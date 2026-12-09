//! A named pipe that only the user who made it can open.

use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF,
    ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    LocalFree, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateEventW, GetCurrentProcess, INFINITE,
    OpenProcessToken, WaitForSingleObject,
};

/// How long a client waits for the daemon to take another connection. A
/// daemon handing over to its successor takes none until that one listens.
const BUSY_PATIENCE: Duration = Duration::from_secs(5);

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A handle this process owns, closed when dropped.
struct Handle(HANDLE);

// SAFETY: a kernel handle names an object any thread of the process may use.
unsafe impl Send for Handle {}
// SAFETY: every call made through a shared handle is one the kernel serialises itself.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and nothing else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    /// Keep what a call returned, unless it returned no handle.
    fn checked(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Handle(handle))
    }

    /// An event that stays signalled once set, for one overlapped call.
    fn event() -> io::Result<Self> {
        // SAFETY: both pointers may be null, which asks for the defaults and no name.
        Self::checked(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
    }
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn failed(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

fn last_error() -> u32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
}

/// FNV-1a, which names the same store the same way in every build.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn pipe_name(prefix: &str, real_store: &str) -> String {
    format!(r"\\.\pipe\{prefix}{:016x}", fnv1a(real_store.to_lowercase().as_bytes()))
}

/// A pipe of a store's, named from `prefix` and the store's real path.
pub fn pipe_for(store: &Path, prefix: &str) -> PathBuf {
    let real = std::fs::canonicalize(store).or_else(|_| std::path::absolute(store));
    PathBuf::from(pipe_name(prefix, &real.unwrap_or_else(|_| store.to_path_buf()).to_string_lossy()))
}

/// Where a store's daemon listens.
pub fn socket_path(store: &Path) -> PathBuf {
    pipe_for(store, "skbd-")
}

/// The outcome of one overlapped call: how many bytes it moved.
///
/// `began` is what the call returned. `patience` is how long to wait for it,
/// and a call that outlasts it is cancelled.
fn settle(handle: HANDLE, began: i32, waited: &mut OVERLAPPED, patience: u32) -> io::Result<usize> {
    if began == 0 {
        let code = last_error();
        if code != ERROR_IO_PENDING {
            return Err(failed(code));
        }
        // SAFETY: the event is open for as long as `waited`, which holds it, is in use.
        let woke = unsafe { WaitForSingleObject(waited.hEvent, patience) };
        if woke != WAIT_OBJECT_0 {
            // SAFETY: `waited` is the call begun on `handle`, and both outlive this.
            unsafe { CancelIoEx(handle, waited) };
        }
    }
    let mut moved = 0u32;
    // SAFETY: `waited` is the call begun on `handle`. Waiting here means the
    // kernel has let go of `waited` and the caller's buffer before this returns.
    let done = unsafe { GetOverlappedResult(handle, waited, &mut moved, 1) };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(moved as usize)
}

/// One connection between a client and the daemon.
pub struct Stream {
    pipe: Handle,
    /// How long a read waits, in milliseconds, shared by every clone.
    patience: Arc<AtomicU32>,
}

impl Stream {
    fn new(pipe: Handle) -> Self {
        Stream { pipe, patience: Arc::new(AtomicU32::new(INFINITE)) }
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        let mut copy: HANDLE = std::ptr::null_mut();
        // SAFETY: the pipe is open, `copy` is a valid place for the new handle,
        // and the pseudo handle of this process needs no closing.
        let made = unsafe {
            let me = GetCurrentProcess();
            DuplicateHandle(me, self.pipe.0, me, &mut copy, 0, 0, DUPLICATE_SAME_ACCESS)
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Stream { pipe: Handle(copy), patience: Arc::clone(&self.patience) })
    }

    /// Whether the other end still has the connection open.
    pub fn is_connected(&self) -> bool {
        let mut waiting = 0;
        let none = std::ptr::null_mut();
        // SAFETY: the pipe is open, nothing is read into, and `waiting` is a valid place for the count.
        unsafe { PeekNamedPipe(self.pipe.0, std::ptr::null_mut(), 0, none, &mut waiting, none) != 0 }
    }

    /// Give up waiting on a read after this long. `None` waits forever.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        let millis = match timeout {
            Some(limit) => u32::try_from(limit.as_millis()).unwrap_or(INFINITE - 1).clamp(1, INFINITE - 1),
            None => INFINITE,
        };
        self.patience.store(millis, Ordering::Relaxed);
        Ok(())
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let event = Handle::event()?;
        let mut waited = OVERLAPPED { hEvent: event.0, ..Default::default() };
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `buf` is valid for `len` bytes, and `settle` does not return
        // until the kernel is done with it and with `waited`.
        let began = unsafe { ReadFile(self.pipe.0, buf.as_mut_ptr(), len, std::ptr::null_mut(), &mut waited) };
        match settle(self.pipe.0, began, &mut waited, self.patience.load(Ordering::Relaxed)) {
            Ok(n) => Ok(n),
            Err(err) => match err.raw_os_error().map(|code| code as u32) {
                // The other end closing is the end of what there is to read.
                Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_HANDLE_EOF) => Ok(0),
                Some(ERROR_OPERATION_ABORTED) => Err(io::ErrorKind::TimedOut.into()),
                _ => Err(err),
            },
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let event = Handle::event()?;
        let mut waited = OVERLAPPED { hEvent: event.0, ..Default::default() };
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `buf` is valid for `len` bytes, and `settle` does not return
        // until the kernel is done with it and with `waited`.
        let began = unsafe { WriteFile(self.pipe.0, buf.as_ptr(), len, std::ptr::null_mut(), &mut waited) };
        settle(self.pipe.0, began, &mut waited, INFINITE)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The current user's SID, as text.
fn user_sid() -> io::Result<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid place for the handle, and the pseudo handle needs no closing.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Handle(token);
    // A TOKEN_USER and the SID it points at, which is at most 68 bytes. The words keep it aligned.
    let mut user = [0u64; 16];
    let mut used = 0u32;
    let size = std::mem::size_of_val(&user) as u32;
    // SAFETY: `user` is writable for `size` bytes and aligned for a TOKEN_USER.
    if unsafe { GetTokenInformation(token.0, TokenUser, user.as_mut_ptr().cast(), size, &mut used) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: the call above filled `user` with a TOKEN_USER, whose SID lies inside it.
    if unsafe { ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `text` is the NUL-terminated string the call above allocated, freed once it is copied.
    unsafe {
        let len = (0..).take_while(|at| *text.add(*at) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// A security descriptor that lets the current user in and nobody else.
struct OnlyMe(*mut c_void);

impl OnlyMe {
    fn new() -> io::Result<Self> {
        let rule = wide(format!("D:P(A;;GA;;;{})", user_sid()?).as_ref());
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `rule` is NUL-terminated, and `descriptor` is a valid place for the result.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rule.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OnlyMe(descriptor))
    }
}

impl Drop for OnlyMe {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated by the call in `new` and is freed once.
        unsafe { LocalFree(self.0) };
    }
}

/// Where a server takes connections.
pub struct Listener {
    name: Vec<u16>,
    /// The instance the next client connects to. One always exists while the
    /// server lives, so the name is never free for another to take.
    waiting: Mutex<Option<Handle>>,
    held: Mutex<Held>,
    changed: Condvar,
}

/// A listener that is taking no connections for now.
#[derive(Default)]
struct Held {
    on: bool,
    /// An instance no client can reach, which keeps the name meanwhile.
    parked: Option<Handle>,
}

/// Lets a listener take connections again when dropped.
pub struct Hold<'a>(&'a Listener);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        lock(&self.0.held).on = false;
        self.0.changed.notify_all();
    }
}

impl Listener {
    fn new(name: Vec<u16>, first: Handle) -> Self {
        Listener { name, waiting: Mutex::new(Some(first)), held: Mutex::default(), changed: Condvar::new() }
    }

    fn instance(name: &[u16], first: bool) -> io::Result<Handle> {
        let only_me = OnlyMe::new()?;
        let security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: only_me.0,
            bInheritHandle: 0,
        };
        let open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // SAFETY: `name` is NUL-terminated, and `security` and what it points at outlive the call.
        Handle::checked(unsafe {
            CreateNamedPipeW(name.as_ptr(), open, mode, PIPE_UNLIMITED_INSTANCES, 65536, 65536, 0, &security)
        })
    }

    /// Wait for a client on the waiting instance, and leave another waiting.
    fn accept(&self) -> io::Result<Stream> {
        loop {
            let mut waiting = lock(&self.waiting);
            let pipe = match waiting.take() {
                Some(pipe) => pipe,
                None => Self::instance(&self.name, false)?,
            };
            let event = Handle::event()?;
            let mut waited = OVERLAPPED { hEvent: event.0, ..Default::default() };
            // SAFETY: the pipe is open, and `settle` does not return until the kernel is done with `waited`.
            let began = unsafe { ConnectNamedPipe(pipe.0, &mut waited) };
            // A client may connect, and even leave, before it is waited for.
            let connected = if began == 0 && [ERROR_PIPE_CONNECTED, ERROR_NO_DATA].contains(&last_error()) {
                Ok(0)
            } else {
                settle(pipe.0, began, &mut waited, INFINITE)
            };
            let mut held = lock(&self.held);
            if !held.on {
                *waiting = Self::instance(&self.name, false).ok();
                return connected.map(|_| Stream::new(pipe));
            }
            // A connected instance takes no other client, and the name stays this process's.
            held.parked = Some(pipe);
            self.changed.notify_all();
            while held.on {
                held = self.changed.wait(held).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            *waiting = Self::instance(&self.name, false).ok();
            held.parked = None;
        }
    }

    /// Each connection as it is made.
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        std::iter::repeat_with(|| self.accept())
    }

    /// Take no connection until the guard is dropped, and keep the name. A
    /// client that connects meanwhile reaches whoever else listens on it.
    pub fn hold(&self) -> Hold<'_> {
        let mut held = lock(&self.held);
        held.on = true;
        while held.parked.is_none() {
            // Whoever waits for a client is woken by one, and parks the instance it came in on.
            drop(open(&self.name));
            let waited = self.changed.wait_timeout(held, Duration::from_millis(50));
            held = waited.unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
        Hold(self)
    }
}

/// Open a pipe as its client, when an instance of it is waiting for one.
fn open(name: &[u16]) -> io::Result<Handle> {
    // Identification stops the server acting as whoever connects.
    let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
    let access = GENERIC_READ | GENERIC_WRITE;
    // SAFETY: `name` is NUL-terminated, and the null pointers ask for the defaults.
    Handle::checked(unsafe {
        CreateFileW(name.as_ptr(), access, 0, std::ptr::null(), OPEN_EXISTING, flags, std::ptr::null_mut())
    })
}

/// Connect to whoever listens on a pipe.
pub fn connect_to(pipe: &Path) -> io::Result<Stream> {
    let name = wide(pipe.as_os_str());
    let begun = Instant::now();
    loop {
        match open(&name) {
            Ok(pipe) => return Ok(Stream::new(pipe)),
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && begun.elapsed() < BUSY_PATIENCE => {
                // SAFETY: `name` is NUL-terminated.
                unsafe { WaitNamedPipeW(name.as_ptr(), 200) };
            }
            Err(err) => return Err(err),
        }
    }
}

/// Connect to a store's daemon.
pub fn connect(store: &Path) -> io::Result<Stream> {
    connect_to(&socket_path(store))
}

/// Listen on a pipe. Only one process can make a pipe's first instance, so
/// `first` fails with access denied while another holds the name. Without
/// it, this listens beside whoever of the same user already does.
pub fn listen_on(pipe: &Path, first: bool) -> io::Result<Listener> {
    let name = wide(pipe.as_os_str());
    let instance = Listener::instance(&name, first)?;
    Ok(Listener::new(name, instance))
}

/// Listen for a store. A daemon that already holds the name is found by trying.
pub fn bind(store: &Path, _answering: impl FnOnce() -> bool) -> Result<Listener> {
    let path = socket_path(store);
    match listen_on(&path, true) {
        Ok(listener) => Ok(listener),
        Err(err) if err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            bail!("a daemon is already running for {}", store.display())
        }
        Err(err) => Err(err).with_context(|| format!("could not listen on {}", path.display())),
    }
}

/// A pipe's name is gone once the daemon is.
pub fn unlisten(_store: &Path) {}

/// The command that runs `bin` as a store's daemon.
///
/// A running program cannot be written over, so the daemon runs from a copy
/// in the store and the next build can replace `bin`. `SKBD_BIN` tells the
/// copy where the program it stands for is.
pub fn daemon_command(store: &Path, bin: &Path) -> io::Result<Command> {
    let dir = store.join("run");
    std::fs::create_dir_all(&dir)?;
    let built = std::fs::metadata(bin)?.modified()?;
    let stamp = built.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |at| at.as_millis());
    let copy = dir.join(format!("skbd-{stamp:x}.exe"));
    if !copy.exists() {
        std::fs::copy(bin, &copy)?;
    }
    // A copy that a daemon is still running from stays until a later start.
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.path() != copy && name.starts_with("skbd-") && name.ends_with(".exe") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let mut command = Command::new(copy);
    command.env("SKBD_BIN", bin);
    Ok(command)
}

/// Start a program that outlives this one, with no console of its own and
/// outside any job this process is in.
///
/// A new process is given every handle of this one that can be inherited.
/// Whoever reads this command's output would wait on the daemon's copy of it,
/// so the three this process was started with are kept back.
pub fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    for ours in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: changes one flag of a handle of this process, and fails harmlessly when there is none.
        unsafe { SetHandleInformation(GetStdHandle(ours), HANDLE_FLAG_INHERIT, 0) };
    }
    let apart = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    match command.creation_flags(apart | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        // A job that forbids leaving it refuses the flag.
        Err(err) if err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => command.creation_flags(apart).spawn(),
        started => started,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    fn pair(store: &Path) -> (Listener, Stream, Stream) {
        let listener = bind(store, || false).unwrap();
        let client = connect(store).unwrap();
        let served = listener.incoming().next().unwrap().unwrap();
        (listener, client, served)
    }

    #[test]
    fn a_store_has_the_same_pipe_in_every_build() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(pipe_name("skbd-", r"\\?\C:\Users\Me\.skeinboard"), r"\\.\pipe\skbd-5f1158b39f4a0627");
        assert_eq!(pipe_name("skbd-host-", r"\\?\C:\Users\Me\.skeinboard"), r"\\.\pipe\skbd-host-5f1158b39f4a0627");
        assert_eq!(
            pipe_name("skbd-", r"\\?\c:\users\me\.SKEINBOARD"),
            pipe_name("skbd-", r"\\?\C:\Users\Me\.skeinboard")
        );
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(socket_path(dir.path()), socket_path(&dir.path().join(".")));
    }

    #[test]
    fn what_one_end_writes_the_other_reads() {
        let dir = tempfile::tempdir().unwrap();
        let (_listener, mut client, mut served) = pair(dir.path());
        client.write_all(b"ping\n").unwrap();
        let mut line = String::new();
        BufReader::new(served.try_clone().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "ping\n");
        served.write_all(b"pong\n").unwrap();
        drop(served);
        let mut rest = String::new();
        client.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "pong\n", "what was written before the end closed is still read, and then the end");
    }

    #[test]
    fn one_stream_is_read_and_written_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (_listener, client, served) = pair(dir.path());
        let mut reading = BufReader::new(served.try_clone().unwrap());
        let mut writing = served;
        // The daemon's shape: one thread blocked in a read while another writes.
        let reader = std::thread::spawn(move || {
            let mut line = String::new();
            reading.read_line(&mut line).unwrap();
            line
        });
        std::thread::sleep(Duration::from_millis(100));
        let begun = Instant::now();
        writing.write_all(b"event\n").unwrap();
        assert!(begun.elapsed() < Duration::from_secs(2), "the write waited for the read");

        let mut theirs = BufReader::new(client.try_clone().unwrap());
        let mut line = String::new();
        theirs.read_line(&mut line).unwrap();
        assert_eq!(line, "event\n");
        let mut client = client;
        client.write_all(b"typed\n").unwrap();
        assert_eq!(reader.join().unwrap(), "typed\n");
    }

    #[test]
    fn a_read_gives_up_when_its_time_runs_out() {
        let dir = tempfile::tempdir().unwrap();
        let (_listener, client, mut served) = pair(dir.path());
        let mut reading = client.try_clone().unwrap();
        // Set on one handle and honoured by its clone, as a client's two halves need.
        client.set_read_timeout(Some(Duration::from_millis(150))).unwrap();
        let begun = Instant::now();
        let quiet = reading.read(&mut [0u8; 8]).unwrap_err();
        assert_eq!(quiet.kind(), io::ErrorKind::TimedOut);
        assert!(begun.elapsed() >= Duration::from_millis(100) && begun.elapsed() < Duration::from_secs(5));

        // The stream still works afterwards.
        served.write_all(b"late").unwrap();
        let mut buf = [0u8; 8];
        let n = reading.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"late");
    }

    #[test]
    fn a_second_daemon_is_refused_while_the_first_listens() {
        let dir = tempfile::tempdir().unwrap();
        let first = bind(dir.path(), || true).unwrap();
        let refused = bind(dir.path(), || true).err().unwrap().to_string();
        assert!(refused.starts_with("a daemon is already running for"), "{refused}");
        assert!(connect(dir.path()).is_ok());
        drop(first);
        assert!(connect(dir.path()).is_err(), "nothing listens once the daemon has gone");
        assert!(bind(dir.path(), || false).is_ok());
    }

    #[test]
    fn a_held_listener_keeps_the_name_and_leaves_clients_to_another() {
        let dir = tempfile::tempdir().unwrap();
        let old = Arc::new(bind(dir.path(), || false).unwrap());
        let (taken_tx, taken) = std::sync::mpsc::channel();
        let accepting = Arc::clone(&old);
        std::thread::spawn(move || {
            for stream in accepting.incoming() {
                let _ = taken_tx.send(stream.is_ok());
            }
        });

        let hold = old.hold();
        assert!(bind(dir.path(), || true).is_err(), "the name is still taken");
        let new = listen_on(&socket_path(dir.path()), false).unwrap();
        let mut client = connect(dir.path()).unwrap();
        client.write_all(b"x").unwrap();
        let mut byte = [0u8; 1];
        new.incoming().next().unwrap().unwrap().read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"x");
        assert!(taken.try_recv().is_err(), "the held listener took nobody");

        // Let go, it takes clients again.
        drop(new);
        drop(hold);
        let _client = connect(dir.path()).unwrap();
        assert!(taken.recv_timeout(Duration::from_secs(5)).unwrap());
    }

    #[test]
    fn many_clients_connect_one_after_another() {
        let dir = tempfile::tempdir().unwrap();
        let listener = bind(dir.path(), || false).unwrap();
        let store = dir.path().to_path_buf();
        let clients = std::thread::spawn(move || {
            for n in 0..20u8 {
                let mut client = connect(&store).unwrap();
                client.write_all(&[n]).unwrap();
            }
        });
        for (n, served) in listener.incoming().take(20).enumerate() {
            let mut byte = [0u8; 1];
            served.unwrap().read_exact(&mut byte).unwrap();
            assert_eq!(byte[0], n as u8);
        }
        clients.join().unwrap();
    }
}

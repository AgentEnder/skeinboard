//! One terminal: a pseudoconsole, the process started on it, and the job
//! that holds everything that process starts.

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
    InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
    WaitForSingleObject,
};

use crate::protocol::Open;
use crate::ring::Ring;

/// How much of a terminal's output is kept, so that a daemon which takes
/// over can ask again for what its predecessor was sent and never read.
pub const KEPT: usize = 256 * 1024;

/// How far reading runs ahead of what the stream has been sent. Reading
/// waits beyond this, so nothing unsent is ever dropped, and the rest of
/// `KEPT` is always output that was sent.
const UNSENT: u64 = 64 * 1024;

/// The most bytes in one event.
const CHUNK: usize = 16 * 1024;

/// How often a stream with nothing to send checks that it is still read.
const STILL_LISTENING: Duration = Duration::from_secs(1);

/// How long a job has to empty once it has been ended outright.
const ENDED_WITHIN: Duration = Duration::from_secs(5);

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Keep a handle a call returned.
fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: the caller got `handle` from a call that made it, and nothing else closes it.
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

/// A pipe with one end for each side: the reading end, then the writing one.
fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both are valid places for a handle, and a null pointer asks for the defaults.
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((File::from(owned(read)), File::from(owned(write))))
}

/// A pseudoconsole, closed when dropped. Closing it hangs up on whatever is attached.
struct Console(HPCON);

// SAFETY: a pseudoconsole is a kernel object any thread may use.
unsafe impl Send for Console {}

impl Console {
    fn new(cols: u16, rows: u16, input: &File, output: &File, flags: u32) -> io::Result<Self> {
        let size = COORD { X: cols as i16, Y: rows as i16 };
        let mut console: HPCON = 0;
        // SAFETY: both handles are open, and `console` is a valid place for the result.
        let made =
            unsafe { CreatePseudoConsole(size, input.as_raw_handle(), output.as_raw_handle(), flags, &mut console) };
        if made != 0 {
            return Err(io::Error::other(format!("the system made no console ({made:#010x})")));
        }
        Ok(Console(console))
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        // SAFETY: the console is open while `self` lives.
        let sized = unsafe { ResizePseudoConsole(self.0, COORD { X: cols as i16, Y: rows as i16 }) };
        if sized != 0 {
            return Err(io::Error::other(format!("the console took no new size ({sized:#010x})")));
        }
        Ok(())
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: the console is open, and this is the one place it is closed.
        unsafe { ClosePseudoConsole(self.0) };
    }
}

/// A job that ends every process in it when its last handle is closed, and
/// that no process leaves.
struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: null pointers ask for the default security and no name.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Job(owned(job));
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        // SAFETY: `limits` is the structure this class takes, valid for `size` bytes.
        let set = unsafe {
            SetInformationJobObject(job.raw(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    /// How many processes in the job are running.
    fn running(&self) -> u32 {
        let mut counts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let size = size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32;
        // SAFETY: `counts` is the structure this class fills, valid for `size` bytes.
        let read = unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectBasicAccountingInformation,
                (&raw mut counts).cast(),
                size,
                std::ptr::null_mut(),
            )
        };
        if read == 0 { 0 } else { counts.ActiveProcesses }
    }

    /// Wait up to `patience` for the job to empty, and say whether it did.
    fn emptied(&self, patience: Duration) -> bool {
        let begun = Instant::now();
        while self.running() > 0 {
            if begun.elapsed() >= patience {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    fn end(&self) {
        // SAFETY: the job is open while `self` lives.
        unsafe { TerminateJobObject(self.raw(), 1) };
    }
}

/// The attributes a process is created with, freed when dropped.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0usize;
        // SAFETY: a null list asks only for the size.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size) };
        // Words, so that the list is aligned as the system expects.
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `list` is writable for `size` bytes.
        if unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), count, 0, &mut size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Attributes(list))
    }

    /// Set one attribute. `value` is read when the process is created, so
    /// what it points at outlives that.
    fn set(&mut self, attribute: u32, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: the list was initialised with room for this, and the caller keeps `value` alive.
        let set = unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                attribute as usize,
                value,
                size,
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if set == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new` and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

/// An environment as `CreateProcessW` reads it.
fn environment(vars: &[(String, String)]) -> Vec<u16> {
    let mut block: Vec<u16> = Vec::new();
    for (key, value) in vars {
        block.extend(format!("{key}={value}").encode_utf16().chain([0]));
    }
    // The block ends with an empty string, and an empty block is two of them.
    block.resize(block.len().max(1) + 1, 0);
    block
}

/// Start `open`'s process on `console` and in `job`, and answer with its handle and pid.
fn spawn(console: &Console, job: &Job, open: &Open) -> io::Result<(OwnedHandle, u32)> {
    let jobs = [job.raw()];
    let mut attributes = Attributes::new(2)?;
    // The console is passed as the value itself, and the jobs as a list.
    attributes.set(PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console.0 as *const c_void, size_of::<HPCON>())?;
    attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr().cast(), size_of_val(&jobs))?;

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // With no handles named, a process can end up writing where this one's
    // output goes and not to its console.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    startup.lpAttributeList = attributes.0.as_mut_ptr().cast();

    let exe = wide(&open.exe);
    let mut line = wide(&open.line);
    let env = environment(&open.env);
    let cwd = open.cwd.as_deref().filter(|cwd| !cwd.is_empty()).map(wide);
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: every string is NUL-terminated and outlives the call, `line` is
    // writable as the call requires, `env` ends with two NULs, and `startup`
    // is an extended structure, as the flag says, whose list `attributes` keeps alive.
    let made = unsafe {
        CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr().cast(),
            cwd.as_ref().map_or(std::ptr::null(), |cwd| cwd.as_ptr()),
            (&raw const startup).cast::<STARTUPINFOW>(),
            &mut started,
        )
    };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(owned(started.hThread));
    Ok((owned(started.hProcess), started.dwProcessId))
}

/// Let ctrl-c interrupt the programs this process starts. A process started in
/// a group of its own ignores ctrl-c, and so does everything it starts.
pub fn hear_ctrl_c() {
    // SAFETY: no handler is named, so this only clears the flag that ignores ctrl-c.
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

/// Start `exe` with `args` apart from the console and any job of this
/// process. It inherits no handle, so nobody waits on it for a pipe of
/// theirs to close.
pub fn start_apart(exe: &std::path::Path, args: &str) -> io::Result<()> {
    let program = wide(exe);
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let apart = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    let start = |flags: u32| {
        let mut line = wide(format!("\"{}\" {args}", exe.display()));
        let mut started = PROCESS_INFORMATION::default();
        // SAFETY: both strings are NUL-terminated and outlive the call, `line`
        // is writable as the call requires, and the null pointers ask for the defaults.
        let made = unsafe {
            CreateProcessW(
                program.as_ptr(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                flags,
                std::ptr::null(),
                std::ptr::null(),
                &startup,
                &mut started,
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        drop((owned(started.hThread), owned(started.hProcess)));
        Ok(())
    };
    match start(apart | CREATE_BREAKAWAY_FROM_JOB) {
        // A job that forbids leaving it refuses the flag.
        Err(err) if err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => start(apart),
        started => started,
    }
}

/// What a terminal has written and who is being sent it.
struct Shown {
    ring: Ring,
    /// The offset the stream has been sent up to.
    sent: u64,
    /// Which stream is the terminal's. An attach takes the next number, and
    /// a stream that finds another's stops.
    stream: u64,
    /// How the process ended.
    exited: Option<i32>,
    /// Nothing more will be read from the console.
    drained: bool,
    /// The terminal is being ended, and what it still writes is dropped.
    closing: bool,
}

pub struct Terminal {
    pub pid: u32,
    process: OwnedHandle,
    job: Job,
    /// Where typing goes.
    keys: Mutex<File>,
    /// `None` once the console has been closed.
    console: Mutex<Option<Console>>,
    shown: Mutex<Shown>,
    changed: Condvar,
}

impl Terminal {
    /// Start a process on a console of its own and in a job of its own.
    pub fn start(open: &Open) -> io::Result<Arc<Self>> {
        let (keys_read, keys) = pipe()?;
        let (screen, screen_write) = pipe()?;
        let console = Console::new(open.cols, open.rows, &keys_read, &screen_write, open.flags)?;
        // The console holds its own copies. Keeping these would hide its end.
        drop((keys_read, screen_write));
        let job = Job::new()?;
        let (process, pid) = spawn(&console, &job, open)?;
        let shown = Shown { ring: Ring::new(KEPT), sent: 0, stream: 0, exited: None, drained: false, closing: false };
        let terminal = Arc::new(Terminal {
            pid,
            process,
            job,
            keys: Mutex::new(keys),
            console: Mutex::new(Some(console)),
            shown: Mutex::new(shown),
            changed: Condvar::new(),
        });
        let reading = Arc::clone(&terminal);
        std::thread::Builder::new().name(format!("read {}", open.id)).spawn(move || reading.read_all(screen))?;
        let waiting = Arc::clone(&terminal);
        std::thread::Builder::new().name(format!("wait {}", open.id)).spawn(move || waiting.wait())?;
        Ok(terminal)
    }

    /// Read the console until it closes. Reading stops while too much is
    /// unsent, which in time stops the process writing.
    fn read_all(&self, mut screen: File) {
        let mut buffer = [0u8; CHUNK];
        loop {
            {
                let mut shown = lock(&self.shown);
                while !shown.closing && shown.ring.end() - shown.sent > UNSENT {
                    shown = self.changed.wait(shown).unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
            let n = match screen.read(&mut buffer) {
                Ok(n) if n > 0 => n,
                _ => break,
            };
            let mut shown = lock(&self.shown);
            if !shown.closing {
                shown.ring.push(&buffer[..n]);
            }
            self.changed.notify_all();
        }
        lock(&self.shown).drained = true;
        self.changed.notify_all();
    }

    /// Wait for the process to end, then hang up. The console's output only
    /// ends once it is closed, so that is what lets the reader finish.
    fn wait(&self) {
        let mut code = 0u32;
        // SAFETY: the process handle is open while `self` lives, and `code` is a valid place for the answer.
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), INFINITE);
            GetExitCodeProcess(self.process.as_raw_handle(), &mut code);
        }
        lock(&self.shown).exited = Some(code as i32);
        self.changed.notify_all();
        self.hang_up();
    }

    /// Close the console. On some systems that waits for its output to be
    /// read, which the reader thread goes on doing.
    fn hang_up(&self) {
        let console = lock(&self.console).take();
        drop(console);
    }

    pub fn exited(&self) -> Option<i32> {
        lock(&self.shown).exited
    }

    pub fn write(&self, bytes: &[u8]) -> io::Result<()> {
        lock(&self.keys).write_all(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        match lock(&self.console).as_ref() {
            Some(console) => console.resize(cols, rows),
            None => Err(io::Error::other("the terminal has ended")),
        }
    }

    /// Become the terminal's stream, from the nearest offset to `from` that
    /// is still kept, and answer with that offset.
    pub fn attach(&self, from: u64) -> (u64, u64) {
        let mut shown = lock(&self.shown);
        shown.stream += 1;
        shown.sent = shown.ring.nearest(from);
        self.changed.notify_all();
        (shown.stream, shown.sent)
    }

    /// Give `send` each chunk from `at` on as it is written, until the
    /// terminal ends, `send` fails, `listening` says nobody is there or
    /// another stream takes over. Answers with how the terminal ended when
    /// it did.
    pub fn stream(
        &self,
        stream: u64,
        mut at: u64,
        mut send: impl FnMut(&[u8]) -> bool,
        listening: impl Fn() -> bool,
    ) -> Option<i32> {
        loop {
            let chunk = {
                let mut shown = lock(&self.shown);
                loop {
                    if shown.stream != stream {
                        return None;
                    }
                    if at < shown.ring.end() {
                        break shown.ring.read(at, CHUNK);
                    }
                    if shown.closing || (shown.drained && shown.exited.is_some()) {
                        return Some(shown.exited.unwrap_or(-1));
                    }
                    // A quiet terminal sends nothing that would find its reader gone.
                    shown = match self.changed.wait_timeout(shown, STILL_LISTENING) {
                        Ok((shown, _)) => shown,
                        Err(poisoned) => poisoned.into_inner().0,
                    };
                    if !listening() {
                        return None;
                    }
                }
            };
            if !send(&chunk) {
                return None;
            }
            at += chunk.len() as u64;
            let mut shown = lock(&self.shown);
            if shown.stream != stream {
                return None;
            }
            shown.sent = at;
            self.changed.notify_all();
        }
    }

    /// Hang up on everything the terminal started, end outright whatever is
    /// still running after `grace`, and wait until it has gone.
    pub fn end(self: &Arc<Self>, grace: Duration) {
        lock(&self.shown).closing = true;
        self.changed.notify_all();
        // Apart, because closing a console can wait on the processes attached to it.
        let hung = Arc::clone(self);
        std::thread::spawn(move || hung.hang_up());
        if !self.job.emptied(grace) {
            self.job.end();
            self.job.emptied(ENDED_WITHIN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_is_one_block_that_ends_twice() {
        let block = environment(&[("A".into(), "1".into()), ("Path".into(), "C:\\x".into())]);
        assert_eq!(String::from_utf16_lossy(&block), "A=1\0Path=C:\\x\0\0");
        assert_eq!(environment(&[]), [0, 0]);
    }
}

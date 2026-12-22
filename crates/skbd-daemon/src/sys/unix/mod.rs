//! A pty the daemon holds the master of, and a daemon that becomes its
//! successor in place, which inherits every descriptor it is left.

mod procs;

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use skbd_daemon_client::daemon::{Listener, OpenTerm};

use super::{HANDOFF_VAR, handoff_path, new_handoff, not_ours};

/// Whether a daemon can become the build on disk and keep its terminals.
pub const RELOADS: bool = true;

/// Whether a reload turns this process into its successor.
pub const IN_PLACE: bool = true;

/// The file whose date says which build is on disk.
pub fn program_on_disk() -> io::Result<PathBuf> {
    std::env::current_exe()
}

/// What a program must read to take over from this daemon.
pub fn reads(handoff: u32) -> String {
    handoff.to_string()
}

/// Terminals here are the daemon's own children.
pub fn host() -> Result<()> {
    bail!("terminals need no host on this system")
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Whether a descriptor is closed when this process becomes another program.
fn close_on_exec(fd: RawFd, on: bool) -> io::Result<()> {
    // SAFETY: `fcntl` with these commands reads and sets one flag of a
    // descriptor and touches no memory.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 {
            -1
        } else {
            libc::fcntl(fd, libc::F_SETFD, if on { flags | libc::FD_CLOEXEC } else { flags & !libc::FD_CLOEXEC })
        }
    };
    if set < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// One argument quoted for a POSIX shell.
fn quoted(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn command_of(open: &OpenTerm, term: &str) -> CommandBuilder {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".to_string());
    let mut command = if open.argv.is_empty() {
        let mut command = CommandBuilder::new(&shell);
        command.arg("-l");
        command
    } else if open.shell {
        // A login, interactive shell reads the same profile a terminal window
        // does, so the program is found on the PATH a person would have.
        let line = open.argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
        let mut command = CommandBuilder::new(&shell);
        command.args(["-l", "-i", "-c", &format!("exec {line}")]);
        command
    } else {
        let mut command = CommandBuilder::new(&open.argv[0]);
        command.args(&open.argv[1..]);
        command
    };
    for (key, _) in std::env::vars() {
        if not_ours(&key) {
            command.env_remove(&key);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("SKBD_TERM", term);
    for (key, value) in &open.env {
        command.env(key, value);
    }
    if let Some(cwd) = open.cwd.as_deref().filter(|c| !c.is_empty()) {
        command.cwd(cwd);
    }
    command
}

/// What waiting on a pty found.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// There is something to take, or the other end has closed.
    Now,
    /// Nothing came in the time allowed.
    Quiet,
    Failed,
}

/// What one read took off a pty.
pub enum Taken {
    Bytes(usize),
    /// Nothing this time, and asking again may find some.
    Nothing,
    Closed,
}

/// The pty's part of a terminal handed from one daemon to the next.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Carry {
    /// The pty, which the successor inherits under the same number.
    fd: Option<i32>,
    /// What an ended terminal's process left running.
    #[serde(default)]
    left: Vec<procs::Named>,
}

/// The processes to end when a terminal is closed.
pub struct Tree(Vec<procs::Named>);

impl Tree {
    /// End them and whatever they start meanwhile, and wait until they have
    /// gone. Each is hung up on first, and anything still running after
    /// `grace` is ended outright.
    pub fn end(self, grace: Duration) {
        procs::end(self.0, grace);
    }
}

/// A terminal's process and this daemon's end of the pty it runs on.
pub struct Pty {
    /// `None` once a terminal that had ended was carried over.
    master: Option<OwnedFd>,
    pid: Option<i32>,
    /// What the process had started that was still running when it ended.
    left: Mutex<Vec<procs::Named>>,
}

impl Pty {
    /// Start a process on a new pty. `shown` is how its command is named to a person.
    pub fn open(term: &str, open: &OpenTerm, shown: &str, cols: u16, rows: u16) -> Result<Self> {
        let size = PtySize { rows, cols, pixel_width: 0, pixel_height: 0 };
        let pair = native_pty_system().openpty(size).context("could not open a pty")?;
        let command = command_of(open, term);
        let child = pair.slave.spawn_command(command).with_context(|| format!("could not start {shown}"))?;
        // The child holds its own end. Keeping ours open would hide its exit.
        drop(pair.slave);

        // The pty and the pid are all a successor daemon can inherit, so they are all that is kept.
        let ours = pair.master.as_raw_fd().context("the pty has no descriptor")?;
        // SAFETY: `ours` is open for as long as `pair.master` lives, which is past this call.
        let master = unsafe { BorrowedFd::borrow_raw(ours) }.try_clone_to_owned()?;
        Ok(Pty { master: Some(master), pid: child.process_id().map(|pid| pid as i32), left: Mutex::new(Vec::new()) })
    }

    /// Take a pty over from the daemon this one replaced. `live` says its
    /// process had not ended.
    pub fn adopt(carry: Carry, pid: Option<u32>, live: bool) -> io::Result<Self> {
        let master = match carry.fd.filter(|_| live) {
            Some(fd) => {
                close_on_exec(fd, true)?;
                // SAFETY: the predecessor left `fd` open for this process alone, and the line above found it open.
                Some(unsafe { OwnedFd::from_raw_fd(fd) })
            }
            None => None,
        };
        Ok(Pty { master, pid: pid.map(|pid| pid as i32), left: Mutex::new(carry.left) })
    }

    /// What a successor needs to take this pty over.
    pub fn carry(&self, live: bool) -> Carry {
        let fd = self.master.as_ref().map(|fd| fd.as_raw_fd()).filter(|_| live);
        Carry { fd, left: lock(&self.left).clone() }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid.map(|pid| pid as u32)
    }

    /// Whether there is a pty to read.
    pub fn is_open(&self) -> bool {
        self.master.is_some()
    }

    /// Wait up to `patience` for something to take. Waiting takes nothing off the pty.
    pub fn ready(&self, patience: Duration) -> Ready {
        let Some(fd) = self.master.as_ref().map(|fd| fd.as_raw_fd()) else { return Ready::Failed };
        let mut waited = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        loop {
            // SAFETY: `waited` is one valid pollfd, and `fd` is open while `self` lives.
            let ready = unsafe { libc::poll(&mut waited, 1, patience.as_millis() as libc::c_int) };
            match ready {
                0 => return Ready::Quiet,
                n if n > 0 => return Ready::Now,
                _ if [libc::EINTR, libc::EAGAIN].contains(&errno()) => continue,
                _ => return Ready::Failed,
            }
        }
    }

    pub fn read(&self, buffer: &mut [u8]) -> Taken {
        let Some(fd) = self.master.as_ref().map(|fd| fd.as_raw_fd()) else { return Taken::Closed };
        // SAFETY: `buffer` is valid for its whole length, and `fd` is open while `self` lives.
        let n = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        match n {
            n if n > 0 => Taken::Bytes(n as usize),
            n if n < 0 && [libc::EINTR, libc::EAGAIN].contains(&errno()) => Taken::Nothing,
            _ => Taken::Closed,
        }
    }

    pub fn write(&self, mut bytes: &[u8]) -> Result<()> {
        let fd = self.master.as_ref().context("the terminal has ended")?.as_raw_fd();
        while !bytes.is_empty() {
            // SAFETY: `bytes` is valid for its whole length, and `fd` is open while `self` lives.
            let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            if n < 0 && errno() != libc::EINTR {
                return Err(io::Error::last_os_error().into());
            }
            bytes = &bytes[n.max(0) as usize..];
        }
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let fd = self.master.as_ref().context("the terminal has ended")?.as_raw_fd();
        let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: `size` is a valid winsize, which is what this request reads.
        if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// How the process ended, or `None` when it has not and `block` does not
    /// wait for it. One a successor found already gone ended with -1.
    pub fn wait(&self, block: bool) -> Option<i32> {
        let Some(pid) = self.pid else { return Some(-1) };
        let mut status = 0;
        loop {
            // SAFETY: `status` is a valid place for the status, and `pid` is a child of this process.
            let waited = unsafe { libc::waitpid(pid, &mut status, if block { 0 } else { libc::WNOHANG }) };
            if waited == pid {
                let code =
                    if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { 128 + libc::WTERMSIG(status) };
                return Some(code);
            }
            if waited == 0 {
                return None;
            }
            if errno() != libc::EINTR {
                return Some(-1);
            }
        }
    }

    /// Name what the ended process left running. Its pid goes back to the
    /// system once its end is collected, so this follows at once.
    pub fn note_left(&self) {
        if let Some(pid) = self.pid {
            let left = procs::tree_of(pid, &procs::list());
            *lock(&self.left) = left.iter().filter(|p| p.pid != pid).map(procs::Proc::named).collect();
        }
    }

    /// The process and everything it started while `live`, or what was left
    /// of them once it ended.
    pub fn tree(&self, live: bool) -> Tree {
        Tree(match self.pid.filter(|_| live) {
            Some(pid) => procs::tree_of(pid, &procs::list()).iter().map(procs::Proc::named).collect(),
            None => lock(&self.left).clone(),
        })
    }
}

/// A file for the handoff, which has no name by the time anything is in it,
/// so only the successor can read it.
pub fn handoff_file(store: &Path) -> io::Result<File> {
    let at = handoff_path(store);
    let file = new_handoff(&at)?;
    std::fs::remove_file(&at)?;
    Ok(file)
}

/// Become `bin`, which inherits the handoff, the socket and every pty in
/// `carried`. This only returns when that could not be done, and then
/// nothing has changed.
pub fn replace(
    _store: &Path,
    bin: &Path,
    handoff: &File,
    listener: &Listener,
    carried: &[Carry],
    env: &BTreeMap<String, String>,
) -> anyhow::Error {
    let (handoff, listener) = (handoff.as_raw_fd(), listener.as_raw_fd());
    let inherited: Vec<RawFd> = carried.iter().filter_map(|carry| carry.fd).chain([handoff, listener]).collect();
    for fd in &inherited {
        let _ = close_on_exec(*fd, false);
    }
    let mut command = Command::new(bin);
    command.args(["daemon", "run"]).envs(env);
    // The two descriptors, which keep their numbers: the handoff, then the socket.
    command.env(HANDOFF_VAR, format!("{handoff}:{listener}"));
    let failed = command.exec();
    for fd in &inherited {
        let _ = close_on_exec(*fd, true);
    }
    anyhow!(failed)
}

/// The handoff and the socket a predecessor left open for this process.
pub fn handed() -> Option<(File, Listener)> {
    let named = std::env::var(HANDOFF_VAR).ok()?;
    // SAFETY: nothing else is running yet, so no other thread reads the environment.
    unsafe { std::env::remove_var(HANDOFF_VAR) };
    let (file, listener) = named.split_once(':')?;
    let (file, listener): (RawFd, RawFd) = (file.parse().ok()?, listener.parse().ok()?);
    close_on_exec(file, true).ok()?;
    close_on_exec(listener, true).ok()?;
    // SAFETY: the predecessor left both open for this process alone, and the lines above found them open.
    Some(unsafe { (File::from_raw_fd(file), Listener::from_raw_fd(listener)) })
}

/// The predecessor became this process, so nobody waits to hear that its
/// terminals arrived.
pub fn arrived() {}

/// Take a session of our own, so the terminal that started the daemon can
/// close without ending it.
pub fn detach() {
    // SAFETY: `setsid` takes no pointers and only changes this process's
    // session. It fails harmlessly when the process already leads one.
    unsafe {
        libc::setsid();
    }
}

/// What the tests run in a terminal.
#[cfg(test)]
pub mod testing {
    /// Terminals need nothing started first.
    pub fn host() {}

    pub const SAYS_HELLO_AND_EXITS_3: &[&str] = &["/bin/sh", "-c", "printf hello; exit 3"];
    pub const ECHOES: &[&str] = &["/bin/cat"];
    /// A line to type, and what shows once it has been echoed back.
    pub const TYPED: (&str, &str) = ("ping\n", "ping\r\nping");
    pub const SAYS_EARLY_AND_STAYS: &[&str] = &["/bin/sh", "-c", "printf early; sleep 30"];
    pub const SAYS_ITS_ENV: &[&str] = &["/bin/sh", "-c", "printf \"[$SKBD_TERM][$TERM][$EXTRA]\""];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{Feed, Terminal};

    #[test]
    fn closing_a_terminal_ends_everything_its_process_started() {
        // A job of its own, as an interactive shell makes, and a grandchild behind another shell.
        let script = "sleep 600 & sh -c 'sleep 601; true' & printf up; wait";
        let argv = ["/bin/zsh", "-m", "-c", script].map(String::from).to_vec();
        let term = Terminal::open("e", &OpenTerm { name: "t".into(), argv, ..OpenTerm::default() }, || {}).unwrap();
        let (replay, rx) = term.attach();
        let mut seen = replay;
        while !String::from_utf8_lossy(&seen).contains("up") {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Feed::Output(chunk)) => seen.extend_from_slice(&chunk),
                _ => panic!("it did not come up"),
            }
        }
        let root = term.info().pid.unwrap() as i32;
        let started = |all: &[procs::Proc]| procs::tree_of(root, all).len();
        let begun = std::time::Instant::now();
        while started(&procs::list()) < 4 {
            assert!(begun.elapsed() < Duration::from_secs(10), "its children did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let tree: Vec<procs::Named> = procs::tree_of(root, &procs::list()).iter().map(procs::Proc::named).collect();

        term.kill_and_wait();
        let begun = std::time::Instant::now();
        while procs::list().iter().any(|p| tree.contains(&p.named())) {
            assert!(begun.elapsed() < Duration::from_secs(10), "something it started is still running");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn an_argument_is_quoted_for_the_shell() {
        assert_eq!(quoted("it's"), "'it'\\''s'");
        assert_eq!(quoted("a b"), "'a b'");
    }
}

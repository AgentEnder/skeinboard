//! A Unix socket in the store.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use anyhow::{Context, Result, bail};

/// The longest path a Unix socket takes on macOS, less its terminator.
const SOCKET_PATH_MAX: usize = 103;

/// Where a store's daemon listens. A store deep in a temporary directory has
/// a path too long for a socket, so that one listens in `/tmp` under a name
/// made from the store's path.
pub fn socket_path(store: &Path) -> PathBuf {
    let plain = store.join("daemon.sock");
    if plain.as_os_str().len() <= SOCKET_PATH_MAX {
        return plain;
    }
    let mut hasher = DefaultHasher::new();
    store.hash(&mut hasher);
    PathBuf::from(format!("/tmp/skbd-{:016x}.sock", hasher.finish()))
}

/// One connection between a client and the daemon.
pub struct Stream(UnixStream);

impl Stream {
    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Stream)
    }

    /// Give up waiting on a read after this long. `None` waits forever.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Where the daemon takes connections.
pub struct Listener(UnixListener);

impl Listener {
    /// Each connection as it is made.
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        self.0.incoming().map(|stream| stream.map(Stream))
    }
}

impl AsRawFd for Listener {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl FromRawFd for Listener {
    unsafe fn from_raw_fd(fd: RawFd) -> Self {
        // SAFETY: the caller upholds what `UnixListener::from_raw_fd` asks.
        Listener(unsafe { UnixListener::from_raw_fd(fd) })
    }
}

/// Connect to a store's daemon.
pub fn connect(store: &Path) -> io::Result<Stream> {
    UnixStream::connect(socket_path(store)).map(Stream)
}

/// Listen for a store. `answering` says whether a daemon already does.
pub fn bind(store: &Path, answering: impl FnOnce() -> bool) -> Result<Listener> {
    let socket = socket_path(store);
    if socket.exists() {
        if answering() {
            bail!("a daemon is already running for {}", store.display());
        }
        // Left by a daemon that did not get to clean up.
        std::fs::remove_file(&socket)?;
    }
    UnixListener::bind(&socket).map(Listener).with_context(|| format!("could not listen on {}", socket.display()))
}

/// Leave nothing behind for the next daemon to find where this one listened.
pub fn unlisten(store: &Path) {
    let _ = std::fs::remove_file(socket_path(store));
}

/// The command that runs `bin` as a store's daemon.
pub fn daemon_command(_store: &Path, bin: &Path) -> io::Result<Command> {
    Ok(Command::new(bin))
}

/// Start a program that outlives this one. The daemon takes a session of
/// its own as it starts, so closing the terminal that ran this does not end it.
pub fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deep_store_listens_in_tmp() {
        assert_eq!(socket_path(Path::new("/s")), PathBuf::from("/s/daemon.sock"));
        let deep = PathBuf::from(format!("/{}", "x".repeat(120)));
        let path = socket_path(&deep);
        assert!(path.starts_with("/tmp") && path.as_os_str().len() <= SOCKET_PATH_MAX);
        assert_eq!(path, socket_path(&deep));
    }
}

//! A Unix socket in the store, which only its own user may reach.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// The longest path a Unix socket takes on macOS, less its terminator.
const SOCKET_PATH_MAX: usize = 103;

/// Where a store's daemon listens. A store deep in a temporary directory has
/// a path too long for a socket, so that one listens in this user's own
/// directory under `/tmp`, under a name made from the store's path.
pub fn socket_path(store: &Path) -> PathBuf {
    let plain = store.join("daemon.sock");
    if plain.as_os_str().len() <= SOCKET_PATH_MAX {
        return plain;
    }
    let mut hasher = DefaultHasher::new();
    store.hash(&mut hasher);
    own_dir().join(format!("{:016x}.sock", hasher.finish()))
}

fn uid() -> u32 {
    // SAFETY: `getuid` takes nothing and cannot fail.
    unsafe { libc::getuid() }
}

/// The directory that holds the sockets of stores with long paths.
fn own_dir() -> PathBuf {
    PathBuf::from(format!("/tmp/skbd-{}", uid()))
}

/// Refuse a socket in `/tmp` whose directory someone else made or can write to.
/// Anyone can make a directory there under this user's name before this user does.
fn trusted(socket: &Path) -> io::Result<()> {
    let dir = own_dir();
    if socket.parent() != Some(&dir) {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    if meta.is_dir() && meta.uid() == uid() && meta.mode() & 0o077 == 0 {
        return Ok(());
    }
    Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is not this user's alone", dir.display())))
}

/// Whether the other end of a connection is this user.
fn same_user(stream: &UnixStream) -> bool {
    #[cfg(target_os = "linux")]
    let peer = {
        let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` and `len` describe one `ucred`, which is what `SO_PEERCRED` writes.
        let got = unsafe {
            libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len)
        };
        (got == 0).then_some(cred.uid)
    };
    #[cfg(not(target_os = "linux"))]
    let peer = {
        let (mut user, mut group) = (u32::MAX, 0);
        // SAFETY: both pointers are to live integers of the types `getpeereid` writes.
        (unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) } == 0).then_some(user)
    };
    peer == Some(uid())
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
    /// Each connection as it is made. One from another user is dropped unanswered.
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        self.0.incoming().filter(|stream| stream.as_ref().map_or(true, same_user)).map(|stream| stream.map(Stream))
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
    let socket = socket_path(store);
    trusted(&socket)?;
    UnixStream::connect(socket).map(Stream)
}

/// How long a socket that takes connections may go without an answer before
/// its daemon counts as gone.
const SILENT: Duration = Duration::from_secs(5);

/// Listen for a store. `answering` says whether a daemon already does. One
/// that is reloading drops connections, but its socket goes on taking them.
pub fn bind(store: &Path, answering: impl Fn() -> bool) -> Result<Listener> {
    let socket = socket_path(store);
    if socket.parent() == Some(&own_dir()) {
        match std::fs::DirBuilder::new().mode(0o700).create(own_dir()) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
            _ => trusted(&socket)?,
        }
    }
    if socket.exists() {
        let begun = Instant::now();
        while connect(store).is_ok() && begun.elapsed() < SILENT {
            if answering() {
                bail!("a daemon is already running for {}", store.display());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Left by a daemon that did not get to clean up.
        std::fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket).with_context(|| format!("could not listen on {}", socket.display()))?;
    // The socket runs programs as its user, so no other user may open it.
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(Listener(listener))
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
    fn a_deep_store_listens_in_this_users_own_directory() {
        assert_eq!(socket_path(Path::new("/s")), PathBuf::from("/s/daemon.sock"));
        let deep = PathBuf::from(format!("/{}", "x".repeat(120)));
        let path = socket_path(&deep);
        assert!(path.starts_with(own_dir()) && path.as_os_str().len() <= SOCKET_PATH_MAX);
        assert_eq!(path, socket_path(&deep));
    }

    #[test]
    fn the_socket_is_its_users_alone() {
        let short = tempfile::Builder::new().prefix("sk").tempdir_in("/tmp").unwrap();
        let listener = bind(short.path(), || false).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().mode() & 0o777;
        assert_eq!(mode(&socket_path(short.path())), 0o600);

        // This user's own connection is served.
        let _client = connect(short.path()).unwrap();
        assert!(listener.incoming().next().unwrap().is_ok());

        // One that takes connections without answering at first is still there.
        let asked = std::cell::Cell::new(0);
        let answers_late = || asked.replace(asked.get() + 1) == 3;
        assert!(bind(short.path(), answers_late).is_err_and(|err| err.to_string().contains("already running")));

        // One that is gone leaves its socket to the next.
        drop(listener);
        assert!(bind(short.path(), || panic!("nobody is there to ask")).is_ok());

        // A store with a long path listens in a directory nobody else can enter.
        let deep = short.path().join("d".repeat(110));
        std::fs::create_dir(&deep).unwrap();
        let _deep = bind(&deep, || false).unwrap();
        assert_eq!((mode(&own_dir()), mode(&socket_path(&deep))), (0o700, 0o600));
        unlisten(&deep);
    }
}

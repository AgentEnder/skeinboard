//! Terminals that the store's host process owns, and a daemon that hands
//! them to a successor process and then exits.

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use skbd_config::{config, paths};
use skbd_daemon_client::daemon::{Listener, OpenTerm, log_path, skbd_bin, socket_path};
use skbd_daemon_client::sys::{daemon_command, listen_on, spawn_detached};
use skbd_pty_host::protocol::{self, Event, Request, decode, encode};
use skbd_pty_host::sys::{Client, run as run_host, start as start_host};

use super::{HANDOFF_VAR, handoff_path, new_handoff, not_ours};

/// Whether a daemon can become the build on disk and keep its terminals.
pub const RELOADS: bool = true;

/// Whether a reload turns this process into its successor. Here the successor
/// is a process of its own, and the listener steps aside for it.
pub const IN_PLACE: bool = false;

/// The file whose date says which build is on disk. The daemon runs from a
/// copy, and `skbd_bin` is the program the copy was made from.
pub fn program_on_disk() -> io::Result<PathBuf> {
    Ok(skbd_bin())
}

/// What a program must read to take over from this daemon. The host
/// outlives the daemon, so its successor has to speak to the same one.
pub fn reads(handoff: u32) -> String {
    format!("{handoff} {}", protocol::VERSION)
}

/// Run as the store's terminal host.
pub fn host() -> Result<()> {
    skbd_pty_host::sys::hear_ctrl_c();
    run_host(&config::store_dir(), || std::process::exit(0))?;
    Ok(())
}

const PSEUDOCONSOLE_INHERIT_CURSOR: u32 = 0x1;
const PSEUDOCONSOLE_RESIZE_QUIRK: u32 = 0x2;
const PSEUDOCONSOLE_WIN32_INPUT_MODE: u32 = 0x4;

/// The flags a terminal emulator makes a console with, since an emulator is
/// what draws each terminal.
const CONSOLE_FLAGS: u32 = PSEUDOCONSOLE_INHERIT_CURSOR | PSEUDOCONSOLE_RESIZE_QUIRK | PSEUDOCONSOLE_WIN32_INPUT_MODE;

/// What a console that inherits the cursor asks as it starts. It waits for
/// the answer, and nobody is attached to a new terminal to give one.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_AT_HOME: &[u8] = b"\x1b[1;1R";

/// How far into its output a console's own query can be. A later one is a
/// program's, for whoever is attached to answer.
const QUERY_WITHIN: u64 = 1024;

/// How long the host has to answer once it has been started.
const HOST_STARTS_WITHIN: Duration = Duration::from_secs(5);

/// How long a successor has to take the terminals over.
const TAKEN_OVER_WITHIN: Duration = Duration::from_secs(10);

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One argument quoted the way a program started by the C runtime reads it.
fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            // Backslashes before a quote are doubled, and the quote takes one more.
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// Whether `cmd.exe` reads part of an argument as its own syntax.
fn read_by_cmd(arg: &str) -> bool {
    arg.contains(['&', '|', '<', '>', '^', '%', '!', '"', '\n', '\r'])
}

fn is_batch(program: &Path) -> bool {
    let extension = program.extension().map(|ext| ext.to_string_lossy().to_lowercase());
    matches!(extension.as_deref(), Some("cmd" | "bat"))
}

/// A program's file and the command line it is started with.
#[derive(Debug, PartialEq)]
struct Start {
    exe: PathBuf,
    line: String,
}

/// How to start `program` with `args`. A batch file is run by `cmd`, which
/// reads the line again, so one is only started with arguments that `cmd`
/// leaves as they are.
fn start_of(program: &Path, args: &[String], cmd: &Path) -> Result<Start> {
    let rest: String = args.iter().map(|arg| format!(" {}", quoted(arg))).collect();
    if !is_batch(program) {
        return Ok(Start { exe: program.to_path_buf(), line: format!("\"{}\"{rest}", program.display()) });
    }
    if args.iter().any(|arg| read_by_cmd(arg)) {
        bail!(
            "{} is a batch file. cmd.exe runs it, and would read part of an argument as a command. Use the program's native .exe.",
            program.display()
        );
    }
    let line = format!("\"{}\" /d /s /c \"\"{}\"{rest}\"", cmd.display(), program.display());
    Ok(Start { exe: cmd.to_path_buf(), line })
}

/// The command interpreter, which also runs batch files.
fn cmd() -> PathBuf {
    std::env::var_os("ComSpec").filter(|cmd| !cmd.is_empty()).map_or_else(|| paths::program("cmd.exe"), PathBuf::from)
}

/// What to start for `open`. The program is started as it is named, with no
/// shell in between, and no arguments start the shell a person would use.
fn command_of(open: &OpenTerm) -> Result<Start> {
    let Some((name, args)) = open.argv.split_first() else {
        let shell = ["pwsh.exe", "powershell.exe"].into_iter().find_map(paths::which).unwrap_or_else(cmd);
        return start_of(&shell, &[], &cmd());
    };
    let program = paths::which(name).with_context(|| format!("no program named {name} is on PATH"))?;
    start_of(&program, args, &cmd())
}

/// The environment a terminal starts with: this daemon's, less what names
/// the multiplexer or agent it was started from, with what was asked for on top.
fn environment(ours: impl Iterator<Item = (String, String)>, open: &OpenTerm, term: &str) -> Vec<(String, String)> {
    // A variable's name is the same in any case, and the last one set wins.
    let mut env: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut set = |key: &str, value: &str| env.insert(key.to_uppercase(), (key.to_string(), value.to_string()));
    for (key, value) in ours.filter(|(key, _)| !not_ours(&key.to_uppercase())) {
        set(&key, &value);
    }
    set("TERM", "xterm-256color");
    set("COLORTERM", "truecolor");
    set("SKBD_TERM", term);
    for (key, value) in &open.env {
        set(key, value);
    }
    env.into_values().collect()
}

fn lossy(text: std::ffi::OsString) -> String {
    text.to_string_lossy().into_owned()
}

/// Held while the host is started, so two terminals opened at once start one.
static STARTING: Mutex<()> = Mutex::new(());

/// A connection to the store's host, which is started first when none answers.
fn reach_host(store: &Path) -> Result<Client> {
    if let Ok(host) = Client::connect(store) {
        return Ok(host);
    }
    let _starting = lock(&STARTING);
    if let Ok(host) = Client::connect(store) {
        return Ok(host);
    }
    // The host is this build, run from the same file as this daemon.
    let exe = std::env::current_exe()?;
    start_host(&exe).with_context(|| format!("could not start {} as the terminal host", exe.display()))?;
    let begun = Instant::now();
    loop {
        match Client::connect(store) {
            Ok(host) => return Ok(host),
            Err(err) if begun.elapsed() > HOST_STARTS_WITHIN => {
                return Err(err).context("the terminal host does not answer");
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// What waiting on a pty found.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// There is something to take, or the stream has ended.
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

/// The host's part of a terminal handed from one daemon to the next.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Carry {
    /// The terminal's name at the host.
    host_id: String,
    /// How much of its output this daemon has taken.
    offset: u64,
    /// Whether the console's first query has been dealt with.
    answered: bool,
}

/// The processes to end when a terminal is closed, which its job at the host holds.
pub struct Tree {
    store: PathBuf,
    id: String,
}

impl Tree {
    /// Hang up on them, end outright whatever is still running after
    /// `grace`, and wait until they have gone.
    pub fn end(self, grace: Duration) {
        // With no host there is nothing left to end.
        if let Ok(mut host) = Client::connect(&self.store) {
            let _ = host.ask(&Request::Close { id: self.id, grace: grace.as_millis() as u64 });
        }
    }
}

/// A terminal's output as the host streams it.
struct Stream {
    host: Client,
    /// Output the host has sent that has not been taken yet.
    pending: Vec<u8>,
    taken: usize,
    exit: Option<i32>,
    /// The host hung up before saying how the terminal ended.
    cut_off: bool,
}

impl Stream {
    /// Stream a terminal from `from`, and say where the stream really begins.
    fn attach(store: &Path, id: &str, from: u64) -> Result<(Self, u64)> {
        let mut host = Client::connect(store)?;
        let reply = host.ask(&Request::Attach { id: id.to_string(), from })?;
        if !reply.ok {
            bail!("{}", reply.error.unwrap_or_else(|| "the terminal host refused".to_string()));
        }
        Ok((Stream { host, pending: Vec::new(), taken: 0, exit: None, cut_off: false }, reply.from.unwrap_or(from)))
    }
}

/// A terminal at the host, and this daemon's two connections to it.
pub struct Pty {
    store: PathBuf,
    id: String,
    pid: Option<u32>,
    /// Where typing and resizing are asked for. `None` when the host could not be reached.
    control: Mutex<Option<Client>>,
    /// `None` once a terminal that had ended was carried over.
    feed: Mutex<Option<Stream>>,
    /// How much of the terminal's output has been taken, as the host counts it.
    offset: AtomicU64,
    answered: AtomicBool,
    ended: AtomicBool,
    /// Whether the host has been asked to end the terminal.
    closing: AtomicBool,
}

impl Pty {
    /// Start a process on a new console at the host. `shown` is how its command is named to a person.
    pub fn open(term: &str, open: &OpenTerm, shown: &str, cols: u16, rows: u16) -> Result<Self> {
        let store = config::store_dir();
        let start = command_of(open).with_context(|| format!("could not start {shown}"))?;
        let request = Request::Open(protocol::Open {
            id: term.to_string(),
            exe: start.exe.to_string_lossy().into_owned(),
            line: start.line,
            env: environment(std::env::vars_os().map(|(k, v)| (lossy(k), lossy(v))), open, term),
            cwd: open.cwd.clone().filter(|cwd| !cwd.is_empty()),
            cols,
            rows,
            flags: CONSOLE_FLAGS,
        });
        let mut control = reach_host(&store)?;
        let reply = match control.ask(&request) {
            Ok(reply) => reply,
            // A host with nothing to do may have been leaving as it was reached.
            Err(_) => {
                control = reach_host(&store)?;
                control.ask(&request)?
            }
        };
        if !reply.ok {
            bail!("could not start {shown}: {}", reply.error.unwrap_or_default());
        }
        let (feed, offset) = Stream::attach(&store, term, 0).inspect_err(|_| {
            Tree { store: store.clone(), id: term.to_string() }.end(Duration::ZERO);
        })?;
        Ok(Pty {
            store,
            id: term.to_string(),
            pid: reply.pid,
            control: Mutex::new(Some(control)),
            feed: Mutex::new(Some(feed)),
            offset: AtomicU64::new(offset),
            answered: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            closing: AtomicBool::new(false),
        })
    }

    /// Take a terminal over from the daemon this one replaced. `live` says
    /// its process had not ended.
    pub fn adopt(carry: Carry, pid: Option<u32>, live: bool) -> io::Result<Self> {
        let store = config::store_dir();
        let (control, feed, offset) = if live {
            let control = Client::connect(&store)?;
            let (feed, offset) = Stream::attach(&store, &carry.host_id, carry.offset).map_err(io::Error::other)?;
            (Some(control), Some(feed), offset)
        } else {
            // Staying connected keeps the host, and with it whatever the terminal left running.
            (Client::connect(&store).ok(), None, carry.offset)
        };
        Ok(Pty {
            store,
            id: carry.host_id,
            pid,
            control: Mutex::new(control),
            feed: Mutex::new(feed),
            offset: AtomicU64::new(offset),
            answered: AtomicBool::new(carry.answered),
            ended: AtomicBool::new(!live),
            closing: AtomicBool::new(false),
        })
    }

    /// What a successor needs to take this terminal over.
    pub fn carry(&self, _live: bool) -> Carry {
        Carry {
            host_id: self.id.clone(),
            offset: self.offset.load(Ordering::Relaxed),
            answered: self.answered.load(Ordering::Relaxed),
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Whether there is a stream to read.
    pub fn is_open(&self) -> bool {
        lock(&self.feed).is_some()
    }

    /// Wait up to `patience` for something to take. What arrives is held
    /// here and counts as taken only once `read` gives it out, so a
    /// successor that asks from this daemon's offset is sent it again.
    pub fn ready(&self, patience: Duration) -> Ready {
        let mut feed = lock(&self.feed);
        let Some(feed) = feed.as_mut() else { return Ready::Failed };
        if feed.taken < feed.pending.len() || feed.exit.is_some() || feed.cut_off {
            return Ready::Now;
        }
        match feed.host.event(patience) {
            Ok(Some(Event::Out { data })) => {
                feed.pending = decode(&data);
                feed.taken = 0;
                Ready::Now
            }
            Ok(Some(Event::Exit { code })) => {
                feed.exit = Some(code);
                self.ended.store(true, Ordering::Relaxed);
                Ready::Now
            }
            Err(err) if err.kind() == io::ErrorKind::TimedOut => Ready::Quiet,
            Ok(None) | Err(_) => {
                feed.cut_off = true;
                Ready::Now
            }
        }
    }

    pub fn read(&self, buffer: &mut [u8]) -> Taken {
        let mut slot = lock(&self.feed);
        let Some(feed) = slot.as_mut() else { return Taken::Closed };
        if feed.taken < feed.pending.len() {
            let n = buffer.len().min(feed.pending.len() - feed.taken);
            buffer[..n].copy_from_slice(&feed.pending[feed.taken..feed.taken + n]);
            feed.taken += n;
            let before = self.offset.fetch_add(n as u64, Ordering::Relaxed);
            return match self.less_the_first_query(&mut buffer[..n], before) {
                0 => Taken::Nothing,
                left => Taken::Bytes(left),
            };
        }
        if feed.exit.is_some() {
            return Taken::Closed;
        }
        if feed.cut_off {
            // A daemon that tried to take over took the stream, and is gone.
            return match Stream::attach(&self.store, &self.id, self.offset.load(Ordering::Relaxed)) {
                Ok((again, _)) => {
                    *feed = again;
                    Taken::Nothing
                }
                Err(_) => Taken::Closed,
            };
        }
        Taken::Nothing
    }

    /// Answer the console's first cursor query and take it out of `bytes`,
    /// which begin at the offset `before`. Answers with how many bytes are left.
    ///
    /// Left in, the query would be answered again by whoever attaches and is
    /// shown it, and that answer would reach the program as typing.
    fn less_the_first_query(&self, bytes: &mut [u8], before: u64) -> usize {
        if self.answered.load(Ordering::Relaxed) {
            return bytes.len();
        }
        let Some(at) = bytes.windows(CURSOR_QUERY.len()).position(|window| window == CURSOR_QUERY) else {
            if before + bytes.len() as u64 >= QUERY_WITHIN {
                self.answered.store(true, Ordering::Relaxed);
            }
            return bytes.len();
        };
        self.answered.store(true, Ordering::Relaxed);
        let _ = self.tell(Request::Write { id: self.id.clone(), data: encode(CURSOR_AT_HOME) });
        bytes.copy_within(at + CURSOR_QUERY.len().., at);
        bytes.len() - CURSOR_QUERY.len()
    }

    /// Ask the host for something that has no answer but whether it was done.
    fn tell(&self, request: Request) -> Result<()> {
        let mut control = lock(&self.control);
        let host = control.as_mut().context("the terminal has ended")?;
        let reply = host.ask(&request)?;
        if !reply.ok {
            bail!("{}", reply.error.unwrap_or_else(|| "the terminal host refused".to_string()));
        }
        Ok(())
    }

    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        if self.ended.load(Ordering::Relaxed) {
            bail!("the terminal has ended");
        }
        self.tell(Request::Write { id: self.id.clone(), data: encode(bytes) })
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        if self.ended.load(Ordering::Relaxed) {
            bail!("the terminal has ended");
        }
        self.tell(Request::Resize { id: self.id.clone(), cols, rows })
    }

    /// How the process ended, or `None` when the host has not said. Waiting
    /// is the reader's part, so one the host never spoke for ended with -1.
    pub fn wait(&self, block: bool) -> Option<i32> {
        let exit = lock(&self.feed).as_ref().and_then(|feed| feed.exit);
        exit.or(block.then_some(-1))
    }

    /// The job keeps what an ended process left running, so nothing is noted here.
    pub fn note_left(&self) {}

    /// Everything the terminal started, whether or not its own process is still there.
    pub fn tree(&self, _live: bool) -> Tree {
        self.closing.store(true, Ordering::Relaxed);
        Tree { store: self.store.clone(), id: self.id.clone() }
    }
}

impl Drop for Pty {
    /// A terminal the daemon forgets is ended at the host, which would
    /// otherwise keep it for as long as anything is connected.
    fn drop(&mut self) {
        if !self.closing.load(Ordering::Relaxed) {
            let tree = self.tree(false);
            std::thread::spawn(move || tree.end(Duration::ZERO));
        }
    }
}

/// A file for the handoff, which the successor removes to say it has arrived.
pub fn handoff_file(store: &Path) -> io::Result<File> {
    new_handoff(&handoff_path(store))
}

/// Start `bin` as this daemon's successor and exit once it has the
/// terminals. This only returns when that could not be done, and then the
/// successor is gone and nothing has changed.
pub fn replace(
    store: &Path,
    bin: &Path,
    _handoff: &File,
    listener: &Listener,
    _carried: &[Carry],
    env: &BTreeMap<String, String>,
) -> anyhow::Error {
    let handoff = handoff_path(store);
    let handed = || -> Result<std::convert::Infallible> {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(log_path(store))?;
        let mut command = daemon_command(store, bin)?;
        command.args(["daemon", "run"]).envs(env).env("SKBD_STORE", store).env(HANDOFF_VAR, &handoff);
        command.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        // Clients are left to the successor, which listens beside this daemon on the same name.
        let _held = listener.hold();
        let mut successor = spawn_detached(&mut command)?;
        let begun = Instant::now();
        loop {
            if !handoff.exists() {
                std::process::exit(0);
            }
            if let Some(status) = successor.try_wait()? {
                bail!("the new daemon stopped ({status})");
            }
            if begun.elapsed() > TAKEN_OVER_WITHIN {
                let _ = successor.kill();
                let _ = successor.wait();
                bail!("the new daemon did not take over in {} seconds", TAKEN_OVER_WITHIN.as_secs());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let Err(failed) = handed();
    let _ = std::fs::remove_file(&handoff);
    failed
}

/// The handoff this daemon was started to read, until it says it has arrived.
static ARRIVING: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The handoff a predecessor left for this process, and a listener beside
/// the predecessor's on the same name.
pub fn handed() -> Option<(File, Listener)> {
    let handoff = PathBuf::from(std::env::var_os(HANDOFF_VAR)?);
    // SAFETY: nothing else is running yet, so no other thread reads the environment.
    unsafe { std::env::remove_var(HANDOFF_VAR) };
    let file = File::open(&handoff).ok()?;
    let listener = listen_on(&socket_path(&config::store_dir()), false).ok()?;
    *lock(&ARRIVING) = Some(handoff);
    Some((file, listener))
}

/// Tell the predecessor that its terminals have been taken over, so it exits.
pub fn arrived() {
    if let Some(handoff) = lock(&ARRIVING).take() {
        let _ = std::fs::remove_file(handoff);
    }
}

/// The daemon is started apart from the console that asked for it.
pub fn detach() {}

/// What the tests run in a terminal.
#[cfg(test)]
pub mod testing {
    use std::sync::Once;

    use super::*;

    /// Run a host in this process, for a store of the tests' own.
    pub fn host() {
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            // Only the name is used, for the host's pipe.
            let store = std::env::temp_dir().join(format!("skbd-daemon-unit-{}", std::process::id()));
            // SAFETY: every test that reads the store's place comes through here first.
            unsafe { std::env::set_var("SKBD_DIR", &store) };
            let hosted = config::store_dir();
            std::thread::spawn(move || run_host(&hosted, || {}));
            let begun = Instant::now();
            while Client::connect(&config::store_dir()).is_err() {
                assert!(begun.elapsed() < Duration::from_secs(10), "the host did not start");
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }

    pub const SAYS_HELLO_AND_EXITS_3: &[&str] = &["cmd", "/c", "echo hello& exit 3"];
    pub const ECHOES: &[&str] = &[
        "powershell",
        "-NoProfile",
        "-Command",
        "while($true){$l=[Console]::ReadLine();if($l -eq $null){break};[Console]::WriteLine($l)}",
    ];
    /// A line to type, and what shows once it has been echoed back.
    pub const TYPED: (&str, &str) = ("ping\r", "ping\r\nping");
    pub const SAYS_EARLY_AND_STAYS: &[&str] = &["cmd", "/c", "echo early& ping -n 30 127.0.0.1 >nul"];
    pub const SAYS_ITS_ENV: &[&str] = &["cmd", "/c", "echo [%SKBD_TERM%][%TERM%][%EXTRA%]"];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{Feed, Terminal};

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn an_argument_is_quoted_as_the_c_runtime_reads_it() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(r"C:\dir\file"), r"C:\dir\file");
        assert_eq!(quoted(""), r#""""#);
        assert_eq!(quoted("two words"), r#""two words""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        // Backslashes are doubled only where a quote follows them.
        assert_eq!(quoted(r"C:\my dir\"), r#""C:\my dir\\""#);
        assert_eq!(quoted(r#"a\\"b"#), r#""a\\\\\"b""#);
        assert_eq!(quoted(r"a\b c"), r#""a\b c""#);
        assert_eq!(quoted("line\nbreak"), "\"line\nbreak\"");
    }

    #[test]
    fn a_program_is_started_as_it_is_named() {
        let cmd = Path::new(r"C:\Windows\System32\cmd.exe");
        let start = start_of(Path::new(r"C:\bin dir\claude.exe"), &args(&["-p", "fix & ship \"it\""]), cmd).unwrap();
        assert_eq!(start.exe, Path::new(r"C:\bin dir\claude.exe"));
        assert_eq!(start.line, r#""C:\bin dir\claude.exe" -p "fix & ship \"it\"""#);
    }

    #[test]
    fn a_batch_file_runs_through_cmd_only_with_arguments_cmd_leaves_alone() {
        let cmd = Path::new(r"C:\Windows\System32\cmd.exe");
        let shim = Path::new(r"C:\npm dir\claude.CMD");
        let start = start_of(shim, &args(&["--resume", "a b", ""]), cmd).unwrap();
        assert_eq!(start.exe, cmd);
        assert_eq!(start.line, r#""C:\Windows\System32\cmd.exe" /d /s /c ""C:\npm dir\claude.CMD" --resume "a b" """"#);

        for unsafe_arg in ["a & b", "a|b", "<in", ">out", "caret^", "%PATH%", "bang!", "\"quoted\"", "two\nlines"] {
            let refused = start_of(shim, &args(&["-p", unsafe_arg]), cmd).unwrap_err().to_string();
            assert!(refused.contains(r"C:\npm dir\claude.CMD is a batch file"), "{refused}");
            assert!(refused.contains("native .exe"), "{refused}");
        }
        assert!(start_of(Path::new(r"C:\x\run.bat"), &args(&["a&b"]), cmd).is_err());
    }

    #[test]
    fn a_terminal_has_the_daemons_environment_less_what_is_not_its_own() {
        let ours = [("Path", r"C:\bin"), ("TMUX", "1"), ("Herdr_Pane", "2"), ("LINEAR_TOKEN", "x"), ("TERM", "dumb")];
        let ours = ours.into_iter().map(|(k, v)| (k.to_string(), v.to_string()));
        let asked = vec![("PATH".to_string(), r"C:\other".to_string()), ("EXTRA".to_string(), "x y".to_string())];
        let env = environment(ours, &OpenTerm { env: asked, ..OpenTerm::default() }, "term-1");
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("COLORTERM", "truecolor"),
                ("EXTRA", "x y"),
                ("PATH", r"C:\other"),
                ("SKBD_TERM", "term-1"),
                ("TERM", "xterm-256color"),
            ]
        );
    }

    /// How many `ping`s have `marker` in their command line.
    fn pinging(marker: &str) -> usize {
        let script = format!(
            "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -like '*{marker}*' }}).Count"
        );
        let found =
            std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
        String::from_utf8_lossy(&found.stdout).trim().parse().unwrap_or(0)
    }

    #[test]
    fn closing_a_terminal_ends_everything_its_process_started() {
        testing::host();
        // One child on the terminal's console, and one that `start` gives a console of its own.
        let nap = 40_000 + std::process::id() % 10_000;
        let script = format!("start /b ping -n {nap} 127.0.0.1 >nul & start ping -n {nap} 127.0.0.1 & echo up& pause");
        let open = OpenTerm { name: "t".into(), argv: args(&["cmd", "/c", &script]), ..OpenTerm::default() };
        let term = Terminal::open("e", &open, || {}).unwrap();
        let (replay, rx) = term.attach();
        let mut seen = replay;
        while !String::from_utf8_lossy(&seen).contains("up") {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Feed::Output(chunk)) => seen.extend_from_slice(&chunk),
                _ => panic!("it did not come up"),
            }
        }
        let marker = format!("-n {nap} ");
        let begun = Instant::now();
        while pinging(&marker) < 2 {
            assert!(begun.elapsed() < Duration::from_secs(20), "its children did not start");
        }

        term.kill_and_wait();
        assert_eq!(pinging(&marker), 0, "something it started is still running");
    }

    #[test]
    fn the_consoles_first_query_is_answered_and_not_shown() {
        testing::host();
        let open = OpenTerm { name: "t".into(), argv: args(testing::SAYS_HELLO_AND_EXITS_3), ..OpenTerm::default() };
        let term = Terminal::open("q", &open, || {}).unwrap();
        let (mut seen, rx) = term.attach();
        while let Ok(Feed::Output(chunk)) = rx.recv_timeout(Duration::from_secs(10)) {
            seen.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&seen);
        assert!(text.contains("hello"), "{text:?}");
        assert!(!text.contains("\x1b[6n"), "{text:?}");
    }
}

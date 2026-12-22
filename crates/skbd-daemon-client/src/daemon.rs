//! Talking to the daemon.
//!
//! `skbd daemon` hosts the terminals of the built-in multiplexer and runs the
//! sweeps. It outlives the board and the command that started it, so an agent
//! keeps working when the window closes. Everything else reaches it through a
//! local socket named for the store, one JSON object per line in each direction.
//!
//! A connection asks and is answered, in order. `attach` and `watch` turn it
//! into a stream: from then on the daemon writes events, and whatever the
//! client still sends is acted on and not answered.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::sys;
pub use crate::sys::{Listener, Stream, socket_path, unlisten};

/// Where the daemon writes what it does.
pub fn log_path(store: &Path) -> PathBuf {
    store.join("daemon.log")
}

/// What to start in a new terminal.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTerm {
    /// The name shown on its tab.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The program and its arguments. Empty starts a login shell.
    #[serde(default)]
    pub argv: Vec<String>,
    /// Run `argv` through the login shell, so it sees the PATH a terminal would.
    #[serde(default)]
    pub shell: bool,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

/// What a client asks of the daemon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    Ping,
    Open(OpenTerm),
    List,
    /// Type into a terminal. `data` is base64.
    Write {
        term: String,
        data: String,
    },
    Resize {
        term: String,
        cols: u16,
        rows: u16,
    },
    Rename {
        term: String,
        name: String,
    },
    /// What the agent in a terminal says it is doing: working, blocked or idle.
    State {
        term: String,
        state: String,
    },
    /// End a terminal's process and forget it.
    Close {
        term: String,
    },
    /// Ask every open board to show a terminal.
    Focus {
        term: String,
    },
    /// Stream a terminal's output from here on, after what it has shown so far.
    Attach {
        term: String,
    },
    /// Stream what changes: terminals opening and closing, sweeps, focus.
    Watch,
    /// Run a sweep, or refetch one task. `wait` answers when it has finished.
    Scan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<String>,
        #[serde(default, rename = "linearToken", skip_serializing_if = "Option::is_none")]
        linear_token: Option<String>,
        #[serde(default)]
        wait: bool,
    },
    /// Values from a command's environment, for the sweeps and terminals started from here on.
    Env {
        vars: BTreeMap<String, String>,
    },
    /// Become the `skbd` on disk, keeping the socket and every terminal.
    /// `idle` refuses while a sweep is running, where a plain reload waits for it.
    Reload {
        #[serde(default)]
        idle: bool,
    },
    Shutdown,
}

/// One terminal the daemon hosts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermInfo {
    pub term: String,
    pub name: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub pid: Option<u32>,
    pub cols: u16,
    pub rows: u16,
    pub started_at: String,
    /// When it last wrote anything.
    #[serde(default)]
    pub output_at: Option<String>,
    /// What its agent last said it was doing, and when.
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub state_at: Option<String>,
    /// Its exit code once the process has ended.
    #[serde(default)]
    pub exited: Option<i32>,
}

/// What the daemon sends on a stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    /// Bytes a terminal wrote, base64.
    Output {
        term: String,
        data: String,
    },
    Exit {
        term: String,
        code: i32,
    },
    /// The list of terminals changed.
    Terms {
        terms: Vec<TermInfo>,
    },
    Focus {
        term: String,
    },
    Scan {
        /// `started`, `finished` or `failed`.
        state: String,
        #[serde(default)]
        task: Option<String>,
        #[serde(default)]
        detail: Option<String>,
    },
}

/// The daemon's answer to one request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(flatten)]
    pub body: serde_json::Map<String, Value>,
}

impl Reply {
    pub fn ok(body: Value) -> Self {
        let body = match body {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        Reply { ok: true, error: None, body }
    }

    pub fn fail(error: impl Into<String>) -> Self {
        Reply { ok: false, error: Some(error.into()), body: serde_json::Map::new() }
    }

    /// One field of the answer, read as `T`.
    pub fn field<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<T> {
        let value = self.body.get(key).cloned().ok_or_else(|| anyhow!("the daemon's answer has no {key}"))?;
        serde_json::from_value(value).with_context(|| format!("the daemon's {key} is not what was expected"))
    }
}

/// Bytes as the protocol carries them.
pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Bytes from the protocol's text. Text that is not base64 reads as empty.
pub fn decode(text: &str) -> Vec<u8> {
    STANDARD.decode(text).unwrap_or_default()
}

/// A connection to the daemon.
pub struct Client {
    reader: BufReader<Stream>,
    writer: Stream,
}

impl Client {
    /// Connect to a store's daemon. Fails when none is running.
    pub fn connect(store: &Path) -> Result<Self> {
        let stream = sys::connect(store).context("the daemon is not running")?;
        let reader = BufReader::new(stream.try_clone()?);
        Ok(Client { reader, writer: stream })
    }

    /// Connect, starting the daemon first when none is running.
    pub fn connect_or_start(store: &Path) -> Result<Self> {
        ensure_running(store)?;
        // A daemon in the middle of a reload may hang up, and answers again in a moment.
        Self::connect(store).or_else(|_| {
            wait_until(Duration::from_secs(2), || is_running(store));
            Self::connect(store)
        })
    }

    /// Send a request without waiting for an answer.
    pub fn send(&mut self, request: &Request) -> Result<()> {
        let mut line = serde_json::to_string(request)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        Ok(())
    }

    fn line(&mut self) -> Result<Option<String>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        Ok(Some(line))
    }

    /// Ask and wait for the answer. A refusal is an error.
    pub fn request(&mut self, request: &Request) -> Result<Reply> {
        self.send(request)?;
        let line = self.line()?.ok_or_else(|| anyhow!("the daemon hung up"))?;
        let reply: Reply = serde_json::from_str(&line).context("the daemon answered with something unexpected")?;
        if !reply.ok {
            bail!("{}", reply.error.unwrap_or_else(|| "the daemon refused".to_string()));
        }
        Ok(reply)
    }

    /// The next event on a stream, or `None` once the daemon hangs up.
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            let Some(line) = self.line()? else { return Ok(None) };
            // A line that is not an event is an answer to something sent
            // before the stream began, and nothing is waiting for it.
            if let Ok(event) = serde_json::from_str::<Event>(&line) {
                return Ok(Some(event));
            }
        }
    }

    /// A second handle that writes to the same connection, for the thread
    /// that types while another reads.
    pub fn writer(&self) -> Result<Sender> {
        Ok(Sender { writer: self.writer.try_clone()? })
    }

    /// Give up waiting on a read after this long. `None` waits forever.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> Result<()> {
        self.writer.set_read_timeout(timeout)?;
        Ok(())
    }
}

/// The writing half of a connection.
pub struct Sender {
    writer: Stream,
}

impl Sender {
    pub fn send(&mut self, request: &Request) -> Result<()> {
        let mut line = serde_json::to_string(request)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        Ok(())
    }
}

/// What a command hands the daemon from its own environment, so a token
/// that changed reaches the next sweep without a restart.
pub const HANDED_ON: &[&str] = &["LINEAR_TOKEN", "GH_TOKEN", "GITHUB_TOKEN", "SSH_AUTH_SOCK"];

/// The values of [`HANDED_ON`] that `get` has. An empty value, or a
/// reference to a secret nothing resolved, is not one.
pub fn handed_on(get: impl Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
    HANDED_ON
        .iter()
        .filter_map(|key| Some((key.to_string(), get(key)?)))
        .filter(|(_, value)| !value.is_empty() && !value.starts_with("secret://"))
        .collect()
}

/// Hand `vars` to a store's daemon when one is running. A value it holds
/// and `vars` lacks is kept.
pub fn hand_on(store: &Path, vars: &BTreeMap<String, String>) -> Result<()> {
    if vars.is_empty() {
        return Ok(());
    }
    let mut client = Client::connect(store)?;
    client.set_read_timeout(Some(Duration::from_secs(3)))?;
    client.request(&Request::Env { vars: vars.clone() })?;
    Ok(())
}

/// Stop a store's daemon, ending the terminals it hosts. Answers with its
/// last ping, or `None` when none was running.
pub fn stop(store: &Path) -> Result<Option<Reply>> {
    let Ok(pong) = ping(store) else { return Ok(None) };
    let _ = Client::connect(store)?.request(&Request::Shutdown);
    if !wait_until(Duration::from_secs(5), || !is_running(store)) {
        bail!("the daemon still answers; see {}", log_path(store).display());
    }
    Ok(Some(pong))
}

/// Have a store's daemon become the `skbd` on disk without ending its
/// terminals. Answers with how many it kept.
pub fn reload(store: &Path) -> Result<u64> {
    let since = |pong: &Reply| pong.body.get("since").and_then(Value::as_u64);
    let before = ping(store).context("the daemon is not running")?;
    let asked = Client::connect(store)?.request(&Request::Reload { idle: false });
    let kept = match asked {
        Ok(reply) => reply.body.get("terms").and_then(Value::as_u64).unwrap_or(0),
        // A daemon from before reloading existed does not know the word.
        Err(err) if err.to_string().contains("not a request") => bail!(
            "this daemon is too old to reload; `skbd daemon restart` replaces it and ends its terminals, and the next one reloads"
        ),
        Err(err) => return Err(err),
    };
    let reloaded = || ping(store).is_ok_and(|pong| since(&pong) != since(&before));
    if !wait_until(Duration::from_secs(10), reloaded) {
        bail!("the daemon did not reload; see {}", log_path(store).display());
    }
    Ok(kept)
}

/// Whether a store's daemon answers.
pub fn is_running(store: &Path) -> bool {
    ping(store).is_ok()
}

/// Listen as a store's daemon. Fails when one already answers.
pub fn listen(store: &Path) -> Result<Listener> {
    sys::bind(store, || is_running(store))
}

/// The daemon's answer to a ping: its pid, its terminals and whether the
/// program on disk is newer than the one running.
pub fn ping(store: &Path) -> Result<Reply> {
    let mut client = Client::connect(store)?;
    client.set_read_timeout(Some(Duration::from_secs(3)))?;
    client.request(&Request::Ping)
}

/// The `skbd` program: `SKBD_BIN` when set, else the one beside this
/// program, else this program when it is `skbd`, else whatever PATH has.
pub fn skbd_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("SKBD_BIN").filter(|b| !b.is_empty()) {
        return PathBuf::from(bin);
    }
    if let Ok(me) = std::env::current_exe() {
        let skbd = format!("skbd{}", std::env::consts::EXE_SUFFIX);
        if me.file_name().is_some_and(|name| name == skbd.as_str()) {
            return me;
        }
        // Beside this program, or one directory up, where cargo puts it for a test binary.
        let dirs = [me.parent(), me.parent().and_then(Path::parent)];
        if let Some(beside) = dirs.into_iter().flatten().map(|dir| dir.join(&skbd)).find(|bin| bin.exists()) {
            return beside;
        }
    }
    PathBuf::from("skbd")
}

/// Start the daemon unless one already answers. A daemon whose program has
/// been rebuilt since it started reloads, which keeps its terminals. One
/// that cannot reload is replaced when it hosts no terminal.
pub fn ensure_running(store: &Path) -> Result<()> {
    if let Ok(pong) = ping(store) {
        let flag = |key: &str| pong.body.get(key).and_then(Value::as_bool).unwrap_or(false);
        let since = |pong: &Reply| pong.body.get("since").and_then(Value::as_u64);
        let terms = pong.body.get("terms").and_then(Value::as_u64).unwrap_or(0);
        if !flag("stale") {
            return Ok(());
        }
        if flag("reloadable") {
            let asked = Client::connect(store).and_then(|mut client| client.request(&Request::Reload { idle: true }));
            if asked.is_ok() {
                let reloaded = || ping(store).is_ok_and(|now| since(&now) != since(&pong));
                wait_until(Duration::from_secs(5), reloaded);
            }
            // A daemon that another command is reloading drops this one's connection
            // while it hands over, so it is given time to answer. It is never shut
            // down here, which would end the terminals the reload keeps.
            if wait_until(Duration::from_secs(5), || is_running(store)) {
                return Ok(());
            }
            return start(store);
        }
        if terms > 0 {
            return Ok(());
        }
        if let Ok(mut client) = Client::connect(store) {
            let _ = client.request(&Request::Shutdown);
        }
        wait_until(Duration::from_secs(3), || !is_running(store));
    }
    start(store)
}

fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    done()
}

/// Start a daemon for a store, detached from this process, and wait for it to answer.
pub fn start(store: &Path) -> Result<()> {
    std::fs::create_dir_all(store)?;
    let mut private = std::fs::OpenOptions::new();
    private.create(true).append(true);
    // The log names what the daemon runs, so a new one is its user's alone.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut private, 0o600);
    let log = private.open(log_path(store))?;
    let bin = skbd_bin();
    let mut command =
        sys::daemon_command(store, &bin).with_context(|| format!("could not start {} daemon", bin.display()))?;
    // The daemon, its sweeps and its terminals all work on the store it was started for.
    command.env("SKBD_STORE", store);
    command.args(["daemon", "run"]).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    sys::spawn_detached(&mut command).map(drop).with_context(|| format!("could not start {} daemon", bin.display()))?;
    // macOS checks a program the first time it runs, which takes seconds on a busy machine.
    if !wait_until(Duration::from_secs(20), || is_running(store)) {
        bail!("the daemon did not start; see {}", log_path(store).display());
    }
    Ok(())
}

/// Ask a store's daemon one thing, starting it first when none is running.
pub fn call(store: &Path, request: &Request) -> Result<Reply> {
    Client::connect_or_start(store)?.request(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_values_of_the_named_variables_are_handed_on() {
        let has = |key: &str| match key {
            "LINEAR_TOKEN" => Some("lin_api_x".to_string()),
            "GH_TOKEN" => Some(String::new()),
            "GITHUB_TOKEN" => Some("secret://op/github".to_string()),
            "PATH" => Some("/bin".to_string()),
            _ => None,
        };
        assert_eq!(handed_on(has), BTreeMap::from([("LINEAR_TOKEN".to_string(), "lin_api_x".to_string())]));
    }

    #[test]
    fn a_request_reads_back_as_it_was_written() {
        let open = Request::Open(OpenTerm {
            name: "t-1".into(),
            argv: vec!["claude".into()],
            shell: true,
            ..OpenTerm::default()
        });
        let line = serde_json::to_string(&open).unwrap();
        assert!(line.contains("\"op\":\"open\""));
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), open);
        let scan = serde_json::from_str::<Request>("{\"op\":\"scan\",\"task\":\"t-1\"}").unwrap();
        assert_eq!(scan, Request::Scan { task: Some("t-1".into()), linear_token: None, wait: false });
    }

    #[test]
    fn an_answer_is_not_mistaken_for_an_event() {
        assert!(serde_json::from_str::<Event>("{\"ok\":true,\"term\":\"a\"}").is_err());
        let event = serde_json::from_str::<Event>("{\"event\":\"exit\",\"term\":\"a\",\"code\":0}").unwrap();
        assert_eq!(event, Event::Exit { term: "a".into(), code: 0 });
    }

    #[test]
    fn bytes_survive_the_protocol() {
        let bytes = [0u8, 27, b'[', 255, b'\n'];
        assert_eq!(decode(&encode(&bytes)), bytes);
        assert!(decode("not base64!").is_empty());
    }
}

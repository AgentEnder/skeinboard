//! Where the board's agents run.
//!
//! A [`Driver`] is one way of hosting an agent: a herdr tab, a detached tmux
//! session, an Orca terminal. The board only ever asks the trait's questions
//! of one, so adding a multiplexer is adding a file that answers them.
//!
//! Each agent's block records which driver opened it, so changing the
//! setting never strands the agents already running.
//!
//! # Drivers of your own
//!
//! An executable file at `<store>/drivers/<name>`, with no extension, is a
//! driver too. [`ExecDriver`] runs it as `<exe> <verb>` for each question,
//! with a JSON object on stdin, and reads JSON from stdout.
//!
//! | verb        | stdin                                                   | stdout                    |
//! |-------------|---------------------------------------------------------|---------------------------|
//! | `available` | `{}`                                                    | `true` or `false`         |
//! | `list`      | `{}`                                                    | an array of rows          |
//! | `status`    | `{block, rows}`                                         | a status, or `null`       |
//! | `open`      | `{label, cwd, prompt, name, agent, resume, argv}`       | the fields of the block   |
//! | `send`      | `{block, prompt}`                                       | ignored                   |
//! | `rename`    | `{block, label}`                                        | ignored                   |
//! | `focus`     | `{block}`                                               | ignored                   |
//! | `close`     | `{block}`                                               | ignored                   |
//! | `where`     | `{block}`                                               | a string                  |
//! | `here`      | `{}`                                                    | a block, or `null`        |
//!
//! In `open`, `agent` is `{name, bin, takesSettings}` and `argv` is the
//! command line that starts the agent on the prompt or resumes its session.
//! A run that exits with anything but 0 is an error, and its message is what
//! the run wrote to stderr.

pub mod builtin;
pub mod herdr;
pub mod orca;
pub mod raise;
pub mod tmux;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::agents::{self, Adapter, ArgOpts};
use skbd_config::config;
use skbd_config::paths;
use skbd_store::model::{Front, MuxBlock};
use skbd_store::store::{self, Record, Stack, Store};

/// What can go wrong reaching a multiplexer or an agent in one.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unknown multiplexer {name}. Use one of {}", .known.join(", "))]
    UnknownDriver { name: String, known: Vec<String> },
    /// The chosen multiplexer is not running. `by_hand` is the command that
    /// does the same job without it, when there is one.
    #[error("{driver} is not reachable. Start it, or run {}", instead(.by_hand.as_ref()))]
    NotReachable { driver: String, by_hand: Option<ByHand> },
    #[error("agents are off here (SKBD_NO_SPAWN is set)")]
    SpawningOff,
    /// A resume was refused, because the agent is still in its terminal.
    #[error("{task} still has a live agent in {at}. `skbd focus {task}` brings it up")]
    AgentAlive { task: String, at: String },
    /// No session of the task's agent was found to resume.
    #[error("{task} has no agent session on record")]
    NoSession { task: String },
    #[error("not a session id: {0}")]
    BadSession(String),
    #[error(
        "this is not a built-in terminal, a herdr pane, a tmux pane or an Orca terminal. Pass --driver to say which"
    )]
    NotInTerminal,
    #[error(transparent)]
    Config(#[from] config::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

/// A command to run in a directory, in place of an agent tab.
#[derive(Clone, Debug, PartialEq)]
pub struct ByHand {
    pub command: String,
    pub cwd: String,
}

fn instead(by_hand: Option<&ByHand>) -> String {
    match by_hand {
        Some(ByHand { command, cwd }) => format!("`{command}` in {cwd}"),
        None => "the action by hand".to_string(),
    }
}

/// The drivers that ship with the board. A new one is added here and given
/// an arm in [`Registry::construct`].
pub const BUILT_IN: &[&str] = &["builtin", "herdr", "tmux", "orca"];

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]*$").unwrap());

/// Statuses meaning an agent needs a look. Neither says the work finished.
pub const NEEDS_LOOK: &[&str] = &["blocked", "idle"];

/// What a block says about the task's job, as opposed to where its agent is.
const ABOUT_THE_JOB: &[&str] = &["action", "label", "kind", "startedAt", "openedAt", "idleSince", "adopted"];

/// What a driver is given to open an agent.
#[derive(Clone, Copy)]
pub struct Open<'a> {
    /// The title of the tab or window.
    pub label: &'a str,
    /// The directory the agent starts in.
    pub cwd: &'a str,
    /// The agent's first message. A resume may have none.
    pub prompt: Option<&'a str>,
    /// What the agent is called, which is its task's id.
    pub name: &'a str,
    /// The agent program to start.
    pub agent: &'a dyn Adapter,
    /// The session to pick back up instead of starting a new one.
    pub resume: Option<&'a str>,
}

/// One way of hosting an agent.
pub trait Driver: Send + Sync {
    /// What records and settings call it.
    fn name(&self) -> &str;
    /// Whether it can be used right now.
    fn available(&self) -> bool;
    /// Every live agent it knows, in whatever shape it likes.
    fn list(&self) -> Vec<Value>;
    /// `working`, `blocked` or `idle`, or `None` when the agent is gone.
    /// `rows` is what [`Driver::list`] returned.
    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String>;
    /// Start `what.agent`, or with `what.resume` pick its session back up.
    /// Returns the fields that find the agent again.
    fn open(&self, what: &Open) -> Result<MuxBlock>;
    /// Hand more work to a live agent.
    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()>;
    /// Relabel it, where that means anything.
    fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool>;
    /// Bring a person to it.
    fn focus(&self, block: &MuxBlock) -> Result<bool>;
    /// End it.
    fn close(&self, block: &MuxBlock) -> Result<bool>;
    /// A few words saying where it is, for messages.
    fn where_(&self, block: &MuxBlock) -> Result<String>;
    /// The block for the terminal this process runs in.
    fn here(&self) -> Result<MuxBlock>;
}

/// What one run of a program amounted to.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ran {
    pub stdout: String,
    pub stderr: String,
    /// The exit status, or `None` when the program never exited by itself.
    pub status: Option<i32>,
    /// Why it never ran or never finished: `ENOENT`, `ETIMEDOUT`, a signal.
    pub code: Option<String>,
}

impl Ran {
    pub fn succeeded(&self) -> bool {
        self.status == Some(0) && self.code.is_none()
    }
}

/// Run a program to its end, or kill it when `timeout` passes.
pub(crate) fn exec<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: &[S],
    input: Option<&str>,
    timeout: Duration,
) -> Ran {
    let mut command = skbd_config::command(program);
    command.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    command.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            let code = match err.kind() {
                std::io::ErrorKind::NotFound => "ENOENT".to_string(),
                std::io::ErrorKind::PermissionDenied => "EACCES".to_string(),
                _ => err.to_string(),
            };
            return Ran { code: Some(code), ..Ran::default() };
        }
    };
    let fed = child.stdin.take().zip(input).map(|(mut pipe, text)| {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        })
    });
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));

    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(1);
    let mut code = None;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break Some(exit),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                code = Some("ETIMEDOUT".to_string());
                break None;
            }
            Ok(None) => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(20));
            }
            Err(err) => {
                code = Some(err.to_string());
                break None;
            }
        }
    };
    if let Some(fed) = fed {
        let _ = fed.join();
    }
    let status = exit.and_then(|e| e.code());
    if let Some(exit) = exit.filter(|_| status.is_none()) {
        code = Some(signal_of(exit));
    }
    Ran { stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default(), status, code }
}

#[cfg(unix)]
fn signal_of(exit: std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match exit.signal() {
        Some(1) => "SIGHUP".to_string(),
        Some(2) => "SIGINT".to_string(),
        Some(9) => "SIGKILL".to_string(),
        Some(15) => "SIGTERM".to_string(),
        Some(n) => format!("signal {n}"),
        None => "killed".to_string(),
    }
}

#[cfg(not(unix))]
fn signal_of(_exit: std::process::ExitStatus) -> String {
    "killed".to_string()
}

/// A field as a message shows it, which is `undefined` when there is none.
pub(crate) fn shown(field: Option<&str>) -> &str {
    field.unwrap_or("undefined")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The multiplexer this process was started inside, going by what each one
/// puts in the environment of its terminals. The board passes its environment
/// on, so this is where `skbd ui` was run. Orca goes first, because its
/// terminals can run inside tmux, and then both variables are set.
pub fn detected() -> Option<&'static str> {
    detected_in(|name| std::env::var(name).ok())
}

fn detected_in(env: impl Fn(&str) -> Option<String>) -> Option<&'static str> {
    let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
    // A built-in terminal goes first: whatever the daemon was started inside is not where this is.
    if set(builtin::TERM_VAR) {
        return Some("builtin");
    }
    if set("ORCA_WORKTREE_ID") {
        return Some("orca");
    }
    if set("TMUX") {
        return Some("tmux");
    }
    if env("HERDR_ENV").as_deref() == Some("1") {
        return Some("herdr");
    }
    None
}

/// The driver somebody picked, if they did.
pub fn saved() -> Option<String> {
    let mux = config::resolve("mux").ok()?;
    if mux.from != "config" {
        return None;
    }
    mux.value.as_ref().and_then(Value::as_str).map(str::to_string)
}

/// The driver new agents are opened with. `SKBD_MUX` decides for one run,
/// else the saved choice, else wherever the board was started, else the built-in one.
pub fn chosen() -> String {
    chosen_from(std::env::var("SKBD_MUX").ok(), saved(), detected())
}

fn chosen_from(env: Option<String>, saved: Option<String>, detected: Option<&str>) -> String {
    env.or(saved).or_else(|| detected.map(str::to_string)).unwrap_or_else(|| "builtin".to_string())
}

/// What a task's agents amount to, given the status of each: `working` when
/// any is, else `blocked` when any is, else whatever the first live one says.
/// `None` when no terminal answers.
pub fn overall(statuses: &[Option<String>]) -> Option<&str> {
    let live = || statuses.iter().filter_map(|s| s.as_deref()).filter(|s| !s.is_empty());
    ["working", "blocked"].into_iter().find(|state| live().any(|s| s == *state)).or_else(|| live().next())
}

/// Which agent follow-up work is sent to: the first whose terminal answers.
/// That is the lead, or the next live agent when the lead's terminal is gone.
pub fn acting_lead(statuses: &[Option<String>]) -> Option<usize> {
    statuses.iter().position(live_status)
}

/// Which agent most needs a person: a blocked one, then an idle one, then a
/// working one. `None` when no terminal answers.
pub fn needing(statuses: &[Option<String>]) -> Option<usize> {
    (0..statuses.len()).filter(|at| live_status(&statuses[*at])).min_by_key(|at| rank_status(statuses[*at].as_deref()))
}

/// Whether an extra agent is still reading the PR for a review in progress.
fn reviewing(front: &Front, block: &MuxBlock) -> bool {
    block.action.as_deref() == Some("review")
        && front.r#loop.as_ref().and_then(|l| l.last.as_deref()) == Some("review")
        && front.status == "running"
}

/// Order for the "what needs me" view. `working` is last of the live ones.
pub fn rank_status(status: Option<&str>) -> u8 {
    match status {
        Some("blocked") => 0,
        Some("idle") => 1,
        Some("working") => 3,
        None | Some("") => 4,
        Some(_) => 2,
    }
}

/// Whether two blocks point at the same agent.
pub fn same_agent(a: &MuxBlock, b: &MuxBlock) -> bool {
    fn place(block: &MuxBlock) -> BTreeMap<String, Value> {
        let Ok(Value::Object(fields)) = serde_json::to_value(block) else { return BTreeMap::new() };
        fields.into_iter().filter(|(k, _)| !ABOUT_THE_JOB.contains(&k.as_str())).collect()
    }
    place(a) == place(b)
}

fn live_status(status: &Option<String>) -> bool {
    status.as_deref().is_some_and(|s| !s.is_empty())
}

/// What a caller gives [`Registry::open`] to start an agent.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenRequest<'a> {
    pub label: &'a str,
    pub cwd: &'a str,
    pub prompt: Option<&'a str>,
    pub name: &'a str,
    /// The agent to start by name. `None` is the chosen one.
    pub agent: Option<&'a str>,
    pub resume: Option<&'a str>,
}

/// What a sweep did with one of a task's agents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Swept {
    pub id: String,
    /// Where the agent is, as [`Driver::where_`] says it.
    pub at: String,
    pub closed: bool,
    /// Set by the idle sweep.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub idle: bool,
    pub why: String,
}

impl Swept {
    fn new(id: &str, at: String, closed: bool, why: impl Into<String>) -> Self {
        Swept { id: id.to_string(), at, closed, idle: false, why: why.into() }
    }
}

/// Live agents, asked for once per driver however many tasks want to know.
/// Pass the same one to every [`Registry::status_of`] in a pass.
pub struct Live<'a> {
    registry: Option<&'a Registry>,
    rows: RefCell<HashMap<String, Rc<Vec<Value>>>>,
}

impl Live<'static> {
    /// Rows that were listed already, by driver.
    pub fn known(rows: HashMap<String, Vec<Value>>) -> Self {
        Live { registry: None, rows: RefCell::new(rows.into_iter().map(|(k, v)| (k, Rc::new(v))).collect()) }
    }
}

impl Live<'_> {
    /// What a driver lists. A driver that cannot be loaded has no live agents.
    pub fn rows(&self, name: &str) -> Rc<Vec<Value>> {
        if let Some(rows) = self.rows.borrow().get(name) {
            return Rc::clone(rows);
        }
        let got = self.registry.and_then(|r| r.driver(name).ok()).map(|d| d.list()).unwrap_or_default();
        let got = Rc::new(got);
        self.rows.borrow_mut().insert(name.to_string(), Rc::clone(&got));
        got
    }
}

type AgentLookup = Box<dyn Fn(&str) -> Result<Box<dyn Adapter>> + Send + Sync>;

/// The drivers by name, and what the board does through them.
pub struct Registry {
    store: Store,
    loaded: Mutex<HashMap<String, Arc<dyn Driver>>>,
    agents: AgentLookup,
    chosen: Option<String>,
    spawning: Option<bool>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry::new()
    }
}

impl Registry {
    /// The registry over the store the settings name.
    pub fn new() -> Self {
        Registry::at(Store::open())
    }

    pub fn at(store: Store) -> Self {
        Registry {
            store,
            loaded: Mutex::new(HashMap::new()),
            agents: Box::new(agents::named),
            chosen: None,
            spawning: None,
        }
    }

    /// Use this driver wherever its name is asked for.
    pub fn with_driver(self, driver: Arc<dyn Driver>) -> Self {
        if let Ok(mut loaded) = self.loaded.lock() {
            loaded.insert(driver.name().to_string(), driver);
        }
        self
    }

    /// Open new agents with this driver, whatever the settings say.
    pub fn with_chosen(mut self, name: &str) -> Self {
        self.chosen = Some(name.to_string());
        self
    }

    /// Find agent adapters through `lookup` and not by their built-in names.
    pub fn with_agents(mut self, lookup: impl Fn(&str) -> Result<Box<dyn Adapter>> + Send + Sync + 'static) -> Self {
        self.agents = Box::new(lookup);
        self
    }

    /// Whether agents may be opened and told things, whatever `SKBD_NO_SPAWN` says.
    pub fn with_spawning(mut self, on: bool) -> Self {
        self.spawning = Some(on);
        self
    }

    fn drivers_dir(&self) -> PathBuf {
        self.store.dir.join("drivers")
    }

    /// Built-in names, then whatever is in `<store>/drivers/`.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = BUILT_IN.iter().map(|n| n.to_string()).collect();
        // No drivers directory is the usual case.
        let mut extra: Vec<String> = std::fs::read_dir(self.drivers_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| driver_name(&e.path()))
            .filter(|n| NAME.is_match(n) && !BUILT_IN.contains(&n.as_str()))
            .collect();
        extra.sort();
        names.extend(extra);
        names
    }

    /// The driver new agents are opened with.
    pub fn chosen(&self) -> String {
        self.chosen.clone().unwrap_or_else(chosen)
    }

    /// A driver by name.
    pub fn driver(&self, name: &str) -> Result<Arc<dyn Driver>, Error> {
        let names = self.names();
        if !NAME.is_match(name) || !names.iter().any(|n| n == name) {
            return Err(Error::UnknownDriver { name: name.to_string(), known: names });
        }
        let mut loaded = self.loaded.lock().map_err(|_| anyhow!("the multiplexer drivers are unreadable"))?;
        if let Some(driver) = loaded.get(name) {
            return Ok(Arc::clone(driver));
        }
        let driver = self.construct(name);
        loaded.insert(name.to_string(), Arc::clone(&driver));
        Ok(driver)
    }

    /// Make a driver. Every built-in one has an arm here.
    fn construct(&self, name: &str) -> Arc<dyn Driver> {
        match name {
            "builtin" => Arc::new(builtin::Builtin::new(&self.store.dir)),
            "herdr" => Arc::new(herdr::Herdr::new()),
            "tmux" => Arc::new(tmux::Tmux::new(&self.store.dir)),
            "orca" => Arc::new(orca::Orca::new()),
            _ => {
                let named = self.drivers_dir().join(name);
                Arc::new(ExecDriver::new(name, paths::runnable(&named).unwrap_or(named)))
            }
        }
    }

    /// Save a choice. `None` forgets it, so the surroundings decide again.
    pub fn choose(&self, name: Option<&str>) -> Result<(), Error> {
        if let Some(name) = name {
            self.driver(name)?;
        }
        Ok(config::set("mux", name.map(|n| json!(n)))?)
    }

    /// Whether the chosen driver can be used right now.
    pub fn available(&self) -> bool {
        self.driver(&self.chosen()).is_ok_and(|d| d.available())
    }

    /// Nothing when the chosen driver can be used, and the error naming it when it cannot.
    pub fn reachable(&self) -> Result<(), Error> {
        if self.available() { Ok(()) } else { Err(Error::NotReachable { driver: self.chosen(), by_hand: None }) }
    }

    pub fn live(&self) -> Live<'_> {
        Live { registry: Some(self), rows: RefCell::new(HashMap::new()) }
    }

    /// The live status of an agent, or `None` when it is gone.
    pub fn status_of(&self, block: Option<&MuxBlock>, seen: &Live) -> Option<String> {
        let block = block?;
        let name = block.driver.as_deref().filter(|d| !d.is_empty())?;
        self.driver(name).ok()?.status(block, &seen.rows(name))
    }

    /// The live status of each of a task's agents, in the order the record
    /// lists them. An agent whose terminal is gone has `None`.
    pub fn statuses(&self, front: &Front, seen: &Live) -> Vec<Option<String>> {
        front.agents.iter().map(|agent| self.status_of(agent.terminal(), seen).filter(|s| !s.is_empty())).collect()
    }

    /// `SKBD_NO_SPAWN` is set by the board's tests and by `skbd ui --no-spawn`.
    /// Under it no agent is opened or told anything.
    fn may_reach(&self) -> Result<(), Error> {
        let on = self.spawning.unwrap_or_else(|| std::env::var_os("SKBD_NO_SPAWN").is_none_or(|v| v.is_empty()));
        if on { Ok(()) } else { Err(Error::SpawningOff) }
    }

    /// Start an agent with the chosen driver. The block names the driver.
    pub fn open(&self, what: &OpenRequest) -> Result<MuxBlock, Error> {
        self.open_in(&self.chosen(), what)
    }

    /// Whether a driver by this name can be used right now.
    pub fn available_in(&self, name: &str) -> bool {
        self.driver(name).is_ok_and(|d| d.available())
    }

    /// Open an agent in the driver named, whichever one is chosen for new agents.
    pub fn open_in(&self, name: &str, what: &OpenRequest) -> Result<MuxBlock, Error> {
        self.may_reach()?;
        let resume = what.resume.filter(|r| !r.is_empty());
        if let Some(resume) = resume.filter(|r| !agents::is_id(r)) {
            return Err(Error::BadSession(resume.to_string()));
        }
        let agent = match what.agent {
            Some(name) => (self.agents)(name)?,
            None => (self.agents)(&agents::chosen())?,
        };
        let driver = self.driver(name)?;
        let mut block = driver.open(&Open {
            label: what.label,
            cwd: what.cwd,
            prompt: what.prompt,
            name: what.name,
            agent: agent.as_ref(),
            resume,
        })?;
        block.driver = Some(driver.name().to_string());
        block.kind = Some(agent.name().to_string());
        block.opened_at = Some(store::now());
        Ok(block)
    }

    /// Take the terminal of the agent at `at` off a task's record.
    ///
    /// The lead keeps its place in the list with its session, so it can be
    /// resumed, and a claim to be running goes with it. An extra agent is
    /// forgotten whole.
    pub fn let_go(&self, front: &mut Front, at: usize) -> Result<()> {
        if at >= front.agents.len() {
            return Ok(());
        }
        if at > 0 {
            front.agents.remove(at);
            return Ok(());
        }
        self.end_lead(front)?;
        if front.status == "running" {
            front.status = if front.prs().next().is_some() { "pr-open" } else { "triaged" }.to_string();
        }
        Ok(())
    }

    /// Record the lead's session and forget its terminal. A lead left with
    /// no session and no name is dropped from the list.
    fn end_lead(&self, front: &mut Front) -> Result<()> {
        let Some(lead) = front.lead() else { return Ok(()) };
        if let Some(session) = agents::session_of_among(&*self.agents, front, lead)? {
            front.agents[0].session = Some(session);
        }
        front.agents[0].mux = None;
        front.forget_spent();
        Ok(())
    }

    /// The block for the terminal this process is running in, going by what
    /// the multiplexer around it put in the environment. `adopted` marks an
    /// agent the board did not open, which it will never close.
    pub fn here(&self, name: Option<&str>) -> Result<MuxBlock, Error> {
        let name = match name {
            Some(name) => name,
            None => detected().ok_or(Error::NotInTerminal)?,
        };
        let driver = self.driver(name)?;
        let mut block = driver.here()?;
        block.driver = Some(driver.name().to_string());
        block.adopted = true;
        Ok(block)
    }

    fn of(&self, block: &MuxBlock) -> Result<Arc<dyn Driver>, Error> {
        self.driver(shown(block.driver.as_deref()))
    }

    /// Hand more work to a live agent.
    pub fn send(&self, block: &MuxBlock, prompt: &str) -> Result<(), Error> {
        self.may_reach()?;
        Ok(self.of(block)?.send(block, prompt)?)
    }

    pub fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool, Error> {
        Ok(self.of(block)?.rename(block, label)?)
    }

    pub fn focus(&self, block: &MuxBlock) -> Result<bool, Error> {
        Ok(self.of(block)?.focus(block)?)
    }

    pub fn where_(&self, block: &MuxBlock) -> Result<String, Error> {
        Ok(self.of(block)?.where_(block)?)
    }

    pub fn close(&self, block: &MuxBlock) -> Result<bool, Error> {
        Ok(self.of(block)?.close(block)?)
    }

    /// The tasks whose lead has a terminal, with the frontmatter and the block.
    fn led(records: &[Record]) -> impl Iterator<Item = (&Record, &Front, &MuxBlock)> {
        records.iter().filter_map(|rec| {
            let front = rec.front.as_ref()?;
            Some((rec, front, front.lead()?.terminal()?))
        })
    }

    /// Every terminal block the tasks hold, with the task it is on.
    fn blocks(records: &[Record]) -> impl Iterator<Item = (&Record, &Front, &MuxBlock)> {
        records
            .iter()
            .filter_map(|rec| Some((rec, rec.front.as_ref()?)))
            .flat_map(|(rec, front)| front.blocks().map(move |block| (rec, front, block)))
    }

    /// End the lead agents of finished tasks, and forget ones that are already gone.
    ///
    /// A task in the done lane has nothing left for its agent to do. An agent
    /// that is still working is left alone and caught by a later sweep. Only
    /// agents the board opened are on a record, so nothing opened by hand is
    /// ever closed. Extra agents are left to [`Registry::sweep_extras`].
    pub fn sweep(&self, dry_run: bool) -> Result<Vec<Swept>> {
        let stack = Stack::default();
        let done = |front: &Front| store::lane_of(Some(front), &stack) == "done";
        let all = self.store.list(true);
        let finished: Vec<_> = Self::led(&all).filter(|(_, front, _)| done(front)).collect();
        if finished.is_empty() {
            return Ok(Vec::new());
        }
        let seen = self.live();
        let open = self.store.list(false);
        let unfinished: Vec<_> = Self::blocks(&open).filter(|(_, front, _)| !done(front)).collect();
        let mut out = Vec::new();
        for (rec, front, block) in finished {
            // A driver that is gone still has its block forgotten below.
            let at = self.where_(block).unwrap_or_else(|_| block.driver.clone().unwrap_or_default());
            let status = self.status_of(Some(block), &seen);
            if status.as_deref() == Some("working") {
                out.push(Swept::new(&rec.id, at, false, "its agent is still working"));
                continue;
            }
            let alive = live_status(&status);
            if dry_run {
                let why = if alive { "would close" } else { "would forget an agent that is gone" };
                out.push(Swept::new(&rec.id, at, false, why));
                continue;
            }
            // One pane can serve several tasks. While an unfinished one still
            // uses it, a finished task only forgets it.
            let sharer = unfinished.iter().find(|(_, _, theirs)| same_agent(theirs, block));
            // An adopted agent was opened by a person. It is forgotten, never closed.
            let closed = alive && !block.adopted && sharer.is_none() && self.of(block)?.close(block)?;
            let mut next = front.clone();
            self.end_lead(&mut next)?;
            self.store.write(&rec.id, &next, &rec.body)?;
            let why = match (closed, alive, sharer) {
                (true, _, _) => "closed".to_string(),
                (_, false, _) => "its agent was already gone".to_string(),
                (_, _, Some((sharer, _, _))) => format!("still used by {}, so only forgotten", sharer.id),
                _ => "adopted, so only forgotten".to_string(),
            };
            out.push(Swept::new(&rec.id, at, closed, why));
        }
        Ok(out)
    }

    /// Close the terminals of extra agents that have stopped, and forget them.
    ///
    /// Every agent after the lead is an extra one, such as a second reviewer.
    /// What it was started for is on the task once it stops working, so there
    /// is nothing left in its terminal. One that stopped to ask is left open,
    /// and so is a reviewer whose review is still in progress. An extra agent
    /// whose terminal is already gone is forgotten too, so a record never
    /// lists an agent that is gone anywhere but first.
    pub fn sweep_extras(&self, dry_run: bool, only: Option<&str>) -> Result<Vec<Swept>> {
        let all = self.store.list(true);
        let held: Vec<(&Record, &Front)> = all
            .iter()
            .filter_map(|rec| Some((rec, rec.front.as_ref()?)))
            .filter(|(rec, front)| front.agents.len() > 1 && only.is_none_or(|id| id.is_empty() || rec.id == id))
            .collect();
        if held.is_empty() {
            return Ok(Vec::new());
        }
        let seen = self.live();
        let mut out = Vec::new();
        for (rec, front) in held {
            let mut next = front.clone();
            next.agents.truncate(1);
            for agent in &front.agents[1..] {
                // With no terminal to ask about there is nothing to close.
                let Some(block) = agent.terminal() else { continue };
                let status = self.status_of(Some(block), &seen);
                let alive = live_status(&status);
                if matches!(status.as_deref(), Some("working" | "blocked")) || (alive && reviewing(front, block)) {
                    next.agents.push(agent.clone());
                    continue;
                }
                if dry_run {
                    next.agents.push(agent.clone());
                    out.push(Swept::new(
                        &rec.id,
                        self.where_(block)?,
                        false,
                        "would close an extra agent that has stopped",
                    ));
                    continue;
                }
                let closed = alive && !block.adopted && self.of(block)?.close(block)?;
                let why = match (closed, alive) {
                    (true, _) => "its extra agent has stopped, so closed",
                    (false, true) => "its extra agent has stopped, so forgotten",
                    (false, false) => "its extra agent was already gone",
                };
                out.push(Swept::new(&rec.id, self.where_(block)?, closed, why));
            }
            if !dry_run && next.agents != front.agents {
                self.store.write(&rec.id, &next, &rec.body)?;
            }
        }
        Ok(out)
    }

    /// Close lead agents that have sat idle past `agents.idleClose`.
    ///
    /// An idle agent holds its session and its helpers in memory for as long
    /// as its tab is open. Its session is recorded first, so the card can
    /// resume it. Only agents the board opened are closed, and never one that
    /// is working or stopped on a question. `now` is in milliseconds, and
    /// `None` is the time it is.
    pub fn sweep_idle(&self, dry_run: bool, now: Option<i64>) -> Result<Vec<Swept>> {
        let limit = config::text("agents.idleClose").unwrap_or_default();
        self.sweep_idle_past(&limit, dry_run, now.unwrap_or_else(now_ms))
    }

    fn sweep_idle_past(&self, limit: &str, dry_run: bool, now: i64) -> Result<Vec<Swept>> {
        if limit == "off" {
            return Ok(Vec::new());
        }
        let after = config::seconds(limit).unwrap_or(0.0) * 1000.0;
        let stack = Stack::default();
        let open = self.store.list(false);
        let held: Vec<_> =
            Self::led(&open).filter(|(_, front, _)| store::lane_of(Some(front), &stack) != "done").collect();
        let every: Vec<_> = Self::blocks(&open).collect();
        let seen = self.live();
        let mut out = Vec::new();
        for (rec, front, block) in &held {
            let stamped = |idle_since: Option<String>| {
                let mut next = (*front).clone();
                next.agents[0].mux = Some(MuxBlock { idle_since, ..(*block).clone() });
                self.store.write(&rec.id, &next, &rec.body)
            };
            let idle = self.status_of(Some(block), &seen).as_deref() == Some("idle");
            if !idle || block.adopted {
                if block.idle_since.as_deref().is_some_and(|s| !s.is_empty()) && !dry_run {
                    stamped(None)?;
                }
                continue;
            }
            let since = store::time(block.idle_since.as_deref());
            if since == 0 {
                if !dry_run {
                    stamped(Some(store::stamp(now)))?;
                }
                continue;
            }
            let shared = every.iter().any(|(other, _, theirs)| other.id != rec.id && same_agent(theirs, block));
            if ((now - since) as f64) < after || shared {
                continue;
            }
            if dry_run {
                out.push(Swept::new(&rec.id, self.where_(block)?, false, "would close an idle agent"));
                continue;
            }
            let mut next = (*front).clone();
            self.let_go(&mut next, 0)?;
            let closed = self.of(block)?.close(block)?;
            self.store.write(&rec.id, &next, &rec.body)?;
            let why = if closed { "idle, so closed" } else { "idle, and would not close" };
            out.push(Swept { idle: true, ..Swept::new(&rec.id, self.where_(block)?, closed, why) });
        }
        Ok(out)
    }
}

/// The name a file in the drivers directory is asked for by, when it is a
/// program: its own, or the shorter one that runs it.
fn driver_name(file: &std::path::Path) -> Option<String> {
    let bare = file.with_extension("");
    let named = [bare.as_path(), file].into_iter().find(|name| paths::runnable(name).as_deref() == Some(file))?;
    Some(named.file_name()?.to_string_lossy().into_owned())
}

/// A driver that is an executable in `<store>/drivers/`. The module docs
/// give the verbs it is run with.
pub struct ExecDriver {
    name: String,
    exe: PathBuf,
    timeout: Duration,
}

impl ExecDriver {
    pub fn new(name: &str, exe: impl Into<PathBuf>) -> Self {
        ExecDriver { name: name.to_string(), exe: exe.into(), timeout: Duration::from_secs(150) }
    }

    /// One run of the driver. Output that is not JSON reads as `null`.
    fn ask(&self, verb: &str, input: Value) -> Result<Value> {
        let ran = exec(&self.exe, &[verb], Some(&input.to_string()), self.timeout);
        if !ran.succeeded() {
            let said = ran.stderr.trim();
            let exit = ran.status.map(|s| format!("exit {s}"));
            let fallback =
                || format!("{} {verb} failed ({})", self.name, ran.code.clone().or(exit).unwrap_or_default());
            bail!("{}", if said.is_empty() { fallback() } else { said.to_string() });
        }
        Ok(serde_json::from_str(ran.stdout.trim()).unwrap_or(Value::Null))
    }
}

impl Driver for ExecDriver {
    fn name(&self) -> &str {
        &self.name
    }

    fn available(&self) -> bool {
        self.ask("available", json!({})).is_ok_and(|v| v == Value::Bool(true))
    }

    fn list(&self) -> Vec<Value> {
        match self.ask("list", json!({})) {
            Ok(Value::Array(rows)) => rows,
            _ => Vec::new(),
        }
    }

    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String> {
        let said = self.ask("status", json!({ "block": block, "rows": rows })).ok()?;
        said.as_str().map(str::to_string)
    }

    fn open(&self, what: &Open) -> Result<MuxBlock> {
        let agent = what.agent;
        let mut argv = vec![agent.bin().to_string()];
        argv.extend(match what.resume {
            Some(id) => agent.resume_args(id, &ArgOpts { prompt: what.prompt, ..ArgOpts::default() }),
            None => agent.prompt_args(what.prompt.unwrap_or_default(), &ArgOpts::default()),
        });
        let made = self.ask(
            "open",
            json!({
                "label": what.label,
                "cwd": what.cwd,
                "prompt": what.prompt,
                "name": what.name,
                "agent": { "name": agent.name(), "bin": agent.bin(), "takesSettings": agent.takes_settings() },
                "resume": what.resume,
                "argv": argv,
            }),
        )?;
        if !made.is_object() {
            bail!("{} open named no agent", self.name);
        }
        Ok(serde_json::from_value(made)?)
    }

    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()> {
        self.ask("send", json!({ "block": block, "prompt": prompt })).map(|_| ())
    }

    fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool> {
        self.ask("rename", json!({ "block": block, "label": label })).map(|_| true)
    }

    fn focus(&self, block: &MuxBlock) -> Result<bool> {
        self.ask("focus", json!({ "block": block })).map(|_| true)
    }

    fn close(&self, block: &MuxBlock) -> Result<bool> {
        self.ask("close", json!({ "block": block })).map(|_| true)
    }

    fn where_(&self, block: &MuxBlock) -> Result<String> {
        let said = self.ask("where", json!({ "block": block }))?;
        Ok(said.as_str().map_or_else(|| said.to_string(), str::to_string))
    }

    fn here(&self) -> Result<MuxBlock> {
        match self.ask("here", json!({}))? {
            Value::Null => Ok(MuxBlock::default()),
            block => Ok(serde_json::from_value(block)?),
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};

    /// Write an executable shell script into a directory.
    ///
    /// It is written from outside, because Linux will not run a file that is
    /// open for writing, and a test forking meanwhile holds it open.
    pub fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let file = dir.join(name);
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""#;
        let done = std::process::Command::new("sh").args(["-c", write, "sh"]).arg(&file).arg(body).status().unwrap();
        assert!(done.success());
        file
    }

    /// The lines a fake program logged, or none when it was never run.
    pub fn logged(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_string).collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::testing::{logged, script};
    use super::*;
    use skbd_store::model::{Agent, Loop, Ref};
    use std::path::Path;

    const AGENTS: &str = r#"{"result":{"agents":[
        {"name":"t-1","pane_id":"w1:p1","tab_id":"w1:t1","agent_status":"idle"},
        {"name":"t-2","pane_id":"w1:p2","tab_id":"w1:t2","agent_status":"working"},
        {"name":"somebody-else","pane_id":"w1:p3","tab_id":"w1:t3","agent_status":"idle"},
        {"name":"t-4","pane_id":"w1:p4","tab_id":"w1:t4","agent_status":"idle"},
        {"name":"t-5","pane_id":"w1:p5","tab_id":"w1:t5","agent_status":"blocked"}]}}"#;

    /// A store in a temp dir, and a herdr that lists `AGENTS` and logs its calls.
    struct Board {
        dir: tempfile::TempDir,
    }

    impl Board {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("herdr.log");
            let body = format!(
                r#"echo "$@" >> "{log}"
case "$1 $2" in
  "agent list") cat <<'JSON'
{AGENTS}
JSON
;;
  "agent get") echo '{{"error":{{"code":"not_found"}}}}'; exit 1 ;;
  "tab create") echo '{{"result":{{"tab":{{"tab_id":"w1:t9"}},"root_pane":{{"pane_id":"w1:p9"}}}}}}' ;;
  "workspace list") echo '{{"result":{{"workspaces":[{{"label":"skeinboard","workspace_id":"w1"}}]}}}}' ;;
  *) echo '{{"result":{{}}}}' ;;
esac"#,
                log = log.display()
            );
            script(dir.path(), "fake-herdr", &body);
            Board { dir }
        }

        fn store(&self) -> Store {
            Store::at(self.dir.path().join("store"))
        }

        fn registry(&self) -> Registry {
            let herdr = herdr::Herdr::with(self.dir.path().join("fake-herdr").to_string_lossy(), "skeinboard");
            let empty = self.dir.path().join("no-sessions");
            Registry::at(self.store())
                .with_driver(Arc::new(herdr))
                .with_chosen("herdr")
                .with_spawning(true)
                .with_agents(move |name| -> Result<Box<dyn Adapter>> {
                    match name {
                        "claude" => Ok(Box::new(agents::Claude::at(&empty))),
                        "codex" => Ok(Box::new(agents::Codex::at(&empty))),
                        _ => agents::named(name),
                    }
                })
        }

        fn calls(&self, verb: &str) -> Vec<String> {
            logged(&self.dir.path().join("herdr.log")).into_iter().filter(|l| l.starts_with(verb)).collect()
        }

        fn make(&self, n: u8, status: &str) -> String {
            self.put(&format!("t-{n}"), status, Some(tab(n)))
        }

        fn put(&self, id: &str, status: &str, mux: Option<MuxBlock>) -> String {
            self.put_all(id, status, mux.into_iter().collect())
        }

        fn put_all(&self, id: &str, status: &str, blocks: Vec<MuxBlock>) -> String {
            let front = Front {
                id: id.to_string(),
                title: id.to_string(),
                status: status.to_string(),
                agents: blocks.into_iter().map(Agent::in_terminal).collect(),
                ..Front::default()
            };
            self.store().write(id, &front, "").unwrap();
            id.to_string()
        }

        /// The lead's terminal block as the record on disk has it.
        fn block(&self, id: &str) -> Option<MuxBlock> {
            self.front(id).lead_block().cloned()
        }

        fn front(&self, id: &str) -> Front {
            self.store().read(id).unwrap().front.unwrap()
        }
    }

    fn tab(n: u8) -> MuxBlock {
        let mut block = MuxBlock {
            driver: Some("herdr".to_string()),
            agent: Some(format!("t-{n}")),
            action: Some("work".to_string()),
            ..MuxBlock::default()
        };
        block.set_field("tabId", format!("w1:t{n}"));
        block.set_field("paneId", format!("w1:p{n}"));
        block
    }

    fn plain(dir: &Path) -> Registry {
        Registry::at(Store::at(dir))
    }

    fn seen(name: &str, rows: Vec<Value>) -> Live<'static> {
        Live::known(HashMap::from([(name.to_string(), rows)]))
    }

    #[test]
    fn with_agents_switched_off_none_is_opened() {
        let board = Board::new();
        let off = board.registry().with_spawning(false);
        let what = OpenRequest { label: "x", cwd: "/tmp", prompt: Some("p"), name: "t-x", ..OpenRequest::default() };
        assert_eq!(off.open(&what).unwrap_err().to_string(), "agents are off here (SKBD_NO_SPAWN is set)");
        assert!(board.calls("").is_empty());
    }

    #[test]
    fn and_none_is_told_anything() {
        let board = Board::new();
        let off = board.registry().with_spawning(false);
        assert_eq!(off.send(&tab(1), "p").unwrap_err().to_string(), "agents are off here (SKBD_NO_SPAWN is set)");
        assert!(board.calls("").is_empty());
    }

    #[test]
    fn the_built_in_drivers_are_offered() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(plain(dir.path()).names(), ["builtin", "herdr", "tmux", "orca"]);
    }

    #[test]
    fn an_unknown_one_is_refused_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let err = plain(dir.path()).driver("screen").err().unwrap();
        assert!(matches!(&err, Error::UnknownDriver { name, .. } if name == "screen"));
        assert_eq!(err.to_string(), "unknown multiplexer screen. Use one of builtin, herdr, tmux, orca");
    }

    #[test]
    fn a_path_is_not_a_name() {
        let dir = tempfile::tempdir().unwrap();
        assert!(plain(dir.path()).driver("../../x").is_err());
        assert!(plain(dir.path()).choose(Some("../../x")).is_err());
    }

    #[test]
    fn each_built_in_driver_answers_to_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let drivers: [Box<dyn Driver>; 3] = [
            Box::new(herdr::Herdr::with("/nonexistent/herdr", "skeinboard")),
            Box::new(tmux::Tmux::with("/nonexistent/tmux", "skeinboard", dir.path())),
            Box::new(orca::Orca::with("/nonexistent/orca")),
        ];
        let names: Vec<&str> = drivers.iter().map(|d| d.name()).collect();
        assert_eq!(names, BUILT_IN[1..]);
        assert_eq!(builtin::Builtin::new(dir.path()).name(), BUILT_IN[0]);
        assert!(drivers.iter().all(|d| !d.available() && d.status(&MuxBlock::default(), &d.list()).is_none()));
    }

    #[test]
    fn the_environment_chooses_the_driver() {
        assert_eq!(chosen_from(Some("tmux".to_string()), Some("orca".to_string()), Some("herdr")), "tmux");
        assert_eq!(chosen_from(None, Some("orca".to_string()), Some("tmux")), "orca");
        assert_eq!(chosen_from(None, None, Some("tmux")), "tmux");
        assert_eq!(chosen_from(None, None, None), "builtin");
    }

    #[test]
    fn where_the_board_was_started_is_where_agents_go() {
        let inside = |vars: &[(&str, &str)]| {
            let vars: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            detected_in(|name| vars.get(name).cloned())
        };
        assert_eq!(inside(&[("TMUX", "/tmp/tmux-1/default,1,0")]), Some("tmux"));
        assert_eq!(inside(&[("ORCA_WORKTREE_ID", "x::/y")]), Some("orca"));
        assert_eq!(inside(&[("ORCA_WORKTREE_ID", "x::/y"), ("TMUX", "/tmp/tmux-1/default,1,0")]), Some("orca"));
        assert_eq!(inside(&[("HERDR_ENV", "1")]), Some("herdr"));
        assert_eq!(inside(&[("HERDR_ENV", "0"), ("TMUX", "")]), None);
        assert_eq!(inside(&[]), None);
    }

    #[test]
    fn a_herdr_agent_reads_by_its_own_pane_tab_and_name() {
        let board = Board::new();
        let registry = board.registry();
        let mut block = tab(1);
        block.agent = Some("t-a".to_string());
        let row =
            |name: &str| json!({ "pane_id": "w1:p1", "tab_id": "w1:t1", "name": name, "agent_status": "blocked" });
        assert_eq!(registry.status_of(Some(&block), &seen("herdr", vec![row("t-a")])).as_deref(), Some("blocked"));
        // The same ids under another name are somebody else.
        assert_eq!(registry.status_of(Some(&block), &seen("herdr", vec![row("other")])), None);
        // A block with no driver has no agent.
        block.driver = None;
        assert_eq!(registry.status_of(Some(&block), &seen("herdr", vec![row("t-a")])), None);
        assert_eq!(registry.status_of(None, &registry.live()), None);
    }

    #[test]
    fn live_agents_are_asked_for_once_per_driver() {
        let board = Board::new();
        let registry = board.registry();
        let live = registry.live();
        assert_eq!(registry.status_of(Some(&tab(1)), &live).as_deref(), Some("idle"));
        assert_eq!(registry.status_of(Some(&tab(2)), &live).as_deref(), Some("working"));
        assert_eq!(board.calls("agent list").len(), 1);
        assert!(live.rows("screen").is_empty());
    }

    #[test]
    fn blocked_leads_then_idle_and_a_gone_pane_trails() {
        let mut order = [Some("working"), None, Some("idle"), Some("blocked"), Some("queued")];
        order.sort_by_key(|s| rank_status(*s));
        assert_eq!(order, [Some("blocked"), Some("idle"), Some("queued"), Some("working"), None]);
    }

    #[test]
    fn two_blocks_are_one_agent_when_only_the_job_differs() {
        let mut review = tab(1);
        review.action = Some("review".to_string());
        review.started_at = Some("2026-12-01T00:00:00.000Z".to_string());
        review.adopted = true;
        assert!(same_agent(&tab(1), &review));
        assert!(!same_agent(&tab(1), &tab(2)));
        let mut elsewhere = tab(1);
        elsewhere.driver = Some("tmux".to_string());
        assert!(!same_agent(&tab(1), &elsewhere));
    }

    #[test]
    fn a_new_agent_opens_in_a_tab_and_is_handed_its_prompt() {
        let board = Board::new();
        let what = OpenRequest {
            label: "fix it",
            cwd: "/tmp/w",
            prompt: Some("the brief"),
            name: "t-7",
            ..OpenRequest::default()
        };
        let block = board.registry().open(&what).unwrap();
        assert_eq!(
            [
                block.driver.as_deref(),
                block.field("tabId"),
                block.field("paneId"),
                block.agent.as_deref(),
                block.kind.as_deref()
            ],
            [Some("herdr"), Some("w1:t9"), Some("w1:p9"), Some("t-7"), Some("claude")]
        );
        assert!(block.opened_at.is_some());
        assert_eq!(board.calls("tab create"), ["tab create --workspace w1 --cwd /tmp/w --label fix it --no-focus"]);
        assert_eq!(board.calls("agent start"), ["agent start t-7 --kind claude --pane w1:p9 --timeout 120000"]);
        assert_eq!(board.calls("pane run"), ["pane run w1:p9 the brief"]);
    }

    #[test]
    fn resuming_starts_the_agent_on_its_session_with_no_prompt_pasted() {
        let board = Board::new();
        let sid = "11111111-2222-4333-8444-555555555555";
        let what = OpenRequest {
            label: "x",
            cwd: "/tmp/w",
            name: "t-7",
            agent: Some("codex"),
            resume: Some(sid),
            ..OpenRequest::default()
        };
        let block = board.registry().open(&what).unwrap();
        assert_eq!(block.kind.as_deref(), Some("codex"));
        assert_eq!(
            board.calls("agent start"),
            [format!("agent start t-7 --kind codex --pane w1:p9 --timeout 120000 -- resume {sid}")]
        );
        assert!(board.calls("pane run").is_empty());
        let bad = OpenRequest { resume: Some("x; rm -rf"), ..what };
        assert_eq!(board.registry().open(&bad).unwrap_err().to_string(), "not a session id: x; rm -rf");
    }

    #[test]
    fn a_dry_run_only_says_what_it_would_do() {
        let board = Board::new();
        board.make(1, "done");
        board.put("t-6", "done", Some(tab(6)));
        let said = board.registry().sweep(true).unwrap();
        let of = |id: &str| said.iter().find(|s| s.id == id).map(|s| (s.at.as_str(), s.closed, s.why.as_str()));
        assert_eq!(of("t-1"), Some(("herdr tab w1:t1", false, "would close")));
        assert_eq!(of("t-6"), Some(("herdr tab w1:t6", false, "would forget an agent that is gone")));
        assert!(board.calls("tab close").is_empty());
        assert!(board.block("t-1").is_some());
    }

    #[test]
    fn a_finished_tasks_idle_tab_is_closed_and_only_that_one() {
        let board = Board::new();
        board.make(1, "done");
        board.make(2, "done");
        // Pane 3 is now somebody else's agent.
        board.make(3, "done");
        board.make(4, "running");
        let said = board.registry().sweep(false).unwrap();
        let why = |id: &str| said.iter().find(|s| s.id == id).map(|s| (s.closed, s.why.as_str()));
        assert_eq!(board.calls("tab close"), ["tab close w1:t1"]);
        assert_eq!(why("t-1"), Some((true, "closed")));
        assert_eq!(board.block("t-1"), None);
        assert_eq!(why("t-2"), Some((false, "its agent is still working")));
        assert_eq!(board.block("t-2").as_ref().and_then(|b| b.field("tabId")), Some("w1:t2"));
        assert_eq!(why("t-3"), Some((false, "its agent was already gone")));
        assert_eq!(board.block("t-3"), None);
        assert_eq!(why("t-4"), None);
        assert_eq!(board.block("t-4").as_ref().and_then(|b| b.field("tabId")), Some("w1:t4"));
    }

    #[test]
    fn a_pane_an_unfinished_task_still_uses_is_not_closed() {
        let board = Board::new();
        let mut shared = tab(1);
        shared.action = Some("review".to_string());
        board.put("t-7", "triaged", Some(shared.clone()));
        board.put("t-8", "done", Some(tab(1)));
        let said = board.registry().sweep(false).unwrap();
        assert!(board.calls("tab close").is_empty());
        assert_eq!(
            said,
            [Swept::new("t-8", "herdr tab w1:t1".to_string(), false, "still used by t-7, so only forgotten")]
        );
        assert_eq!(board.block("t-8"), None);
        assert_eq!(board.block("t-7"), Some(shared));
    }

    #[test]
    fn an_adopted_pane_is_never_closed_only_forgotten() {
        let board = Board::new();
        board.put("t-1", "done", Some(MuxBlock { adopted: true, ..tab(1) }));
        let said = board.registry().sweep(false).unwrap();
        assert!(board.calls("tab close").is_empty());
        assert_eq!(said[0].why, "adopted, so only forgotten");
        assert_eq!(board.block("t-1"), None);
    }

    #[test]
    fn a_driver_that_is_gone_still_has_its_block_forgotten() {
        let board = Board::new();
        board.put("t-1", "done", Some(MuxBlock { driver: Some("screen".to_string()), ..tab(1) }));
        let said = board.registry().sweep(false).unwrap();
        assert_eq!(said, [Swept::new("t-1", "screen".to_string(), false, "its agent was already gone")]);
        assert_eq!(board.block("t-1"), None);
    }

    #[test]
    fn letting_go_drops_the_block_and_the_claim() {
        let board = Board::new();
        let registry = board.registry();
        let agents = vec![Agent::in_terminal(tab(1)), Agent::in_terminal(tab(2)), Agent::in_terminal(tab(4))];
        let mut front = Front { id: "t-1".to_string(), status: "running".to_string(), agents, ..Front::default() };
        // An extra agent is forgotten whole, and the claim stays with the lead.
        registry.let_go(&mut front, 1).unwrap();
        assert_eq!(front.agents, [Agent::in_terminal(tab(1)), Agent::in_terminal(tab(4))]);
        assert_eq!(front.status, "running");
        // A lead with nothing to resume leaves the list, and the next agent leads.
        registry.let_go(&mut front, 0).unwrap();
        assert_eq!(
            (front.agents.as_slice(), front.status.as_str()),
            ([Agent::in_terminal(tab(4))].as_slice(), "triaged")
        );
        // A lead with a name or a session keeps its place.
        front.agents[0].name = Some("t-1".to_string());
        front.status = "running".to_string();
        front.refs = vec![Ref::new("github:o/r#1", "pr", None)];
        registry.let_go(&mut front, 0).unwrap();
        assert_eq!(front.status, "pr-open");
        assert_eq!(front.agents, [Agent { name: Some("t-1".to_string()), ..Agent::default() }]);
        front.status = "needs-input".to_string();
        registry.let_go(&mut front, 0).unwrap();
        assert_eq!(front.status, "needs-input");
    }

    #[test]
    fn idle_agents_are_closed_past_the_limit() {
        let board = Board::new();
        let registry = board.registry();
        let now = store::time(Some("2026-12-08T18:00:00Z"));
        let id = board.put("t-10", "running", Some(tab(4)));
        let put = |block: MuxBlock| board.put("t-10", "running", Some(block));

        // An agent seen idle for the first time is only marked.
        assert!(registry.sweep_idle_past("1h", true, now).unwrap().is_empty());
        assert_eq!(board.block(&id).and_then(|b| b.idle_since), None);
        assert!(registry.sweep_idle_past("1h", false, now).unwrap().is_empty());
        assert_eq!(board.block(&id).and_then(|b| b.idle_since).as_deref(), Some("2026-12-08T18:00:00.000Z"));
        assert!(board.calls("tab close").is_empty());

        // With idle closing off it is left alone.
        let long_ago = MuxBlock { idle_since: Some(store::stamp(now - 2 * 3_600_000)), ..tab(4) };
        put(long_ago.clone());
        assert!(registry.sweep_idle_past("off", false, now).unwrap().is_empty());
        assert!(registry.sweep_idle_past("3h", false, now).unwrap().is_empty());
        assert_eq!(board.block(&id), Some(long_ago.clone()));

        // An agent a person opened is never closed for idling.
        put(MuxBlock { adopted: true, ..long_ago.clone() });
        assert!(registry.sweep_idle_past("1h", false, now).unwrap().is_empty());
        let kept = board.block(&id).unwrap();
        assert_eq!((kept.field("tabId"), kept.idle_since.as_deref()), (Some("w1:t4"), None));

        // A pane another task uses is left for that task.
        put(long_ago.clone());
        board.put("t-11", "triaged", Some(MuxBlock { action: Some("review".to_string()), ..long_ago.clone() }));
        assert!(registry.sweep_idle_past("1h", false, now).unwrap().is_empty());
        board.put("t-11", "triaged", None);

        // One idle past the limit is closed, and the task drops its claim.
        let would = registry.sweep_idle_past("1h", true, now).unwrap();
        assert_eq!(would, [Swept::new("t-10", "herdr tab w1:t4".to_string(), false, "would close an idle agent")]);
        let said = registry.sweep_idle_past("1h", false, now).unwrap();
        assert_eq!(
            said,
            [Swept { idle: true, ..Swept::new("t-10", "herdr tab w1:t4".to_string(), true, "idle, so closed") }]
        );
        assert_eq!(board.calls("tab close"), ["tab close w1:t4"]);
        let after = board.front(&id);
        assert_eq!((after.agents.len(), after.status.as_str()), (0, "triaged"));
        assert_eq!(serde_json::to_value(&said[0]).unwrap()["idle"], true);
    }

    #[test]
    fn an_agent_that_is_working_again_loses_its_idle_mark() {
        let board = Board::new();
        board.put(
            "t-2",
            "running",
            Some(MuxBlock { idle_since: Some("2026-12-08T10:00:00.000Z".to_string()), ..tab(2) }),
        );
        let now = store::time(Some("2026-12-08T18:00:00Z"));
        assert!(board.registry().sweep_idle_past("1h", false, now).unwrap().is_empty());
        assert_eq!(board.block("t-2"), Some(tab(2)));
        assert!(board.calls("tab close").is_empty());
    }

    #[test]
    fn an_extra_agent_that_has_stopped_has_its_terminal_closed() {
        let board = Board::new();
        let registry = board.registry();
        let review = |n: u8| MuxBlock { action: Some("review".to_string()), ..tab(n) };
        let held = |id: &str, n: u8, status: &str, last: Option<&str>| {
            let front = Front {
                id: id.to_string(),
                status: status.to_string(),
                agents: vec![Agent::in_terminal(tab(3)), Agent::in_terminal(review(n))],
                r#loop: last.map(|l| Loop { last: Some(l.to_string()), ..Loop::default() }),
                ..Front::default()
            };
            board.store().write(id, &front, "").unwrap();
        };
        held("t-a", 1, "pr-open", Some("fix"));
        // Still reviewing, though its agent has gone quiet.
        held("t-b", 4, "running", Some("review"));
        held("t-c", 2, "pr-open", None);
        // Stopped on a question.
        held("t-d", 5, "pr-open", None);
        held("t-e", 6, "pr-open", None);

        let would = registry.sweep_extras(true, Some("t-a")).unwrap();
        let said = "would close an extra agent that has stopped";
        assert_eq!(would, [Swept::new("t-a", "herdr tab w1:t1".to_string(), false, said)]);
        assert!(board.calls("tab close").is_empty());

        let mut said = registry.sweep_extras(false, None).unwrap();
        said.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            said,
            [
                Swept::new("t-a", "herdr tab w1:t1".to_string(), true, "its extra agent has stopped, so closed"),
                Swept::new("t-e", "herdr tab w1:t6".to_string(), false, "its extra agent was already gone"),
            ]
        );
        assert_eq!(board.calls("tab close"), ["tab close w1:t1"]);
        // The lead's terminal is gone too, and its entry is the one that stays.
        for id in ["t-a", "t-e"] {
            assert_eq!(board.front(id).agents, [Agent::in_terminal(tab(3))], "{id} keeps only its lead");
        }
        for id in ["t-b", "t-c", "t-d"] {
            assert_eq!(board.front(id).agents.len(), 2, "{id} keeps its extra agent");
        }
    }

    #[test]
    fn the_sweep_closes_a_stopped_extra_agent_keeps_a_blocked_one_and_keeps_the_lead() {
        let board = Board::new();
        // The lead is idle, and so is the second agent. The third is working and the fourth has asked something.
        let id = board.put_all("t-many", "pr-open", vec![tab(1), tab(4), tab(2), tab(5)]);
        let said = board.registry().sweep_extras(false, None).unwrap();
        assert_eq!(
            said,
            [Swept::new(&id, "herdr tab w1:t4".to_string(), true, "its extra agent has stopped, so closed")]
        );
        assert_eq!(board.calls("tab close"), ["tab close w1:t4"]);
        let kept: Vec<MuxBlock> = board.front(&id).blocks().cloned().collect();
        assert_eq!(kept, [tab(1), tab(2), tab(5)]);
        // A second pass has nothing to do, and the idle lead is never an extra agent.
        assert!(board.registry().sweep_extras(false, None).unwrap().is_empty());
        assert_eq!(board.calls("tab close").len(), 1);
    }

    #[test]
    fn work_goes_to_the_lead_or_to_the_next_live_agent() {
        let board = Board::new();
        let registry = board.registry();
        let statuses = |blocks: Vec<MuxBlock>| {
            let id = board.put_all("t-many", "pr-open", blocks);
            registry.statuses(&board.front(&id), &registry.live())
        };
        let all = statuses(vec![tab(1), tab(2), tab(5)]);
        assert_eq!(all, [Some("idle".to_string()), Some("working".to_string()), Some("blocked".to_string())]);
        assert_eq!(acting_lead(&all), Some(0), "the lead takes the work while its terminal answers");
        assert_eq!((overall(&all), needing(&all)), (Some("working"), Some(2)));
        // Pane 6 is gone, so the next live agent stands in for the lead.
        let orphaned = statuses(vec![tab(6), tab(7), tab(4), tab(2)]);
        assert_eq!(acting_lead(&orphaned), Some(2));
        assert_eq!((overall(&orphaned), needing(&orphaned)), (Some("working"), Some(2)));
        let none = statuses(vec![tab(6)]);
        assert_eq!((acting_lead(&none), overall(&none), needing(&none)), (None, None, None));
    }

    #[test]
    fn an_executable_in_the_store_is_a_driver() {
        let dir = tempfile::tempdir().unwrap();
        let drivers = dir.path().join("drivers");
        std::fs::create_dir_all(&drivers).unwrap();
        let log = dir.path().join("calls.log");
        let body = format!(
            r#"input=$(cat)
echo "$1 $input" >> "{log}"
case "$1" in
  available) echo true ;;
  list) echo '[{{"id":"a1","state":"blocked"}}]' ;;
  status) echo '"blocked"' ;;
  open) echo '{{"agent":"t-9","window":"w7"}}' ;;
  where) echo '"screen window w7"' ;;
  here) echo null ;;
  focus) echo "no such window" >&2; exit 2 ;;
  *) echo done ;;
esac"#,
            log = log.display()
        );
        script(&drivers, "screen", &body);
        std::fs::write(drivers.join("notes"), "not a program").unwrap();
        script(&drivers, "Bad_Name", "exit 0");

        let registry = Registry::at(Store::at(dir.path())).with_chosen("screen").with_spawning(true);
        assert_eq!(registry.names(), ["builtin", "herdr", "tmux", "orca", "screen"]);
        assert!(registry.available());
        let block = registry
            .open(&OpenRequest { label: "l", cwd: "/w", prompt: Some("p q"), name: "t-9", ..OpenRequest::default() })
            .unwrap();
        assert_eq!(
            [block.driver.as_deref(), block.agent.as_deref(), block.field("window")],
            [Some("screen"), Some("t-9"), Some("w7")]
        );
        let asked: Value =
            serde_json::from_str(logged(&log).iter().find_map(|l| l.strip_prefix("open ")).unwrap()).unwrap();
        assert_eq!(asked["argv"], json!(["claude", "p q"]));
        assert_eq!(asked["agent"], json!({ "name": "claude", "bin": "claude", "takesSettings": true }));
        assert_eq!(
            [&asked["label"], &asked["cwd"], &asked["name"], &asked["resume"]],
            [&json!("l"), &json!("/w"), &json!("t-9"), &Value::Null]
        );

        let live = registry.live();
        assert_eq!(live.rows("screen").len(), 1);
        assert_eq!(registry.status_of(Some(&block), &live).as_deref(), Some("blocked"));
        assert_eq!(registry.where_(&block).unwrap(), "screen window w7");
        registry.send(&block, "more").unwrap();
        assert!(registry.rename(&block, "new").unwrap());
        assert!(registry.close(&block).unwrap());
        assert_eq!(registry.focus(&block).unwrap_err().to_string(), "no such window");
        let here = registry.here(Some("screen")).unwrap();
        assert_eq!((here.driver.as_deref(), here.adopted), (Some("screen"), true));
        let sent: Value =
            serde_json::from_str(logged(&log).iter().find_map(|l| l.strip_prefix("send ")).unwrap()).unwrap();
        assert_eq!((sent["prompt"].as_str(), sent["block"]["window"].as_str()), (Some("more"), Some("w7")));
    }

    #[test]
    fn a_program_that_hangs_is_cut_off() {
        let ran = exec("/bin/sh", &["-c", "exec sleep 30"], None, Duration::from_millis(100));
        assert_eq!((ran.status, ran.code.as_deref(), ran.succeeded()), (None, Some("ETIMEDOUT"), false));
        let missing = exec("/nonexistent/program", &["x"], None, Duration::from_secs(1));
        assert_eq!(missing.code.as_deref(), Some("ENOENT"));
        let fed = exec("/bin/cat", &[] as &[&str], Some("in"), Duration::from_secs(5));
        assert_eq!((fed.stdout.as_str(), fed.succeeded()), ("in", true));
    }
}

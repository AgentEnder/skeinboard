//! `skbd daemon`: the process that hosts the built-in multiplexer's terminals
//! and runs the sweeps.
//!
//! It is small on purpose. A terminal's agent must survive the board closing
//! and the CLI exiting, so the one process that owns the ptys does little that
//! can fail. A sweep runs as a child `skbd scan`, where a bad answer from
//! GitHub can do no harm to the terminals.

pub mod control;
mod sys;
mod term;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::json;
use skbd_config::config;
use skbd_daemon_client::daemon::{
    Event, HANDED_ON, Listener, Reply, Request, Stream, TermInfo, decode, encode, handed_on, listen, skbd_bin,
    socket_path, unlisten,
};
use skbd_store::store::now;

use term::{Carried, Feed, Terminal};

/// How long the daemon stays with no terminal and nobody connected.
const IDLE_EXIT: Duration = Duration::from_secs(600);

/// How long an ended terminal stays listed, so its last output can be read.
const ENDED_KEPT: Duration = Duration::from_secs(600);

/// How long a working agent's terminal may be still before the agent is taken for idle.
const STILL: Duration = Duration::from_secs(300);

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn log(text: &str) {
    eprintln!("{}  {text}", now());
}

/// The shape of what one daemon hands the next. A daemon only hands over to
/// a program that reads this one.
pub const HANDOFF: u32 = 1;

/// The first line of a handoff. What each terminal has shown follows it, in order.
#[derive(serde::Serialize, serde::Deserialize)]
struct Handoff {
    version: u32,
    /// The number the next terminal's id ends with.
    next: u64,
    terms: Vec<Carried>,
}

/// A sweep somebody asked for, and who is waiting to hear how it went.
struct Sweep {
    task: Option<String>,
    done: Option<Sender<Result<String, String>>>,
}

struct Host {
    store: PathBuf,
    started: SystemTime,
    terms: Mutex<BTreeMap<String, Arc<Terminal>>>,
    ended: Mutex<BTreeMap<String, Instant>>,
    /// Each open stream of changes, by the number its connection was given.
    watchers: Mutex<Vec<(u64, Sender<Event>)>>,
    sweeps: Mutex<Sender<Sweep>>,
    /// What commands handed on from their environments. A sweep gets all of
    /// it, and a terminal all but the Linear token.
    env: Mutex<BTreeMap<String, String>>,
    connections: AtomicUsize,
    next: AtomicU64,
    quiet_since: Mutex<Instant>,
    /// The socket, which a successor inherits so that nobody is refused meanwhile.
    listener: Listener,
    /// Held while a sweep runs, so a reload waits for it.
    sweeping: Mutex<()>,
    /// Held to start a connection's thread, and while this process becomes its
    /// successor. Linux refuses it new threads meanwhile.
    serving: Mutex<()>,
    /// The build this daemon is, by when it was written.
    running: Option<SystemTime>,
    /// The build this daemon could not become, so that nothing keeps asking it to.
    refused: Mutex<Option<SystemTime>>,
}

impl Host {
    fn tell(&self, event: Event) {
        lock(&self.watchers).retain(|(_, w)| w.send(event.clone()).is_ok());
    }

    fn list(&self) -> Vec<TermInfo> {
        lock(&self.terms).values().map(|t| t.info()).collect()
    }

    fn tell_terms(&self) {
        self.tell(Event::Terms { terms: self.list() });
    }

    fn term(&self, id: &str) -> Result<Arc<Terminal>> {
        lock(&self.terms).get(id).cloned().ok_or_else(|| anyhow!("no terminal {id}"))
    }

    fn live(&self) -> usize {
        lock(&self.terms).values().filter(|t| t.is_live()).count()
    }

    /// When the program on disk was last written.
    fn built() -> Option<SystemTime> {
        sys::program_on_disk().and_then(std::fs::metadata).and_then(|meta| meta.modified()).ok()
    }

    /// Whether the program on disk is another build than the one running.
    fn stale(&self) -> bool {
        Self::built() != self.running
    }

    /// Whether a reload is worth asking for: the program on disk is newer,
    /// and it is not one this daemon cannot or already failed to become.
    fn reloadable(&self) -> bool {
        sys::RELOADS && self.stale() && *lock(&self.refused) != Self::built()
    }

    /// Keep the named values a command handed on, over the ones held.
    fn hold(&self, vars: impl IntoIterator<Item = (String, String)>) {
        let vars = vars.into_iter().filter(|(key, value)| HANDED_ON.contains(&key.as_str()) && !value.is_empty());
        lock(&self.env).extend(vars);
    }

    /// The names of the values held, never the values.
    fn holds(&self) -> Vec<String> {
        lock(&self.env).keys().cloned().collect()
    }

    fn open(self: &Arc<Self>, open: &skbd_daemon_client::daemon::OpenTerm) -> Result<TermInfo> {
        // What was handed on comes first, so what the terminal was asked to have wins.
        let mut env: Vec<_> = lock(&self.env).clone().into_iter().filter(|(key, _)| key != "LINEAR_TOKEN").collect();
        env.extend(open.env.iter().cloned());
        let open = &skbd_daemon_client::daemon::OpenTerm { env, ..open.clone() };
        // A terminal opened while the others are handed over would be left behind.
        let _steady = term::steady();
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let id = format!("term-{stamp:x}-{}", self.next.fetch_add(1, Ordering::Relaxed));
        let terminal = Terminal::open(&id, open, self.gone(&id))?;
        let info = terminal.info();
        lock(&self.terms).insert(id.clone(), terminal);
        log(&format!("{id} opened for {}: {}", info.name, info.command));
        self.tell_terms();
        Ok(info)
    }

    /// What to do once a terminal's process has ended.
    fn gone(self: &Arc<Self>, id: &str) -> impl FnOnce() + Send + 'static {
        let (host, id) = (Arc::clone(self), id.to_string());
        move || {
            lock(&host.ended).insert(id.clone(), Instant::now());
            log(&format!("{id} ended"));
            host.tell_terms();
        }
    }

    /// Take over the terminals of the daemon this one replaced.
    fn take_over(self: &Arc<Self>, mut from: File) -> Result<usize> {
        let mut all = Vec::new();
        from.read_to_end(&mut all)?;
        let split = all.iter().position(|b| *b == b'\n').context("the handoff has no first line")?;
        let handoff: Handoff = serde_json::from_slice(&all[..split]).context("the handoff does not read")?;
        if handoff.version != HANDOFF {
            bail!("the handoff is version {}, and this daemon reads {HANDOFF}", handoff.version);
        }
        self.next.store(handoff.next, Ordering::Relaxed);
        let mut rest = &all[split + 1..];
        let mut live = 0;
        for carried in handoff.terms {
            let (kept, after) = rest.split_at(carried.kept.min(rest.len()));
            rest = after;
            let id = carried.info.term.clone();
            let ended = carried.info.exited.is_some();
            match Terminal::take_over(carried, kept.to_vec(), self.gone(&id)) {
                Ok(terminal) => {
                    if ended {
                        lock(&self.ended).insert(id.clone(), Instant::now());
                    } else {
                        live += 1;
                    }
                    lock(&self.terms).insert(id, terminal);
                }
                Err(err) => log(&format!("{id} was lost in the handoff: {err:#}")),
            }
        }
        Ok(live)
    }

    /// Become `bin`, which takes over the socket and every terminal. This
    /// only returns when that could not be done, and then nothing has changed.
    fn hand_over(&self, bin: &Path) -> anyhow::Error {
        // A sweep is a child whose answer only this process can collect.
        let _sweeping = lock(&self.sweeping);
        let paused = term::pause();
        let written = (|| -> Result<(File, Vec<sys::Carry>, usize)> {
            let terms = lock(&self.terms);
            let (carried, kept): (Vec<Carried>, Vec<Vec<u8>>) = terms.values().map(|t| t.hand_over()).unzip();
            let passed: Vec<sys::Carry> = carried.iter().map(|c| c.pty.clone()).collect();
            let live = carried.iter().filter(|c| c.info.exited.is_none()).count();
            let first = Handoff { version: HANDOFF, next: self.next.load(Ordering::Relaxed), terms: carried };
            let mut file = sys::handoff_file(&self.store)?;
            serde_json::to_writer(&mut file, &first)?;
            file.write_all(b"\n")?;
            for shown in &kept {
                file.write_all(shown)?;
            }
            file.rewind()?;
            Ok((file, passed, live))
        })();
        let (file, passed, live) = match written {
            Ok(written) => written,
            Err(err) => return err.context("could not write the handoff"),
        };
        log(&format!("handing {live} terminal(s) to {}", bin.display()));
        let _serving = sys::IN_PLACE.then(|| lock(&self.serving));
        let failed = sys::replace(&self.store, bin, &file, &self.listener, &passed, &lock(&self.env));
        drop(paused);
        failed.context(format!("could not run {}", bin.display()))
    }

    fn close(&self, id: &str) -> Result<()> {
        let terminal = lock(&self.terms).remove(id).ok_or_else(|| anyhow!("no terminal {id}"))?;
        lock(&self.ended).remove(id);
        terminal.kill();
        log(&format!("{id} closed"));
        self.tell_terms();
        Ok(())
    }

    /// Forget terminals that ended a while ago.
    fn reap(&self) {
        let old: Vec<String> =
            lock(&self.ended).iter().filter(|(_, at)| at.elapsed() > ENDED_KEPT).map(|(id, _)| id.clone()).collect();
        if old.is_empty() {
            return;
        }
        for id in &old {
            lock(&self.terms).remove(id);
            lock(&self.ended).remove(id);
        }
        self.tell_terms();
    }

    /// Mark idle each agent that says it is working in a terminal that has gone still.
    fn settle(&self) {
        let terms: Vec<Arc<Terminal>> = lock(&self.terms).values().cloned().collect();
        let mut settled = false;
        for terminal in terms.iter().filter(|terminal| terminal.settle(STILL)) {
            let info = terminal.info();
            log(&format!("{} {}: working -> idle, its terminal still for {}s", info.term, info.name, STILL.as_secs()));
            settled = true;
        }
        if settled {
            self.tell_terms();
        }
    }

    fn queue_sweep(&self, task: Option<String>, done: Option<Sender<Result<String, String>>>) {
        let _ = lock(&self.sweeps).send(Sweep { task, done });
    }
}

/// Run sweeps one at a time, in the order they were asked for.
fn sweep_loop(host: Arc<Host>, asked: Receiver<Sweep>) {
    for sweep in asked {
        let _sweeping = lock(&host.sweeping);
        host.tell(Event::Scan { state: "started".into(), task: sweep.task.clone(), detail: None });
        let mut command = Command::new(skbd_bin());
        command.arg("scan").stdin(Stdio::null());
        if let Some(task) = &sweep.task {
            command.args(["--task", task]);
        }
        command.envs(lock(&host.env).iter());
        let outcome = match command.output() {
            Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
            Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
            Err(err) => Err(format!("could not run {} scan: {err}", skbd_bin().display())),
        };
        let (state, detail) = match &outcome {
            Ok(text) => ("finished", text.clone()),
            Err(text) => ("failed", text.clone()),
        };
        if let Err(text) = &outcome {
            log(&format!("sweep failed: {}", text.lines().next().unwrap_or_default()));
        }
        host.tell(Event::Scan { state: state.into(), task: sweep.task.clone(), detail: Some(detail) });
        if let Some(done) = sweep.done {
            let _ = done.send(outcome);
        }
    }
}

/// Once a second: forget old terminals, and leave when nothing has needed
/// the daemon for a while. A board says when a sweep is due.
fn clock(host: Arc<Host>) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        host.reap();
        host.settle();

        let busy = host.live() > 0 || host.connections.load(Ordering::Relaxed) > 0;
        let mut quiet = lock(&host.quiet_since);
        if busy {
            *quiet = Instant::now();
        } else if quiet.elapsed() > IDLE_EXIT {
            log("nothing to host and nobody connected: leaving");
            unlisten(&host.store);
            std::process::exit(0);
        }
    }
}

/// The log line for a terminal's agent changing state. A state repeated says nothing.
fn state_change(term: &str, name: &str, was: Option<&str>, now: &str) -> Option<String> {
    (was != Some(now)).then(|| format!("{term} {name}: {} -> {now}", was.unwrap_or("no state")))
}

type Shared = Arc<Mutex<Stream>>;

fn say(out: &Shared, line: &impl serde::Serialize) -> bool {
    let Ok(mut text) = serde_json::to_string(line) else { return false };
    text.push('\n');
    lock(out).write_all(text.as_bytes()).is_ok()
}

/// What one connection has turned into.
#[derive(Default)]
struct Conn {
    /// Events are being written to it, so nothing it sends is answered.
    streaming: bool,
    /// Its place among the watchers, when it asked to watch.
    watching: Option<u64>,
}

fn handle(host: &Arc<Host>, request: Request, out: &Shared, conn: &mut Conn) -> Result<Option<Reply>> {
    let reply = match request {
        Request::Ping => Reply::ok(json!({
            "pid": std::process::id(),
            "terms": host.live(),
            "stale": host.stale(),
            "reloadable": host.reloadable(),
            "upSecs": host.started.elapsed().map_or(0, |up| up.as_secs()),
            "since": host.started.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |at| at.as_millis() as u64),
            "holds": host.holds(),
            "store": host.store,
        })),
        Request::Open(open) => Reply::ok(json!({ "term": host.open(&open)? })),
        Request::List => Reply::ok(json!({ "terms": host.list() })),
        Request::Write { term, data } => {
            host.term(&term)?.write(&decode(&data))?;
            Reply::ok(json!({}))
        }
        Request::Resize { term, cols, rows } => {
            host.term(&term)?.resize(cols, rows)?;
            Reply::ok(json!({}))
        }
        Request::Rename { term, name } => {
            host.term(&term)?.rename(&name);
            host.tell_terms();
            Reply::ok(json!({}))
        }
        Request::State { term, state } => {
            if !["working", "blocked", "idle"].contains(&state.as_str()) {
                bail!("a terminal's agent is working, blocked or idle, not {state}");
            }
            let terminal = host.term(&term)?;
            let was = terminal.set_state(&state);
            if let Some(line) = state_change(&term, &terminal.info().name, was.as_deref(), &state) {
                log(&line);
            }
            host.tell_terms();
            Reply::ok(json!({}))
        }
        Request::Close { term } => {
            host.close(&term)?;
            Reply::ok(json!({}))
        }
        Request::Focus { term } => {
            host.term(&term)?;
            let shown = lock(&host.watchers).len();
            host.tell(Event::Focus { term });
            Reply::ok(json!({ "boards": shown }))
        }
        Request::Attach { term } => {
            let terminal = host.term(&term)?;
            let (replay, feed) = terminal.attach();
            let info = terminal.info();
            // The answer goes first, so the stream begins after it.
            say(out, &Reply::ok(json!({ "term": info, "replay": encode(&replay) })));
            conn.streaming = true;
            let out = Arc::clone(out);
            std::thread::spawn(move || {
                for item in feed {
                    let event = match item {
                        Feed::Output(chunk) => Event::Output { term: term.clone(), data: encode(&chunk) },
                        Feed::Exit(code) => Event::Exit { term: term.clone(), code },
                    };
                    if !say(&out, &event) {
                        break;
                    }
                }
            });
            return Ok(None);
        }
        Request::Watch => {
            let (tx, rx) = channel();
            let id = host.next.fetch_add(1, Ordering::Relaxed);
            lock(&host.watchers).push((id, tx));
            say(out, &Reply::ok(json!({ "terms": host.list() })));
            conn.streaming = true;
            conn.watching = Some(id);
            let out = Arc::clone(out);
            std::thread::spawn(move || {
                for event in rx {
                    if !say(&out, &event) {
                        break;
                    }
                }
            });
            return Ok(None);
        }
        Request::Scan { task, linear_token, wait } => {
            host.hold(linear_token.map(|token| ("LINEAR_TOKEN".to_string(), token)));
            if !wait {
                host.queue_sweep(task, None);
                return Ok(Some(Reply::ok(json!({ "queued": true }))));
            }
            let (tx, rx) = channel();
            host.queue_sweep(task, Some(tx));
            match rx.recv() {
                Ok(Ok(text)) => Reply::ok(json!({ "output": text })),
                Ok(Err(text)) => Reply::fail(text),
                Err(_) => Reply::fail("the sweep was dropped"),
            }
        }
        Request::Env { vars } => {
            host.hold(vars);
            Reply::ok(json!({ "holds": host.holds() }))
        }
        Request::Reload { idle } => {
            if !sys::RELOADS {
                bail!("this daemon cannot reload; `skbd daemon restart` replaces it and ends its terminals");
            }
            if idle && host.sweeping.try_lock().is_err() {
                log("asked to reload, and waiting for a sweep to finish first");
                bail!("a sweep is running");
            }
            let bin = skbd_bin();
            let built = Host::built();
            if let Err(refusal) = accepts(&bin) {
                log(&format!("asked to reload, and refused: {refusal:#}"));
                *lock(&host.refused) = built;
                return Err(refusal);
            }
            say(out, &Reply::ok(json!({ "terms": host.live() })));
            let failed = host.hand_over(&bin);
            *lock(&host.refused) = built;
            log(&format!("the reload failed, and this daemon carries on: {failed:#}"));
            return Ok(None);
        }
        Request::Shutdown => {
            say(out, &Reply::ok(json!({})));
            log("asked to shut down");
            // Each terminal's processes are ended, where exiting would only hang up on the ones in front.
            let terms: Vec<Arc<Terminal>> = lock(&host.terms).values().cloned().collect();
            let ending: Vec<_> = terms.into_iter().map(|t| std::thread::spawn(move || t.kill_and_wait())).collect();
            ending.into_iter().for_each(|thread| drop(thread.join()));
            term::settle();
            unlisten(&host.store);
            std::process::exit(0);
        }
    };
    Ok(Some(reply))
}

fn serve(host: Arc<Host>, stream: Stream) {
    let Ok(read_half) = stream.try_clone() else { return };
    let out: Shared = Arc::new(Mutex::new(stream));
    let mut conn = Conn::default();
    for line in BufReader::new(read_half).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Request>(&line) {
            Ok(request) => {
                let was_streaming = conn.streaming;
                match handle(&host, request, &out, &mut conn) {
                    // On a stream nothing is waiting for an answer.
                    Ok(_) if was_streaming => None,
                    Ok(reply) => reply,
                    Err(_) if was_streaming => None,
                    Err(err) => Some(Reply::fail(format!("{err:#}"))),
                }
            }
            Err(err) if !conn.streaming => Some(Reply::fail(format!("not a request: {err}"))),
            Err(_) => None,
        };
        if let Some(reply) = reply
            && !say(&out, &reply)
        {
            break;
        }
    }
    if let Some(id) = conn.watching {
        lock(&host.watchers).retain(|(w, _)| *w != id);
    }
}

/// What a program must read to take over from this daemon: its handoff, and
/// whatever its terminals are reached through.
pub fn reads() -> String {
    sys::reads(HANDOFF)
}

/// Whether `bin` is a program that reads what this daemon hands over.
/// Becoming one that does not would end every terminal.
fn accepts(bin: &Path) -> Result<()> {
    let asked = Command::new(bin).args(["daemon", "accepts"]).stdin(Stdio::null()).output();
    let theirs = match &asked {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Ok(out) => bail!(
            "{} cannot take over a running daemon: {}",
            bin.display(),
            String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("it said nothing")
        ),
        Err(err) => bail!("could not run {}: {err}", bin.display()),
    };
    let ours = reads();
    if theirs != ours {
        bail!(
            "{} reads handoff {theirs} and this daemon writes {ours}; `skbd daemon restart` replaces it and ends its terminals",
            bin.display()
        );
    }
    Ok(())
}

/// Run the daemon until it is told to stop or has nothing left to host.
pub fn run() -> Result<()> {
    let store = config::store_dir();
    std::fs::create_dir_all(&store)?;
    let (handoff, listener) = match sys::handed() {
        Some((handoff, listener)) => (Some(handoff), listener),
        None => {
            let listener = listen(&store)?;
            sys::detach();
            (None, listener)
        }
    };

    let (sweeps, asked) = channel();
    let host = Arc::new(Host {
        store: store.clone(),
        started: SystemTime::now(),
        terms: Mutex::new(BTreeMap::new()),
        ended: Mutex::new(BTreeMap::new()),
        watchers: Mutex::new(Vec::new()),
        sweeps: Mutex::new(sweeps),
        env: Mutex::new(handed_on(|key| std::env::var(key).ok())),
        connections: AtomicUsize::new(0),
        next: AtomicU64::new(1),
        quiet_since: Mutex::new(Instant::now()),
        listener,
        sweeping: Mutex::new(()),
        serving: Mutex::new(()),
        running: Host::built(),
        refused: Mutex::new(None),
    });
    match handoff.map(|handoff| host.take_over(handoff)) {
        None => log(&format!("listening on {} as pid {}", socket_path(&store).display(), std::process::id())),
        Some(Ok(live)) => log(&format!("reloaded as pid {}, with {live} terminal(s) kept", std::process::id())),
        Some(Err(err)) => log(&format!("reloaded as pid {}, and lost the terminals: {err:#}", std::process::id())),
    }
    sys::arrived();

    {
        let host = Arc::clone(&host);
        std::thread::spawn(move || sweep_loop(host, asked));
    }
    {
        let host = Arc::clone(&host);
        std::thread::spawn(move || clock(host));
    }

    for stream in host.listener.incoming() {
        let Ok(stream) = stream else { continue };
        let _serving = lock(&host.serving);
        let host = Arc::clone(&host);
        std::thread::spawn(move || {
            host.connections.fetch_add(1, Ordering::Relaxed);
            serve(Arc::clone(&host), stream);
            host.connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_is_logged_when_it_changes_and_not_when_it_repeats() {
        let line = |was, now| state_change("term-1a-2", "t-o-r-1", was, now);
        assert_eq!(line(Some("working"), "blocked").as_deref(), Some("term-1a-2 t-o-r-1: working -> blocked"));
        assert_eq!(line(None, "working").as_deref(), Some("term-1a-2 t-o-r-1: no state -> working"));
        assert_eq!(line(Some("blocked"), "blocked"), None);
    }
}

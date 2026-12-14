//! One hosted terminal: a process on a pty, what it has written, and whoever
//! is watching it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use skbd_daemon_client::daemon::{OpenTerm, TermInfo};
use skbd_store::store::now;

use crate::sys::{Carry, Pty, Ready, Taken, Tree};

/// How much of a terminal's output is kept for whoever attaches later.
const KEPT: usize = 4 * 1024 * 1024;

/// A chunk of output, shared by everyone it is sent to.
pub type Chunk = Arc<[u8]>;

/// What a terminal sends to whoever is attached.
pub enum Feed {
    Output(Chunk),
    Exit(i32),
}

struct Shown {
    kept: VecDeque<u8>,
    /// Whether the start of `kept` was cut, so a replay begins mid-stream.
    cut: bool,
    watchers: Vec<Sender<Feed>>,
}

pub struct Terminal {
    info: Mutex<TermInfo>,
    shown: Mutex<Shown>,
    pty: Pty,
    writing: Mutex<()>,
    /// When the terminal last wrote, or its agent last said what it is doing.
    stirred: Mutex<Instant>,
}

/// How long a closed terminal's processes have to leave after being hung up on.
const GRACE: Duration = Duration::from_millis(1500);

/// Held for reading while bytes are taken off a pty, and for writing by a
/// daemon about to hand its terminals to its successor. From then on nothing
/// more is taken, and what a process writes waits in the pty for the successor.
static HANDOFF: RwLock<()> = RwLock::new(());

/// How many closed terminals are still being ended by `Terminal::kill`.
static ENDING: AtomicUsize = AtomicUsize::new(0);

/// How long a daemon that is leaving waits for those.
const ENDED_WITHIN: Duration = Duration::from_secs(10);

/// Wait until every terminal that was closed has been ended. A daemon that
/// left sooner would leave their processes to nobody.
pub fn settle() {
    let begun = Instant::now();
    while ENDING.load(Ordering::Relaxed) > 0 && begun.elapsed() < ENDED_WITHIN {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Stop every terminal reading, until the guard is dropped.
pub fn pause() -> RwLockWriteGuard<'static, ()> {
    settle();
    HANDOFF.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Hold off a handoff, until the guard is dropped.
pub fn steady() -> RwLockReadGuard<'static, ()> {
    HANDOFF.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A terminal as one daemon hands it to the next.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Carried {
    pub info: TermInfo,
    #[serde(flatten)]
    pub pty: Carry,
    pub cut: bool,
    /// How many bytes of what it has shown follow in the handoff.
    pub kept: usize,
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A thread that panicked while holding a lock left data that is still
    // usable: every value here is updated in one step.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Terminal {
    /// Start a process on a new pty. `gone` runs once, after the process has
    /// ended and everything it wrote has been read.
    pub fn open(term: &str, open: &OpenTerm, gone: impl FnOnce() + Send + 'static) -> Result<Arc<Self>> {
        let (cols, rows) = (open.cols.unwrap_or(120), open.rows.unwrap_or(40));
        let command = if open.argv.is_empty() { "shell".to_string() } else { open.argv.join(" ") };
        let pty = Pty::open(term, open, &command, cols, rows)?;
        let info = TermInfo {
            term: term.to_string(),
            name: open.name.clone(),
            cwd: open.cwd.clone(),
            command,
            pid: pty.pid(),
            cols,
            rows,
            started_at: now(),
            ..TermInfo::default()
        };
        let shown = Shown { kept: VecDeque::new(), cut: false, watchers: Vec::new() };
        Self::follow(info, shown, pty, gone)
    }

    /// Take a terminal over from the daemon this one replaced.
    pub fn take_over(carried: Carried, kept: Vec<u8>, gone: impl FnOnce() + Send + 'static) -> Result<Arc<Self>> {
        let info = carried.info;
        let pty = Pty::adopt(carried.pty, info.pid, info.exited.is_none())
            .with_context(|| format!("{} did not arrive", info.term))?;
        let shown = Shown { kept: kept.into(), cut: carried.cut, watchers: Vec::new() };
        Self::follow(info, shown, pty, gone)
    }

    /// What a successor needs to take this terminal over, and what it has shown.
    pub fn hand_over(&self) -> (Carried, Vec<u8>) {
        let shown = lock(&self.shown);
        let kept: Vec<u8> = shown.kept.iter().copied().collect();
        let info = lock(&self.info).clone();
        let pty = self.pty.carry(info.exited.is_none());
        (Carried { info, pty, cut: shown.cut, kept: kept.len() }, kept)
    }

    fn follow(info: TermInfo, shown: Shown, pty: Pty, gone: impl FnOnce() + Send + 'static) -> Result<Arc<Self>> {
        let name = format!("pty {}", info.term);
        let terminal = Arc::new(Terminal {
            info: Mutex::new(info),
            shown: Mutex::new(shown),
            pty,
            writing: Mutex::new(()),
            stirred: Mutex::new(Instant::now()),
        });
        if !terminal.pty.is_open() {
            return Ok(terminal);
        }
        let reading = Arc::clone(&terminal);
        std::thread::Builder::new().name(name).spawn(move || {
            let code = reading.read_all();
            reading.pty.note_left();
            reading.ended(code);
            gone();
        })?;
        Ok(terminal)
    }

    /// Read the pty until its process has ended, and say how it ended.
    ///
    /// The other end closing is not waited for. On Linux it stays open for as
    /// long as anything the process started still holds it, which can be forever.
    fn read_all(&self) -> i32 {
        let mut buffer = [0u8; 16 * 1024];
        let mut ended = None;
        loop {
            // Waiting takes nothing off the pty, so a handoff can begin while this waits.
            // Once the process has ended, only what it already wrote is left to take.
            let patience = Duration::from_millis(if ended.is_some() { 0 } else { 200 });
            let ready = self.pty.ready(patience);
            if ready == Ready::Quiet {
                match ended.or_else(|| self.pty.wait(false)) {
                    Some(code) if ended.is_some() => return code,
                    found => ended = found,
                }
                continue;
            }
            let _reading = steady();
            let taken = if ready == Ready::Failed { Taken::Closed } else { self.pty.read(&mut buffer) };
            match taken {
                Taken::Bytes(n) => self.wrote(&buffer[..n]),
                Taken::Nothing => continue,
                Taken::Closed => return ended.or_else(|| self.pty.wait(true)).unwrap_or(-1),
            }
        }
    }

    fn wrote(&self, bytes: &[u8]) {
        *lock(&self.stirred) = Instant::now();
        lock(&self.info).output_at = Some(now());
        let chunk: Chunk = Arc::from(bytes);
        let mut shown = lock(&self.shown);
        shown.kept.extend(bytes);
        if shown.kept.len() > KEPT {
            let over = shown.kept.len() - KEPT;
            shown.kept.drain(..over);
            shown.cut = true;
        }
        shown.watchers.retain(|w| w.send(Feed::Output(Arc::clone(&chunk))).is_ok());
    }

    fn ended(&self, code: i32) {
        lock(&self.info).exited = Some(code);
        let mut shown = lock(&self.shown);
        for watcher in shown.watchers.drain(..) {
            let _ = watcher.send(Feed::Exit(code));
        }
    }

    pub fn info(&self) -> TermInfo {
        lock(&self.info).clone()
    }

    pub fn is_live(&self) -> bool {
        lock(&self.info).exited.is_none()
    }

    /// Everything shown so far, and a feed of what follows. Taken under one
    /// lock, so no byte is missed or sent twice.
    pub fn attach(&self) -> (Vec<u8>, std::sync::mpsc::Receiver<Feed>) {
        let (tx, rx) = channel();
        let mut shown = lock(&self.shown);
        let mut replay: Vec<u8> = shown.kept.iter().copied().collect();
        if shown.cut {
            // The cut landed anywhere, perhaps inside an escape sequence. The
            // next line break is the first place that is surely between them.
            if let Some(at) = replay.iter().position(|b| *b == b'\n') {
                replay.drain(..=at);
            }
        }
        match lock(&self.info).exited {
            Some(code) => {
                let _ = tx.send(Feed::Exit(code));
            }
            None => shown.watchers.push(tx),
        }
        (replay, rx)
    }

    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let _writing = lock(&self.writing);
        self.pty.write(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let (cols, rows) = (cols.max(2), rows.max(2));
        self.pty.resize(cols, rows)?;
        let mut info = lock(&self.info);
        info.cols = cols;
        info.rows = rows;
        Ok(())
    }

    pub fn rename(&self, name: &str) {
        lock(&self.info).name = name.to_string();
    }

    /// Record what the agent says it is doing. Returns what it said before.
    pub fn set_state(&self, state: &str) -> Option<String> {
        *lock(&self.stirred) = Instant::now();
        let mut info = lock(&self.info);
        info.state_at = Some(now());
        info.state.replace(state.to_string())
    }

    /// Take an agent that says it is working for idle once its terminal has
    /// been still for `after`. An agent at work redraws its terminal every
    /// second, so a still one has stopped and its last word never arrived.
    /// A blocked agent is waiting on a person and stays blocked.
    pub fn settle(&self, after: Duration) -> bool {
        if lock(&self.stirred).elapsed() < after {
            return false;
        }
        let mut info = lock(&self.info);
        let stalled = info.exited.is_none() && info.state.as_deref() == Some("working");
        if stalled {
            info.state = Some("idle".to_string());
            info.state_at = Some(now());
        }
        stalled
    }

    /// The processes to end when this terminal is closed: its own and
    /// everything that one started, or what was left of them once it ended.
    fn tree(&self) -> Tree {
        // The pid is ours until its exit has been collected, which is when `exited` is set.
        let info = lock(&self.info);
        self.pty.tree(info.exited.is_none())
    }

    /// End the terminal's process and everything it started, without waiting for them to go.
    pub fn kill(&self) {
        let tree = self.tree();
        ENDING.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            tree.end(GRACE);
            ENDING.fetch_sub(1, Ordering::Relaxed);
        });
    }

    /// End the terminal's process and everything it started, and wait until they have gone.
    pub fn kill_and_wait(&self) {
        self.tree().end(GRACE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::testing;

    fn open(argv: &[&str]) -> OpenTerm {
        testing::host();
        OpenTerm { name: "t".into(), argv: argv.iter().map(|a| a.to_string()).collect(), ..OpenTerm::default() }
    }

    /// What a terminal shows once the sequences that place and colour it are taken out.
    fn plain(shown: &[u8]) -> String {
        let text = String::from_utf8_lossy(shown);
        let mut out = String::new();
        let mut rest = text.chars().peekable();
        while let Some(c) = rest.next() {
            if c != '\x1b' {
                out.push(c);
                continue;
            }
            match rest.next() {
                Some('[') => {
                    let mut sequence = String::new();
                    let ends = rest.by_ref().find(|c| {
                        sequence.push(*c);
                        ('@'..='~').contains(c)
                    });
                    // A console steps over a blank cell where a program wrote a space.
                    if ends == Some('C') {
                        let cells = sequence.trim_end_matches('C').parse().unwrap_or(1);
                        out.push_str(&" ".repeat(cells));
                    }
                }
                Some(']') => {
                    while let Some(c) = rest.next() {
                        if c == '\x07' || (c == '\x1b' && rest.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Read until `want` has been shown, or until the process ends when there is none.
    fn read_until(
        rx: &std::sync::mpsc::Receiver<Feed>,
        mut seen: Vec<u8>,
        want: Option<&str>,
    ) -> (String, Option<i32>) {
        let mut code = None;
        while let Ok(feed) = rx.recv_timeout(Duration::from_secs(10)) {
            match feed {
                Feed::Output(chunk) => seen.extend_from_slice(&chunk),
                Feed::Exit(c) => {
                    code = Some(c);
                    break;
                }
            }
            if want.is_some_and(|w| plain(&seen).contains(w)) {
                break;
            }
        }
        (plain(&seen), code)
    }

    #[test]
    fn a_terminal_shows_what_its_process_writes_and_how_it_ended() {
        let term = Terminal::open("a", &open(testing::SAYS_HELLO_AND_EXITS_3), || {}).unwrap();
        let (replay, rx) = term.attach();
        let (text, code) = read_until(&rx, replay, None);
        assert!(text.contains("hello"), "{text:?}");
        assert_eq!(code, Some(3));
        assert!(!term.is_live());
    }

    #[test]
    fn what_is_typed_reaches_the_process() {
        let term = Terminal::open("b", &open(testing::ECHOES), || {}).unwrap();
        let (replay, rx) = term.attach();
        let (typed, echoed) = testing::TYPED;
        term.write(typed.as_bytes()).unwrap();
        let (text, _) = read_until(&rx, replay, Some(echoed));
        assert!(text.contains(echoed), "{text:?}");
        term.kill();
    }

    #[test]
    fn a_working_agent_in_a_still_terminal_is_taken_for_idle() {
        let term = Terminal::open("s", &open(testing::ECHOES), || {}).unwrap();
        let long = Duration::from_secs(3600);
        term.set_state("working");
        assert!(!term.settle(long), "it stirred a moment ago");
        assert!(term.settle(Duration::ZERO));
        assert_eq!(term.info().state.as_deref(), Some("idle"));

        // An agent waiting on a person is left waiting, and an idle one has nothing to settle.
        term.set_state("blocked");
        assert!(!term.settle(Duration::ZERO));
        assert_eq!(term.info().state.as_deref(), Some("blocked"));
        term.set_state("idle");
        assert!(!term.settle(Duration::ZERO));
        term.kill_and_wait();
    }

    #[test]
    fn a_late_watcher_sees_what_came_before() {
        let term = Terminal::open("c", &open(testing::SAYS_EARLY_AND_STAYS), || {}).unwrap();
        let begun = std::time::Instant::now();
        loop {
            let (replay, _rx) = term.attach();
            if plain(&replay).contains("early") {
                break;
            }
            assert!(begun.elapsed() < Duration::from_secs(10), "nothing was kept");
            std::thread::sleep(Duration::from_millis(20));
        }
        term.kill();
    }

    #[test]
    fn setting_a_state_says_what_it_was_before() {
        let term = Terminal::open("d", &open(testing::SAYS_EARLY_AND_STAYS), || {}).unwrap();
        assert_eq!(term.set_state("working"), None);
        assert_eq!(term.set_state("blocked").as_deref(), Some("working"));
        assert_eq!(term.info().state.as_deref(), Some("blocked"));
        term.kill();
    }

    #[test]
    fn a_terminal_knows_its_own_id_and_no_other_multiplexer() {
        let mut spec = open(testing::SAYS_ITS_ENV);
        spec.env.push(("EXTRA".into(), "x y".into()));
        let term = Terminal::open("term-9", &spec, || {}).unwrap();
        let (replay, rx) = term.attach();
        let (text, _) = read_until(&rx, replay, None);
        assert!(text.contains("[term-9][xterm-256color][x y]"), "{text:?}");
    }

    #[test]
    fn the_sequences_that_place_and_colour_are_not_text() {
        let shown =
            b"\x1b[?25l\x1b[2J\x1b[m\x1b[Hhel\x1b[1;4Hlo\x1b[1Cyou\x1b[2C\r\n\x1b]0;a title\x07!\x1b]0;b\x1b\\?";
        assert_eq!(plain(shown), "hello you  \r\n!?");
    }
}

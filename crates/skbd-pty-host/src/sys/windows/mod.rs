//! The host as a server on a pipe of the store's, and the client the daemon
//! reaches it with.

mod console;

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use skbd_daemon_client::sys::{Stream, connect_to, listen_on, pipe_for};

use crate::protocol::{Event, Hosted, Lines, Reply, Request, VERSION, decode, encode, line};
use console::Terminal;
pub use console::hear_ctrl_c;

/// How long terminals outlive the last connection. A daemon that crashed
/// takes its terminals with it, and one that is being replaced is back sooner.
const ORPHANED: Duration = Duration::from_secs(30);

/// How long a host waits for the name of one that is leaving.
const NAME_FREE_WITHIN: Duration = Duration::from_secs(2);

/// How long the host has to answer `hello`.
const HELLO_WITHIN: Duration = Duration::from_secs(3);

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where a store's host listens.
pub fn pipe(store: &Path) -> PathBuf {
    pipe_for(store, "skbd-host-")
}

struct Host {
    terms: Mutex<BTreeMap<String, Arc<Terminal>>>,
    connections: AtomicUsize,
}

impl Host {
    fn term(&self, id: &str) -> Result<Arc<Terminal>, String> {
        lock(&self.terms).get(id).cloned().ok_or_else(|| format!("no terminal {id}"))
    }

    fn answer(&self, request: Request) -> Result<Reply, String> {
        let said = |err: io::Error| err.to_string();
        match request {
            Request::Hello => {
                let terms = lock(&self.terms);
                let hosted = terms.iter().map(|(id, t)| Hosted { id: id.clone(), pid: t.pid, exited: t.exited() });
                Ok(Reply {
                    version: Some(VERSION),
                    pid: Some(std::process::id()),
                    terms: Some(hosted.collect()),
                    ..Reply::ok()
                })
            }
            Request::Open(open) => {
                let mut terms = lock(&self.terms);
                if terms.contains_key(&open.id) {
                    return Err(format!("there is already a terminal {}", open.id));
                }
                let terminal = Terminal::start(&open).map_err(said)?;
                let pid = terminal.pid;
                terms.insert(open.id, terminal);
                Ok(Reply { pid: Some(pid), ..Reply::ok() })
            }
            Request::Write { id, data } => self.term(&id)?.write(&decode(&data)).map(|()| Reply::ok()).map_err(said),
            Request::Resize { id, cols, rows } => {
                self.term(&id)?.resize(cols, rows).map(|()| Reply::ok()).map_err(said)
            }
            Request::Close { id, grace } => {
                let terminal = lock(&self.terms).remove(&id).ok_or_else(|| format!("no terminal {id}"))?;
                terminal.end(Duration::from_millis(grace));
                Ok(Reply::ok())
            }
            Request::Attach { .. } | Request::Shutdown => Err("not asked this way".to_string()),
        }
    }

    /// End every terminal outright.
    fn end_all(&self) {
        let terms = std::mem::take(&mut *lock(&self.terms));
        let ending: Vec<_> = terms.into_values().map(|t| std::thread::spawn(move || t.end(Duration::ZERO))).collect();
        ending.into_iter().for_each(|thread| drop(thread.join()));
    }
}

fn say(out: &mut Stream, message: &impl serde::Serialize) -> bool {
    line(message).and_then(|line| out.write_all(&line)).is_ok()
}

/// Turn a connection into a terminal's stream.
fn stream_to(host: &Host, id: &str, from: u64, out: &mut Stream) {
    let terminal = match host.term(id) {
        Ok(terminal) => terminal,
        Err(err) => {
            say(out, &Reply::fail(err));
            return;
        }
    };
    let (stream, at) = terminal.attach(from);
    if !say(out, &Reply { from: Some(at), ..Reply::ok() }) {
        return;
    }
    let Ok(reader) = out.try_clone() else { return };
    let ended =
        terminal.stream(stream, at, |chunk| say(out, &Event::Out { data: encode(chunk) }), || reader.is_connected());
    if let Some(code) = ended {
        say(out, &Event::Exit { code });
    }
}

fn serve(host: &Host, stream: Stream, leave: &(impl Fn() + ?Sized)) {
    let Ok(mut out) = stream.try_clone() else { return };
    let mut lines = Lines::new(stream);
    while let Ok(Some(text)) = lines.next_line() {
        let reply = match serde_json::from_slice::<Request>(&text) {
            Ok(Request::Attach { id, from }) => return stream_to(host, &id, from, &mut out),
            Ok(Request::Shutdown) => {
                host.end_all();
                say(&mut out, &Reply::ok());
                return leave();
            }
            Ok(request) => host.answer(request).unwrap_or_else(Reply::fail),
            Err(err) => Reply::fail(format!("not a request: {err}")),
        };
        if !say(&mut out, &reply) {
            break;
        }
    }
}

/// End the terminals and leave when nobody has been connected for a while.
fn clock(host: &Host, leave: &(impl Fn() + ?Sized)) {
    let mut quiet = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if host.connections.load(Ordering::Relaxed) > 0 {
            quiet = Instant::now();
        } else if quiet.elapsed() >= ORPHANED {
            host.end_all();
            return leave();
        }
    }
}

/// Host a store's terminals. `leave` is called when the host has nothing
/// left to do, and a host that is a process of its own exits there: when
/// the last connection closes on a host with no terminal, and when nobody
/// has come back for the terminals of a host that has some.
pub fn run(store: &Path, leave: impl Fn() + Send + Sync + 'static) -> io::Result<()> {
    let pipe = pipe(store);
    let begun = Instant::now();
    let listener = loop {
        match listen_on(&pipe, true) {
            Ok(listener) => break listener,
            // A host that is leaving still holds the name for a moment. One that stays is the store's host.
            Err(_) if begun.elapsed() < NAME_FREE_WITHIN => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => return Err(err),
        }
    };
    let host = Arc::new(Host { terms: Mutex::new(BTreeMap::new()), connections: AtomicUsize::new(0) });
    let leave: Arc<dyn Fn() + Send + Sync> = Arc::new(leave);
    {
        let (host, leave) = (Arc::clone(&host), Arc::clone(&leave));
        std::thread::spawn(move || clock(&host, &*leave));
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        host.connections.fetch_add(1, Ordering::Relaxed);
        let (host, leave) = (Arc::clone(&host), Arc::clone(&leave));
        std::thread::spawn(move || {
            serve(&host, stream, &*leave);
            let last = host.connections.fetch_sub(1, Ordering::Relaxed) == 1;
            if last && lock(&host.terms).is_empty() {
                leave();
            }
        });
    }
    Ok(())
}

/// Start `exe`, which is `skbd`, as a host. It finds its store the way the daemon does.
pub fn start(exe: &Path) -> io::Result<()> {
    console::start_apart(exe, "daemon host")
}

/// A connection to a store's host.
pub struct Client {
    lines: Lines<Stream>,
    out: Stream,
}

impl Client {
    /// Connect to a store's host. Fails when none answers, or when the one
    /// that does speaks another protocol.
    pub fn connect(store: &Path) -> io::Result<Self> {
        let out = connect_to(&pipe(store))?;
        let mut client = Client { lines: Lines::new(out.try_clone()?), out };
        client.out.set_read_timeout(Some(HELLO_WITHIN))?;
        let hello = client.ask(&Request::Hello)?;
        client.out.set_read_timeout(None)?;
        match hello.version {
            Some(VERSION) => Ok(client),
            theirs => Err(io::Error::other(format!(
                "the terminal host speaks protocol {} and this daemon speaks {VERSION}",
                theirs.unwrap_or(0)
            ))),
        }
    }

    /// Ask and wait for the answer, which may be a refusal.
    pub fn ask(&mut self, request: &Request) -> io::Result<Reply> {
        self.out.write_all(&line(request)?)?;
        let answer = self.lines.next_line()?.ok_or(io::ErrorKind::UnexpectedEof)?;
        Ok(serde_json::from_slice(&answer)?)
    }

    /// The next event of a stream, or `None` once the host hangs up. Waits
    /// up to `patience`, and then fails as timed out with nothing lost.
    pub fn event(&mut self, patience: Duration) -> io::Result<Option<Event>> {
        self.out.set_read_timeout(Some(patience))?;
        match self.lines.next_line()? {
            Some(text) => Ok(Some(serde_json::from_slice(&text)?)),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Open;

    /// A host in this process for a store nothing else uses.
    fn hosted(name: &str) -> PathBuf {
        // Only the name is used, for the host's pipe.
        let store = std::env::temp_dir().join(format!("skbd-host-{name}-{}", std::process::id()));
        let hosting = store.clone();
        std::thread::spawn(move || run(&hosting, || {}));
        let begun = Instant::now();
        while Client::connect(&store).is_err() {
            assert!(begun.elapsed() < Duration::from_secs(10), "the host did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        store
    }

    /// Start `cmd /c script` as the terminal `id`, on a console with `flags`.
    fn open(store: &Path, id: &str, script: &str, flags: u32) -> Reply {
        let cmd = std::env::var("ComSpec").unwrap();
        let open = Open {
            id: id.to_string(),
            line: format!("\"{cmd}\" /c {script}"),
            exe: cmd,
            env: std::env::vars().collect(),
            cwd: None,
            cols: 100,
            rows: 30,
            flags,
        };
        Client::connect(store).unwrap().ask(&Request::Open(open)).unwrap()
    }

    fn attach(store: &Path, id: &str, from: u64) -> (Client, Reply) {
        let mut client = Client::connect(store).unwrap();
        let reply = client.ask(&Request::Attach { id: id.to_string(), from }).unwrap();
        (client, reply)
    }

    /// What a console shows once the sequences that place and colour it are taken out.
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

    /// Everything a stream carries until it ends, and how it ended.
    fn rest(client: &mut Client) -> (Vec<u8>, Option<i32>) {
        let mut seen = Vec::new();
        loop {
            match client.event(Duration::from_secs(20)) {
                Ok(Some(Event::Out { data })) => seen.extend(decode(&data)),
                Ok(Some(Event::Exit { code })) => return (seen, Some(code)),
                Ok(None) | Err(_) => return (seen, None),
            }
        }
    }

    #[test]
    fn a_stream_begins_at_any_offset_and_ends_with_how_the_process_did() {
        let store = hosted("replay");
        let opened = open(&store, "a", "echo hello& exit 3", 0);
        assert!(opened.ok && opened.pid.is_some(), "{opened:?}");
        let (mut first, began) = attach(&store, "a", 0);
        assert_eq!(began.from, Some(0));
        let (all, code) = rest(&mut first);
        assert!(String::from_utf8_lossy(&all).contains("hello"), "{:?}", String::from_utf8_lossy(&all));
        assert_eq!(code, Some(3));

        // It is kept until it is closed, and read again from wherever is asked.
        let hello = Client::connect(&store).unwrap().ask(&Request::Hello).unwrap();
        assert_eq!(hello.version, Some(VERSION));
        assert_eq!(hello.terms.unwrap(), [Hosted { id: "a".into(), pid: opened.pid.unwrap(), exited: Some(3) }]);
        let (mut again, began) = attach(&store, "a", 4);
        assert_eq!(began.from, Some(4));
        assert_eq!(rest(&mut again), (all[4..].to_vec(), Some(3)));
        let (mut past, began) = attach(&store, "a", u64::MAX);
        assert_eq!(began.from, Some(all.len() as u64));
        assert_eq!(rest(&mut past), (Vec::new(), Some(3)));

        let mut control = Client::connect(&store).unwrap();
        assert!(control.ask(&Request::Close { id: "a".into(), grace: 0 }).unwrap().ok);
        assert!(!control.ask(&Request::Close { id: "a".into(), grace: 0 }).unwrap().ok, "it is forgotten");
        assert!(!attach(&store, "a", 0).1.ok);
    }

    #[test]
    fn output_nobody_reads_waits_and_none_of_it_is_lost() {
        let store = hosted("waits");
        // Far more than is kept, written at once and before anyone attaches.
        let dir = tempfile::tempdir().unwrap();
        let lines: String = (1..=40_000).map(|n| format!("line {n}.\r\n")).collect();
        std::fs::write(dir.path().join("lines.txt"), &lines).unwrap();
        assert!(lines.len() > console::KEPT);
        assert!(open(&store, "b", &format!("type \"{}\"", dir.path().join("lines.txt").display()), 0).ok);
        std::thread::sleep(Duration::from_secs(1));

        let (mut stream, began) = attach(&store, "b", 0);
        assert_eq!(began.from, Some(0), "nothing was dropped to make room");
        let (all, code) = rest(&mut stream);
        assert_eq!(code, Some(0));
        let text = plain(&all);
        let numbers: Vec<u32> =
            text.lines().filter_map(|l| l.trim().strip_prefix("line ")?.strip_suffix('.')?.parse().ok()).collect();
        assert!(numbers.iter().copied().eq(1..=40_000), "{} lines of {} bytes", numbers.len(), all.len());
    }

    #[test]
    fn a_new_stream_takes_the_place_of_the_old_one() {
        let store = hosted("replaced");
        assert!(open(&store, "c", "echo first& pause", 0).ok);
        let (mut old, _) = attach(&store, "c", 0);
        let (mut new, _) = attach(&store, "c", 0);
        let (_, ended) = rest(&mut old);
        assert_eq!(ended, None, "the old stream is hung up on, and is told of no exit");
        let begun = Instant::now();
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains("first") {
            assert!(begun.elapsed() < Duration::from_secs(10), "the new stream was sent nothing");
            if let Ok(Some(Event::Out { data })) = new.event(Duration::from_millis(200)) {
                seen.extend(decode(&data));
            }
        }
        let mut control = Client::connect(&store).unwrap();
        assert!(control.ask(&Request::Shutdown).unwrap().ok);
        assert_eq!(rest(&mut new).1, Some(-1), "ending a terminal ends its stream");
        let hello = Client::connect(&store).unwrap().ask(&Request::Hello).unwrap();
        assert_eq!(hello.terms, Some(Vec::new()));
    }
}

//! The built-in multiplexer end to end: the driver opens an agent in a
//! terminal the real daemon hosts, hands it work, reads its state and closes it.
//!
//! The store is a throwaway directory and the agent is a program that echoes its input.

mod sys;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use skbd_agents::agents::{Adapter, ArgOpts, Opening, Transcript};
use skbd_agents::mux::builtin::{Builtin, agent_state_hook};
use skbd_agents::mux::{Driver, Open};
use skbd_daemon_client::daemon::{self, Client, Event, Request, decode};
use skbd_store::model::MuxBlock;

/// An agent that echoes what it is sent.
struct Cat {
    hooks: bool,
}

impl Adapter for Cat {
    fn name(&self) -> &'static str {
        "cat"
    }
    fn bin(&self) -> &'static str {
        sys::ECHO.0
    }
    fn takes_settings(&self) -> bool {
        self.hooks
    }
    fn prompt_args(&self, _: &str, _: &ArgOpts) -> Vec<String> {
        echo_args()
    }
    fn resume_args(&self, _: &str, _: &ArgOpts) -> Vec<String> {
        echo_args()
    }
    fn session_here(&self) -> Option<String> {
        None
    }
    fn transcripts(&self) -> Vec<Transcript> {
        Vec::new()
    }
    fn opening(&self, _: &Path) -> Opening {
        Opening::default()
    }
}

fn echo_args() -> Vec<String> {
    sys::ECHO.1.iter().map(|arg| arg.to_string()).collect()
}

/// The echoing program as a terminal runs it.
fn echo() -> Vec<String> {
    std::iter::once(sys::ECHO.0.to_string()).chain(echo_args()).collect()
}

struct Store(PathBuf);

impl Store {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("skbd-builtin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: each test file is its own process, and its tests name the same program.
        unsafe { std::env::set_var("SKBD_BIN", env!("CARGO_BIN_EXE_skbd")) };
        Store(dir)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Ok(mut client) = Client::connect(&self.0) {
            let _ = client.request(&Request::Shutdown);
        }
        // A daemon that is on its way out still holds the program it ran from.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.0).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let started = Instant::now();
    while !holds() {
        assert!(started.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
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

/// The text a terminal has shown so far.
fn shown(store: &Path, block: &MuxBlock) -> String {
    let term = block.field("term").unwrap().to_string();
    let reply = Client::connect(store).unwrap().request(&Request::Attach { term }).unwrap();
    plain(&decode(&reply.field::<String>("replay").unwrap()))
}

#[test]
fn an_agent_runs_in_a_daemon_terminal_from_open_to_close() {
    let store = Store::new("lifecycle");
    let builtin = Builtin::new(&store.0);
    assert!(builtin.list().is_empty(), "asking for terminals does not start a daemon");
    assert!(!daemon::is_running(&store.0));

    let agent = Cat { hooks: true };
    let cwd = store.0.to_string_lossy().into_owned();
    let what = Open { label: "fix the thing", cwd: &cwd, prompt: Some("go"), name: "t-a", agent: &agent, resume: None };
    let block = builtin.open(&what).unwrap();
    assert!(daemon::is_running(&store.0), "opening an agent starts the daemon");
    assert_eq!(block.agent.as_deref(), Some("t-a"));
    let term = block.field("term").unwrap().to_string();

    let rows = builtin.list();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "fix the thing");
    // An agent with hooks is working until its first one says otherwise.
    assert_eq!(builtin.status(&block, &rows).as_deref(), Some("working"));

    // The hook is told which terminal it is in by the daemon, and reports through it.
    let asked = r#"{"hook_event_name":"Notification","notification_type":"permission_prompt"}"#;
    agent_state_hook("claude", asked, &store.0, Some(&term)).unwrap();
    assert_eq!(builtin.status(&block, &builtin.list()).as_deref(), Some("blocked"));
    agent_state_hook("claude", r#"{"hook_event_name":"Stop"}"#, &store.0, Some(&term)).unwrap();
    assert_eq!(builtin.status(&block, &builtin.list()).as_deref(), Some("idle"));
    agent_state_hook("claude", asked, &store.0, None).unwrap();
    assert_eq!(builtin.status(&block, &builtin.list()).as_deref(), Some("idle"), "no terminal, nothing told");

    // More work is pasted in and entered, and the agent is working again.
    builtin.send(&block, "do the next thing").unwrap();
    until("the prompt to reach the agent", || shown(&store.0, &block).contains("do the next thing"));
    assert_eq!(builtin.status(&block, &builtin.list()).as_deref(), Some("working"));

    assert!(builtin.rename(&block, "renamed").unwrap());
    assert_eq!(builtin.list()[0]["name"], "renamed");

    // A board that is watching is asked to show it. With none open, nothing shows it.
    assert!(!builtin.focus(&block).unwrap());
    let mut board = Client::connect(&store.0).unwrap();
    board.request(&Request::Watch).unwrap();
    assert!(builtin.focus(&block).unwrap());
    let focused = loop {
        match board.next_event().unwrap() {
            Some(Event::Focus { term }) => break term,
            Some(_) => {}
            None => panic!("the daemon hung up"),
        }
    };
    assert_eq!(focused, term);

    assert!(builtin.close(&block).unwrap());
    assert!(builtin.list().is_empty());
    assert_eq!(builtin.status(&block, &builtin.list()), None);
    assert!(!builtin.close(&block).unwrap(), "a terminal that is gone cannot be closed twice");
}

#[test]
fn an_agent_with_no_hooks_is_working_while_it_writes() {
    let store = Store::new("hookless");
    let builtin = Builtin::new(&store.0);
    let agent = Cat { hooks: false };
    let cwd = store.0.to_string_lossy().into_owned();
    let block = builtin
        .open(&Open { label: "codex", cwd: &cwd, prompt: None, name: "t-b", agent: &agent, resume: None })
        .unwrap();
    assert!(builtin.list()[0]["state"].is_null(), "nothing reports for it");

    builtin.send(&block, "hello").unwrap();
    until("its echo", || shown(&store.0, &block).contains("hello"));
    assert_eq!(builtin.status(&block, &builtin.list()).as_deref(), Some("working"));
    assert!(builtin.list()[0]["state"].is_null(), "a send does not invent a state for it");
    builtin.close(&block).unwrap();
}

/// `skbd` on a store, with nothing of this machine's in its environment
/// but what a program needs to start.
fn skbd_command(store: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Command {
    let kept = ["PATH", "SystemRoot", "TEMP", "TMP"];
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_skbd"));
    command
        .args(args)
        .env_clear()
        .envs(kept.iter().filter_map(|key| Some((key, std::env::var_os(key)?))))
        .env("HOME", store.join("home"))
        .env("SKBD_DIR", store)
        .envs(env.iter().copied());
    command
}

fn skbd(store: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = skbd_command(store, args, env).output().unwrap();
    assert!(out.status.success(), "skbd {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_daemon_says_what_it_hosts_takes_new_tokens_and_stops_when_told() {
    let store = Store::new("control");
    let builtin = Builtin::new(&store.0);
    let cwd = store.0.to_string_lossy().into_owned();
    let agent = Cat { hooks: true };
    let what = Open { label: "t-a", cwd: &cwd, prompt: Some("go"), name: "t-a", agent: &agent, resume: None };
    let term = builtin.open(&what).unwrap().field("term").unwrap().to_string();
    std::fs::create_dir_all(store.0.join("tasks")).unwrap();
    let record = format!(
        "---\nid: t-a\ntitle: a task\nstatus: running\nagents:\n- mux:\n    driver: builtin\n    kind: claude\n    term: {term}\n  \
         session:\n    kind: claude\n    id: 11111111-2222-3333-4444-555555555555\n    cwd: {cwd}\n---\n"
    );
    std::fs::write(store.0.join("tasks/t-a.md"), record).unwrap();

    // Any command hands the daemon the tokens it was run with. One that has none takes none away.
    skbd(&store.0, &["agents"], &[("LINEAR_TOKEN", "lin_api_x"), ("GH_TOKEN", "gh_x")]);
    skbd(&store.0, &["agents"], &[("GH_TOKEN", "secret://op/unresolved")]);
    let said: serde_json::Value = serde_json::from_str(&skbd(&store.0, &["daemon", "--json"], &[])).unwrap();
    assert_eq!(said["running"], true);
    let holds: Vec<&str> = said["holds"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(holds.contains(&"GH_TOKEN") && holds.contains(&"LINEAR_TOKEN"), "{holds:?}");
    assert!(!said.to_string().contains("lin_api_x"), "names, never values");
    assert_eq!(said["agents"][0]["task"], "t-a");
    assert_eq!(said["agents"][0]["state"], "working");
    assert!(skbd(&store.0, &["daemon"], &[]).contains(&format!("pid {}", said["pid"])));

    // A terminal opened from here on has the GitHub token. The Linear one is the sweep's alone.
    let open =
        Request::Open(daemon::OpenTerm { name: "probe".into(), argv: sys::says_its_tokens(), ..Default::default() });
    let probe: daemon::TermInfo = daemon::call(&store.0, &open).unwrap().field("term").unwrap();
    let block: MuxBlock = serde_json::from_value(serde_json::json!({ "term": probe.term })).unwrap();
    until("the probe to print", || shown(&store.0, &block).contains("G="));
    assert!(shown(&store.0, &block).contains("L=none G=gh_x"), "{}", shown(&store.0, &block));

    assert!(skbd(&store.0, &["daemon", "stop"], &[]).contains("2 terminal(s)"));
    assert!(!daemon::is_running(&store.0));
    let said: serde_json::Value = serde_json::from_str(&skbd(&store.0, &["daemon", "--json"], &[])).unwrap();
    assert_eq!(said["running"], false, "asking does not start it");
    assert_eq!(said["agents"][0]["state"], "resumable", "its session outlives its terminal");
    assert!(skbd(&store.0, &["daemon", "stop"], &[]).contains("was not running"));
}

#[test]
fn a_reload_keeps_the_daemons_terminals_and_what_they_showed() {
    let store = Store::new("reload");
    skbd(&store.0, &["daemon", "start"], &[("GH_TOKEN", "gh_x")]);
    let cwd = Some(store.0.to_string_lossy().into_owned());
    // Each sleeper outlives a hangup, so it outlives its terminal unless it is ended outright.
    // The sleepers are told apart from any other by a length nothing else would ask for.
    let nap = 70_000 + std::process::id() % 10_000;
    let argv = sys::echo_beside_a_sleeper(nap);
    let napping = || sys::sleeping(nap);
    let open = Request::Open(daemon::OpenTerm { name: "keep".into(), argv, cwd, ..Default::default() });
    let before: daemon::TermInfo = daemon::call(&store.0, &open).unwrap().field("term").unwrap();
    let block: MuxBlock = serde_json::from_value(serde_json::json!({ "term": before.term })).unwrap();
    let typed = |text: &str| {
        let write = Request::Write { term: before.term.clone(), data: daemon::encode(text.as_bytes()) };
        daemon::call(&store.0, &write).unwrap();
    };
    typed(&format!("one{}", sys::ENTER));
    until("the first line to echo", || shown(&store.0, &block).contains(&sys::echoed("one")));
    // A board that is attached is hung up on, which is how it knows to attach again.
    let mut attached = Client::connect(&store.0).unwrap();
    attached.request(&Request::Attach { term: before.term.clone() }).unwrap();
    let old = daemon::ping(&store.0).unwrap().body;

    assert!(skbd(&store.0, &["daemon", "reload"], &[]).contains("kept its 1 terminal(s)"));
    assert!(matches!(attached.next_event(), Ok(None)), "the old connection ends");
    let pong = daemon::ping(&store.0).unwrap().body;
    assert_ne!(pong["since"], old["since"], "the daemon is the new build");
    if sys::RELOAD_KEEPS_PID {
        assert_eq!(pong["pid"], old["pid"], "the daemon is the same process, so its terminals are still its children");
    }
    assert!(pong["holds"].to_string().contains("GH_TOKEN"), "and it still has what it was handed");
    let terms: Vec<daemon::TermInfo> = daemon::call(&store.0, &Request::List).unwrap().field("terms").unwrap();
    assert_eq!(
        terms.iter().map(|t| (&t.term, t.pid, t.exited)).collect::<Vec<_>>(),
        [(&before.term, before.pid, None)]
    );

    // What it showed is still there, and the process still answers.
    assert!(shown(&store.0, &block).contains(&sys::echoed("one")));
    typed(&format!("two{}", sys::ENTER));
    until("a line typed after the reload to echo", || shown(&store.0, &block).contains(&sys::echoed("two")));
    // The next terminal does not take the id of one that was carried over.
    let other: daemon::TermInfo = daemon::call(&store.0, &open).unwrap().field("term").unwrap();
    assert_ne!(other.term, before.term);

    // The process ending is still noticed, with how it ended.
    typed(sys::END_OF_INPUT);
    until("the carried terminal to end", || {
        let terms: Vec<daemon::TermInfo> = daemon::call(&store.0, &Request::List).unwrap().field("terms").unwrap();
        terms.iter().any(|t| t.term == before.term && t.exited == Some(0))
    });

    // Closing a terminal ends what its process started, whether the terminal was
    // carried over a reload or opened since, and whether its own process is still there.
    assert_eq!(napping(), 2);
    daemon::call(&store.0, &Request::Close { term: other.term.clone() }).unwrap();
    until("the open terminal's child to end", || napping() == 1);
    daemon::call(&store.0, &Request::Close { term: before.term.clone() }).unwrap();
    until("the ended terminal's child to end", || napping() == 0);
    skbd(&store.0, &["daemon", "stop"], &[]);
}

#[test]
fn a_daemon_older_than_the_skbd_on_disk_reloads_at_the_next_command() {
    let store = Store::new("auto");
    // The daemon runs from a copy, so writing to it makes no other test's daemon look old.
    let bin = store.0.join(format!("skbd{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_skbd"), &bin).unwrap();
    let ours = [("SKBD_BIN", bin.to_str().unwrap())];
    skbd(&store.0, &["daemon", "start"], &ours);
    let cwd = Some(store.0.to_string_lossy().into_owned());
    let open = Request::Open(daemon::OpenTerm { name: "keep".into(), argv: echo(), cwd, ..Default::default() });
    let term: daemon::TermInfo = Client::connect(&store.0).unwrap().request(&open).unwrap().field("term").unwrap();
    let before = daemon::ping(&store.0).unwrap().body;
    assert_eq!(before["stale"], false);

    // A new build lands, and the next command has the daemon become it.
    sys::stamp(&bin);
    assert_eq!(daemon::ping(&store.0).unwrap().body["stale"], true);
    skbd(&store.0, &["agents"], &ours);
    let after = daemon::ping(&store.0).unwrap().body;
    let log = std::fs::read_to_string(store.0.join("daemon.log")).unwrap_or_default();
    assert_ne!(after["since"], before["since"], "it reloaded: {log}");
    assert_eq!(after["stale"], false);
    if sys::RELOAD_KEEPS_PID {
        assert_eq!(after["pid"], before["pid"]);
    }
    let terms: Vec<daemon::TermInfo> =
        Client::connect(&store.0).unwrap().request(&Request::List).unwrap().field("terms").unwrap();
    assert_eq!(terms.iter().map(|t| (&t.term, t.pid, t.exited)).collect::<Vec<_>>(), [(&term.term, term.pid, None)]);
    skbd(&store.0, &["daemon", "stop"], &ours);
}

#[test]
fn commands_that_all_find_the_daemon_old_at_once_do_not_end_its_terminals() {
    let store = Store::new("crowd");
    let bin = store.0.join(format!("skbd{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_skbd"), &bin).unwrap();
    let ours = [("SKBD_BIN", bin.to_str().unwrap())];
    skbd(&store.0, &["daemon", "start"], &ours);
    let cwd = Some(store.0.to_string_lossy().into_owned());
    let open = Request::Open(daemon::OpenTerm { name: "keep".into(), argv: echo(), cwd, ..Default::default() });
    let term: daemon::TermInfo = Client::connect(&store.0).unwrap().request(&open).unwrap().field("term").unwrap();

    // Each round a new build lands and a crowd of commands asks for the reload at once.
    // The ones that lose must wait for the daemon that is taking over, and not replace it.
    for _ in 0..5 {
        sys::stamp(&bin);
        let crowd: Vec<_> = (0..12).map(|_| skbd_command(&store.0, &["agents"], &ours).spawn().unwrap()).collect();
        crowd.into_iter().for_each(|mut child| drop(child.wait()));
    }
    let log = std::fs::read_to_string(store.0.join("daemon.log")).unwrap_or_default();
    assert!(!log.contains("asked to shut down"), "no command shut the daemon down: {log}");
    let terms: Vec<daemon::TermInfo> =
        Client::connect(&store.0).unwrap().request(&Request::List).unwrap().field("terms").unwrap();
    assert_eq!(terms.iter().map(|t| (&t.term, t.pid, t.exited)).collect::<Vec<_>>(), [(&term.term, term.pid, None)]);
    skbd(&store.0, &["daemon", "stop"], &ours);
}

#[test]
fn a_build_that_cannot_take_over_is_refused_and_the_daemon_carries_on() {
    let store = Store::new("refused");
    // The daemon is told its program is one that reads another handoff.
    let other = sys::program_that_says(&store.0, "0");
    let mut daemon = skbd_command(&store.0, &["daemon", "run"], &[("SKBD_BIN", other.to_str().unwrap())])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("the daemon to answer", || daemon::is_running(&store.0));
    let cwd = Some(store.0.to_string_lossy().into_owned());
    let open = Request::Open(daemon::OpenTerm { name: "keep".into(), argv: echo(), cwd, ..Default::default() });
    let term: daemon::TermInfo = Client::connect(&store.0).unwrap().request(&open).unwrap().field("term").unwrap();
    let before = daemon::ping(&store.0).unwrap().body;

    let refused = skbd_command(&store.0, &["daemon", "reload"], &[]).output().unwrap();
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success() && said.contains("reads handoff 0"), "{said}");

    let after = daemon::ping(&store.0).unwrap().body;
    assert_eq!((&after["pid"], &after["since"]), (&before["pid"], &before["since"]));
    let terms: Vec<daemon::TermInfo> =
        Client::connect(&store.0).unwrap().request(&Request::List).unwrap().field("terms").unwrap();
    assert_eq!(terms.iter().map(|t| (&t.term, t.pid, t.exited)).collect::<Vec<_>>(), [(&term.term, term.pid, None)]);
    let block: MuxBlock = serde_json::from_value(serde_json::json!({ "term": term.term })).unwrap();
    let write =
        Request::Write { term: term.term.clone(), data: daemon::encode(format!("still{}", sys::ENTER).as_bytes()) };
    Client::connect(&store.0).unwrap().request(&write).unwrap();
    until("the terminal to answer after the refusal", || shown(&store.0, &block).contains(&sys::echoed("still")));

    Client::connect(&store.0).unwrap().request(&Request::Shutdown).unwrap();
    daemon.wait().unwrap();
}

#[test]
fn a_terminal_is_attached_to_typed_into_and_left_running() {
    let store = Store::new("attach");
    skbd(&store.0, &["daemon", "start"], &[]);
    let open = |name: &str, argv: Vec<String>| -> daemon::TermInfo {
        let cwd = Some(store.0.to_string_lossy().into_owned());
        let open = Request::Open(daemon::OpenTerm { name: name.into(), argv, cwd, ..Default::default() });
        daemon::call(&store.0, &open).unwrap().field("term").unwrap()
    };
    let block = |term: &str| -> MuxBlock { serde_json::from_value(serde_json::json!({ "term": term })).unwrap() };
    let typed = |term: &str, text: &str| {
        let write = Request::Write { term: term.to_string(), data: daemon::encode(text.as_bytes()) };
        daemon::call(&store.0, &write).unwrap();
    };
    // `skbd term attach` needs a terminal of its own to run on, and the daemon has those.
    let inner = open("inner", echo());
    let attach = [env!("CARGO_BIN_EXE_skbd"), "term", "attach", &inner.term].map(String::from).to_vec();
    let outer = open("outer", attach);

    typed(&outer.term, &format!("hi{}", sys::ENTER));
    until("what is typed where it is attached to reach the terminal", || {
        shown(&store.0, &block(&inner.term)).contains(&sys::echoed("hi"))
    });
    until("the terminal's answer to show where it is attached", || {
        shown(&store.0, &block(&outer.term)).matches("hi").count() >= 2
    });

    // ctrl-\ leaves, and the terminal it was attached to stays.
    typed(&outer.term, "\u{1c}");
    let listed =
        || -> Vec<daemon::TermInfo> { daemon::call(&store.0, &Request::List).unwrap().field("terms").unwrap() };
    until("the attaching command to leave", || listed().iter().any(|t| t.term == outer.term && t.exited == Some(0)));
    assert!(shown(&store.0, &block(&outer.term)).contains("detached from"));
    assert!(listed().iter().any(|t| t.term == inner.term && t.exited.is_none()));
    skbd(&store.0, &["daemon", "stop"], &[]);
}

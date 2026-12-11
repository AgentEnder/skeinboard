//! The coding agents the board can run.
//!
//! An [`Adapter`] is one agent program. The board asks the trait's questions
//! of it, so adding an agent is adding a file that answers them.
//!
//! The board opens an agent with a prompt that names its task. So an agent's
//! session is the newest one that began after the agent opened and whose
//! opening names the task. Its id and directory are what a resume needs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use anyhow::{Result, bail};
use regex::Regex;

use skbd_config::config;
use skbd_config::paths;
use skbd_plugins::{Plugged, Setup};
use skbd_store::model::{Agent, AgentSession, Front};
use skbd_store::store;

pub(crate) static ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$").unwrap());

pub use skbd_plugin_api::agent::{Activity, Adapter, ArgOpts, Opening, Said, Transcript};

/// How an adapter is found by name. Tests pass one that reads a temp dir.
pub type Lookup<'a> = &'a (dyn Fn(&str) -> Result<Box<dyn Adapter>> + Send + Sync);

fn plugins() -> PathBuf {
    config::dir().join("plugins")
}

/// The agents the board knows, in the order they are tried. Each is a
/// plugin, and the ones the board is built with come first.
pub fn names() -> Vec<String> {
    skbd_plugins::agents(&plugins())
}

/// Whether text is a session id, which is the only thing a resume is given.
pub fn is_id(id: &str) -> bool {
    ID.is_match(id)
}

/// The variable that says where a built-in agent's sessions are, for a test that keeps its own.
const MOVED: [(&str, &str); 2] = [("claude", "SKBD_CLAUDE_PROJECTS"), ("codex", "SKBD_CODEX_SESSIONS")];

/// The variable an agent's program reads for its home, and where that home is without it.
const HOMES: [(&str, &str, &str); 1] = [("codex", "CODEX_HOME", "~/.codex")];

/// The plugins already loaded, by agent and by where its sessions are. A
/// plugin is asked every few seconds, and loading one costs more than asking it.
static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(Mutex::default);

type Loaded = BTreeMap<(String, Option<PathBuf>), Plugged>;

/// An agent's plugin, reading its sessions under `root` when one is given.
fn load(name: &str, root: Option<&Path>) -> Result<Plugged> {
    let key = (name.to_string(), root.map(Path::to_path_buf));
    let mut loaded = LOADED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(had) = loaded.get(&key) {
        return Ok(had.clone());
    }
    let known = names();
    if !known.iter().any(|known| known == name) {
        bail!("unknown agent {name} — one of {}", known.join(", "));
    }
    let listed = skbd_plugins::manifests(&plugins()).into_iter().find(|manifest| manifest.name == name);
    let mut setup = Setup::default();
    // A setting named for a program the plugin runs says which file that is.
    for program in listed.iter().flat_map(|manifest| &manifest.permissions.exec) {
        if let Some(chosen) = config::text(&format!("{program}.bin")).filter(|chosen| !chosen.is_empty()) {
            setup.programs.insert(program.clone(), chosen);
        }
    }
    // An agent's own variable for its home moves the files the plugin writes there.
    for (_, var, home) in HOMES.iter().filter(|(agent, ..)| *agent == name) {
        let Some(moved) = std::env::var_os(var).filter(|moved| !moved.is_empty()) else { continue };
        for file in listed.iter().flat_map(|manifest| &manifest.permissions.write) {
            if let Some(rest) = file.strip_prefix(home) {
                setup.places.insert(file.clone(), PathBuf::from(&moved).join(rest.trim_start_matches('/')));
            }
        }
    }
    // The sessions are under the first directory the plugin may read.
    if let (Some(root), Some(listed)) = (root, listed.and_then(|manifest| manifest.permissions.read.into_iter().next()))
    {
        setup.places.insert(listed, root.to_path_buf());
    }
    let agent = skbd_plugins::agent(&plugins(), &config::home_dir(), &setup, name)?;
    loaded.insert(key, agent.clone());
    Ok(agent)
}

/// What is left of the plan each agent runs on, where its plugin can say.
/// Each is asked at once, because one may run its program to find out.
pub fn plans() -> Vec<skbd_plugin_api::Plan> {
    let agents: Vec<Box<dyn Adapter>> = names().iter().filter_map(|name| named(name).ok()).collect();
    std::thread::scope(|scope| {
        let asked: Vec<_> = agents.iter().map(|agent| scope.spawn(|| agent.usage())).collect();
        asked.into_iter().flat_map(|plans| plans.join().unwrap_or_default()).collect()
    })
}

/// The adapter for an agent by name.
pub fn named(name: &str) -> Result<Box<dyn Adapter>> {
    let moved = MOVED.iter().find(|(agent, _)| *agent == name).and_then(|(_, var)| std::env::var_os(var));
    Ok(Box::new(load(name, moved.map(PathBuf::from).as_deref())?))
}

/// Claude Code's adapter, reading the sessions kept somewhere else.
pub struct Claude;

impl Claude {
    pub fn at(root: impl Into<PathBuf>) -> Plugged {
        load("claude", Some(&root.into())).expect("the built-in claude plugin loads")
    }
}

/// Codex's adapter, reading the sessions kept somewhere else.
pub struct Codex;

impl Codex {
    pub fn at(root: impl Into<PathBuf>) -> Plugged {
        load("codex", Some(&root.into())).expect("the built-in codex plugin loads")
    }
}

/// The adapter for an agent, or for the chosen one when none is named.
pub fn get(name: Option<&str>) -> Result<Box<dyn Adapter>> {
    match name {
        Some(name) => named(name),
        None => named(&chosen()),
    }
}

/// Whether an agent's program is on PATH.
pub fn installed(name: &str) -> Result<bool> {
    Ok(paths::which(named(name)?.bin()).is_some())
}

/// The agent that gives a second opinion on work `kind` did, or `None`.
///
/// `work.secondReviewer` is `auto` for the other installed agent, `off` for
/// none, or an agent's name. A second opinion from the same agent is not one.
pub fn second_reviewer(kind: &str) -> Option<String> {
    let want = config::text("work.secondReviewer").unwrap_or_default();
    second_reviewer_given(&want, kind, |name| installed(name).unwrap_or(false))
}

fn second_reviewer_given(want: &str, kind: &str, installed: impl Fn(&str) -> bool) -> Option<String> {
    if want == "off" {
        return None;
    }
    let names = names();
    if want != "auto" {
        return (names.iter().any(|name| name == want) && want != kind).then(|| want.to_string());
    }
    names.into_iter().find(|name| name != kind && installed(name))
}

/// The agent new work is given to.
pub fn chosen() -> String {
    config::text("agent").unwrap_or_else(|| "claude".to_string())
}

/// The session an agent of `kind` opened at `since` for `task` is running, or `None`.
pub fn find(kind: &str, task: &str, since: Option<&str>) -> Result<Option<AgentSession>> {
    find_among(&named, kind, task, since)
}

/// [`find`], with the adapters looked up through `lookup`.
pub fn find_among(lookup: Lookup, kind: &str, task: &str, since: Option<&str>) -> Result<Option<AgentSession>> {
    let opened = store::time(since);
    if task.is_empty() || opened == 0 {
        return Ok(None);
    }
    let from = (opened - 60000) as f64;
    let adapter = lookup(kind)?;
    let mut later: Vec<Transcript> = adapter.transcripts().into_iter().filter(|t| t.born >= from).collect();
    later.sort_by(|a, b| b.born.total_cmp(&a.born));
    for t in later {
        let Opening { prompts, cwd } = adapter.opening(&t.file);
        let Some(cwd) = cwd.filter(|c| !c.is_empty()) else { continue };
        if prompts.iter().any(|p| p.contains(task)) {
            return Ok(Some(session(adapter.name(), t.id, cwd)));
        }
    }
    Ok(None)
}

fn session(kind: &str, id: String, cwd: String) -> AgentSession {
    AgentSession { kind: Some(kind.to_string()), id: Some(id), cwd: Some(cwd), ..AgentSession::default() }
}

/// The session this process is running inside, whichever agent started it.
pub fn here() -> Option<AgentSession> {
    for name in names() {
        let Ok(adapter) = named(&name) else { continue };
        let Some(id) = adapter.session_here().filter(|id| is_id(id)) else { continue };
        let known = adapter.transcripts().into_iter().find(|t| t.id == id);
        let cwd = known
            .and_then(|t| adapter.opening(&t.file).cwd)
            .or_else(|| std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned()))
            .unwrap_or_default();
        return Some(session(adapter.name(), id, cwd));
    }
    None
}

/// The session to resume one of a task's agents in. The one on record wins,
/// else the one its terminal block leads to.
pub fn session_of(front: &Front, agent: &Agent) -> Result<Option<AgentSession>> {
    session_of_among(&named, front, agent)
}

/// [`session_of`], with the adapters looked up through `lookup`.
pub fn session_of_among(lookup: Lookup, front: &Front, agent: &Agent) -> Result<Option<AgentSession>> {
    if let Some(kept) = &agent.session {
        let id = kept.id.as_deref().is_some_and(is_id);
        let cwd = kept.cwd.as_deref().is_some_and(|c| !c.is_empty());
        if id && cwd && kept.kind.as_deref().is_some_and(|k| names().iter().any(|name| name == k)) {
            return Ok(Some(begun_since(lookup, front, agent, kept)?.unwrap_or_else(|| kept.clone())));
        }
    }
    let Some(block) = &agent.mux else { return Ok(None) };
    // `startedAt` moves each time a job is sent to a live agent, so a block that
    // never recorded when it opened is searched from the task's own beginning.
    let since = block.opened_at.as_deref().or(front.created.as_deref()).or(block.started_at.as_deref());
    find_among(lookup, block.kind.as_deref().unwrap_or("claude"), &front.id, since)
}

/// The session an agent's terminal began for the task after it opened, when
/// the one on record was last written before then. A terminal that started
/// afresh leaves the record naming a session nothing runs in any more.
fn begun_since(lookup: Lookup, front: &Front, agent: &Agent, kept: &AgentSession) -> Result<Option<AgentSession>> {
    let Some(block) = &agent.mux else { return Ok(None) };
    let opened = store::time(block.opened_at.as_deref());
    let kind = kept.kind.as_deref().unwrap_or("claude");
    if opened == 0 || block.kind.as_deref().is_some_and(|of| of != kind) {
        return Ok(None);
    }
    let written = |t: Transcript| std::fs::metadata(&t.file).and_then(|file| file.modified()).ok();
    let last = lookup(kind)?.transcripts().into_iter().find(|t| Some(&t.id) == kept.id.as_ref()).and_then(written);
    let since = std::time::UNIX_EPOCH + std::time::Duration::from_millis(opened.unsigned_abs());
    if last.is_some_and(|last| last >= since) {
        return Ok(None);
    }
    let found = find_among(lookup, kind, &front.id, block.opened_at.as_deref())?;
    Ok(found.filter(|found| found.id != kept.id))
}

/// `working`, `blocked` or `idle`, for the session of an agent that began in
/// `cwd` no earlier than `since` (milliseconds), when its transcript says which.
pub fn state_in(adapter: &dyn Adapter, cwd: &str, since: f64) -> Option<&'static str> {
    // A session is born a moment after its terminal, and the clocks are one clock.
    let mut began: Vec<Transcript> = adapter.transcripts().into_iter().filter(|t| t.born >= since - 2000.0).collect();
    began.sort_by(|a, b| a.born.total_cmp(&b.born));
    let here = |t: &&Transcript| adapter.opening(&t.file).cwd.is_some_and(|dir| paths::real(&dir) == paths::real(cwd));
    adapter.state(&began.iter().find(here)?.file)
}

/// The session each of a task's agents can be resumed in, in list order.
///
/// A search goes by the task a session's opening names, so two agents of one
/// kind can lead to the same session. The earlier agent in the list keeps it,
/// because two programs must not write to one session.
pub fn sessions_of(front: &Front) -> Result<Vec<Option<AgentSession>>> {
    sessions_of_among(&named, front)
}

/// [`sessions_of`], with the adapters looked up through `lookup`.
pub fn sessions_of_among(lookup: Lookup, front: &Front) -> Result<Vec<Option<AgentSession>>> {
    let mut found: Vec<Option<AgentSession>> = Vec::new();
    for agent in &front.agents {
        let session = session_of_among(lookup, front, agent)?;
        let taken = session.as_ref().is_some_and(|s| found.iter().flatten().any(|had| had.id == s.id));
        found.push(session.filter(|_| !taken));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use skbd_store::model::MuxBlock;

    fn id(n: u8) -> String {
        format!("{}-2222-4333-8444-555555555555", n.to_string().repeat(8))
    }

    struct Sessions {
        root: tempfile::TempDir,
    }

    impl Sessions {
        fn new() -> Self {
            let s = Sessions { root: tempfile::tempdir().unwrap() };
            s.write(1, json!("Brief for task t-a."));
            s.write(2, json!("Brief for task t-b."));
            std::fs::write(s.root.path().join("claude/-w/notes.jsonl"), "{}").unwrap();
            s
        }

        fn write(&self, n: u8, prompt: Value) {
            let dir = self.root.path().join("claude/-w");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::create_dir_all(self.root.path().join("codex")).unwrap();
            let lines = [
                json!({ "type": "summary" }),
                json!({ "type": "user", "cwd": "/w", "message": { "content": prompt } }),
            ];
            let text = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
            std::fs::write(dir.join(format!("{}.jsonl", id(n))), text).unwrap();
        }

        fn lookup(&self) -> impl Fn(&str) -> Result<Box<dyn Adapter>> + Send + Sync + use<> {
            let root = self.root.path().to_path_buf();
            move |name: &str| -> Result<Box<dyn Adapter>> {
                match name {
                    "claude" => Ok(Box::new(Claude::at(root.join("claude")))),
                    "codex" => Ok(Box::new(Codex::at(root.join("codex")))),
                    _ => named(name),
                }
            }
        }

        fn find(&self, task: &str, since: Option<&str>) -> Option<AgentSession> {
            find_among(&self.lookup(), "claude", task, since).unwrap()
        }

        fn of(&self, front: &Front) -> Option<AgentSession> {
            session_of_among(&self.lookup(), front, &front.agents[0]).unwrap()
        }
    }

    fn soon() -> String {
        store::stamp(chrono::Utc::now().timestamp_millis() - 1000)
    }

    fn later() -> String {
        store::stamp(chrono::Utc::now().timestamp_millis() + 3_600_000)
    }

    fn front(id: &str, mux: MuxBlock) -> Front {
        Front { id: id.to_string(), agents: vec![Agent::in_terminal(mux)], ..Front::default() }
    }

    fn started(at: &str) -> MuxBlock {
        MuxBlock { started_at: Some(at.to_string()), ..MuxBlock::default() }
    }

    #[test]
    fn a_session_is_found_by_the_task_its_first_prompt_names() {
        let s = Sessions::new();
        assert_eq!(s.find("t-a", Some(&soon())), Some(session("claude", id(1), "/w".to_string())));
    }

    #[test]
    fn a_prompt_given_as_blocks_is_read_too() {
        let s = Sessions::new();
        s.write(3, json!([{ "type": "text", "text": "for t-c" }]));
        assert_eq!(s.find("t-c", Some(&soon())).and_then(|f| f.id), Some(id(3)));
    }

    #[test]
    fn a_task_nothing_names_has_none() {
        assert_eq!(Sessions::new().find("t-z", Some(&soon())), None);
    }

    #[test]
    fn one_that_began_before_the_agent_opened_is_not_its() {
        assert_eq!(Sessions::new().find("t-a", Some(&later())), None);
    }

    #[test]
    fn with_no_time_to_go_by_there_is_none() {
        assert_eq!(Sessions::new().find("t-a", None), None);
    }

    #[test]
    fn the_session_on_record_wins_over_a_search() {
        let s = Sessions::new();
        let mut f = front("t-a", started(&soon()));
        f.agents[0].session = Some(session("claude", id(9), "/x".to_string()));
        assert_eq!(s.of(&f).and_then(|f| f.id), Some(id(9)));
    }

    #[test]
    fn a_terminal_that_began_a_new_session_leads_to_it_and_not_to_the_old_one_on_record() {
        let s = Sessions::new();
        let block = MuxBlock { opened_at: Some(soon()), ..started(&soon()) };
        let mut f = front("t-a", block);
        f.agents[0].session = Some(session("claude", id(2), "/w".to_string()));
        assert_eq!(
            s.of(&f).and_then(|f| f.id),
            Some(id(2)),
            "a session written since the terminal opened is live in it"
        );

        let kept = s.root.path().join(format!("claude/-w/{}.jsonl", id(2)));
        let before = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        std::fs::File::options().write(true).open(&kept).unwrap().set_modified(before).unwrap();
        assert_eq!(s.of(&f).and_then(|f| f.id), Some(id(1)), "the one on record went quiet before the terminal opened");

        f.agents[0].mux = Some(started(&soon()));
        assert_eq!(s.of(&f).and_then(|f| f.id), Some(id(2)), "with no time it opened, the record stands");
    }

    #[test]
    fn a_record_with_none_is_searched_by_its_agent_block() {
        let s = Sessions::new();
        assert_eq!(s.of(&front("t-b", started(&soon()))).and_then(|f| f.id), Some(id(2)));
    }

    #[test]
    fn two_agents_never_share_the_session_a_search_finds() {
        let s = Sessions::new();
        let mut f = front("t-b", started(&soon()));
        f.agents.push(Agent::in_terminal(started(&soon())));
        f.agents.push(Agent { session: Some(session("claude", id(9), "/x".to_string())), ..Agent::default() });
        let found = sessions_of_among(&s.lookup(), &f).unwrap();
        let ids: Vec<Option<String>> = found.into_iter().map(|s| s.and_then(|s| s.id)).collect();
        assert_eq!(ids, [Some(id(2)), None, Some(id(9))]);
    }

    #[test]
    fn a_block_that_never_said_when_it_opened_is_searched_from_when_the_task_began() {
        let s = Sessions::new();
        let mut f = front("t-b", started(&later()));
        f.created = Some(soon());
        assert_eq!(s.of(&f).and_then(|f| f.id), Some(id(2)));
    }

    #[test]
    fn when_the_block_opened_is_what_counts_not_the_last_job_sent() {
        let s = Sessions::new();
        let block = MuxBlock { opened_at: Some(soon()), ..started(&later()) };
        assert_eq!(s.of(&front("t-b", block)).and_then(|f| f.id), Some(id(2)));
    }

    #[test]
    fn only_a_session_id_is_taken_for_one() {
        assert!(is_id(&id(1)));
        assert!(!is_id("x; rm -rf"));
        assert!(!is_id(""));
    }

    #[test]
    fn each_agent_has_its_own_way_to_resume() {
        let none = ArgOpts::default();
        assert_eq!(named("claude").unwrap().resume_args(&id(1), &none), ["--resume", &id(1)]);
        assert_eq!(named("codex").unwrap().resume_args(&id(1), &none), ["resume", &id(1)]);
    }

    #[test]
    fn only_claude_takes_state_hooks_as_settings() {
        let opts = ArgOpts { settings: Some("{}"), prompt: None };
        assert_eq!(named("claude").unwrap().prompt_args("p", &opts), ["--settings", "{}", "p"]);
        assert_eq!(named("codex").unwrap().prompt_args("p", &opts), ["p"]);
    }

    #[test]
    fn a_resume_is_told_its_prompt_first() {
        let opts = ArgOpts { settings: Some("{}"), prompt: Some("go on") };
        assert_eq!(
            named("claude").unwrap().resume_args(&id(1), &opts),
            ["--settings", "{}", "--resume", &id(1), "go on"]
        );
        assert_eq!(named("codex").unwrap().resume_args(&id(1), &opts), ["resume", &id(1), "go on"]);
    }

    #[test]
    fn a_block_that_names_no_agent_is_claude() {
        let s = Sessions::new();
        assert_eq!(s.of(&front("t-b", started(&soon()))).and_then(|f| f.kind).as_deref(), Some("claude"));
    }

    #[test]
    fn a_codex_block_is_not_searched_among_claude_sessions() {
        let s = Sessions::new();
        let block = MuxBlock { kind: Some("codex".to_string()), ..started(&soon()) };
        assert_eq!(s.of(&front("t-b", block)), None);
    }

    #[test]
    fn an_agent_nobody_knows_is_refused() {
        let err = named("hal").err().map(|e| e.to_string());
        assert_eq!(err.as_deref(), Some("unknown agent hal — one of claude, codex"));
    }

    #[test]
    fn a_codex_session_is_found_by_the_prompt_after_its_instructions() {
        let s = Sessions::new();
        let thread = id(4);
        let day = s.root.path().join("codex/2026/12/08");
        std::fs::create_dir_all(&day).unwrap();
        let item = |role: &str, content: Value| json!({ "type": "response_item", "payload": { "type": "message", "role": role, "content": content } });
        let lines = [
            json!({ "type": "session_meta", "payload": { "cwd": "/c" } }),
            item("user", json!("the project's instructions")),
            item("user", json!([{ "type": "input_text", "text": "Brief for task t-d." }])),
            item("assistant", json!("on it")),
            item("user", json!("and now t-e")),
        ];
        let text = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        std::fs::write(day.join(format!("rollout-2026-12-08T10-00-00-{thread}.jsonl")), text).unwrap();
        std::fs::write(day.join("rollout-unnamed.jsonl"), "{}").unwrap();
        let lookup = s.lookup();
        let found = find_among(&lookup, "codex", "t-d", Some(&soon())).unwrap();
        assert_eq!(found, Some(session("codex", thread, "/c".to_string())));
        assert_eq!(find_among(&lookup, "codex", "t-e", Some(&soon())).unwrap(), None);
    }

    #[test]
    fn the_second_reviewer_is_the_other_agent() {
        let both = |_: &str| true;
        assert_eq!(second_reviewer_given("auto", "claude", both).as_deref(), Some("codex"));
        assert_eq!(second_reviewer_given("auto", "codex", both).as_deref(), Some("claude"));
        assert_eq!(second_reviewer_given("auto", "claude", |_| false), None);
        assert_eq!(second_reviewer_given("off", "claude", both), None);
        assert_eq!(second_reviewer_given("codex", "claude", |_| false).as_deref(), Some("codex"));
        assert_eq!(second_reviewer_given("claude", "claude", both), None);
        assert_eq!(second_reviewer_given("hal", "claude", both), None);
    }

    #[test]
    fn a_program_is_installed_when_it_is_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let on_path = || paths::which_in("codex", dir.path().as_os_str()).is_some();
        assert!(!on_path());
        let file = dir.path().join(format!("codex{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(!on_path());
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(on_path());
    }

    #[test]
    fn a_session_gives_what_the_person_typed_and_what_ended_each_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path().join("c.jsonl");
        let lines = [
            json!({"type":"user","timestamp":"t1","origin":{"kind":"human"},"message":{"content":"push it"}}),
            json!({"type":"user","timestamp":"t2","isMeta":true,"origin":{"kind":"human"},"message":{"content":"skill text"}}),
            json!({"type":"user","timestamp":"t3","origin":{"kind":"task-notification"},"message":{"content":"done"}}),
            json!({"type":"user","timestamp":"t4","message":{"content":[{"type":"tool_result","content":"\"kind\":\"human\""}]}}),
            json!({"type":"user","timestamp":"t4b","message":{"content":"<command-name>/clear</command-name>"}}),
            json!({"type":"user","timestamp":"t4c","message":{"content":"a prompt from another program"}}),
            json!({"type":"assistant","timestamp":"t5","message":{"stop_reason":"tool_use","content":[{"type":"text","text":"looking"}]}}),
            json!({"type":"assistant","timestamp":"t6","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Pushed."}]}}),
            json!({"type":"ai-title","aiTitle":"T-x brief"}),
            json!({"type":"custom-title","customTitle":"first name"}),
            json!({"type":"custom-title","customTitle":"cache pinning"}),
        ];
        std::fs::write(&claude, lines.map(|l| l.to_string()).join("\n")).unwrap();
        let said = |at: &str, agent: bool, text: &str| Said { at: at.into(), agent, text: text.into() };
        assert_eq!(
            Claude::at(tmp.path()).said(&claude),
            [
                said("t1", false, "push it"),
                said("t4c", false, "a prompt from another program"),
                said("t6", true, "Pushed.")
            ]
        );

        // A session goes by the last name the person gave it, and the agent by its own.
        let agent = Claude::at(tmp.path());
        assert_eq!((agent.title(), agent.session_name(&claude).as_deref()), ("Claude", Some("cache pinning")));
        assert_eq!(Codex::at(tmp.path()).title(), "Codex");

        let codex = tmp.path().join("x.jsonl");
        let message = |at: &str, role: &str, phase: Option<&str>, texts: &[&str]| {
            let content: Vec<Value> = texts.iter().map(|t| json!({"type":"input_text","text":t})).collect();
            json!({"type":"response_item","timestamp":at,"payload":{"type":"message","role":role,"phase":phase,"content":content}})
        };
        let lines = [
            message(
                "t1",
                "user",
                None,
                &["# AGENTS.md instructions for /w", "<environment_context>x</environment_context>"],
            ),
            message("t2", "user", None, &["review it again"]),
            message("t3", "assistant", Some("commentary"), &["reading"]),
            message("t4", "assistant", Some("final_answer"), &["No findings."]),
        ];
        std::fs::write(&codex, lines.map(|l| l.to_string()).join("\n")).unwrap();
        assert_eq!(
            Codex::at(tmp.path()).said(&codex),
            [said("t2", false, "review it again"), said("t4", true, "No findings.")]
        );
    }

    #[test]
    fn the_end_of_a_session_says_what_the_agent_is_doing() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("c.jsonl");
        let assistant = |kind: &str, stop: Option<&str>| json!({"type":"assistant","message":{"stop_reason":stop,"content":[{"type":kind,"name":"Bash","text":"x"}]}});
        let result =
            |more: Value| json!({"type":"user","toolUseResult":more,"message":{"content":[{"type":"tool_result"}]}});
        let claude = Claude::at(tmp.path());
        let after = |lines: &[Value]| {
            std::fs::write(&file, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
            claude.activity(&file)
        };
        assert_eq!(after(&[]), None);
        assert_eq!(after(&[assistant("thinking", None)]), Some(Activity::Thinking));
        assert_eq!(after(&[assistant("text", None)]), Some(Activity::Typing));
        assert_eq!(after(&[assistant("tool_use", Some("tool_use"))]), Some(Activity::Running("Bash".into())));
        assert_eq!(after(&[assistant("tool_use", Some("tool_use")), result(json!({}))]), Some(Activity::Thinking));
        assert_eq!(after(&[assistant("text", Some("end_turn"))]), Some(Activity::Idle));

        // A turn that ended with a background command out waits on it until the notice of its end.
        let started = result(json!({"backgroundTaskId":"b1"}));
        let ended = assistant("text", Some("end_turn"));
        assert_eq!(after(&[started.clone(), ended.clone()]), Some(Activity::Waiting("a command".into())));
        let notice =
            json!({"type":"queue-operation","content":"<task-notification><task-id>b1</task-id></task-notification>"});
        assert_eq!(after(&[started, ended.clone(), notice, ended]), Some(Activity::Idle));

        let rollout = tmp.path().join("x.jsonl");
        let lines = [
            json!({"type":"event_msg","payload":{"type":"task_started"}}),
            json!({"type":"response_item","payload":{"type":"function_call","name":"shell"}}),
        ];
        std::fs::write(&rollout, lines.map(|l| l.to_string()).join("\n")).unwrap();
        assert_eq!(Codex::at(tmp.path()).activity(&rollout), Some(Activity::Running("shell".into())));
    }
}

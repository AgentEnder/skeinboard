//! What the person and a task's agents said to each other, read from the agents' own
//! session files and kept in `<store>/said/<task>.json`. A task records only
//! the session each agent is in now, so what was read from an earlier session
//! stays in that file after the task moves on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
pub use skbd_agents::agents::Activity;
use skbd_agents::agents::{self, Adapter, Lookup, Said};
use skbd_store::model::{Agent, Front};
use skbd_store::store::Store;

/// The longest message kept whole. A paste can run to thousands of lines.
const MOST: usize = 4000;
const SHAPE: u8 = 8;

/// What was read from one session, and how big its file was then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Session {
    /// The agent the session is in, as its record names it and as a person does.
    kind: String,
    title: String,
    /// The name the person gave the session.
    name: Option<String>,
    /// The shape of what was read. A file read by an older shape is read again.
    shape: u8,
    size: u64,
    said: Vec<Said>,
}

/// One side of a conversation, and the agent and session it was in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spoken {
    pub said: Said,
    /// The agent as its record names it, as in `claude`, and as a person does, as in `Claude`.
    pub kind: String,
    pub title: String,
    /// The name the person gave the session.
    pub session: Option<String>,
}

/// What a task's agent is doing, and which agent it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doing {
    pub kind: String,
    pub title: String,
    pub activity: Activity,
}

/// Where each session's file is. Finding one walks every session an agent has kept.
static FILES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

fn file_of(adapter: &dyn Adapter, session: &str) -> Option<PathBuf> {
    let known = FILES.lock().ok().and_then(|files| files.get(session).cloned());
    if let Some(file) = known.filter(|file| file.exists()) {
        return Some(file);
    }
    let file = adapter.transcripts().into_iter().find(|t| t.id == session)?.file;
    if let Ok(mut files) = FILES.lock() {
        files.insert(session.to_string(), file.clone());
    }
    Some(file)
}

/// The session found in each terminal, by task and by when the terminal opened, with when it was looked for.
type Found = std::collections::HashMap<(String, String), (std::time::Instant, Option<(String, String)>)>;
static IN_TERMINAL: std::sync::LazyLock<std::sync::Mutex<Found>> = std::sync::LazyLock::new(Default::default);

/// The session running in an agent's terminal, as its kind and id.
///
/// The session on an agent's record is the one it can be resumed in, and that
/// is an older one when a fresh agent took the terminal. So the terminal's own
/// session is looked for among those born since it opened. A miss is looked
/// for again after a while, because a session is born a moment after its terminal.
fn in_terminal(front: &Front, agent: &Agent, lookup: Lookup) -> Option<(String, String)> {
    let block = agent.mux.as_ref()?;
    let opened = block.opened_at.clone().or_else(|| block.started_at.clone())?;
    let key = (front.id.clone(), opened.clone());
    let known = IN_TERMINAL.lock().ok().and_then(|found| found.get(&key).cloned());
    if let Some((at, found)) = known
        && (found.is_some() || at.elapsed() < std::time::Duration::from_secs(30))
    {
        return found;
    }
    let kind = block.kind.as_deref().unwrap_or("claude");
    let session = agents::find_among(lookup, kind, &front.id, Some(&opened)).ok().flatten();
    // A terminal's session is born as the terminal opens. One born long after is another's,
    // found only because its first prompt speaks of this task.
    let latest = skbd_store::store::time(Some(&opened)) as f64 + 600000.0;
    let born = |id: &str| lookup(kind).ok()?.transcripts().into_iter().find(|t| t.id == id).map(|t| t.born);
    let found = session.and_then(|s| Some((s.kind?, s.id?))).filter(|(_, id)| born(id).is_some_and(|at| at <= latest));
    if let Ok(mut all) = IN_TERMINAL.lock() {
        all.insert(key, (std::time::Instant::now(), found.clone()));
    }
    found
}

/// The sessions found for each task by what began them, and the newest session looked at so far, by kind.
type Begun = std::collections::HashMap<String, (BTreeMap<String, f64>, Vec<(String, String)>)>;
static BEGUN: std::sync::LazyLock<std::sync::Mutex<Begun>> = std::sync::LazyLock::new(Default::default);

/// Whether a prompt is the board handing over the task's brief. A prompt that only mentions
/// the task, as a long summary of other work may, is not: its session is somebody else's.
fn names_task(prompt: &str, id: &str) -> bool {
    prompt.len() < 2000 && prompt.contains("follow it exactly") && prompt.contains(&format!("/briefs/{id}."))
}

/// Every session that began with the task's name in its first prompt, as its kind and id.
///
/// An agent whose work is over leaves the task's record, a second reviewer
/// above all, and what it said would go with it. A brief names its task, so
/// the sessions are found again by that. Only sessions born since the last
/// look are opened.
fn begun_for(front: &Front, lookup: Lookup) -> Vec<(String, String)> {
    let since = skbd_store::store::time(front.created.as_deref()) as f64 - 60000.0;
    let (mut seen, mut found) = BEGUN.lock().ok().and_then(|all| all.get(&front.id).cloned()).unwrap_or_default();
    for kind in agents::names() {
        let Ok(adapter) = lookup(&kind) else { continue };
        let from = seen.get(&kind).copied().unwrap_or(since);
        let mut newest = from;
        // A session is born before its first prompt is written, so a young one is looked at again.
        let settled = chrono::Utc::now().timestamp_millis() as f64 - 120000.0;
        for transcript in adapter.transcripts().into_iter().filter(|t| t.born > from) {
            if transcript.born < settled {
                newest = newest.max(transcript.born);
            }
            if found.iter().any(|(_, id)| *id == transcript.id) {
                continue;
            }
            if adapter.opening(&transcript.file).prompts.iter().any(|prompt| names_task(prompt, &front.id)) {
                found.push((kind.clone(), transcript.id));
            }
        }
        seen.insert(kind, newest);
    }
    if let Ok(mut all) = BEGUN.lock() {
        all.insert(front.id.clone(), (seen, found.clone()));
    }
    found
}

/// The session an agent is resumed in, as its kind and id.
fn kept_session(agent: &Agent) -> Option<(String, String)> {
    let session = agent.session.as_ref()?;
    Some((session.kind.clone()?, session.id.clone()?))
}

/// What each agent of a task is doing, as the end of its session tells it,
/// by the agent's place in the task's list.
pub fn doing_in(store: &Store, id: &str, lookup: Lookup) -> Vec<(usize, Doing)> {
    let Some(front) = store.read(id).and_then(|record| record.front) else { return Vec::new() };
    let agents = &front.agents;
    let of = |agent: &Agent| {
        let (kind, session) = in_terminal(&front, agent, lookup).or_else(|| kept_session(agent))?;
        let adapter = lookup(&kind).ok()?;
        let activity = adapter.activity(&file_of(adapter.as_ref(), &session)?)?;
        Some(Doing { title: adapter.title().to_string(), kind, activity })
    };
    agents.iter().enumerate().filter_map(|(at, agent)| Some((at, of(agent)?))).collect()
}

/// [`doing_in`] with the agents this machine has.
pub fn doing(store: &Store, id: &str) -> Vec<(usize, Doing)> {
    doing_in(store, id, &agents::named)
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("said")
}

/// How the first line of a comment sent to an agent ends.
pub const FROM_THE_PANE: &str = "from the board's review pane.";

/// What an agent ends its turn with when a comment's thread already has its answer.
pub const IN_THE_THREAD: &str = "Answered in the thread.";

/// Whether the board typed a message itself: a brief to read, or a message it passed on.
fn from_the_board(text: &str) -> bool {
    let brief = text.starts_with("Read ") && text.contains("/briefs/") && text.contains("follow it exactly");
    // A comment is shown in its own thread.
    let comment = text.starts_with('[') && text.lines().next().is_some_and(|line| line.ends_with(FROM_THE_PANE));
    brief || comment || text.starts_with("Message from ") || text.starts_with("# Message from ")
}

/// Whether `kept` is what is held here of a message that read `text`.
pub fn is_of(kept: &str, text: &str) -> bool {
    let cut = kept.strip_suffix('\u{2026}').filter(|start| start.chars().count() == MOST);
    cut.map_or(kept.trim() == text.trim(), |start| text.trim().starts_with(start))
}

fn kept(said: Said) -> Option<Said> {
    let text = said.text.trim();
    let left_out = if said.agent { text == IN_THE_THREAD } else { from_the_board(text) };
    if text.is_empty() || left_out {
        return None;
    }
    let text = match text.char_indices().nth(MOST) {
        Some((cut, _)) => format!("{}\u{2026}", &text[..cut]),
        None => text.to_string(),
    };
    Some(Said { at: said.at, agent: said.agent, text })
}

/// Everything the person typed to a task's agents and what they answered, oldest first. Reads
/// the sessions on the task's record that have grown since the last look.
pub fn sync(store: &Store, id: &str, lookup: Lookup) -> Vec<Spoken> {
    let file = dir(&store.dir).join(format!("{id}.json"));
    let had = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok());
    let mut sessions: BTreeMap<String, Session> = had.unwrap_or_default();
    let before = sessions.clone();
    let front = store.read(id).and_then(|record| record.front);
    // An agent's kept session and the one in its terminal are both the task's.
    let of = |front: &Front, agent: &Agent| [kept_session(agent), in_terminal(front, agent, lookup)];
    let mut on_record: Vec<(String, String)> =
        front.iter().flat_map(|front| front.agents.iter().flat_map(move |agent| of(front, agent))).flatten().collect();
    on_record.extend(front.iter().flat_map(|front| begun_for(front, lookup)));
    on_record.sort();
    on_record.dedup();
    for (kind, session) in &on_record {
        let (kind, session) = (kind.as_str(), session.as_str());
        let Ok(adapter) = lookup(kind) else { continue };
        let Some(file) = file_of(adapter.as_ref(), session) else { continue };
        let size = std::fs::metadata(&file).map_or(0, |meta| meta.len());
        if sessions.get(session).is_some_and(|read| read.size == size && read.shape == SHAPE) {
            continue;
        }
        let said = adapter.said(&file).into_iter().filter_map(kept).collect();
        let (title, name) = (adapter.title().to_string(), adapter.session_name(&file));
        sessions.insert(session.to_string(), Session { shape: SHAPE, kind: kind.to_string(), title, name, size, said });
    }
    // What an older reading kept and this one did not find again is not the task's.
    sessions.retain(|_, read| read.shape == SHAPE);
    if sessions != before
        && std::fs::create_dir_all(dir(&store.dir)).is_ok()
        && let Ok(text) = serde_json::to_string(&sessions)
    {
        let _ = std::fs::write(&file, text);
    }
    in_order(sessions)
}

/// What a task's sessions hold, oldest first.
fn in_order(sessions: BTreeMap<String, Session>) -> Vec<Spoken> {
    let spoken = |session: Session| {
        let Session { kind, title, name, said, .. } = session;
        let one = move |said| Spoken { said, kind: kind.clone(), title: title.clone(), session: name.clone() };
        said.into_iter().map(one).collect::<Vec<_>>()
    };
    let mut all: Vec<Spoken> = sessions.into_values().flat_map(spoken).collect();
    all.sort_by(|a, b| a.said.at.cmp(&b.said.at));
    all.dedup();
    all
}

/// What the last [`sync`] kept of a task, read from its own file. It opens no session,
/// so it is there at once and may lack the newest of a session that has grown since.
pub fn last_read(store_dir: &Path, id: &str) -> Vec<Spoken> {
    let file = dir(store_dir).join(format!("{id}.json"));
    let kept = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok());
    let mut sessions: BTreeMap<String, Session> = kept.unwrap_or_default();
    sessions.retain(|_, read| read.shape == SHAPE);
    in_order(sessions)
}

/// [`sync`] with the agents this machine has.
pub fn of(store: &Store, id: &str) -> Vec<Spoken> {
    sync(store, id, &agents::named)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_board_typed_is_left_out_and_a_long_paste_is_cut() {
        let said = |text: &str| kept(Said { at: "t".into(), agent: false, text: text.into() }).map(|said| said.text);
        assert_eq!(said("  push it  ").as_deref(), Some("push it"));
        assert_eq!(said("Read /s/briefs/t-x.md and follow it exactly. It is your whole brief for task t-x."), None);
        assert_eq!(said("Message from somebody at a command line, sent through Skeinboard: hi"), None);
        assert_eq!(said("[t-x/c3] A comment on src/a.rs:4, from the board's review pane.\n\nWhy?"), None);
        assert_eq!(said(""), None);
        let long = said(&"é".repeat(MOST + 5)).unwrap();
        assert_eq!(long.chars().count(), MOST + 1);
        // What is left of a long paste is still known as that paste.
        assert!(is_of(&long, &"é".repeat(MOST + 5)) && !is_of(&long, "é"));
        assert!(is_of("push it", " push it ") && !is_of("push\u{2026}", "push it"));
    }

    #[test]
    fn an_agents_word_that_it_answered_in_a_thread_is_left_out() {
        let said = |text: &str| kept(Said { at: "t".into(), agent: true, text: text.into() }).map(|said| said.text);
        assert_eq!(said(&format!("{IN_THE_THREAD}\n")), None);
        let more = format!("{IN_THE_THREAD} The tests also fail on main.");
        assert_eq!(said(&more), Some(more.clone()));
    }

    #[test]
    fn a_session_is_read_once_and_kept_after_the_task_moves_to_another() {
        use serde_json::json;
        use skbd_agents::agents::Adapter;
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::at(tmp.path().join("store"));
        let projects = tmp.path().join("claude");
        std::fs::create_dir_all(projects.join("-w")).unwrap();
        let lookup = |_: &str| -> anyhow::Result<Box<dyn Adapter>> {
            Ok(Box::new(skbd_agents::agents::Claude::at(tmp.path().join("claude"))))
        };
        let on = |session: &str| {
            let front = json!({ "id": "t-x", "status": "running", "agents": [{ "session": { "kind": "claude", "id": session } }] });
            store.write("t-x", &serde_json::from_value(front).unwrap(), "").unwrap();
        };
        let typed = |session: &str, at: &str, text: &str| {
            let line = json!({"type":"user","timestamp":at,"origin":{"kind":"human"},"message":{"content":text}});
            std::fs::write(projects.join("-w").join(format!("{session}.jsonl")), line.to_string()).unwrap();
        };
        let (first, second) = ("11111111-2222-4333-8444-555555555555", "22222222-2222-4333-8444-555555555555");
        typed(first, "t1", "push it");
        on(first);
        let texts = |said: Vec<Spoken>| said.into_iter().map(|spoken| spoken.said.text).collect::<Vec<_>>();
        let read = sync(&store, "t-x", &lookup);
        assert_eq!(
            (read[0].kind.as_str(), read[0].title.as_str(), read[0].session.as_deref()),
            ("claude", "Claude", None)
        );
        assert_eq!(texts(read), ["push it"]);

        // The task moves to a new session, and the first one's file goes away.
        std::fs::remove_file(projects.join("-w").join(format!("{first}.jsonl"))).unwrap();
        typed(second, "t2", "now rebase");
        on(second);
        assert_eq!(texts(sync(&store, "t-x", &lookup)), ["push it", "now rebase"]);
    }

    #[test]
    fn the_session_in_an_agents_terminal_is_read_beside_the_one_it_keeps() {
        use serde_json::json;
        use skbd_agents::agents::Adapter;
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::at(tmp.path().join("store"));
        let projects = tmp.path().join("claude").join("-w");
        std::fs::create_dir_all(&projects).unwrap();
        let lookup = |_: &str| -> anyhow::Result<Box<dyn Adapter>> {
            Ok(Box::new(skbd_agents::agents::Claude::at(tmp.path().join("claude"))))
        };
        let typed = |at: &str, text: &str| {
            json!({"type":"user","timestamp":at,"cwd":"/w","origin":{"kind":"human"},"message":{"content":text}})
                .to_string()
        };
        // Ids no other test uses: where a session's file is, is remembered for the whole process.
        let (kept, fresh) = ("55555555-2222-4333-8444-555555555555", "33333333-2222-4333-8444-555555555555");
        std::fs::write(projects.join(format!("{kept}.jsonl")), typed("t1", "push it")).unwrap();
        // A fresh agent took the terminal, and the record still keeps the older session.
        let brief = typed("t2", "Read /s/briefs/t-y.md and follow it exactly. It is your whole brief for task t-y.");
        std::fs::write(projects.join(format!("{fresh}.jsonl")), format!("{brief}\n{}", typed("t3", "fix the nit")))
            .unwrap();
        let opened = chrono::Utc::now() - chrono::Duration::seconds(5);
        let front = json!({ "id": "t-y", "status": "running", "agents": [{
            "mux": { "driver": "builtin", "kind": "claude", "openedAt": opened.to_rfc3339() },
            "session": { "kind": "claude", "id": kept, "cwd": "/w" },
        }] });
        store.write("t-y", &serde_json::from_value(front).unwrap(), "").unwrap();
        let texts: Vec<String> = sync(&store, "t-y", &lookup).into_iter().map(|spoken| spoken.said.text).collect();
        assert_eq!(texts, ["push it", "fix the nit"]);
    }

    #[test]
    fn a_session_begun_for_a_task_is_read_after_its_agent_has_left_the_record() {
        use serde_json::json;
        use skbd_agents::agents::Adapter;
        assert!(names_task("Read /s/briefs/t-z.review.md and follow it exactly.", "t-z"));
        assert!(!names_task("Read /s/briefs/t-z9.md and follow it exactly.", "t-z"));
        assert!(!names_task("Earlier I looked at t-z, whose brief said to follow it exactly.", "t-z"));
        let summary = format!("{} Read /s/briefs/t-z.md and follow it exactly.", "x".repeat(2000));
        assert!(!names_task(&summary, "t-z"), "a long prompt that quotes a brief is not one");

        let tmp = tempfile::tempdir().unwrap();
        let store = Store::at(tmp.path().join("store"));
        let projects = tmp.path().join("claude").join("-w");
        std::fs::create_dir_all(&projects).unwrap();
        let lookup = |_: &str| -> anyhow::Result<Box<dyn Adapter>> {
            Ok(Box::new(skbd_agents::agents::Claude::at(tmp.path().join("claude"))))
        };
        let typed = |at: &str, text: &str| {
            json!({"type":"user","timestamp":at,"cwd":"/w","origin":{"kind":"human"},"message":{"content":text}})
                .to_string()
        };
        let brief =
            typed("t1", "Read /s/briefs/t-z.review.md and follow it exactly. It is your whole brief for task t-z.");
        let gone = "44444444-2222-4333-8444-555555555555";
        std::fs::write(
            projects.join(format!("{gone}.jsonl")),
            format!("{brief}\n{}", typed("t2", "look again at the lock")),
        )
        .unwrap();
        // The record names no agent at all.
        let created = (chrono::Utc::now() - chrono::Duration::seconds(30)).to_rfc3339();
        let front = json!({ "id": "t-z", "status": "pr-open", "created": created });
        store.write("t-z", &serde_json::from_value(front).unwrap(), "").unwrap();
        let texts = || sync(&store, "t-z", &lookup).into_iter().map(|spoken| spoken.said.text).collect::<Vec<_>>();
        assert_eq!(texts(), ["look again at the lock"]);
        assert_eq!(texts(), ["look again at the lock"], "and it is still the task's on the next look");
    }
}

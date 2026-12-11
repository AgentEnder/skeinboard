//! What the person and a task's agents said to each other, read from the agents' own
//! session files and kept in `<store>/said/<task>.json`. A task records only
//! the session each agent is in now, so what was read from an earlier session
//! stays in that file after the task moves on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use skbd_agents::agents::{self, Lookup, Said};
use skbd_store::store::Store;

/// The longest message kept whole. A paste can run to thousands of lines.
const MOST: usize = 4000;
const SHAPE: u8 = 3;

/// What was read from one session, and how big its file was then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Session {
    /// The shape of what was read. A file read by an older shape is read again.
    shape: u8,
    size: u64,
    said: Vec<Said>,
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("said")
}

/// Whether the board typed a message itself: a brief to read, or a message it passed on.
fn from_the_board(text: &str) -> bool {
    let brief = text.starts_with("Read ") && text.contains("/briefs/") && text.contains("follow it exactly");
    brief || text.starts_with("Message from ") || text.starts_with("# Message from ")
}

fn kept(said: Said) -> Option<Said> {
    let text = said.text.trim();
    if text.is_empty() || (!said.agent && from_the_board(text)) {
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
pub fn sync(store: &Store, id: &str, lookup: Lookup) -> Vec<Said> {
    let file = dir(&store.dir).join(format!("{id}.json"));
    let had = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok());
    let mut sessions: BTreeMap<String, Session> = had.unwrap_or_default();
    let before = sessions.clone();
    let record = store.read(id);
    let on_record = record.iter().filter_map(|r| r.front.as_ref()).flat_map(|front| &front.agents);
    for session in on_record.filter_map(|agent| agent.session.as_ref()) {
        let (Some(kind), Some(session)) = (session.kind.as_deref(), session.id.as_deref()) else { continue };
        let Ok(adapter) = lookup(kind) else { continue };
        let Some(transcript) = adapter.transcripts().into_iter().find(|t| t.id == session) else { continue };
        let size = std::fs::metadata(&transcript.file).map_or(0, |meta| meta.len());
        if sessions.get(session).is_some_and(|read| read.size == size && read.shape == SHAPE) {
            continue;
        }
        let said = adapter.said(&transcript.file).into_iter().filter_map(kept).collect();
        sessions.insert(session.to_string(), Session { shape: SHAPE, size, said });
    }
    if sessions != before
        && std::fs::create_dir_all(dir(&store.dir)).is_ok()
        && let Ok(text) = serde_json::to_string(&sessions)
    {
        let _ = std::fs::write(&file, text);
    }
    let mut all: Vec<Said> = sessions.into_values().flat_map(|session| session.said).collect();
    all.sort_by(|a, b| a.at.cmp(&b.at));
    all.dedup();
    all
}

/// [`sync`] with the agents this machine has.
pub fn of(store: &Store, id: &str) -> Vec<Said> {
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
        assert_eq!(said(""), None);
        let long = said(&"é".repeat(MOST + 5)).unwrap();
        assert_eq!(long.chars().count(), MOST + 1);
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
        let texts = |said: Vec<Said>| said.into_iter().map(|said| said.text).collect::<Vec<_>>();
        assert_eq!(texts(sync(&store, "t-x", &lookup)), ["push it"]);

        // The task moves to a new session, and the first one's file goes away.
        std::fs::remove_file(projects.join("-w").join(format!("{first}.jsonl"))).unwrap();
        typed(second, "t2", "now rebase");
        on(second);
        assert_eq!(texts(sync(&store, "t-x", &lookup)), ["push it", "now rebase"]);
    }
}

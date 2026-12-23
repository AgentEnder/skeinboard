//! Adding a link to a task, and which of two tasks stays open when both hold it.

use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};
use skbd_agents::mux::{Driver, Open, Registry};
use skbd_board::comments::{self, Asked, Comment};
use skbd_ops::link::{Linked, link};
use skbd_ops::{Ops, Store, edit};
use skbd_store::model::{Front, MuxBlock};

const ISSUE: &str = "https://github.com/o/r/issues/1";
const PR: &str = "https://github.com/o/r/pull/2";

/// Settings of nobody's, shared by every test.
static HOME: LazyLock<()> = LazyLock::new(|| {
    let dir = tempfile::tempdir().unwrap().keep();
    // SAFETY: the one place the variables are set, before any test has read them.
    unsafe {
        std::env::set_var("HOME", &dir);
        std::env::set_var("SKBD_DIR", dir.join("store"));
        std::env::set_var("SKBD_NO_DAEMON", "1");
    }
});

/// A multiplexer whose live panes are the ones listed.
struct Panes(Mutex<Vec<&'static str>>);

impl Driver for Panes {
    fn name(&self) -> &str {
        "herdr"
    }
    fn available(&self) -> bool {
        true
    }
    fn list(&self) -> Vec<Value> {
        Vec::new()
    }
    fn status(&self, block: &MuxBlock, _rows: &[Value]) -> Option<String> {
        let live = self.0.lock().unwrap();
        block.field("paneId").is_some_and(|pane| live.contains(&pane)).then(|| "idle".to_string())
    }
    fn open(&self, _what: &Open) -> anyhow::Result<MuxBlock> {
        anyhow::bail!("nothing opens here")
    }
    fn send(&self, _block: &MuxBlock, _prompt: &str) -> anyhow::Result<()> {
        anyhow::bail!("nobody is told")
    }
    fn rename(&self, _block: &MuxBlock, _label: &str) -> anyhow::Result<bool> {
        Ok(false)
    }
    fn focus(&self, _block: &MuxBlock) -> anyhow::Result<bool> {
        Ok(false)
    }
    fn where_(&self, _block: &MuxBlock) -> anyhow::Result<String> {
        Ok("a pane".to_string())
    }
    fn here(&self) -> anyhow::Result<MuxBlock> {
        anyhow::bail!("not in a pane")
    }
    fn close(&self, _block: &MuxBlock) -> anyhow::Result<bool> {
        panic!("a merge closes no terminal")
    }
}

struct Bench {
    ops: Ops,
    _dir: tempfile::TempDir,
}

impl Bench {
    /// `t-1` with an issue and `t-2` with a PR, each with the fields given, and these panes live.
    fn new(one: Value, two: Value, live: &[&'static str]) -> Self {
        LazyLock::force(&HOME);
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let registry = Registry::at(store.clone()).with_driver(Arc::new(Panes(Mutex::new(live.to_vec()))));
        let bench = Bench { ops: Ops::with(store, registry), _dir: dir };
        let issue = json!({ "ref": "github:o/r#1", "kind": "issue", "url": ISSUE, "state": "open" });
        let pr = json!({ "ref": "github:o/r#2", "kind": "pr", "url": PR, "state": "open" });
        bench.keep("t-1", "triaged", issue, one);
        bench.keep("t-2", "pr-open", pr, two);
        bench
    }

    fn keep(&self, id: &str, status: &str, held: Value, more: Value) {
        let mut front = json!({ "id": id, "title": id, "status": status, "refs": [held] });
        front.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let front: Front = serde_json::from_value(front).unwrap();
        self.ops.store.write(id, &front, &format!("notes of {id}")).unwrap();
    }

    fn front(&self, id: &str) -> Front {
        self.ops.store.read(id).unwrap().front.unwrap()
    }

    /// Link the PR to the issue's task, and give the task that stays and the one that closed.
    fn merged(&self) -> (String, String) {
        match link(&self.ops, "t-1", PR).unwrap() {
            Linked::Merged { id, closed, .. } => (id, closed),
            other => panic!("expected a merge, got {other:?}"),
        }
    }
}

fn agent(pane: &str) -> Value {
    json!([{ "mux": { "driver": "herdr", "paneId": pane } }])
}

fn pair(stays: &str, closed: &str) -> (String, String) {
    (stays.to_string(), closed.to_string())
}

#[test]
fn the_task_the_link_is_added_to_stays_when_nothing_tells_them_apart() {
    let bench = Bench::new(json!({}), json!({ "note": "from two" }), &[]);
    assert_eq!(bench.merged(), pair("t-1", "t-2"));
    let kept = bench.front("t-1");
    assert_eq!(kept.ref_keys(), ["github:o/r#1", "github:o/r#2"]);
    assert_eq!(kept.joined, ["github:o/r#2"], "so a sweep keeps it here");
    assert_eq!(kept.note.as_deref(), Some("from two"));
    let body = bench.ops.store.read("t-1").unwrap().body;
    assert!(body.contains("notes of t-1") && body.contains("## merged t-2\n\nnotes of t-2"), "{body}");
    let gone = bench.front("t-2");
    assert_eq!((gone.status.as_str(), gone.note.as_deref()), ("dismissed", Some("merged into t-1")));
    assert!(gone.refs.is_empty());
}

#[test]
fn a_task_with_a_live_agent_is_never_the_one_closed() {
    // The other task has a worktree and an agent that is gone.
    let one = json!({ "worktree": "/w/one", "agents": agent("gone") });
    let bench = Bench::new(one, json!({ "agents": agent("live") }), &["live"]);
    assert_eq!(bench.merged(), pair("t-2", "t-1"));
    let kept = bench.front("t-2");
    let panes: Vec<_> = kept.blocks().filter_map(|block| block.field("paneId")).collect();
    assert_eq!(panes, ["live", "gone"], "the live agent still leads");
    assert_eq!(kept.worktree.as_deref(), Some("/w/one"));
    assert_eq!(kept.status, "pr-open");

    // A finished task whose agent is still open stays too, and is open again.
    let bench = Bench::new(json!({}), json!({ "status": "done", "agents": agent("live") }), &["live"]);
    assert_eq!(bench.merged(), pair("t-2", "t-1"));
    assert_eq!(bench.front("t-2").status, "triaged");
}

#[test]
fn a_task_claimed_by_an_agent_the_board_cannot_see_stays() {
    let bench = Bench::new(json!({ "worktree": "/w/one" }), json!({ "status": "running" }), &[]);
    assert_eq!(bench.merged(), pair("t-2", "t-1"));
    assert_eq!(bench.front("t-2").status, "running");
}

#[test]
fn two_tasks_with_agents_at_work_are_both_left_alone() {
    let bench = Bench::new(json!({ "agents": agent("a") }), json!({ "agents": agent("b") }), &["a", "b"]);
    let before = (bench.front("t-1"), bench.front("t-2"));
    let refused = link(&bench.ops, "t-1", PR).unwrap_err().to_string();
    assert!(refused.contains("t-1 and t-2 each have an agent"), "{refused}");
    assert_eq!((bench.front("t-1"), bench.front("t-2")), before);
}

#[test]
fn the_closed_task_leaves_nothing_for_a_sweep_to_clean_up() {
    let trees = |at: &str| json!({ "worktree": at, "branch": at.trim_start_matches("/w/") });
    let mut two = trees("/w/two");
    two["agents"] = json!([{ "session": { "kind": "claude", "id": "s-2" } }]);
    two["repos"] = json!(["o/r"]);
    let bench = Bench::new(trees("/w/one"), two, &[]);
    assert_eq!(bench.merged(), pair("t-2", "t-1"), "the one with a session to resume");
    let kept = bench.front("t-2");
    assert_eq!((kept.worktree.as_deref(), kept.branch.as_deref()), (Some("/w/two"), Some("two")));
    let both = json!([{ "repo": "o/r", "path": "/w/two" }, { "repo": "o/r", "path": "/w/one" }]);
    assert_eq!(json!(kept.worktrees), both);
    let gone = bench.front("t-1");
    assert!(gone.agents.is_empty() && gone.worktree.is_none() && gone.worktrees.is_empty() && gone.branch.is_none());
}

#[test]
fn comments_go_with_the_task_and_still_name_their_agent() {
    let bench = Bench::new(json!({ "agents": agent("live") }), json!({ "agents": agent("gone") }), &["live"]);
    let dir = &bench.ops.store.dir;
    let write = |task: &str, text: &str| {
        let asked = Some(Asked { who: Some(0), ..Asked::default() });
        comments::change(dir, task, |book| {
            let id = book.next_id();
            book.comments.push(Comment { id, text: text.into(), asked, ..Comment::default() });
            Ok(())
        })
        .unwrap();
    };
    write("t-1", "mine");
    write("t-2", "theirs");
    bench.merged();
    let book = comments::read(dir, "t-1").unwrap();
    let said: Vec<_> = book
        .comments
        .iter()
        .map(|c| (c.id.as_str(), c.text.as_str(), c.asked.as_ref().and_then(|asked| asked.who)))
        .collect();
    assert_eq!(said, [("c1", "mine", Some(0)), ("c2", "theirs", Some(1))]);
    assert!(comments::read(dir, "t-2").unwrap().comments.is_empty());
}

#[test]
fn a_link_nobody_holds_is_added_and_one_no_provider_knows_is_kept() {
    let bench = Bench::new(json!({}), json!({}), &[]);
    let ticket = "https://linear.app/acme/issue/ENG-7/slow";
    let added = link(&bench.ops, "t-1", ticket).unwrap();
    assert_eq!(added, Linked::Added { id: "t-1".into(), r#ref: "linear:ENG-7".into() });
    assert_eq!(bench.front("t-1").joined, ["linear:ENG-7"]);
    assert!(link(&bench.ops, "t-1", ticket).unwrap_err().to_string().contains("already holds"));

    let doc = "https://example.com/notes?a=1";
    link(&bench.ops, "t-1", doc).unwrap();
    link(&bench.ops, "t-1", doc).unwrap();
    assert_eq!(bench.front("t-1").links, [doc], "once");
    assert!(link(&bench.ops, "t-1", "some words").unwrap_err().to_string().contains("not a link"));

    // A merge takes them along, and they can be taken off again.
    assert_eq!(bench.merged(), pair("t-1", "t-2"));
    assert_eq!(bench.front("t-1").links, [doc]);
    edit::detach(&bench.ops, "t-1", doc).unwrap();
    assert!(bench.front("t-1").links.is_empty());
}

#[test]
fn a_ref_on_several_other_tasks_merges_with_none() {
    let bench = Bench::new(json!({}), json!({}), &[]);
    let pr = json!({ "ref": "github:o/r#2", "kind": "pr", "url": PR, "state": "open" });
    bench.keep("t-3", "pr-open", pr, json!({}));
    let refused = link(&bench.ops, "t-1", PR).unwrap_err().to_string();
    assert!(refused.contains("is on 2 tasks: "), "{refused}");
    assert_eq!(bench.front("t-1").ref_keys(), ["github:o/r#1"]);
}

#[test]
fn a_link_split_off_by_hand_is_followed_again_once_it_is_added_back() {
    let bench = Bench::new(json!({}), json!({}), &[]);
    let pair = ("github:o/r#2".to_string(), "github:o/r#1".to_string());
    let other = ("github:o/r#1".to_string(), "github:o/r#9".to_string());
    bench.ops.store.keep_apart(&[pair, other]).unwrap();
    bench.merged();
    let apart = bench.ops.store.apart();
    assert!(!apart.contains("github:o/r#1 github:o/r#2") && apart.contains("github:o/r#1 github:o/r#9"));
}

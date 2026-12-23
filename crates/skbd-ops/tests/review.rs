//! A review of a task's changes from start to finish, against a real git
//! repository, a `gh` that is a script and a multiplexer that keeps what it is told.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};
use skbd_agents::mux::{Driver, Open, Registry};
use skbd_ops::changes::{self, Subject, Version};
use skbd_ops::comments::{self, Answer, Asked, By, Comment, Finding, Place, Side};
use skbd_ops::posting::{self, Event, Way};
use skbd_ops::{Ops, Store};
use skbd_store::model::{Front, MuxBlock};
use skbd_worktrees::changes as git;

const PR: &str = "github:o/r#7";

/// Settings and programs every test shares. Each test's store and repository are its own.
static WORLD: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = tempfile::tempdir().unwrap().keep();
    let checkouts = dir.join("repos");
    std::fs::create_dir_all(&checkouts).unwrap();
    let gh = dir.join("gh");
    // It answers from the files in the directory it is told of, and keeps what it was asked.
    let script = r#"#!/bin/sh
printf '%s\n--\n' "$*" >> "$FAKE_GH/asked"
case "$*" in
  *submitPullRequestReview*) echo '{"data":{}}' ;;
  *addPullRequestReviewThreadReply*) echo '{"data":{}}' ;;
  *"addPullRequestReviewThread("*) echo '{"data":{"t0":{"thread":{"id":"T0"}},"t1":{"thread":{"id":"T1"}}}}' ;;
  *"addPullRequestReview("*) echo '{"data":{"addPullRequestReview":{"pullRequestReview":{"id":"PRR","url":"https://x/r"}}}}' ;;
  *resolveReviewThread*) echo '{"data":{}}' ;;
  *"headRefOid state"*) cat "$FAKE_GH/pull" ;;
  *reviewThreads*) cat "$FAKE_GH/threads" ;;
  "pr create"*) echo 'https://github.com/o/r/pull/9' ;;
  *) echo '{"data":{}}' ;;
esac
"#;
    std::fs::write(&gh, script).unwrap();
    assert!(Command::new("chmod").arg("755").arg(&gh).status().unwrap().success());
    // SAFETY: the one place the variables are set, before any test has read them.
    unsafe {
        std::env::set_var("HOME", &dir);
        std::env::set_var("SKBD_DIR", dir.join("store"));
        std::env::set_var("SKBD_NO_DAEMON", "1");
        std::env::set_var("SKBD_MUX", "herdr");
        std::env::set_var("SKBD_GH_BIN", &gh);
        std::env::set_var("FAKE_GH", dir.join("answers"));
        std::env::set_var("SKBD_REPOS_DIR", &checkouts);
        std::env::set_var("ISSUE_WORKTREE_ROOT", dir.join("trees"));
        std::env::set_var("GIT_CONFIG_GLOBAL", dir.join("gitconfig"));
    }
    std::fs::write(dir.join("gitconfig"), "[user]\nname = t\nemail = t@example.com\n[init]\ndefaultBranch = main\n")
        .unwrap();
    dir
});

/// One review at a time, because the checkout's place on disk is a setting.
static TURN: Mutex<()> = Mutex::new(());

/// A multiplexer with one agent in it, whose status a test sets.
#[derive(Default)]
struct Fake {
    status: Mutex<Option<String>>,
    told: Mutex<Vec<String>>,
}

impl Driver for Fake {
    fn name(&self) -> &str {
        "herdr"
    }
    fn available(&self) -> bool {
        true
    }
    fn list(&self) -> Vec<Value> {
        Vec::new()
    }
    fn status(&self, _block: &MuxBlock, _rows: &[Value]) -> Option<String> {
        self.status.lock().unwrap().clone()
    }
    fn open(&self, _what: &Open) -> anyhow::Result<MuxBlock> {
        anyhow::bail!("nothing opens here")
    }
    fn send(&self, _block: &MuxBlock, prompt: &str) -> anyhow::Result<()> {
        // A slow terminal gives two senders time to cross.
        std::thread::sleep(std::time::Duration::from_millis(5));
        self.told.lock().unwrap().push(prompt.to_string());
        Ok(())
    }
    fn rename(&self, _block: &MuxBlock, _label: &str) -> anyhow::Result<bool> {
        Ok(true)
    }
    fn focus(&self, _block: &MuxBlock) -> anyhow::Result<bool> {
        Ok(true)
    }
    fn close(&self, _block: &MuxBlock) -> anyhow::Result<bool> {
        Ok(true)
    }
    fn where_(&self, _block: &MuxBlock) -> anyhow::Result<String> {
        Ok("a pane".to_string())
    }
    fn here(&self) -> anyhow::Result<MuxBlock> {
        anyhow::bail!("not in a pane")
    }
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let done = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

struct Bench {
    _turn: std::sync::MutexGuard<'static, ()>,
    ops: Ops,
    mux: Arc<Fake>,
    origin: PathBuf,
    tree: PathBuf,
    answers: PathBuf,
}

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";

impl Bench {
    /// A task `t-7` with pull request 7 of `o/r`, whose branch changes line 2 of `a.txt`.
    fn new(pr: Value) -> Bench {
        let world = &*WORLD;
        let turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for dir in ["repos", "trees", "answers", "store", "origin"] {
            let _ = std::fs::remove_dir_all(world.join(dir));
            std::fs::create_dir_all(world.join(dir)).unwrap();
        }
        let (origin, tree) = (world.join("origin/r"), world.join("repos/r"));
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), BASE).unwrap();
        std::fs::write(origin.join("other.txt"), "other\n").unwrap();
        sh(&origin, &["add", "-A"]);
        sh(&origin, &["commit", "-q", "-m", "base"]);
        sh(&origin, &["checkout", "-q", "-b", "work"]);
        std::fs::write(origin.join("a.txt"), BASE.replace("two", "TWO")).unwrap();
        sh(&origin, &["commit", "-q", "-am", "work"]);
        sh(&origin, &["update-ref", "refs/pull/7/head", "HEAD"]);
        sh(&origin, &["checkout", "-q", "main"]);
        sh(world, &["clone", "-q", &origin.to_string_lossy(), &tree.to_string_lossy()]);

        let store = Store::at(world.join("store"));
        let mux = Arc::new(Fake { status: Mutex::new(Some("idle".into())), ..Fake::default() });
        let registry = Registry::at(store.clone()).with_driver(mux.clone()).with_spawning(true);
        let ops = Ops::with(store, registry);
        let mut fields = json!({
            "ref": PR, "kind": "pr", "state": "open", "url": "https://github.com/o/r/pull/7",
            "headRefName": "work", "baseRefName": "main", "lastCommitAt": "2026-01-01T00:00:00Z",
        });
        fields.as_object_mut().unwrap().extend(pr.as_object().unwrap().clone());
        let front: Front = serde_json::from_value(json!({
            "id": "t-7", "title": "Seven", "status": "pr-open", "refs": [fields],
            "agents": [{ "mux": { "driver": "herdr", "kind": "claude", "paneId": "p" } }],
        }))
        .unwrap();
        ops.store.write("t-7", &front, "").unwrap();
        let bench = Bench { _turn: turn, ops, mux, origin, tree, answers: world.join("answers") };
        bench.pull_is_at(&bench.head());
        bench.threads(json!([]));
        bench
    }

    fn head(&self) -> String {
        sh(&self.origin, &["rev-parse", "refs/pull/7/head"])
    }

    fn pull_is_at(&self, sha: &str) {
        let pull =
            json!({ "data": { "repository": { "pullRequest": { "id": "PR", "headRefOid": sha, "state": "OPEN" } } } });
        std::fs::write(self.answers.join("pull"), pull.to_string()).unwrap();
    }

    fn threads(&self, nodes: Value) {
        let pull = json!({
            "headRefOid": self.head(), "headRefName": "work", "headRepository": { "nameWithOwner": "o/r" },
            "reviewThreads": { "pageInfo": { "hasNextPage": false }, "nodes": nodes },
        });
        let answer = json!({ "data": { "viewer": { "login": "me" }, "repository": { "pullRequest": pull } } });
        std::fs::write(self.answers.join("threads"), answer.to_string()).unwrap();
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.answers.join("asked")).unwrap_or_default()
    }

    fn subject(&self) -> Subject {
        let subject = changes::subject(&self.ops, "t-7", None).unwrap();
        subject.fetch_if_stale().unwrap();
        subject
    }

    fn comment(&self, version: Version, at: &str, comment: Comment) -> String {
        let subject = self.subject();
        let place = Place { side: comment.place.side, ..comments::parse_place(at) };
        comments::add(&self.ops, "t-7", &subject.span(version).unwrap(), Comment { place, ..comment }).unwrap()
    }

    fn get(&self, id: &str) -> Comment {
        comments::read(&self.ops.store.dir, "t-7").unwrap().find(id).unwrap().clone()
    }

    fn told(&self) -> Vec<String> {
        self.mux.told.lock().unwrap().clone()
    }

    fn agent_is(&self, status: Option<&str>) {
        *self.mux.status.lock().unwrap() = status.map(str::to_string);
    }
}

fn says(text: &str) -> Comment {
    Comment { text: text.into(), ..Comment::default() }
}

fn asks(text: &str) -> Comment {
    Comment { asked: Some(Asked::default()), ..says(text) }
}

fn held(text: &str) -> Comment {
    Comment { in_review: true, ..says(text) }
}

#[test]
fn a_pull_request_with_no_worktree_is_read_and_none_is_made() {
    let bench = Bench::new(json!({ "theirs": true }));
    let subject = bench.subject();
    assert_eq!((subject.name().as_str(), subject.theirs()), ("r#7", true));
    assert_eq!(subject.place.worktree, None);
    let files = changes::files(&subject, Version::Pushed).unwrap();
    assert_eq!(files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["a.txt"]);
    assert_eq!(sh(&bench.tree, &["worktree", "list"]).lines().count(), 1);
    assert!(changes::readable(&bench.ops.must_read(Some("t-7")).unwrap().front));
}

#[test]
fn comments_reach_the_agent_whole_and_in_order_however_they_are_sent() {
    let bench = Bench::new(json!({}));
    let ids: Vec<String> = (1..=6)
        .map(|n| bench.comment(Version::Pushed, "a.txt:2-3", asks(&format!("Line one of {n}\nline two of {n}"))))
        .collect();
    bench.agent_is(Some("working"));
    let store = bench.ops.store.clone();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let (store, mux) = (store.clone(), bench.mux.clone());
            scope.spawn(move || {
                let registry = Registry::at(store.clone()).with_driver(mux).with_spawning(true);
                comments::send(&Ops::with(store, registry), "t-7").unwrap()
            });
        }
    });
    let told = bench.told();
    assert_eq!(told.len(), 6, "each is sent once");
    for (n, (text, id)) in told.iter().zip(&ids).enumerate() {
        let n = n + 1;
        assert!(text.starts_with(&format!("[t-7/{id}] A comment on a.txt:2-3")), "{text}");
        assert!(text.contains("> TWO\n> three"), "{text}");
        assert!(text.contains(&format!("Line one of {n}\nline two of {n}")), "{text}");
        assert!(text.contains(&format!("skbd reply t-7/{id} ")), "{text}");
        assert!(text.contains(skbd_ops::said::IN_THE_THREAD), "{text}");
    }
    assert!(bench.get(&ids[0]).asked.unwrap().sent_at.is_some());
}

#[test]
fn a_comment_waits_for_a_blocked_agent_and_for_one_that_is_turned_off() {
    let bench = Bench::new(json!({}));
    let id = bench.comment(Version::Pushed, "a.txt:2", asks("Why?"));
    bench.agent_is(Some("blocked"));
    assert!(comments::send(&bench.ops, "t-7").unwrap().waits.unwrap().contains("waiting on an answer"));
    comments::set_agent(&bench.ops, "t-7", false).unwrap();
    bench.agent_is(Some("idle"));
    assert!(comments::send(&bench.ops, "t-7").unwrap().waits.unwrap().contains("turned off"));
    assert!(bench.told().is_empty());
    comments::set_agent(&bench.ops, "t-7", true).unwrap();
    assert_eq!(comments::send(&bench.ops, "t-7").unwrap().sent, 1);
    assert!(bench.get(&id).asked.unwrap().sent_at.is_some());
}

#[test]
fn an_agent_answers_in_the_thread_and_its_commit_is_the_comments() {
    let bench = Bench::new(json!({}));
    let id = bench.comment(Version::Pushed, "a.txt:2", asks("Lower case, please."));
    let tree = changes::worktree_for(&bench.ops, &bench.subject()).unwrap();
    std::fs::write(tree.join("a.txt"), BASE).unwrap();
    sh(&tree, &["commit", "-q", "-am", "Lower case"]);
    let sha = sh(&tree, &["rev-parse", "HEAD"]);
    let answer = Answer { to: format!("t-7/{id}"), text: "Done.".into(), addressed: true, ..Answer::default() };
    comments::answer(&bench.ops, &answer).unwrap();
    let had = bench.get(&id);
    assert_eq!(had.commits, [sha.as_str()]);
    assert_eq!(had.addressed.unwrap().commit.as_deref(), Some(sha.as_str()));
    assert!(matches!(&had.replies[0].by, By::Agent(_)));
    assert!(bench.get(&id).unread() && !had.resolved_at.is_some(), "only the person resolves");

    // More from the person opens it again, and its commit can still be undone.
    comments::reply(&bench.ops, "t-7", &id, "The heading too.", Some(Asked::default()), false).unwrap();
    assert!(bench.get(&id).addressed.is_none());
    assert_eq!(bench.get(&id).commits, [sha.as_str()]);
    comments::answer(&bench.ops, &answer).unwrap();
    assert!(bench.get(&id).addressed.is_some(), "the agent can say so again");

    // The next commit goes to the next comment.
    std::fs::write(tree.join("other.txt"), "more\n").unwrap();
    sh(&tree, &["commit", "-q", "-am", "More"]);
    let second = bench.comment(Version::Local, "other.txt:1", asks("More."));
    comments::answer(&bench.ops, &Answer { to: format!("t-7/{second}"), addressed: true, ..Answer::default() })
        .unwrap();
    assert_eq!(bench.get(&second).commits, [sh(&tree, &["rev-parse", "HEAD"])]);

    // Undoing the first leaves the second.
    comments::undo(&bench.ops, &bench.subject(), &id).unwrap();
    assert!(std::fs::read_to_string(tree.join("a.txt")).unwrap().contains("TWO"));
    assert_eq!(std::fs::read_to_string(tree.join("other.txt")).unwrap(), "more\n");
    assert!(bench.get(&id).addressed.is_none());

    let book = comments::read(&bench.ops.store.dir, "t-7").unwrap();
    assert!(git::only_unpushed(&tree, &book.commits), "every commit here was made for a comment");
    let card = || {
        let board = skbd_ops::view::board_view(&bench.ops, true);
        let cards = board["groups"].as_object().unwrap().values().flat_map(|lane| lane.as_array().unwrap());
        cards.clone().find(|card| card["id"] == "t-7").unwrap().clone()
    };
    let waits = card();
    assert_eq!(waits["status"], "pr-open", "commits that wait for a push strand nothing: {waits}");
    assert!(waits["reasons"].to_string().contains("wait for a push"), "{waits}");
    changes::push(&bench.ops, &bench.subject()).unwrap();
    assert_eq!(sh(&bench.origin, &["rev-parse", "work"]), sh(&tree, &["rev-parse", "HEAD"]));
    assert!(!bench.subject().place.standing().unwrap().ahead());
}

#[test]
fn a_suggested_edit_is_applied_as_one_commit_unless_an_agent_is_working() {
    let bench = Bench::new(json!({}));
    let suggestion = Some("2".to_string());
    let id = bench.comment(Version::Pushed, "a.txt:2", Comment { suggestion, ..says("Use a digit") });
    bench.agent_is(Some("working"));
    let refused = comments::apply(&bench.ops, &bench.subject(), &id).unwrap_err().to_string();
    assert!(refused.contains("is working"), "{refused}");
    bench.agent_is(Some("idle"));
    let sha = comments::apply(&bench.ops, &bench.subject(), &id).unwrap();
    let tree = bench.subject().place.worktree.unwrap();
    assert!(std::fs::read_to_string(tree.join("a.txt")).unwrap().starts_with("one\n2\nthree\n"));
    assert_eq!(sh(&tree, &["log", "-1", "--format=%s"]), "Use a digit");
    assert_eq!(bench.get(&id).commits, [sha]);

    // A file that was renamed since is changed under the name it has now.
    let id = bench.comment(Version::Local, "a.txt:3", Comment { suggestion: Some("3".into()), ..says("And here") });
    sh(&tree, &["mv", "a.txt", "b.txt"]);
    sh(&tree, &["commit", "-q", "-m", "A better name"]);
    comments::apply(&bench.ops, &bench.subject(), &id).unwrap();
    assert!(std::fs::read_to_string(tree.join("b.txt")).unwrap().starts_with("one\n2\n3\n"));
    assert!(!tree.join("a.txt").exists());

    let read_only = Bench::new_after(bench, json!({ "theirs": true, "readOnly": true }));
    let id = read_only.comment(Version::Pushed, "a.txt:2", Comment { suggestion: Some("2".into()), ..says("x") });
    assert!(comments::apply(&read_only.ops, &read_only.subject(), &id).unwrap_err().to_string().contains("no push"));
    let asked = read_only.comment(Version::Pushed, "a.txt:2", asks("Change it"));
    comments::send(&read_only.ops, "t-7").unwrap();
    let told = read_only.told().join("\n");
    assert!(told.contains(&asked) && told.contains("change nothing"), "{told}");
}

impl Bench {
    /// A fresh bench once `old` has let go of its turn.
    fn new_after(old: Bench, pr: Value) -> Bench {
        drop(old);
        Bench::new(pr)
    }
}

#[test]
fn the_pending_review_goes_out_as_one_and_says_what_it_leaves_out() {
    let bench = Bench::new(json!({ "theirs": true }));
    let file = |at: &str, text: &str| {
        let finding = Finding { task: "t-7".into(), at: at.into(), text: text.into(), ..Finding::default() };
        comments::find(&bench.ops, &finding)
    };
    let kept = file("a.txt:2", "It shouts").unwrap();
    let left = file("a.txt:3", "Spacing").unwrap();
    let closed = file("a.txt:4", "Wrong").unwrap();
    assert!(file("a.txt:99", "Nowhere").unwrap_err().to_string().contains("has 12 lines"));
    assert!(file("nope.txt:1", "Nowhere").is_err());
    let short = |name: &str| name.split('/').next_back().unwrap().to_string();
    comments::resolve(&bench.ops, "t-7", &short(&closed), true).unwrap();
    comments::edit(&bench.ops, "t-7", &short(&kept), |had| {
        had.in_review = true;
        had.review_text = Some("Please do not shout.".into());
    })
    .unwrap();
    let inline = bench.comment(Version::Pushed, "a.txt:1-2", held("Both of these"));
    let far = bench.comment(Version::Pushed, "a.txt:12", held("Far from any change"));
    let whole = bench.comment(Version::Pushed, "other.txt", held("Not in the diff"));

    let subject = bench.subject();
    let plan = posting::plan(&bench.ops, &subject).unwrap();
    let way = |id: &str| plan.comments.iter().find(|out| out.comment.id == id).unwrap().way.clone();
    assert_eq!(way(&inline), Way::Inline { path: "a.txt".into(), lines: Some((1, 2)), old_side: false });
    assert_eq!((way(&far), way(&whole)), (Way::Summary, Way::Summary));
    assert_eq!(plan.left_out.iter().map(|had| had.id.clone()).collect::<Vec<_>>(), [short(&left)]);
    assert_eq!(plan.resolved.len(), 1);

    let posted = posting::post(&bench.ops, &subject, Event::RequestChanges, "Nearly there.").unwrap();
    assert_eq!((posted.count, posted.held), (4, 0));
    let asked = bench.asked();
    assert!(asked.contains("Please do not shout.") && !asked.contains("It shouts"), "the edited text goes out");
    assert!(
        asked.contains("body=Nearly there.\n\n**`a.txt:12`**\n\nFar from any change\n\n**`other.txt`**"),
        "{asked}"
    );
    assert!(!asked.contains("Spacing"), "a finding that was not added stays here");
    assert_eq!(bench.get(&short(&kept)).thread.unwrap().id, "T0");
    let after = posting::plan(&bench.ops, &subject).unwrap();
    assert_eq!(after.count(), 0, "nothing is posted twice");
    let front = bench.ops.must_read(Some("t-7")).unwrap().front;
    assert!(front.refs[0].my_review_at.is_some());
}

#[test]
fn a_comment_on_code_that_is_not_pushed_is_held() {
    let bench = Bench::new(json!({}));
    let tree = changes::worktree_for(&bench.ops, &bench.subject()).unwrap();
    std::fs::write(tree.join("a.txt"), BASE.replace("two", "Two and a half")).unwrap();
    let id = bench.comment(Version::Local, "a.txt:2", held("Half?"));
    let subject = bench.subject();
    assert_eq!(subject.opens_on(&subject.place.standing().unwrap()), Version::Local);
    let plan = posting::plan(&bench.ops, &subject).unwrap();
    assert_eq!((plan.comments[0].comment.id.as_str(), &plan.comments[0].way), (id.as_str(), &Way::Held));
    assert_eq!(plan.count(), 0);
    assert!(posting::post(&bench.ops, &subject, Event::Comment, "").is_err());
    let own = posting::post(&bench.ops, &subject, Event::Approve, "ok").unwrap_err().to_string();
    assert!(own.contains("your own pull request"));
}

#[test]
fn a_review_is_not_posted_on_commits_nobody_read() {
    let bench = Bench::new(json!({ "theirs": true }));
    bench.comment(Version::Pushed, "a.txt:2", held("Hm"));
    let subject = bench.subject();
    bench.pull_is_at(&"f".repeat(40));
    let refused = posting::post(&bench.ops, &subject, Event::Comment, "").unwrap_err().to_string();
    assert!(refused.contains("was pushed since"), "{refused}");
    assert_eq!(posting::plan(&bench.ops, &subject).unwrap().count(), 1, "the review is still pending");
}

fn thread(id: &str, line: Value, resolved: bool, said: Value) -> Value {
    json!({ "id": id, "path": "a.txt", "line": line, "startLine": null, "originalLine": 2, "diffSide": "RIGHT",
        "subjectType": "LINE", "isResolved": resolved, "isOutdated": line.is_null(), "comments": { "nodes": said } })
}

fn said(id: &str, who: &str, body: &str) -> Value {
    json!({ "id": id, "url": "https://x", "createdAt": format!("2026-01-0{}T00:00:00Z", &id[1..]), "body": body,
        "author": { "login": who }, "originalCommit": { "oid": "0".repeat(40) } })
}

#[test]
fn githubs_threads_are_read_answered_and_resolved_here() {
    let bench = Bench::new(json!({ "theirs": true }));
    let first = json!([
        thread("TA", json!(2), false, json!([said("C1", "rev", "Why loud?")])),
        thread("TB", Value::Null, true, json!([said("C2", "rev", "Old")])),
    ]);
    bench.threads(first);
    posting::sync(&bench.ops, &bench.subject()).unwrap();
    let book = comments::read(&bench.ops.store.dir, "t-7").unwrap();
    let [open, old] = &book.comments[..] else { panic!("two threads: {book:?}") };
    assert_eq!((open.place.lines, open.place.quote.as_str()), (Some((2, 2)), "TWO"));
    assert_eq!((&open.by, open.place.side), (&By::Github("rev".into()), Side::New));
    assert!(old.resolved() && old.thread.as_ref().unwrap().outdated);

    // Reading again changes nothing, and a reply waits with the pending review.
    posting::sync(&bench.ops, &bench.subject()).unwrap();
    assert_eq!(comments::read(&bench.ops.store.dir, "t-7").unwrap(), book);
    comments::reply(&bench.ops, "t-7", &open.id, "It is a heading.", None, true).unwrap();
    assert!(!bench.asked().contains("It is a heading."));
    bench.comment(Version::Pushed, "a.txt:2", held("And another thing"));
    posting::post(&bench.ops, &bench.subject(), Event::Comment, "").unwrap();
    let asked = bench.asked();
    let of = |what: &str| asked.split("\n--\n").find(|call| call.contains(what)).unwrap().to_string();
    assert!(of("addPullRequestReviewThreadReply").contains("pullRequestReviewId: \"PRR\""));
    assert!(of("addPullRequestReviewThread(").contains("pullRequestReviewId: \"PRR\""), "both are in one review");

    // It comes back from GitHub as the reply that was sent, and not as a second one.
    let answered = json!([said("C1", "rev", "Why loud?"), said("C3", "me", "It is a heading.")]);
    bench.threads(json!([thread("TA", json!(2), false, answered)]));
    posting::sync(&bench.ops, &bench.subject()).unwrap();
    let had = bench.get(&open.id);
    assert_eq!(had.replies.len(), 1);
    assert_eq!(had.replies[0].github.as_deref(), Some("C3"));
    assert!(comments::read(&bench.ops.store.dir, "t-7").unwrap().find(&old.id).is_none(), "a deleted thread goes");

    comments::resolve(&bench.ops, "t-7", &open.id, true).unwrap();
    assert!(bench.asked().contains("threadId: \"TA\""));
    assert!(bench.get(&open.id).resolved());
}

#[test]
fn a_task_with_no_pull_request_gets_one_from_its_worktree() {
    let bench = Bench::new(json!({}));
    let tree = changes::worktree_for(&bench.ops, &bench.subject()).unwrap();
    let mut front = bench.ops.must_read(Some("t-7")).unwrap().front;
    front.refs.clear();
    front.repos = vec!["o/r".into()];
    front.worktree = Some(tree.to_string_lossy().into_owned());
    bench.ops.store.write("t-7", &front, "").unwrap();
    let subject = bench.subject();
    assert_eq!((subject.key().as_str(), subject.pr.is_none()), ("o/r", true));
    assert_eq!(posting::proposed(&bench.ops, &subject).unwrap().0, "work");
    posting::propose(&bench.ops, "t-7", "Shout the second line", "Because.").unwrap();
    assert_eq!(posting::proposed(&bench.ops, &subject).unwrap().0, "Shout the second line");
    let url = posting::create_pr(&bench.ops, &subject, "Shout", "Because.", true).unwrap();
    assert_eq!(url, "https://github.com/o/r/pull/9");
    let asked = bench.asked();
    assert!(
        asked.contains("pr create --repo o/r --head work --base main --title Shout --body Because. --draft"),
        "{asked}"
    );
    let front = bench.ops.must_read(Some("t-7")).unwrap().front;
    assert_eq!((front.refs[0].r#ref.as_str(), front.refs[0].state.as_deref()), ("github:o/r#9", Some("draft")));
}

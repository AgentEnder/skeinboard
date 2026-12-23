//! The review pane, driven by clicks and keys against a real git repository
//! and a `gh` that is a script.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::MutexGuard;

use gpui::component::diff::DiffSide;
use gpui::{AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};
use serde_json::{Value, json};
use skbd_ops::changes::Version;
use skbd_ops::comments::{self, Asked, By, Comment, Place, Reply, Side};
use skbd_ops::edit::Verdict;
use skbd_ops::{Ops, Store};

use super::ReviewPane;
use super::source::Kind;
use crate::ui_tests::{STORE, bounds, click, press};
use crate::{BoardView, cli};

const TASK: &str = "t-7";

/// Answers from the files beside it, and keeps what it was asked.
const GH: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n--\n' "$*" >> "$here/asked"
case "$*" in
  *"addPullRequestReviewThread("*) echo '{"data":{"t0":{"thread":{"id":"T0"}},"t1":{"thread":{"id":"T1"}}}}' ;;
  *"addPullRequestReview("*) echo '{"data":{"addPullRequestReview":{"pullRequestReview":{"id":"PRR","url":"https://x/r"}}}}' ;;
  *"headRefOid state"*) cat "$here/pull" ;;
  *reviewThreads*) cat "$here/threads" ;;
  "pr create"*) echo 'https://github.com/o/r/pull/9' ;;
  *) echo '{"data":{}}' ;;
esac
"#;

/// The settings a bench adds to what the board's own tests set.
const ADDED: [&str; 4] = ["SKBD_REPOS_DIR", "ISSUE_WORKTREE_ROOT", "GIT_CONFIG_GLOBAL", "SKBD_MUX"];

struct Bench {
    _lock: MutexGuard<'static, ()>,
    dir: PathBuf,
    ops: Ops,
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let done = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

/// What the branch makes of `src/a.rs`, which is more than a window holds.
fn worked() -> String {
    let long: Vec<(usize, String)> = (40..=110).map(|at| (at, format!("let line_{at} = 0;"))).collect();
    let mut lines: Vec<(usize, &str)> = vec![(3, "let three = helper();")];
    lines.extend(long.iter().map(|(at, text)| (*at, text.as_str())));
    code(120, &lines)
}

/// `many` numbered lines of code, with some of them replaced.
fn code(many: usize, instead: &[(usize, &str)]) -> String {
    (1..=many)
        .map(|at| match instead.iter().find(|(line, _)| *line == at) {
            Some((_, text)) => format!("{text}\n"),
            None => format!("let line_{at} = {at};\n"),
        })
        .collect()
}

impl Bench {
    /// A task whose worktree is on the branch `work`, which changes two files.
    /// With a `pr`, the branch is pull request 7.
    fn new(pr: Option<Value>) -> Self {
        let lock = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
        for made in ["repos", "trees", "store", "origin/r"] {
            std::fs::create_dir_all(dir.join(made)).unwrap();
        }
        std::fs::write(dir.join("gh"), GH).unwrap();
        assert!(Command::new("chmod").arg("755").arg(dir.join("gh")).status().unwrap().success());
        let config = "[user]\nname = t\nemail = t@example.com\n[init]\ndefaultBranch = main\n";
        std::fs::write(dir.join("gitconfig"), config).unwrap();
        // SAFETY: the lock above means no other test is reading these.
        unsafe {
            std::env::set_var("SKBD_DIR", dir.join("store"));
            std::env::set_var("SKBD_NO_SPAWN", "1");
            std::env::set_var("SKBD_NO_DAEMON", "1");
            std::env::set_var("SKBD_CODEX_SESSIONS", "/nonexistent/skeinboard-ui");
            std::env::set_var("SKBD_CLAUDE_BIN", "/nonexistent/claude");
            std::env::set_var("SKBD_HERDR_BIN", "/nonexistent/herdr");
            std::env::set_var("SKBD_GH_BIN", dir.join("gh"));
            std::env::set_var("SKBD_MUX", "herdr");
            std::env::set_var("SKBD_REPOS_DIR", dir.join("repos"));
            std::env::set_var("ISSUE_WORKTREE_ROOT", dir.join("trees"));
            std::env::set_var("GIT_CONFIG_GLOBAL", dir.join("gitconfig"));
        }
        let origin = dir.join("origin/r");
        sh(&origin, &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(origin.join("src")).unwrap();
        std::fs::write(origin.join("src/a.rs"), code(120, &[])).unwrap();
        std::fs::write(origin.join("src/b.rs"), code(20, &[])).unwrap();
        std::fs::write(origin.join("lib.rs"), "fn helper() {}\n").unwrap();
        sh(&origin, &["add", "-A"]);
        sh(&origin, &["commit", "-q", "-m", "base"]);
        sh(&origin, &["checkout", "-q", "-b", "work"]);
        std::fs::write(origin.join("src/a.rs"), worked()).unwrap();
        std::fs::write(origin.join("src/b.rs"), code(20, &[(5, "let five = 0;")])).unwrap();
        sh(&origin, &["commit", "-q", "-am", "the work"]);
        sh(&origin, &["update-ref", "refs/pull/7/head", "HEAD"]);
        sh(&origin, &["update-ref", "refs/pull/9/head", "HEAD"]);
        let head = sh(&origin, &["rev-parse", "HEAD"]);
        sh(&origin, &["checkout", "-q", "main"]);
        let (from, checkout, tree) = (origin.display().to_string(), dir.join("repos/r"), dir.join("trees/work"));
        sh(&dir, &["clone", "-q", &from, &checkout.display().to_string()]);
        sh(&checkout, &["worktree", "add", "-q", "-b", "work", &tree.display().to_string(), "origin/work"]);

        let pull =
            json!({ "data": { "repository": { "pullRequest": { "id": "PR", "headRefOid": head, "state": "OPEN" } } } });
        std::fs::write(dir.join("pull"), pull.to_string()).unwrap();
        let ops = Ops::at(Store::at(dir.join("store")));
        let refs: Vec<Value> = pr
            .into_iter()
            .map(|extra| {
                let mut fields = json!({
                    "ref": "github:o/r#7", "kind": "pr", "state": "open", "url": "https://github.com/o/r/pull/7",
                    "title": "The work", "headRefName": "work", "baseRefName": "main",
                    "lastCommitAt": "2026-01-01T00:00:00Z",
                });
                fields.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                fields
            })
            .chain([json!({ "ref": "github:o/r#1", "kind": "issue", "state": "open" })])
            .collect();
        let front = json!({
            "id": TASK, "title": "Seven", "status": "pr-open", "refs": refs, "branch": "work", "worktree": tree,
        });
        ops.store.write(TASK, &serde_json::from_value(front).unwrap(), "").unwrap();
        let bench = Self { _lock: lock, dir, ops };
        bench.threads(&head, json!([]));
        bench
    }

    fn threads(&self, head: &str, nodes: Value) {
        let pull = json!({
            "headRefOid": head, "headRefName": "work", "headRepository": { "nameWithOwner": "o/r" },
            "reviewThreads": { "pageInfo": { "hasNextPage": false }, "nodes": nodes },
        });
        let answer = json!({ "data": { "viewer": { "login": "me" }, "repository": { "pullRequest": pull } } });
        std::fs::write(self.dir.join("threads"), answer.to_string()).unwrap();
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.dir.join("trees/work").join(path), text).unwrap();
    }

    fn comments(&self) -> Vec<Comment> {
        comments::read(&self.ops.store.dir, TASK).unwrap().comments
    }

    fn add(&self, comment: Comment) -> String {
        let subject = skbd_ops::changes::subject(&self.ops, TASK, None).unwrap();
        subject.fetch_if_stale().unwrap();
        let version = if subject.pr.is_some() { Version::Pushed } else { Version::Local };
        comments::add(&self.ops, TASK, &subject.span(version).unwrap(), comment).unwrap()
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.dir.join("asked")).unwrap_or_default()
    }

    /// Open the board itself, with no pane on it.
    fn board<'a>(&self, cx: &'a mut TestAppContext) -> (Entity<BoardView>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui::init(cx);
            crate::kit::init(cx);
            crate::bind_tab(cx);
        });
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(BoardView::new);
            made = Some(view.clone());
            gpui::base::Root::new(view, window, cx)
        });
        let cx = Box::leak(Box::new(VisualTestContext::from_window(window.into(), cx)));
        cx.simulate_resize(size(px(1500.), px(900.)));
        cx.run_until_parked();
        (made.unwrap(), cx)
    }

    /// Open the task's pane without the board around it.
    fn open<'a>(&self, cx: &'a mut TestAppContext) -> (Entity<ReviewPane>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui::init(cx);
            crate::kit::init(cx);
        });
        let board = cli::board().unwrap();
        let card = board.groups.values().flatten().find(|task| task.id == TASK).unwrap().clone();
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let palette = crate::theme::Palette::default();
            let pane = cx.new(|cx| {
                ReviewPane::new(
                    gpui::WeakEntity::new_invalid(),
                    card,
                    palette,
                    super::open::Start::default(),
                    window,
                    cx,
                )
            });
            let focus = pane.read(cx).focus.clone();
            window.focus(&focus, cx);
            made = Some(pane.clone());
            gpui::base::Root::new(pane, window, cx)
        });
        let cx = Box::leak(Box::new(VisualTestContext::from_window(window.into(), cx)));
        cx.simulate_resize(size(px(1500.), px(900.)));
        cx.run_until_parked();
        (made.unwrap(), cx)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        // SAFETY: the lock is still held.
        unsafe { ADDED.iter().for_each(|name| std::env::remove_var(name)) };
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn no_failure(pane: &Entity<ReviewPane>, cx: &mut VisualTestContext) {
    pane.read_with(cx, |pane, _| assert_eq!(pane.failure, None));
}

fn here(pane: &Entity<ReviewPane>, cx: &mut VisualTestContext) -> String {
    pane.read_with(cx, |pane, _| pane.here.path.clone().unwrap_or_default())
}

/// The kit lays its lines out over a few frames.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// Where a character of the file on screen is drawn, found by moving the pointer over it.
fn point_at(
    pane: &Entity<ReviewPane>,
    cx: &mut VisualTestContext,
    line: usize,
    byte: usize,
) -> gpui::Point<gpui::Pixels> {
    settle(cx);
    let source = bounds(cx, "pane-source");
    let mut y = source.top() + px(4.);
    while y < source.bottom() {
        let mut x = source.left() + px(60.);
        while x < source.left() + px(420.) {
            cx.simulate_mouse_move(point(x, y), None, Modifiers::none());
            let over = pane.read_with(cx, |pane, _| pane.source.over().cloned());
            match over.map(|over| (over.position().side(), over.position().line(), over.offset())) {
                Some((DiffSide::Modified, on, at)) if on == line && at == byte => return point(x, y),
                _ => x += px(3.),
            }
        }
        y += px(8.);
    }
    panic!("line {line} is not on screen");
}

#[gpui::test]
fn the_pane_opens_on_the_worktree_and_moves_through_files_and_back(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    no_failure(&pane, cx);
    assert_eq!(here(&pane, cx), "src/a.rs");
    pane.read_with(cx, |pane, _| assert_eq!(pane.version, Some(Version::Local)));
    bounds(cx, "pane-create-pr");
    click(cx, "tree-src/b.rs");
    assert_eq!(here(&pane, cx), "src/b.rs");
    press(cx, "cmd-[");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/a.rs");
    press(cx, "cmd-]");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/b.rs");
    press(cx, "k");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/a.rs");
    click(cx, "tree-src");
    assert!(cx.debug_bounds("tree-src/b.rs").is_none(), "the folder is shut");
}

#[gpui::test]
fn words_typed_on_a_line_stay_while_the_agent_changes_the_file(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    // The other file is read too, and nothing happens to it below.
    click(cx, "tree-src/b.rs");
    let other = pane.read_with(cx, |pane, _| pane.pages.last().unwrap().state().unwrap().entity_id());
    click(cx, "tree-src/a.rs");

    let place = Place {
        path: "src/a.rs".into(),
        lines: Some((90, 90)),
        quote: "let line_90 = 0;\n".into(),
        ..Place::default()
    };
    pane.update(cx, |pane, cx| pane.open_file("src/a.rs", Some(90), cx));
    cx.run_until_parked();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.write_on(place, None, window, cx)));
    cx.run_until_parked();
    bounds(cx, "pane-new");
    cx.simulate_input("half a thou");
    let top = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, cx| pane.top(cx)).unwrap();
    let before = top(cx);
    assert!(before.1 > 40, "{before:?}");

    // Ten lines go in above, as an agent would write them.
    let text = worked();
    bench.write("src/a.rs", &format!("{}{text}", "// new\n".repeat(10)));
    pane.update(cx, |pane, cx| pane.load(cx));
    cx.run_until_parked();
    no_failure(&pane, cx);
    cx.simulate_input("ght");

    pane.read_with(cx, |pane, cx| {
        let writing = &pane.writing[0];
        assert_eq!(writing.words.read(cx).value(), "half a thought", "the keyboard never left the box");
        let Kind::On(place) = &writing.kind else { panic!() };
        assert_eq!(place.lines, Some((100, 100)), "the box is on the same code");
        let kept = pane.pages.iter().find(|shown| shown.page.path == "src/b.rs").unwrap();
        assert_eq!(kept.state().unwrap().entity_id(), other, "a file that did not change is not read again");
    });
    assert_eq!(top(cx), (Side::New, before.1 + 10), "the same code is at the top");
    bounds(cx, "pane-new");
}

#[gpui::test]
fn a_drag_over_part_of_a_line_is_what_the_comment_is_on(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    // `helper` in `let three = helper();`
    let (from, to) = (point_at(&pane, cx, 3, 12), point_at(&pane, cx, 3, 18));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point((from.x + to.x) / 2., from.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    bounds(cx, "pane-picked");
    press(cx, "c");
    cx.run_until_parked();
    cx.simulate_input("why this one?");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    let made = bench.comments();
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].place.lines, made[0].place.span), (Some((3, 3)), Some((12, 18))));
    assert_eq!(made[0].text, "why this one?");
    assert!(made[0].asked.is_some() && !made[0].in_review, "a task of the person's own asks the agent");
    pane.read_with(cx, |pane, _| assert!(!pane.writing.iter().any(|w| matches!(w.kind, Kind::On(_)))));
    bounds(cx, &format!("thread-at-{}", made[0].id));
}

/// Hold the comment button of one line, and let go at another.
fn drag_button(cx: &mut VisualTestContext, from: &str, to: &str) {
    settle(cx);
    let (from, to) = (bounds(cx, from).center(), bounds(cx, to).center());
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    settle(cx);
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    settle(cx);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    settle(cx);
}

#[gpui::test]
fn the_comment_button_takes_one_line_or_the_lines_it_is_dragged_over(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let boxes = |cx: &mut VisualTestContext| -> Vec<(Side, Option<(usize, usize)>)> {
        pane.read_with(cx, |pane, _| {
            let on = pane.writing.iter().filter_map(|writing| match &writing.kind {
                Kind::On(place) => Some((place.side, place.lines)),
                _ => None,
            });
            on.collect()
        })
    };
    drag_button(cx, "pane-add-new-4", "pane-add-new-4");
    assert_eq!(boxes(cx), [(Side::New, Some((4, 4)))]);
    // Down and up both work, and a removed line at the end leaves it about the new ones.
    for (from, to, lines) in [("new-5", "new-7", (5, 7)), ("new-7", "new-4", (4, 7)), ("new-4", "old-3", (3, 4))] {
        press(cx, "escape");
        pane.update(cx, |pane, cx| {
            pane.writing.clear();
            cx.notify();
        });
        drag_button(cx, &format!("pane-add-{from}"), &format!("pane-add-{to}"));
        assert_eq!(boxes(cx), [(Side::New, Some(lines))], "{from} to {to}");
    }
    assert!(pane.read_with(cx, |pane, _| pane.source.drag.is_none()));
    no_failure(&pane, cx);
}

#[gpui::test]
fn a_hunk_has_one_tick_at_the_right_of_its_top_line_and_a_new_file_has_none(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    bench.write("src/a.rs", &code(120, &[(3, "let a = 0;"), (4, "let b = 0;"), (5, "let c = 0;")]));
    bench.write("src/new.rs", &code(5, &[]));
    let (pane, cx) = bench.open(cx);
    settle(cx);
    let mut places = Vec::new();
    for line in [3, 5] {
        let at = point_at(&pane, cx, line, 4);
        settle(cx);
        places.push((at.y, bounds(cx, "pane-hunk-0")));
    }
    assert!(places[0].0 < places[1].0);
    assert_eq!(places[0].1, places[1].1, "the tick stays where it is as the pointer moves");
    let (tick, source, top) = (places[0].1, bounds(cx, "pane-source"), bounds(cx, "pane-add-old-3"));
    assert!(source.right() - tick.right() < px(30.), "{tick:?} in {source:?}");
    assert!((tick.center().y - top.center().y).abs() < px(4.), "{tick:?} beside {top:?}");

    click(cx, "tree-src/new.rs");
    point_at(&pane, cx, 2, 4);
    settle(cx);
    assert!(cx.debug_bounds("pane-hunk-0").is_none(), "the file's own box marks a new file");
}

#[gpui::test]
fn a_name_is_looked_for_in_the_whole_repository(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let at = point_at(&pane, cx, 3, 14);
    let held = if crate::keys::MAC { Modifiers::command() } else { Modifiers::control() };
    cx.simulate_mouse_move(at, None, held);
    cx.simulate_click(at, held);
    cx.run_until_parked();
    bounds(cx, "pane-search");
    // The definition comes first, in a file the changes do not touch.
    click(cx, "pane-hit-0");
    assert_eq!(here(&pane, cx), "lib.rs");
    no_failure(&pane, cx);
    press(cx, "cmd-[");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/a.rs");
}

#[gpui::test]
fn the_commit_on_screen_is_beside_the_file_and_a_press_copies_it(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let (path, sha) = (bounds(cx, "pane-path"), bounds(cx, "pane-sha"));
    assert!(sha.left() > path.right() && sha.left() - path.right() < px(12.), "{path:?} {sha:?}");
    let commit =
        pane.read_with(cx, |pane, _| pane.reading.as_ref().unwrap().look.as_ref().unwrap().span.commit.clone());
    click(cx, "pane-sha");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).and_then(|item| item.text());
    assert_eq!(copied, Some(commit));
}

#[gpui::test]
fn what_is_read_folds_away_until_a_commit_changes_it(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let read = |cx: &mut VisualTestContext| {
        let mut read: Vec<String> = pane.read_with(cx, |pane, _| pane.read.iter().cloned().collect());
        read.sort();
        read
    };
    let folder = |cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| pane.rows.iter().find(|row| row.path == "src").unwrap().what.clone())
    };
    // The first file changes in two places, and is read once both are.
    settle(cx);
    assert!(cx.debug_bounds("pane-hunk-0").is_none(), "the pointer is on no hunk");
    point_at(&pane, cx, 3, 12);
    settle(cx);
    click(cx, "pane-hunk-0");
    assert!(read(cx).is_empty());
    click(cx, "pane-hunk-0");
    click(cx, "pane-hunk-0");
    pane.update(cx, |pane, cx| pane.next_change(true, cx));
    settle(cx);
    let second = bounds(cx, "pane-add-old-40").center();
    cx.simulate_mouse_move(second, None, Modifiers::none());
    settle(cx);
    click(cx, "pane-hunk-1");
    assert_eq!(read(cx), ["src/a.rs"]);
    press(cx, "r");
    assert!(read(cx).is_empty(), "the key takes the mark off the file");
    assert_eq!(folder(cx), super::What::Folder { open: true });

    // A folder marks every file in it, and is shut then.
    let row = bounds(cx, "tree-src").center();
    cx.simulate_mouse_move(row, None, Modifiers::none());
    cx.run_until_parked();
    click(cx, "pane-read-src");
    assert_eq!(read(cx), ["src/a.rs", "src/b.rs"]);
    assert_eq!(folder(cx), super::What::Folder { open: false });
    click(cx, "tree-src");
    assert_eq!(folder(cx), super::What::Folder { open: true }, "it opens by hand");
    click(cx, "tree-src");

    // A commit that changes one file clears that one, and its folder opens.
    let tree = bench.dir.join("trees/work");
    std::fs::write(tree.join("src/b.rs"), code(20, &[(5, "let five = 5;")])).unwrap();
    sh(&tree, &["commit", "-q", "-am", "count from five"]);
    pane.update(cx, |pane, cx| pane.load(cx));
    settle(cx);
    assert_eq!(read(cx), ["src/a.rs"]);
    assert_eq!(folder(cx), super::What::Folder { open: true });
    no_failure(&pane, cx);

    // The marks are kept with the task.
    let kept = comments::read(&bench.ops.store.dir, TASK).unwrap().read;
    assert!(kept.values().any(|files| files.contains_key("src/a.rs")), "{kept:?}");
}

/// What is found in the file on screen: how many places, which one is lit, and its line.
fn found(pane: &Entity<ReviewPane>, cx: &mut VisualTestContext) -> (usize, Option<(usize, usize)>) {
    pane.read_with(cx, |pane, _| {
        let lit = pane.find.at.map(|at| (at, pane.find.found[at].line));
        (pane.find.found.len(), lit)
    })
}

#[gpui::test]
fn text_is_found_in_the_open_file_and_gone_through_with_enter(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    cx.update(|_, cx| crate::menubar::bind(cx));
    press(cx, "cmd-f");
    bounds(cx, "pane-find-bar");
    cx.simulate_input("LINE_11");
    assert_eq!(found(&pane, cx), (0, None), "a capital makes case count");
    press(cx, "cmd-a");
    // Line 110 is changed, so it has an old side and a new one, and 111 to 119 follow it.
    cx.simulate_input("line_11");
    assert_eq!(found(&pane, cx), (12, Some((0, 11))));
    press(cx, "enter");
    assert_eq!(found(&pane, cx).1, Some((1, 110)));
    press(cx, "shift-enter shift-enter");
    assert_eq!(found(&pane, cx).1, Some((11, 119)), "it goes round");
    press(cx, "cmd-g");
    assert_eq!(found(&pane, cx).1, Some((0, 11)));

    // The keys are the pane's again once the box is shut.
    press(cx, "escape");
    assert!(cx.debug_bounds("pane-find-bar").is_none());
    assert_eq!(found(&pane, cx), (0, None));
    press(cx, "j");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/b.rs");
}

#[gpui::test]
fn the_find_keys_work_from_the_chats_box(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    cx.update(|_, cx| crate::menubar::bind(cx));
    let say = pane.read_with(cx, |pane, _| pane.say.clone());
    for (keys, shows) in [("cmd-f", "pane-find-bar"), ("cmd-shift-f", "pane-search")] {
        cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(say.read(cx), cx), cx));
        press(cx, keys);
        bounds(cx, shows);
        assert!(cx.update(|window, cx| pane.read(cx).find.typing(window, cx)), "{keys}");
    }
}

#[gpui::test]
fn text_is_found_in_every_file_and_the_list_stays_while_hits_are_opened(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    cx.update(|_, cx| crate::menubar::bind(cx));
    press(cx, "cmd-shift-f");
    cx.simulate_input("helper");
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let paths = pane.read_with(cx, |pane, _| {
        let search = pane.source.search.as_ref().unwrap();
        search.hits.iter().map(|hit| (hit.path.clone(), hit.line)).collect::<Vec<_>>()
    });
    assert_eq!(paths, [("src/a.rs".to_string(), 3), ("lib.rs".to_string(), 1)], "a changed file comes first");
    press(cx, "down enter");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "lib.rs");
    assert_eq!(found(&pane, cx), (1, Some((0, 1))), "the text is marked in the file");
    bounds(cx, "pane-search");
    press(cx, "up enter");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/a.rs");
    press(cx, "escape");
    assert!(cx.debug_bounds("pane-search").is_none());
    no_failure(&pane, cx);
}

#[gpui::test]
fn a_review_of_somebody_elses_pull_request_goes_out_as_one(cx: &mut TestAppContext) {
    let bench = Bench::new(Some(json!({ "theirs": true, "author": "ada" })));
    let place = |lines| Place { path: "src/a.rs".into(), lines: Some(lines), ..Place::default() };
    let finding = |text: &str, lines| Comment {
        by: By::Agent("claude".into()),
        finding: true,
        place: place(lines),
        text: text.into(),
        ..Comment::default()
    };
    let wanted = bench.add(finding("this call can fail", (3, 3)));
    let left = bench.add(finding("a name to argue about", (90, 90)));
    let (pane, cx) = bench.open(cx);
    no_failure(&pane, cx);
    pane.read_with(cx, |pane, _| assert_eq!(pane.version, Some(Version::Pushed)));

    // A finding is read over before it goes in.
    click(cx, &format!("pane-hold-{wanted}"));
    bounds(cx, &format!("pane-review-{wanted}"));
    cx.simulate_input(" ");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    assert!(bench.comments().iter().find(|c| c.id == wanted).unwrap().in_review);

    click(cx, "pane-post");
    bounds(cx, &format!("plan-{wanted}"));
    bounds(cx, &format!("plan-{left}"));
    click(cx, &format!("pane-plan-hold-{left}"));
    let both = bench.comments().iter().filter(|c| c.in_review).count();
    assert_eq!(both, 2, "a finding left out can be added from here");
    click(cx, &format!("pane-plan-hold-{left}"));
    click(cx, "pane-event-request-changes");
    click(cx, "pane-post-now");
    no_failure(&pane, cx);
    assert!(cx.debug_bounds("pane-look").is_none(), "the last look closes once it is out");
    let asked = bench.asked();
    assert!(asked.contains("this call can fail") && asked.contains("REQUEST_CHANGES"), "{asked}");
    assert!(!asked.contains("a name to argue about"));
    assert!(bench.comments().iter().find(|c| c.id == wanted).unwrap().posted_at.is_some());
}

#[gpui::test]
fn a_community_review_goes_from_the_review_board_to_a_posted_review(cx: &mut TestAppContext) {
    let bench = Bench::new(Some(json!({ "theirs": true, "author": "ada" })));
    let head = sh(&bench.dir.join("origin/r"), &["rev-parse", "work"]);
    let said = json!({
        "id": "C5", "body": "is five used?", "createdAt": "2026-01-01T00:00:00Z", "author": { "login": "grace" },
    });
    let theirs = json!([{
        "id": "T5", "isResolved": false, "isOutdated": false, "path": "src/b.rs", "line": 5, "originalLine": 5,
        "diffSide": "RIGHT", "comments": { "nodes": [said] },
    }]);
    bench.threads(&head, theirs);

    // The agent files a finding on its lines and gives a verdict, and the task waits on the review board.
    let place = Place { path: "src/a.rs".into(), lines: Some((40, 40)), ..Place::default() };
    let finding = bench.add(Comment {
        by: By::Agent("claude".into()),
        finding: true,
        blocking: true,
        place,
        text: "line 40 is zero now".into(),
        ..Comment::default()
    });
    let given = Verdict { id: TASK.into(), verdict: "changes-needed".into(), ..Verdict::default() };
    skbd_ops::edit::verdict(&bench.ops, &given).unwrap();
    let waits =
        || cli::board().unwrap().groups.get("reading:human").is_some_and(|tasks| tasks.iter().any(|t| t.id == TASK));
    assert!(waits());

    // The person comments on a line of their own choice.
    let (pane, cx) = bench.open(cx);
    let (from, to) = (point_at(&pane, cx, 3, 12), point_at(&pane, cx, 3, 18));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point((from.x + to.x) / 2., from.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    press(cx, "c");
    cx.run_until_parked();
    cx.simulate_input("name this one");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    let own = bench.comments().into_iter().find(|c| c.text == "name this one").unwrap();
    assert!(own.in_review && own.asked.is_none(), "on somebody else's pull request the review is the first choice");

    // The finding goes in as the agent wrote it.
    click(cx, &format!("talk-{finding}"));
    settle(cx);
    click(cx, &format!("pane-hold-{finding}"));
    press(cx, "cmd-enter");
    cx.run_until_parked();

    // The keys are the pane's again once a box is sent. The thread from GitHub is answered in the same review.
    let thread = bench.comments().into_iter().find(|c| c.thread.is_some()).expect("the thread was read").id;
    press(cx, "escape");
    cx.run_until_parked();
    click(cx, &format!("talk-{thread}"));
    settle(cx);
    click(cx, &format!("pane-reply-{thread}"));
    cx.simulate_input("only in the tests");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    no_failure(&pane, cx);
    assert!(!bench.asked().contains("addPullRequestReview("), "nothing goes out before the last look");

    click(cx, "pane-post");
    click(cx, "pane-event-request-changes");
    click(cx, "pane-post-now");
    no_failure(&pane, cx);
    let asked = bench.asked();
    for part in ["name this one", "line 40 is zero now", "only in the tests", "T5", "REQUEST_CHANGES", &head] {
        assert!(asked.contains(part), "{part} did not go out: {asked}");
    }
    assert_eq!(asked.matches("submitPullRequestReview(").count(), 1, "the author hears of it once");
    assert!(!waits(), "the review is no longer the person's to do");
}

#[gpui::test]
fn a_file_named_in_a_comment_opens_at_its_line(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let place = Place { path: "src/b.rs".into(), lines: Some((5, 5)), ..Place::default() };
    let id = bench.add(Comment { place, text: "src/a.rs:60 has the same".into(), ..Comment::default() });
    let (pane, cx) = bench.open(cx);
    click(cx, &format!("talk-{id}"));
    settle(cx);
    assert_eq!(here(&pane, cx), "src/b.rs");
    // The words are above the row of actions, and start where it does.
    let actions = bounds(cx, &format!("pane-resolve-{id}"));
    let card = bounds(cx, &format!("thread-at-{id}"));
    let mut at = gpui::point(card.left() + px(24.), actions.top());
    while here(&pane, cx) == "src/b.rs" && at.y > card.top() {
        at.y -= px(4.);
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }
    assert_eq!(here(&pane, cx), "src/a.rs");
    assert_eq!(pane.read_with(cx, |pane, _| pane.here.line), Some(60));
    press(cx, "cmd-[");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/b.rs");
}

#[gpui::test]
fn a_thread_is_answered_and_resolved_from_its_card(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let place = Place { path: "src/b.rs".into(), lines: Some((5, 5)), ..Place::default() };
    let asked = Some(Asked { sent_at: Some(comments::now()), ..Asked::default() });
    let id = bench.add(Comment { place, text: "why zero?".into(), asked, ..Comment::default() });
    comments::change(&bench.ops.store.dir, TASK, |book| {
        let comment = book.find_mut(&id).unwrap();
        let reply = Reply {
            id: "r-1".into(),
            by: By::Agent("claude".into()),
            at: comments::now(),
            text: "It is a count.".into(),
            ..Reply::default()
        };
        comment.replies.push(reply);
        Ok(())
    })
    .unwrap();
    let (pane, cx) = bench.open(cx);
    // Opening the thread goes to its line, and back returns.
    click(cx, &format!("talk-{id}"));
    assert_eq!(here(&pane, cx), "src/b.rs");
    bounds(cx, &format!("thread-at-{id}"));
    assert!(!bench.comments()[0].unread(), "a thread that was opened has been read");
    // The box is there without asking, and escape leaves it with its words.
    click(cx, &format!("pane-reply-{id}"));
    cx.simulate_input("then name");
    press(cx, "escape");
    press(cx, "j");
    settle(cx);
    click(cx, &format!("pane-reply-{id}"));
    cx.simulate_input(" it so");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    no_failure(&pane, cx);
    settle(cx);
    let boxes = pane.read_with(cx, |pane, cx| {
        let words = |w: &super::Writing| (w.kind.clone(), w.words.read(cx).value().to_string());
        pane.writing.iter().map(words).collect::<Vec<_>>()
    });
    assert_eq!(boxes, [(Kind::Reply(id.clone()), String::new())], "a new box follows the one that was sent");
    assert_eq!(bench.comments()[0].replies.last().unwrap().text, "then name it so");
    click(cx, &format!("pane-resolve-{id}"));
    assert!(bench.comments()[0].resolved());
    press(cx, "cmd-[");
    cx.run_until_parked();
    assert_eq!(here(&pane, cx), "src/a.rs");
}

#[gpui::test]
fn each_message_in_a_github_thread_says_where_it_went(cx: &mut TestAppContext) {
    let bench = Bench::new(Some(json!({})));
    let head = sh(&bench.dir.join("origin/r"), &["rev-parse", "work"]);
    let said = |id: &str, by: &str| json!({ "id": id, "body": id, "createdAt": "2026-01-01T00:00:00Z", "author": { "login": by } });
    let thread = json!([{
        "id": "T1", "isResolved": false, "isOutdated": false, "path": "src/b.rs", "line": 5, "startLine": null,
        "diffSide": "RIGHT", "originalLine": 5, "comments": { "nodes": [said("why zero?", "ada"), said("a count", "me")] },
    }]);
    bench.threads(&head, thread);
    let subject = skbd_ops::changes::subject(&bench.ops, TASK, None).unwrap();
    skbd_ops::posting::sync(&bench.ops, &subject).unwrap();
    let id = bench.comments()[0].id.clone();
    let posted = bench.comments()[0].replies[0].id.clone();
    comments::change(&bench.ops.store.dir, TASK, |book| {
        let reply = |id: &str, by, asked| Reply {
            id: id.into(),
            by,
            at: comments::now(),
            text: id.into(),
            asked,
            ..Reply::default()
        };
        let sent = Some(Asked { sent_at: Some(comments::now()), ..Asked::default() });
        let replies = &mut book.find_mut(&id).unwrap().replies;
        replies.push(reply("told", By::You, sent));
        replies.push(reply("answered", By::Agent("claude".into()), None));
        replies.push(Reply { in_review: true, ..reply("held", By::You, None) });
        Ok(())
    })
    .unwrap();
    let (pane, cx) = bench.open(cx);
    click(cx, &format!("talk-{id}"));
    for (reply, went) in [("told", "sent-to-agent"), ("answered", "not-on-github"), ("held", "in-review")] {
        bounds(cx, &format!("went-{reply}-{went}"));
    }
    let on_github = format!("went-{posted}-github");
    assert!(cx.debug_bounds(Box::leak(on_github.into_boxed_str())).is_none(), "its thread says so already");
    // Only what nobody else has seen can be taken back.
    assert!(cx.debug_bounds(Box::leak(format!("pane-drop-{posted}").into_boxed_str())).is_none());
    assert!(cx.debug_bounds("pane-drop-told").is_none());
    bounds(cx, "pane-drop-held");
    no_failure(&pane, cx);
}

#[gpui::test]
fn what_there_is_to_know_about_a_message_is_on_the_right(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let place = Place { path: "src/b.rs".into(), lines: Some((5, 5)), ..Place::default() };
    let text = "why is this zero, and who counts on it? ".repeat(12);
    let resolved_at = Some(comments::now());
    let id = bench.add(Comment { place, text, resolved_at, ..Comment::default() });
    comments::reply(&bench.ops, TASK, &id, "a count", None, false).unwrap();
    let reply = bench.comments()[0].replies[0].id.clone();
    let (_pane, cx) = bench.open(cx);
    click(cx, "tree-src/b.rs");
    settle(cx);
    // Folded, the words run up to what is on the right.
    let card = bounds(cx, &format!("thread-at-{id}"));
    let (words, about) = (bounds(cx, &format!("words-at-{id}")), bounds(cx, &format!("about-at-{id}")));
    assert!(words.right() <= about.left() && card.right() - about.right() < px(16.), "{words:?} {about:?} {card:?}");
    assert!(words.size.width > card.size.width / 2.);
    click(cx, &format!("about-at-{id}"));
    settle(cx);
    assert_eq!(bounds(cx, &format!("about-at-{reply}")).right(), about.right(), "a reply's are in the same column");
}

#[gpui::test]
fn the_tree_can_hold_only_the_files_with_open_comments(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let place = Place { path: "src/b.rs".into(), lines: Some((5, 5)), ..Place::default() };
    let id = bench.add(Comment { place, text: "why zero?".into(), ..Comment::default() });
    let (pane, cx) = bench.open(cx);
    let files = |cx: &mut VisualTestContext| {
        settle(cx);
        ["src/a.rs", "src/b.rs"].map(|path| pane.read_with(cx, |pane, _| pane.rows.iter().any(|row| row.path == path)))
    };
    assert_eq!(files(cx), [true, true]);
    click(cx, "pane-commented");
    assert_eq!(files(cx), [false, true]);
    assert_eq!(here(&pane, cx), "src/a.rs", "the source stays where it is");
    click(cx, "tree-src/b.rs");
    click(cx, &format!("pane-resolve-{id}"));
    assert_eq!(files(cx), [false, false]);
    click(cx, "pane-all-files");
    assert_eq!(files(cx), [true, true]);
}

#[gpui::test]
fn the_send_buttons_are_inside_the_box_that_is_typed_in(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let place = Place { path: "src/b.rs".into(), lines: Some((5, 5)), ..Place::default() };
    let id = bench.add(Comment { place, text: "why zero?".into(), ..Comment::default() });
    let (_pane, cx) = bench.open(cx);
    let inside = |cx: &mut VisualTestContext| {
        settle(cx);
        let (area, send) = (bounds(cx, "pane-say-box"), bounds(cx, "pane-say"));
        assert!(area.contains(&send.origin) && area.contains(&send.bottom_right()), "{send:?} in {area:?}");
    };
    inside(cx);
    click(cx, &format!("talk-{id}"));
    inside(cx);
}

#[gpui::test]
fn an_edit_is_applied_as_a_commit_of_its_own_and_undone(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let tree = bench.dir.join("trees/work");
    let place = Place {
        path: "src/a.rs".into(),
        lines: Some((3, 3)),
        quote: "let three = helper();\n".into(),
        ..Place::default()
    };
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| pane.write_on(place, Some("let three = 3;".into()), window, cx));
    });
    cx.run_until_parked();
    let id = pane.read_with(cx, |pane, _| pane.writing[0].id);
    click(cx, &format!("pane-apply-{id}"));
    no_failure(&pane, cx);
    let made = bench.comments().remove(0);
    assert_eq!(made.commits.len(), 1);
    let line =
        |tree: &Path| std::fs::read_to_string(tree.join("src/a.rs")).unwrap().lines().nth(2).unwrap().to_string();
    assert_eq!(line(&tree), "let three = 3;");
    pane.read_with(cx, |pane, _| {
        let standing = &pane.reading.as_ref().unwrap().standing;
        assert!(standing.unpushed.iter().any(|commit| commit.sha == made.commits[0]));
    });

    // The commit is read by itself, and taken back by itself.
    let short = &made.commits[0][..8];
    click(cx, &format!("pane-commit-{short}-{}", made.id));
    bounds(cx, "pane-commit");
    click(cx, "pane-sheet-close");
    click(cx, &format!("pane-undo-{}", made.id));
    no_failure(&pane, cx);
    assert_eq!(line(&tree), "let three = helper();");
}

#[gpui::test]
fn a_pull_request_is_made_from_the_branch_as_a_draft(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    click(cx, "pane-create-pr");
    bounds(cx, "pane-new-pr");
    click(cx, "pane-create");
    no_failure(&pane, cx);
    let asked = bench.asked();
    let made = asked.split("--\n").find(|call| call.starts_with("pr create")).expect("the pull request is made");
    assert!(made.contains("--draft") && made.contains("the work"), "{made}");
    let refs = serde_json::to_string(&bench.ops.must_read(Some(TASK)).unwrap().front).unwrap();
    assert!(refs.contains("o/r#9"), "it is tied to the task: {refs}");
}

#[gpui::test]
fn a_closed_pane_comes_back_with_its_place_and_its_words(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    {
        let (pane, cx) = bench.open(cx);
        click(cx, "tree-src/b.rs");
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.comment_on("src/b.rs", false, window, cx)));
        cx.run_until_parked();
        cx.simulate_input("not sent yet");
        pane.read_with(cx, |pane, cx| pane.save(cx));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        let gone = pane.downgrade();
        drop(pane);
        cx.run_until_parked();
        assert!(gone.upgrade().is_none(), "a closed pane lets go of its files");
    }
    let (pane, cx) = bench.open(cx);
    assert_eq!(here(&pane, cx), "src/b.rs");
    pane.read_with(cx, |pane, cx| assert_eq!(pane.writing[0].words.read(cx).value(), "not sent yet"));
}

#[gpui::test]
fn a_pane_left_further_down_than_its_thread_comes_back_there(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let saved = serde_json::json!({ "here": { "path": "src/b.rs", "side": "new", "line": 9, "thread": "c1" } });
    comments::change(&bench.ops.store.dir, TASK, |book| {
        let id = book.next_id();
        let place = comments::Place { path: "src/a.rs".into(), lines: Some((1, 1)), ..Default::default() };
        book.comments.push(Comment { id, place, text: "here".into(), ..Comment::default() });
        book.pane = saved;
        Ok(())
    })
    .unwrap();
    let (pane, cx) = bench.open(cx);
    pane.read_with(cx, |pane, _| {
        assert_eq!((pane.here.path.as_deref(), pane.here.line), (Some("src/b.rs"), Some(9)));
        assert_eq!(pane.here.thread.as_deref(), Some("c1"));
    });
}

#[gpui::test]
fn long_lines_wrap_when_asked_and_the_pane_remembers(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let long = format!("let three = \"{}\";", "word ".repeat(80));
    bench.write("src/a.rs", &code(120, &[(3, &long)]));
    {
        let (pane, cx) = bench.open(cx);
        // Where the lines after the long one are drawn says how much room it takes.
        let before = point_at(&pane, cx, 4, 12).y;
        press(cx, "w");
        let after = point_at(&pane, cx, 5, 12).y;
        assert!(after > before + px(50.), "the long line goes on below: {before:?} to {after:?}");
        pane.read_with(cx, |pane, cx| pane.save(cx));
    }
    let (again, cx) = bench.open(cx);
    assert!(again.read_with(cx, |pane, _| pane.wrap));
    click(cx, "pane-wrap");
    assert!(!again.read_with(cx, |pane, _| pane.wrap));
}

#[gpui::test]
fn a_comment_follows_a_file_the_branch_made_and_then_renamed(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let tree = bench.dir.join("trees/work");
    bench.write("src/host.rs", &code(30, &[]));
    sh(&tree, &["add", "-A"]);
    sh(&tree, &["commit", "-q", "-m", "a host"]);
    let place = Place { path: "src/host.rs".into(), lines: Some((4, 4)), ..Place::default() };
    let id = bench.add(Comment { place, text: "call it a client".into(), ..Comment::default() });
    sh(&tree, &["mv", "src/host.rs", "src/client.rs"]);
    sh(&tree, &["commit", "-q", "-m", "a client"]);
    let (pane, cx) = bench.open(cx);
    settle(cx);
    assert!(cx.debug_bounds("tree-src/host.rs").is_none(), "the old name is not a file any more");
    pane.update(cx, |pane, cx| pane.open_thread(&id, cx));
    settle(cx);
    assert_eq!(here(&pane, cx), "src/client.rs");
    bounds(cx, &format!("thread-at-{id}"));
    no_failure(&pane, cx);
}

#[gpui::test]
fn a_press_on_the_pull_requests_name_offers_what_can_be_done_with_it(cx: &mut TestAppContext) {
    let bench = Bench::new(Some(json!({})));
    let (view, cx) = bench.board(cx);
    view.update(cx, |view, cx| view.open_pane(TASK, None, cx));
    settle(cx);
    click(cx, "pane-subject");
    settle(cx);
    click(cx, "subject-copy");
    settle(cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("https://github.com/o/r/pull/7"));
    assert!(cx.debug_bounds("pane-subject-list").is_none(), "a choice shuts the list");
    click(cx, "pane-subject");
    settle(cx);
    press(cx, "escape");
    settle(cx);
    assert!(cx.debug_bounds("pane-subject-list").is_none());
    click(cx, "pane-subject");
    settle(cx);
    click(cx, "subject-task");
    settle(cx);
    assert_eq!(view.read_with(cx, |view, _| view.detail.clone()).as_deref(), Some(TASK));
}

#[gpui::test]
fn a_file_that_was_only_renamed_shows_both_names_and_its_text(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let tree = bench.dir.join("trees/work");
    sh(&tree, &["mv", "lib.rs", "src/helper.rs"]);
    sh(&tree, &["commit", "-q", "-m", "move the helper"]);
    let (pane, cx) = bench.open(cx);
    assert!(cx.debug_bounds("pane-renamed").is_none(), "the first file kept its name");
    click(cx, "tree-src/helper.rs");
    no_failure(&pane, cx);
    bounds(cx, "pane-renamed");
    // The pointer finds the text, so the file's lines are drawn.
    point_at(&pane, cx, 1, 3);
}

#[gpui::test]
fn the_lines_under_the_three_headers_meet(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (_pane, cx) = bench.open(cx);
    let [files, source, chat] = ["bar-files", "bar-source", "bar-chat"].map(|bar| bounds(cx, bar).bottom());
    assert_eq!((files, chat), (source, source));
}

#[gpui::test]
fn the_newest_message_is_at_the_bottom_and_stays_in_sight(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    let said = |at: usize| skbd_ops::thread::Entry {
        at: Some(format!("2026-01-01T00:{at:02}:00Z")),
        from: skbd_ops::thread::From::You,
        text: format!("message {at}"),
    };
    pane.update(cx, |pane, cx| {
        pane.said = (0..30).map(said).collect();
        cx.notify();
    });
    settle(cx);
    let (last, before) = (bounds(cx, "pane-said-29"), bounds(cx, "pane-said-28"));
    let foot = bounds(cx, "pane-say-box").top();
    assert!(before.bottom() <= last.top() && last.bottom() <= foot && foot - last.bottom() < px(40.));
    // A new one comes in below, and the chat goes on showing its end.
    pane.update(cx, |pane, cx| {
        pane.said.push(said(30));
        cx.notify();
    });
    settle(cx);
    assert_eq!(bounds(cx, "pane-said-30").bottom(), last.bottom());
}

#[gpui::test]
fn a_stack_is_walked_in_one_tab_and_opened_beside_it_when_asked(cx: &mut TestAppContext) {
    let bench = Bench::new(Some(json!({})));
    let above = json!({
        "id": "t-9", "title": "Nine", "status": "pr-open", "refs": [{
            "ref": "github:o/r#9", "kind": "pr", "state": "draft", "url": "https://github.com/o/r/pull/9",
            "title": "On top", "headRefName": "more", "baseRefName": "work", "lastCommitAt": "2026-01-01T00:00:00Z",
        }],
    });
    bench.ops.store.write("t-9", &serde_json::from_value(above).unwrap(), "").unwrap();
    let (view, cx) = bench.board(cx);
    view.update(cx, |view, cx| view.open_pane(TASK, None, cx));
    settle(cx);
    let on = |cx: &mut VisualTestContext| {
        settle(cx);
        let pane = view.update_in(cx, |view, window, cx| view.front_pane(window, cx).unwrap());
        let key = pane.read_with(cx, |pane, _| pane.on().map(|subject| subject.key()));
        (view.read_with(cx, |view, _| view.pane_tabs()), key.unwrap_or_default().replace("github:o/r", ""))
    };
    assert_eq!(on(cx), (vec![TASK.to_string()], "#7".to_string()));

    // Up takes the tab along, and down brings it back.
    click(cx, "pane-stack-up");
    assert_eq!(on(cx), (vec!["t-9".to_string()], "#9".to_string()));
    press(cx, "alt-up");
    assert_eq!(on(cx).1, "#9", "nothing is above the top");
    press(cx, "alt-down");
    assert_eq!(on(cx), (vec![TASK.to_string()], "#7".to_string()));

    // The list has the top first, and a press beside it shuts it.
    click(cx, "pane-stack");
    settle(cx);
    let (top, bottom) = (bounds(cx, "stack-github:o/r#9"), bounds(cx, "stack-github:o/r#7"));
    assert!(top.bottom() <= bottom.top());
    click(cx, "pane-source");
    settle(cx);
    assert!(cx.debug_bounds("pane-stack-list").is_none());

    // With the key held it opens a tab of its own, and then each keeps to its tab.
    click(cx, "pane-stack");
    settle(cx);
    let held = if crate::MAC { Modifiers::command() } else { Modifiers::control() };
    let at = bounds(cx, "stack-github:o/r#9").center();
    cx.simulate_click(at, held);
    let both = vec![TASK.to_string(), "t-9".to_string()];
    assert_eq!(on(cx), (both.clone(), "#9".to_string()));
    click(cx, "pane-stack-down");
    assert_eq!(on(cx), (both, "#7".to_string()));
}

#[gpui::test]
fn a_path_typed_after_an_at_sign_is_completed_from_the_root_or_the_open_file(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let (pane, cx) = bench.open(cx);
    click(cx, "tree-src/a.rs");
    let place = Place { path: "src/a.rs".into(), lines: Some((3, 3)), ..Place::default() };
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.write_on(place, None, window, cx)));
    cx.run_until_parked();
    let text = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, cx| pane.writing[0].words.read(cx).value());

    cx.simulate_input("see @lib");
    cx.run_until_parked();
    bounds(cx, "pane-offer-lib.rs");
    press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(text(cx), "see lib.rs ");
    assert!(cx.debug_bounds("pane-offer").is_none(), "the list is shut once a file is taken");

    // Only what is beside the open file, and the arrows go round.
    cx.simulate_input("@./");
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-offer-lib.rs").is_none());
    let (first, second) = (bounds(cx, "pane-offer-src/a.rs"), bounds(cx, "pane-offer-src/b.rs"));
    assert!(first.top() < second.top());
    press(cx, "up");
    press(cx, "tab");
    cx.run_until_parked();
    assert_eq!(text(cx), "see lib.rs src/b.rs ");

    // Escape shuts the list alone, and it stays shut for that word.
    cx.simulate_input("@a");
    cx.run_until_parked();
    bounds(cx, "pane-offer");
    press(cx, "escape");
    cx.simulate_input(".");
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-offer").is_none());
    press(cx, "enter");
    assert_eq!(text(cx), "see lib.rs src/b.rs @a.\n", "the key is the box's own again");

    cx.simulate_input("@b");
    cx.run_until_parked();
    click(cx, "pane-offer-src/b.rs");
    cx.simulate_input("too");
    assert_eq!(text(cx), "see lib.rs src/b.rs @a.\nsrc/b.rs too", "a press takes a file and leaves the keyboard");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    no_failure(&pane, cx);
    assert_eq!(bench.comments().len(), 1);
}

#[gpui::test]
fn the_agent_button_opens_its_terminal_over_the_pane(cx: &mut TestAppContext) {
    let bench = Bench::new(None);
    let record = bench.ops.store.dir.join("tasks").join(format!("{TASK}.md"));
    let agents: String = ["lead", "second"]
        .map(|name| format!("- name: {name}\n  mux:\n    driver: builtin\n    term: term-{name}\n    action: {name}\n"))
        .concat();
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replacen("---\n", &format!("---\nagents:\n{agents}"), 1)).unwrap();
    let (view, cx) = bench.board(cx);
    view.update(cx, |view, cx| view.open_pane(TASK, None, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-agent").is_none(), "an agent with no terminal has nothing to show");

    let [lead, second] = [("lead", "working"), ("second", "blocked")].map(|(name, state)| {
        view.update(cx, |view, cx| view.hub.update(cx, |hub, cx| hub.seed(name, Some(state), b"$ ready", cx)))
    });
    let typed = |session: &crate::term::Session| session.typed.lock().unwrap().clone();
    view.update(cx, |view, cx| view.reload(cx));
    cx.run_until_parked();
    click(cx, "pane-agent");
    bounds(cx, "pane-agent-sheet");
    cx.simulate_input("yes");
    assert_eq!((typed(&lead), typed(&second)), (vec![], b"yes".to_vec()), "the one that asks comes first");
    click(cx, "pane-agent-term-lead");
    cx.simulate_input("jk");
    assert_eq!(typed(&lead), b"jk", "its tab gives another the keyboard, and the pane's keys are the terminal's");

    press(cx, "escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-agent-sheet").is_none());
    assert!(cx.debug_bounds("review-pane").is_some(), "escape closes the terminal alone");
    cx.simulate_input("x");
    assert_eq!(typed(&lead), b"jk", "the pane has the keyboard again");
}

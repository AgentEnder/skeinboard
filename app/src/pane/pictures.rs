//! Pictures of the review pane over a small repository made for them.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use gpui::{AppContext as _, Context, VisualTestAppContext, Window, point, px, size};
use serde_json::json;
use skbd_ops::comments::{self, Addressed, Asked, By, Comment, Place, Reply, Side};
use skbd_ops::thread::{Entry, From};
use skbd_ops::{Ops, Store};

use super::ReviewPane;
use crate::BoardView;
use crate::cli;

const TASK: &str = "t-acme-api-9";

const BEFORE: &str = r#"use std::time::{Duration, Instant};

/// How many requests a client may make in one window.
pub struct Limits {
    pub allowed: u32,
    pub window: Duration,
}

pub struct Counter {
    started: Instant,
    used: u32,
}

impl Counter {
    pub fn new(now: Instant) -> Self {
        Self { started: now, used: 0 }
    }

    /// Whether one more request goes through.
    pub fn take(&mut self, limits: &Limits, now: Instant) -> bool {
        if now - self.started >= limits.window {
            self.started = now;
            self.used = 0;
        }
        self.used += 1;
        self.used <= limits.allowed
    }

    pub fn left(&self, limits: &Limits) -> u32 {
        limits.allowed.saturating_sub(self.used)
    }
}
"#;

const AFTER: &str = r#"use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many requests a client may make in one window.
pub struct Limits {
    pub allowed: usize,
    pub window: Duration,
}

/// The requests of the last window, oldest first.
#[derive(Default)]
pub struct Counter {
    made: VecDeque<Instant>,
}

impl Counter {
    /// Whether one more request goes through.
    pub fn take(&mut self, limits: &Limits, now: Instant) -> bool {
        self.forget(limits, now);
        if self.made.len() >= limits.allowed {
            return false;
        }
        self.made.push_back(now);
        true
    }

    pub fn left(&self, limits: &Limits) -> usize {
        limits.allowed - self.made.len()
    }

    fn forget(&mut self, limits: &Limits, now: Instant) {
        while self.made.front().is_some_and(|at| now - *at >= limits.window) {
            self.made.pop_front();
        }
    }
}
"#;

const SNAP: &str = "---\nsource: tests/limits.rs\nexpression: burst(23, 59)\n---\nallowed: 1000\nrefused: 1000\nnext_at: 2026-12-21T23:59:00Z\n";

const METER: &str = "import { left } from './left';\n\n/** How full the bar is, from 0 to 1. */\nexport function full(used: number): number {\n  return Math.min(1, used / 2000);\n}\n\nexport function label(used: number): string {\n  return `${left(used)} left`;\n}\n";

const GH: &str = "#!/bin/sh\nhere=\"$(dirname \"$0\")\"\ncase \"$*\" in\n  *\"headRefOid state\"*) cat \"$here/pull\" ;;\n  *reviewThreads*) cat \"$here/threads\" ;;\n  *) echo '{\"data\":{}}' ;;\nesac\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=ada", "-c", "user.email=ada@example.com"];
    let done = Command::new("git").args(who).args(args).current_dir(dir).output().expect("git runs");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).expect("the folder is writable");
        std::fs::write(path, text).expect("the folder is writable");
    }
}

/// A checkout with a pull request on it, and the task that holds it.
fn fill(dir: &Path) {
    let (origin, repos) = (dir.join("origin/api"), dir.join("repos"));
    std::fs::create_dir_all(&origin).expect("the folder is writable");
    std::fs::create_dir_all(&repos).expect("the folder is writable");
    git(&origin, &["init", "-q", "-b", "main"]);
    write(
        &origin,
        &[
            ("src/limits.rs", BEFORE),
            ("src/server.rs", "mod limits;\n\nfn main() {\n    serve(Counter::new(Instant::now()));\n}\n"),
            ("web/usage.ts", "export const left = (used: number) => 2000 - used;\n"),
            ("docs/limits.md", "# Limits\n\nThe allowance starts again at midnight UTC.\n"),
            ("tests/snapshots/api__fixed__limits__a_burst_at_midnight.snap", SNAP),
            ("web/meter.ts", METER),
        ],
    );
    git(&origin, &["add", "-A"]);
    git(&origin, &["commit", "-q", "-m", "base"]);
    git(&origin, &["checkout", "-q", "-b", "rolling"]);
    write(
        &origin,
        &[
            ("src/limits.rs", AFTER),
            ("src/server.rs", "mod limits;\n\nfn main() {\n    serve(Counter::default());\n}\n"),
            (
                "web/usage.ts",
                "export const left = (used: number, allowed = 1000): number =>\n  Math.max(0, allowed - used);\n",
            ),
            ("docs/limits.md", "# Limits\n\nThe allowance is for the last 24 hours, whenever they began.\n"),
            ("tests/rolling.rs", "#[test]\nfn a_burst_at_midnight_gets_one_allowance() {\n    // ...\n}\n"),
        ],
    );
    let snaps = "tests/snapshots";
    let [was, is] = ["fixed", "rolling"].map(|kind| format!("{snaps}/api__{kind}__limits__a_burst_at_midnight.snap"));
    git(&origin, &["mv", &was, &is]);
    std::fs::create_dir_all(origin.join("web/usage")).expect("the folder is writable");
    git(&origin, &["mv", "web/meter.ts", "web/usage/meter.ts"]);
    write(&origin, &[("web/usage/meter.ts", &METER.replace("2000", "allowed"))]);
    git(&origin, &["add", "-A"]);
    git(&origin, &["commit", "-q", "-m", "limits: count over a rolling window"]);
    git(&origin, &["update-ref", "refs/pull/9/head", "HEAD"]);
    let head = git(&origin, &["rev-parse", "HEAD"]);
    git(&origin, &["checkout", "-q", "main"]);
    git(&repos, &["clone", "-q", &origin.display().to_string(), "api"]);
    let said = |author: &str, body: &str| json!({ "id": body, "body": body, "createdAt": "2026-12-20T10:00:00Z", "author": { "login": author } });
    let threads = json!([{
        "id": "T1", "isResolved": false, "isOutdated": false, "path": "docs/limits.md", "line": 3, "startLine": null,
        "diffSide": "RIGHT", "originalLine": 3,
        "comments": { "nodes": [
            said("grace", "Say what happens to a client that is over the limit when this ships."),
            said("me", "It keeps its count, so it waits until enough of its requests are a day old."),
        ] },
    }]);
    let pull = json!({
        "headRefOid": head, "headRefName": "rolling", "headRepository": { "nameWithOwner": "acme/api" },
        "reviewThreads": { "pageInfo": { "hasNextPage": false }, "nodes": threads },
    });
    let answers = json!({ "data": { "viewer": { "login": "me" }, "repository": { "pullRequest": pull } } }).to_string();
    let at =
        json!({ "data": { "repository": { "pullRequest": { "id": "PR", "headRefOid": head, "state": "OPEN" } } } });
    write(dir, &[("gh", GH), ("threads", &answers), ("pull", &at.to_string())]);
    assert!(Command::new("chmod").arg("755").arg(dir.join("gh")).status().is_ok_and(|done| done.success()));
    // SAFETY: the pictures are drawn by one thread.
    unsafe {
        std::env::set_var("SKBD_REPOS_DIR", &repos);
        std::env::set_var("SKBD_GH_BIN", dir.join("gh"));
    }

    let ops = Ops::at(Store::at(cli::store_dir()));
    let front = json!({
        "id": TASK, "title": "Rate limits reset at midnight UTC", "status": "triaged",
        "refs": [{
            "ref": "github:acme/api#9", "kind": "pr", "state": "open", "theirs": true, "author": "ada",
            "url": "https://github.com/acme/api/pull/9", "title": "Count requests over a rolling window",
            "headRefName": "rolling", "baseRefName": "main", "lastCommitAt": "2026-12-20T09:00:00Z",
        }],
        "reviews": { "github:acme/api#9": {
            "verdict": "changes-needed", "note": "left() can underflow", "at": "2026-12-21T09:00:00Z",
            "commit": "2026-12-20T09:00:00Z",
        } },
    });
    ops.store.write(TASK, &serde_json::from_value(front).expect("the sample task parses"), "").expect("it is kept");
    // Two more pull requests sit on it, each in a task of its own.
    let above = [
        (10, "rolling", "headers", "draft", "Say how many requests are left in a header"),
        (11, "headers", "dashboard", "open", "Show the allowance on the dashboard"),
    ];
    for (number, base, head, state, title) in above {
        let front = json!({
            "id": format!("t-acme-api-{number}"), "title": title, "status": "triaged",
            "refs": [{
                "ref": format!("github:acme/api#{number}"), "kind": "pr", "state": state, "theirs": true,
                "url": format!("https://github.com/acme/api/pull/{number}"), "title": title,
                "headRefName": head, "baseRefName": base, "lastCommitAt": "2026-12-20T09:00:00Z",
            }],
        });
        let front = serde_json::from_value(front).expect("the sample task parses");
        ops.store.write(&format!("t-acme-api-{number}"), &front, "").expect("it is kept");
    }
    let subject = skbd_ops::changes::subject(&ops, TASK, None).expect("the task has changes");
    subject.fetch_if_stale().expect("the pull request is read");
    skbd_ops::posting::sync(&ops, &subject).expect("the threads are read");
    let span = subject.span(skbd_ops::changes::Version::Pushed).expect("its commits are here");
    let claude = || By::Agent("claude".into());
    let ago = |minutes: i64| {
        (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let add = |at: &str, comment: Comment| {
        let place = Place { side: Side::New, ..comments::parse_place(at) };
        comments::add(&ops, TASK, &span, Comment { place, ..comment }).expect("the comment is kept")
    };
    add(
        "src/limits.rs:27-29",
        Comment {
            by: claude(),
            finding: true,
            blocking: true,
            text: "`left` can underflow. `allowed` is read from the config on each request, so it can drop below what was already made in this window.".into(),
            suggestion: Some("    pub fn left(&self, limits: &Limits) -> usize {\n        limits.allowed.saturating_sub(self.made.len())\n    }\n".into()),
            ..Comment::default()
        },
    );
    let asked = add(
        "src/limits.rs:19",
        Comment {
            text: "Does this run once per request, or once per client?".into(),
            asked: Some(Asked { sent_at: Some(ago(9)), ..Asked::default() }),
            ..Comment::default()
        },
    );
    add(
        "web/usage.ts:1",
        Comment {
            by: claude(),
            finding: true,
            text: "The default of 1000 repeats the server's setting.".into(),
            ..Comment::default()
        },
    );
    add(
        "src/server.rs:4",
        Comment { text: "Name what is counted here.".into(), in_review: true, ..Comment::default() },
    );
    add(
        "docs/limits.md:1",
        Comment {
            text: "Say which clients this is about. The dashboard has a limit of its own, and nobody reading this page would know that the two are counted apart from each other.".into(),
            asked: Some(Asked { sent_at: Some(ago(40)), ..Asked::default() }),
            resolved_at: Some(ago(20)),
            ..Comment::default()
        },
    );
    comments::change(&ops.store.dir, TASK, |book| {
        let comment = book.find_mut(&asked).expect("it was just made");
        comment.replies.push(Reply {
            id: "r-1".into(),
            by: claude(),
            at: ago(7),
            text: "Once per request. `serve` keeps one `Counter` for each client, so the queue holds at most `allowed` times.".into(),
            ..Reply::default()
        });
        comment.addressed = Some(Addressed { at: ago(7), ..Addressed::default() });
        let github = book.comments.iter_mut().find(|comment| comment.thread.is_some()).expect("one was read");
        github.replies.push(Reply {
            id: "r-2".into(),
            at: ago(3),
            text: "Is that so for a client on the old limit too?".into(),
            asked: Some(Asked { sent_at: Some(ago(3)), ..Asked::default() }),
            ..Reply::default()
        });
        github.replies.push(Reply {
            id: "r-3".into(),
            by: claude(),
            at: ago(2),
            text: "Yes. src/server.rs:4 drops the old counter, and the new one in `limits.rs` starts empty.".into(),
            ..Reply::default()
        });
        Ok(())
    })
    .expect("the reply is kept");
}

type Step = Box<dyn FnOnce(&mut ReviewPane, &mut Window, &mut Context<ReviewPane>)>;

/// Draw the pane's pictures, or only the ones named in `wanted`.
pub fn draw(out: &Path, room: (f32, f32), wanted: &[String], cx: &mut VisualTestAppContext) {
    fill(&cli::store_dir().join("pane"));
    let mut made = None;
    let window = cx
        .open_offscreen_window(size(px(room.0), px(room.1)), |window, cx| {
            let view = cx.new(BoardView::new);
            made = Some(view.clone());
            cx.new(|cx| gpui::base::Root::new(view, window, cx))
        })
        .expect("the window opens");
    let board = made.expect("the window was built");
    cx.run_until_parked();
    let pane = cx
        .update_window(window.into(), |_, window, cx| {
            board.update(cx, |view, cx| {
                for task in ["t-acme-api-4", "t-acme-api-2", TASK] {
                    view.open_pane(task, None, cx);
                }
                view.front_pane(window, cx).expect("the task is there")
            })
        })
        .expect("the window is open");
    let steps: Vec<(&str, Step)> = vec![
        (
            "pane",
            Box::new(|pane, _, cx| {
                pane.open_file("src/limits.rs", None, cx);
                let at = |minutes: i64| {
                    Some(
                        (chrono::Utc::now() - chrono::Duration::minutes(minutes))
                            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    )
                };
                let from = From::Reply { kind: "claude".into(), title: "Claude".into(), session: None };
                pane.said = vec![Entry {
                    at: at(30),
                    from,
                    text: "The PR does what it says. One finding blocks it, in `left`.".into(),
                }];
            }),
        ),
        (
            "pane-thread",
            Box::new(|pane, _, cx| {
                let id = pane
                    .reading
                    .as_ref()
                    .and_then(|r| r.comments().find(|c| !c.replies.is_empty()))
                    .map(|c| c.id.clone());
                pane.open_thread(&id.expect("one has a reply"), cx);
            }),
        ),
        (
            "pane-github-thread",
            Box::new(|pane, window, cx| {
                let on = pane.reading.as_ref().and_then(|r| r.comments().find(|c| c.thread.is_some()));
                let id = on.expect("one is on GitHub").id.clone();
                pane.open_thread(&id, cx);
                pane.show_commented(true, cx);
                pane.say.update(cx, |say, cx| say.set_value("Say so in the docs.", window, cx));
            }),
        ),
        (
            "pane-suggest",
            Box::new(|pane, window, cx| {
                let quote =
                    "        while self.made.front().is_some_and(|at| now - *at >= limits.window) {".to_string();
                let place = Place {
                    path: "src/limits.rs".into(),
                    lines: Some((32, 32)),
                    quote: quote.clone(),
                    ..Place::default()
                };
                pane.show_commented(false, cx);
                pane.say.update(cx, |say, cx| say.set_value("", window, cx));
                pane.go(super::Stop { path: Some("src/limits.rs".into()), line: Some(30), ..Default::default() }, cx);
                pane.write_on(place, Some(quote), window, cx);
            }),
        ),
        (
            "pane-search",
            Box::new(|pane, _, cx| {
                pane.writing.clear();
                pane.look_for("Counter".into(), cx);
            }),
        ),
        (
            "pane-find-all",
            Box::new(|pane, _, cx| {
                pane.source.search = None;
                pane.ask_find(true, cx);
            }),
        ),
        ("pane-find-all-typed", Box::new(|pane, window, cx| pane.find.type_in(true, "allowed", window, cx))),
        (
            "pane-find",
            Box::new(|pane, _, cx| {
                pane.source.search = None;
                pane.ask_find(false, cx);
            }),
        ),
        ("pane-find-typed", Box::new(|pane, window, cx| pane.find.type_in(false, "limits", window, cx))),
        (
            "pane-look",
            Box::new(|pane, window, cx| {
                pane.close_find(cx);
                pane.open_last_look(window, cx);
            }),
        ),
        (
            "pane-read",
            Box::new(|pane, _, cx| {
                pane.sheet = None;
                pane.show_commented(false, cx);
                pane.mark_read("tests", true, cx);
                pane.mark_read("docs/limits.md", true, cx);
                pane.go(super::Stop { path: Some("src/limits.rs".into()), line: Some(1), ..Default::default() }, cx);
            }),
        ),
        ("pane-read-hunk", Box::new(|pane, _, cx| pane.read_first_hunk(cx))),
        ("pane-new-pr", Box::new(|pane, window, cx| pane.open_new_pr(window, cx))),
        (
            "pane-commit",
            Box::new(|pane, _, cx| {
                let look = pane.reading.as_ref().and_then(|reading| reading.look.as_ref());
                let sha = look.expect("there are changes").span.commit.clone();
                pane.open_commit(&sha, cx);
            }),
        ),
        ("pane-commit-scrolled", Box::new(|pane, _, cx| pane.scroll_commit("src/limits.rs", 20, cx))),
        (
            "pane-split",
            Box::new(|pane, _, cx| {
                pane.sheet = None;
                pane.turn_split(cx);
            }),
        ),
        ("pane-wrap", Box::new(|pane, _, cx| pane.turn_wrap(cx))),
        (
            "pane-stack",
            Box::new(|pane, _, cx| {
                pane.turn_wrap(cx);
                pane.dropped = Some(super::stack::Drop::Stack);
            }),
        ),
        (
            "pane-offer",
            Box::new(|pane, window, cx| {
                pane.dropped = None;
                let place = Place { path: "src/limits.rs".into(), lines: Some((8, 8)), ..Place::default() };
                pane.write_on(place, None, window, cx);
                let words = pane.writing.last().expect("the box is open").words.clone();
                words.update(cx, |words, cx| words.insert("The same check is in @./", window, cx));
                pane.offer(&words, cx);
            }),
        ),
        ("pane-subject", Box::new(|pane, _, _| pane.dropped = Some(super::stack::Drop::Subject))),
        (
            "pane-renamed",
            Box::new(|pane, _, cx| {
                pane.dropped = None;
                pane.turn_split(cx);
                pane.open_file("tests/snapshots/api__rolling__limits__a_burst_at_midnight.snap", None, cx);
            }),
        ),
        ("pane-renamed-edited", Box::new(|pane, _, cx| pane.open_file("web/usage/meter.ts", None, cx))),
        (
            "pane-agent",
            Box::new(|pane, window, cx| {
                let board = pane.board.upgrade().expect("the board is there");
                board.update(cx, |view, cx| {
                    let said = b"\x1b[1m> Does this run once per request, or once per client?\x1b[0m\r\n\r\n\x1b[32m*\x1b[0m Read(src/server.rs)\r\n\x1b[32m*\x1b[0m Bash(cargo test limits)\r\n  test a_burst_at_midnight ... \x1b[32mok\x1b[0m\r\n";
                    view.hub.update(cx, |hub, cx| {
                        hub.seed("work", Some("working"), said, cx);
                        hub.seed("review", Some("idle"), b"$ ", cx);
                    });
                    let agents = ["work", "review"].map(|action| crate::model::Herdr {
                        action: Some(action.into()),
                        kind: Some("claude".into()),
                        driver: Some("builtin".into()),
                        term: Some(format!("term-{action}")),
                        status: Some("working".into()),
                        ..Default::default()
                    });
                    // The review board holds copies of the tasks it lists.
                    for task in view.board.groups.values_mut().flatten().filter(|task| task.id == TASK) {
                        task.agents = agents.to_vec();
                    }
                });
                pane.watch_agent(window, cx);
            }),
        ),
    ];
    for (name, step) in steps {
        cx.update_window(window.into(), |_, window, cx| {
            pane.update(cx, |pane, cx| {
                step(pane, window, cx);
                cx.notify();
            });
        })
        .expect("the window is open");
        if !wanted.is_empty() && !wanted.iter().any(|one| one == name) {
            continue;
        }
        for _ in 0..8 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(50));
            let _ = cx.capture_screenshot(window.into());
        }
        let picture = cx.capture_screenshot(window.into()).expect("the window draws");
        picture.save(out.join(format!("{name}.png"))).expect("the picture is saved");
        println!("{name}");
        if name == "pane-read-hunk" {
            press_lines(out, window.into(), cx);
        }
    }
}

/// The pointer on a changed line, and then dragging that line's comment button down.
fn press_lines(out: &Path, window: gpui::AnyWindowHandle, cx: &mut VisualTestAppContext) {
    let (left, bare) = (gpui::MouseButton::Left, gpui::Modifiers::none());
    let (from, to) = (point(px(344.), px(328.)), point(px(344.), px(366.)));
    let shot = |cx: &mut VisualTestAppContext, name: &str| {
        for _ in 0..3 {
            cx.run_until_parked();
            let _ = cx.capture_screenshot(window);
        }
        let picture = cx.capture_screenshot(window).expect("the window draws");
        picture.save(out.join(format!("{name}.png"))).expect("the picture is saved");
        println!("{name}");
    };
    cx.simulate_mouse_move(window, from, None, bare);
    shot(cx, "pane-hunk-hover");
    cx.simulate_mouse_down(window, from, left, bare);
    cx.simulate_mouse_move(window, to, left, bare);
    shot(cx, "pane-lines-drag");
    cx.simulate_mouse_up(window, to, left, bare);
    shot(cx, "pane-lines-dropped");
    let away = point(px(10.), px(10.));
    cx.simulate_mouse_move(window, away, None, bare);
}

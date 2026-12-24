//! The pictures in the guides: one task followed from an open issue to a merge.
//!
//! The rest of the board is the sample one. Nothing here runs an agent, so the
//! terminals show words written below.

use gpui::Context;
use skbd_ops::asks::{self, Choice, Question};
use skbd_ops::edit::{self, New};
use skbd_ops::preview;

use super::{Step, close_all, job, show_reviews, showcase};
use crate::field::Field;
use crate::model::{Herdr, Loop, Ref, Review, Task};
use crate::{BoardView, cli};

const ID: &str = "t-acme-api-412";

const WORK: &str =
    "\x1b[2m> Task t-acme-api-412: Export drops the last row of a page. Fix it here and open a draft PR.\x1b[0m\r
\r
The issue says page 2 of an export is one row short. I'll write a test that shows it.\r
\r
\x1b[36m$\x1b[0m cargo test export\r
test export::keeps_every_row ... \x1b[31mFAILED\x1b[0m\r
  left: 99\r
 right: 100\r
\r
Reproduced. `rows_of` stops at `page.end - 1`, but `end` is already one past the last row.\r
\r
\x1b[1msrc/export/pages.rs\x1b[0m\r
\x1b[31m-  for row in page.start..page.end - 1 {\x1b[0m\r
\x1b[32m+  for row in page.start..page.end {\x1b[0m\r
\r
\x1b[36m$\x1b[0m cargo test export\r
test result: \x1b[32mok\x1b[0m. 14 passed; 0 failed\r
\r
";

const ASKS: &str = "The spreadsheet export has a copy of the same loop, so it drops a row too.\r\n";

const REVIEW: &str = "\x1b[2m> Review acme/api#433. Record a verdict when you are done.\x1b[0m\r
\r
Reading the diff and the code that calls it.\r
\r
\x1b[36m$\x1b[0m gh pr diff 433 --repo acme/api\r
\x1b[1msrc/export/pages.rs\x1b[0m\r
\x1b[1msrc/export/sheet.rs\x1b[0m\r
\x1b[1mtests/export.rs\x1b[0m\r
\r
Both loops now end at `page.end`. Checking that an empty page still writes no rows.\r
\r
\x1b[36m$\x1b[0m cargo test export::empty_page\r
test result: \x1b[32mok\x1b[0m. 1 passed; 0 failed\r
\r
";

const BODY: &str = "## What was wrong

An export left out the last row of every page. `rows_of` stopped at `page.end - 1`, but `page.end` is
already one past the last row.

## What changed

- The CSV export writes every row.
- The spreadsheet export had a copy of the loop, and it is fixed too.

| Export | Rows before | Rows after |
| --- | --- | --- |
| CSV, 3 pages of 100 | 297 | 300 |

Fixes #412
";

/// The sample board with the followed task moved to a lane.
fn follow(v: &mut BoardView, lane: &str, change: impl FnOnce(&mut Task)) {
    close_all(v);
    showcase(v);
    v.asks.clear();
    v.board.repos = vec!["acme/api".into(), "acme/web".into(), "acme/cli".into()];
    v.board.default_repo = Some("acme/api".into());
    let todo = v.board.groups.get_mut("todo").expect("the sample board has a task to start");
    let mut task = todo.remove(0);
    task.id = ID.into();
    task.lane = lane.into();
    change(&mut task);
    v.board.groups.entry(lane.into()).or_default().insert(0, task);
    v.selected = Some(ID.into());
    v.sync_lists();
}

/// Put an agent's terminal up, showing `words`, in place of the one it had.
fn terminal(v: &mut BoardView, action: &str, status: &str, words: &str, cx: &mut Context<BoardView>) {
    v.hub.update(cx, |hub, cx| {
        hub.forget(&format!("term-{action}"), cx);
        hub.seed(action, Some(status), words.as_bytes(), cx)
    });
    let tasked = ["term-work", "term-review"].map(String::from).into();
    v.terminals.update(cx, |pane, cx| pane.set_tasked(tasked, cx));
}

fn agent(action: &str, kind: &str, status: &str) -> Herdr {
    Herdr {
        action: Some(action.into()),
        kind: Some(kind.into()),
        driver: Some("builtin".into()),
        term: Some(format!("term-{action}")),
        status: Some(status.into()),
        ..Herdr::default()
    }
}

fn pull(state: &str, ci: &str) -> Ref {
    Ref {
        kind: "pr".into(),
        provider: "github".into(),
        label: "acme/api#433".into(),
        url: Some("https://github.com/acme/api/pull/433".into()),
        title: Some("fix: export the last row of each page".into()),
        state: Some(state.into()),
        ci: Some(ci.into()),
        ..Ref::default()
    }
}

fn working(task: &mut Task) {
    task.status = Some("running".into());
    task.branch = Some("fix/issue-412".into());
    task.agents = vec![agent("work", "claude", "working")];
    task.review_loop = Some(Loop { round: 1, max: 5, last: Some("work".into()), ..Loop::default() });
}

fn passed(task: &mut Task) {
    task.status = Some("pr-open".into());
    task.branch = Some("fix/issue-412".into());
    task.review = Some(Review {
        verdict: "passed".into(),
        note: Some("Both exports write every row, and an empty page still writes none.".into()),
        ..Review::default()
    });
}

/// Every picture the guides use, in the order they are drawn.
pub fn steps() -> Vec<(&'static str, Step)> {
    vec![
        (
            "board",
            Box::new(|v, _| {
                follow(v, "todo", |_| {});
                v.selected = None;
            }),
        ),
        ("card-menu", Box::new(|v, _| v.menu = Some((ID.into(), gpui::point(gpui::px(250.), gpui::px(150.)))))),
        (
            "agent-working",
            Box::new(|v, cx| {
                follow(v, "active", working);
                terminal(v, "work", "working", WORK, cx);
                v.open_terminal(ID, "term-work", cx);
            }),
        ),
        (
            "agent-asks",
            Box::new(|v, cx| {
                follow(v, "mine", |task| {
                    working(task);
                    task.reasons = vec!["agent asks: Fix the spreadsheet export in this PR too?".into()];
                    task.agents = vec![agent("work", "claude", "blocked")];
                });
                terminal(v, "work", "blocked", &format!("{WORK}{ASKS}"), cx);
                let choice = |label: &str, about: &str| Choice { label: label.into(), description: Some(about.into()) };
                let question = Question {
                    question: "Fix the spreadsheet export in this PR too?".into(),
                    options: vec![
                        choice("Yes, fix both", "one PR, and one more test"),
                        choice("CSV only", "I file an issue for the spreadsheet"),
                    ],
                    ..Question::default()
                };
                asks::put(&cli::store_dir(), ID, Some("term-work"), vec![question]).expect("the question is kept");
                v.asks_read = false;
                v.sync_asks(cx);
                v.open_terminal(ID, "term-work", cx);
            }),
        ),
        (
            "draft",
            Box::new(|v, cx| {
                follow(v, "mine", |task| {
                    working(task);
                });
                let body = cli::store_dir().join("pr.md");
                std::fs::write(&body, BODY).expect("the store is writable");
                let asked = job(cli::run(|ops| {
                    preview::ask(ops, &body, Some("PR body"), Some("open the draft PR with this body"))
                }));
                v.drafts_read = false;
                v.sync_drafts(cx);
                v.drafts.retain(|draft| draft.preview.id == asked.id);
                v.drafts[0].preview.task = Some(ID.into());
                v.open_terminal(ID, "term-work", cx);
            }),
        ),
        (
            "review-loop",
            Box::new(|v, cx| {
                follow(v, "active", |task| {
                    working(task);
                    task.prs = vec![pull("draft", "passing")];
                    task.agents = vec![agent("work", "claude", "idle"), agent("review", "codex", "working")];
                    task.review_loop = Some(Loop { round: 1, max: 5, last: Some("review".into()), ..Loop::default() });
                });
                terminal(v, "work", "idle", WORK, cx);
                terminal(v, "review", "working", REVIEW, cx);
                v.open_terminal(ID, "term-review", cx);
            }),
        ),
        (
            "review-passed",
            Box::new(|v, cx| {
                follow(v, "mine", |task| {
                    passed(task);
                    task.job = "pr".into();
                    task.prs = vec![pull("draft", "passing")];
                });
                v.hub.update(cx, |hub, cx| ["term-work", "term-review"].map(|term| hub.forget(term, cx)));
                v.open_detail(ID, cx);
            }),
        ),
        (
            "ready-to-merge",
            Box::new(|v, _| {
                follow(v, "ready", |task| {
                    passed(task);
                    task.prs = vec![Ref {
                        review_decision: Some("APPROVED".into()),
                        mergeable: Some("MERGEABLE".into()),
                        merge_state_status: Some("CLEAN".into()),
                        merge_ready: true,
                        ..pull("open", "passing")
                    }];
                });
            }),
        ),
        (
            "inbox",
            Box::new(|v, cx| {
                let url = "https://github.com/acme/api/issues/412".to_string();
                job(cli::run(|ops| edit::new(ops, &New { url, ..New::default() })));
                let said = "**The last row of every page was missing.** `rows_of` stopped one short, and the spreadsheet export had a copy of the same loop.\n\n- both exports write every row now\n- an empty page still writes none\n\nThe draft PR is open.";
                job(cli::run(|ops| edit::note(ops, ID, said)));
                let kept = std::fs::read_to_string(cli::store_dir().join(format!("tasks/{ID}.md"))).expect("a record");
                let body = kept.splitn(3, "---\n").nth(2).unwrap_or_default().to_string();
                follow(v, "active", |task| {
                    working(task);
                    task.prs = vec![pull("draft", "pending")];
                    task.body = body;
                });
                v.sync_threads(cx);
                v.inbox_at = Some(ID.into());
                v.toggle_inbox(cx);
            }),
        ),
        (
            "new-task",
            Box::new(|v, cx| {
                follow(v, "todo", |_| {});
                v.inbox = false;
                v.open_new_task(cx);
                if let Some(new) = v.creating.as_mut() {
                    new.draft = Field::area("Upgrade the TLS library in the API, and drop the workaround in the CLI.");
                    new.repos.picked = vec!["acme/api".into(), "acme/cli".into()];
                }
            }),
        ),
        (
            "checkouts",
            Box::new(|v, cx| {
                follow(v, "todo", |_| {});
                v.open_config(cx);
                v.show_section("repos", cx);
            }),
        ),
        (
            "review-board",
            Box::new(|v, cx| {
                follow(v, "todo", |_| {});
                show_reviews(v, cx);
            }),
        ),
    ]
}

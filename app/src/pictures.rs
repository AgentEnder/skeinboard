//! Pictures of the board, drawn off screen by the real renderer.
//!
//! The `pictures` example runs this. It fills the store at `SKBD_DIR` with a
//! few tasks and saves one PNG per state of the board. No window shows and no
//! sound plays. With `guides` after the folder it draws the
//! pictures in the guides instead, or only the ones named after that. `guides-close`
//! draws them in a smaller window, and `pane` draws the review pane, all of it or the pictures named after that. `states` draws what
//! shows only when something is wrong, and `narrow` after a set draws it in the smallest window.

mod tour;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, Context, VisualTestAppContext, point, px, size};
use skbd_ops::asks::{self, Choice, Question};
use skbd_ops::edit::{self, Attach, New, SetStatus};
use skbd_ops::preview;

use crate::model::{Feedback, Herdr, Loop, Task};
use crate::{BoardView, cli};

type Step = Box<dyn FnOnce(&mut BoardView, &mut Context<BoardView>)>;

const TITLES: [&str; 4] = [
    "Export drops the last row of a page",
    "Rate limits reset at midnight UTC",
    "Document the retry headers",
    "Config reload loses the cached token",
];

const NOTE: &str = "**The window is fixed, not rolling.** `limits.rs` rounds to the day, so:\n\n- a burst at 23:59 gets two allowances\n- a client west of UTC resets mid-afternoon\n\n| Window | Requests let through |\n| --- | --- |\n| fixed | 2000 |\n| rolling | 1000 |";

fn job<T>(done: cli::Done<T>) -> T {
    done.unwrap_or_else(|failure| panic!("{failure}"))
}

/// The draft in the pictures, with one of each thing a body tends to hold.
const BODY: &str = "## Current Behavior

This change make the daemon start 40% faster, because the **graph** is read from `.cache/graph` once.
See [the issue](https://github.com/acme/api/issues/4).

## Expected Behavior

- The watcher starts before the first scan.
- A cold start reads each file once.

```rust
let graph = read(&store)?;
```

| Run | Before | After |
| --- | --- | --- |
| cold | 4.1 s | 2.4 s |

<!-- Please link the issue being fixed. -->

Fixes #4
";

/// Four tasks, one of them running with a note and one with a PR, and a draft that waits.
fn fill() -> String {
    for (n, title) in TITLES.iter().enumerate() {
        let url = format!("https://github.com/acme/api/issues/{}", n + 1);
        job(cli::run(|ops| edit::new(ops, &New { url, title: Some(title.to_string()), ..New::default() })));
    }
    let running = SetStatus { id: "t-acme-api-2".into(), status: "running".into(), note: Some(NOTE.into()) };
    job(cli::run(|ops| edit::set_status(ops, &running)));
    let pr = Attach {
        id: "t-acme-api-4".into(),
        url: "https://github.com/acme/api/pull/9".into(),
        title: Some("Keep the token when the config reloads".into()),
        ..Attach::default()
    };
    job(cli::run(|ops| edit::attach(ops, &pr)));
    job(cli::run(|ops| edit::note(ops, "t-acme-api-2", NOTE)));
    let body = cli::store_dir().join("body.md");
    std::fs::write(&body, BODY).expect("the store is writable");
    job(cli::run(|ops| preview::ask(ops, &body, Some("PR body"), Some("post it as you")))).id
}

/// A home folder with a few checkouts in it.
fn sample_home() -> PathBuf {
    // A store at `<home>/.skeinboard` is where a person has it, so paths read as theirs do.
    let store = cli::store_dir();
    let home = store.parent().filter(|_| store.ends_with(".skeinboard")).map_or(store.join("home"), PathBuf::from);
    for repo in ["api", "web", "cli"] {
        let dir = home.join("repos").join(repo);
        std::fs::create_dir_all(&dir).expect("the store is writable");
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git").arg("-C").arg(&dir).args(args).output();
            assert!(done.is_ok_and(|out| out.status.success()), "git {args:?}");
        };
        git(&["init", "--quiet"]);
        git(&["remote", "add", "origin", &format!("https://github.com/acme/{repo}.git")]);
    }
    home
}

/// The board the guides show: a working day's tasks, one of each kind of card.
fn showcase(v: &mut BoardView) {
    let mut groups: std::collections::HashMap<String, Vec<serde_json::Value>> =
        serde_json::from_str(include_str!("pictures/showcase.json")).expect("the sample board parses");
    for task in groups.values_mut().flatten() {
        let ago = chrono::Duration::minutes(task["minutesAgo"].as_i64().unwrap_or_default());
        task["updated"] = (chrono::Utc::now() - ago).to_rfc3339().into();
    }
    let read = |tasks: Vec<serde_json::Value>| -> Vec<Task> {
        tasks.into_iter().map(|task| serde_json::from_value(task).expect("a sample task parses")).collect()
    };
    v.board.groups = groups.into_iter().map(|(lane, tasks)| (lane, read(tasks))).collect();
    v.selected = None;
    v.can_spawn = true;
    v.sync_lists();
}

pub fn draw(args: &[String]) {
    let out = PathBuf::from(args.first().expect("a folder for the pictures"));
    std::fs::create_dir_all(&out).expect("the folder can be made");
    // SAFETY: nothing else runs yet.
    unsafe {
        std::env::set_var("SKBD_MUTE", "1");
        std::env::set_var("SKBD_NO_SPAWN", "1");
        std::env::set_var("SKBD_NO_DAEMON", "1");
    }
    // The settings look for checkouts under the home folder, which is made up here too.
    let home = sample_home();
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("HOME", &home) };
    let draft = fill();

    let platform = gpui::platform::current_platform(false);
    let mut cx = VisualTestAppContext::with_asset_source(platform, Arc::new(gpui::assets::AllAssets));
    cx.update(|cx| {
        gpui::init(cx);
        crate::kit::init(cx);
        crate::bind_tab(cx);
    });
    // The guides show their pictures small, so a window with one thing in it is drawn smaller.
    let (wide, tall) = if args.get(1).is_some_and(|which| which == "guides-close") {
        (1080., 680.)
    } else if args.get(2).is_some_and(|size| size == "narrow") {
        (1190., 560.)
    } else {
        (1440., 900.)
    };
    #[cfg(unix)]
    if args.get(1).is_some_and(|which| which == "pane") {
        let wanted: Vec<String> = args[2..].iter().filter(|word| *word != "narrow").cloned().collect();
        return crate::pane::pictures::draw(&out, (wide, tall), &wanted, &mut cx);
    }
    let mut board = None;
    let window = cx
        .open_offscreen_window(size(px(wide), px(tall)), |window, cx| {
            let view = cx.new(BoardView::new);
            let focus = view.read(cx).focus.clone();
            window.focus(&focus, cx);
            board = Some(view.clone());
            cx.new(|cx| gpui::base::Root::new(view, window, cx))
        })
        .expect("the window opens");
    let board = board.expect("the window was built");

    let at = point(px(420.), px(260.));
    let steps: Vec<(&str, Step)> = vec![
        ("board", Box::new(|_, _| {})),
        ("card-menu", Box::new(move |v, _| v.menu = Some(("t-acme-api-1".into(), at)))),
        (
            "mixer",
            Box::new(|v, _| {
                v.menu = None;
                v.mixing = true;
            }),
        ),
        (
            "picker",
            Box::new(|v, _| {
                v.mixing = false;
                v.picking = true;
            }),
        ),
        (
            "detail",
            Box::new(|v, cx| {
                v.picking = false;
                v.open_detail("t-acme-api-2", cx);
            }),
        ),
        (
            "detail-link",
            Box::new(|v, cx| {
                let doc = "https://docs.example.com/config-reload/notes";
                job(cli::run(|ops| skbd_ops::link::link(ops, "t-acme-api-2", doc)));
                v.reload(cx);
                v.open_linking("t-acme-api-2", cx);
                v.linking.as_mut().expect("the box is open").draft.set("https://github.com/acme/api/pull/9");
            }),
        ),
        (
            "draft",
            Box::new(move |v, cx| {
                v.close_overlays();
                v.open_draft(&draft, cx);
            }),
        ),
        (
            "draft-edited",
            Box::new(|v, cx| {
                if let Some(reading) = v.reading_mut() {
                    reading.set_text(BODY.trim_end().replace("This change make", "This change makes"));
                    let note = |lines, quote: Option<&str>, text: &str| preview::Note {
                        lines: Some(lines),
                        quote: quote.map(str::to_string),
                        text: text.into(),
                    };
                    reading.notes.push(note((3, 3), Some("40% faster"), "Which benchmark? Cite it or drop the claim."));
                    reading.notes.push(note((8, 8), None, "Say what happens to a file that is already open."));
                }
                cx.notify();
            }),
        ),
        (
            "draft-writing",
            Box::new(|v, cx| {
                if let Some(reading) = v.reading_mut() {
                    reading.picked = Some((4, 4, "each file once".into()));
                    reading.at = 4;
                }
                v.note_draft(false, cx);
            }),
        ),
        (
            "draft-editing",
            Box::new(|v, cx| {
                if let Some(reading) = v.reading_mut() {
                    reading.start_edit(3);
                }
                cx.notify();
            }),
        ),
        (
            "composer",
            Box::new(|v, cx| {
                v.reading = None;
                v.open_composer(cx);
            }),
        ),
        (
            "new-task",
            Box::new(|v, cx| {
                v.composing = None;
                v.open_new_task(cx);
            }),
        ),
        (
            "rename",
            Box::new(|v, cx| {
                v.creating = None;
                v.open_rename("t-acme-api-1", cx);
            }),
        ),
        (
            "palette",
            Box::new(|v, cx| {
                v.renaming = None;
                v.run(crate::menubar::Command::Palette, cx);
            }),
        ),
        (
            "settings",
            Box::new(|v, cx| {
                v.spotlight = None;
                v.open_config(cx);
            }),
        ),
        ("settings-template", Box::new(|v, cx| v.open_brief("*", "rebase", cx))),
        ("settings-prompt", Box::new(|v, cx| v.open_brief("acme/api", "review-mine", cx))),
        (
            "inbox",
            Box::new(|v, cx| {
                v.configuring = None;
                v.toggle_inbox(cx);
            }),
        ),
        (
            "reviews",
            Box::new(|v, cx| {
                v.toggle_inbox(cx);
                v.toggle_reads(cx);
            }),
        ),
        (
            "filter",
            Box::new(|v, cx| {
                v.toggle_reads(cx);
                v.filter_menu = true;
            }),
        ),
    ];
    let mut cx = cx;
    let set = |cx: &mut VisualTestAppContext, step: Step| {
        cx.update(|cx| {
            board.update(cx, |view, cx| {
                step(view, cx);
                cx.notify();
            })
        });
    };
    let shot = |cx: &mut VisualTestAppContext, name: &str| {
        // A kit control is built in one frame and drawn in the next.
        for _ in 0..3 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(50));
            let _ = cx.capture_screenshot(window.into());
        }
        let picture = cx.capture_screenshot(window.into()).expect("the window draws");
        picture.save(out.join(format!("{name}.png"))).expect("the picture is saved");
        println!("{name}");
    };
    if args.get(1).is_some_and(|which| which.starts_with("guides")) {
        for (name, step) in tour::steps() {
            set(&mut cx, step);
            if args.len() > 2 && !args[2..].iter().any(|wanted| wanted == name) {
                continue;
            }
            // Whatever the last picture closed fades out first.
            for _ in 0..8 {
                cx.run_until_parked();
                cx.advance_clock(Duration::from_millis(50));
                let _ = cx.capture_screenshot(window.into());
            }
            shot(&mut cx, name);
        }
        return;
    }
    if args.get(1).is_some_and(|which| which == "states") {
        set(&mut cx, Box::new(|v, _| showcase(v)));
        for (name, step) in states() {
            set(
                &mut cx,
                Box::new(|v, cx| {
                    close_all(v);
                    step(v, cx);
                }),
            );
            shot(&mut cx, name);
            // Where the pointer rests, as shares of the window. A tooltip waits before it shows.
            let rests: &[(&str, f32, f32)] = match name {
                "failure-offer" => &[("tip-copy", 0.701, 0.855), ("tip-labels", 0.07, 0.204)],
                "marks" => &[("tip-notices", 0.44, 0.028), ("tip-ci", 0.804, 0.372)],
                "filters" => &[("tip-only", 0.88, 0.33)],
                "terminals" => &[("tip-widen", 0.950, 0.08)],
                _ => &[],
            };
            for (tip, x, y) in rests {
                let at = point(px(wide * x), px(tall * y));
                cx.simulate_mouse_move(window.into(), at, None, gpui::Modifiers::default());
                cx.advance_clock(Duration::from_secs(1));
                shot(&mut cx, tip);
            }
        }
        set(&mut cx, Box::new(|v, cx| v.terminals.update(cx, |pane, cx| pane.hide(cx))));
        // Two moments of the same board, which differ in what moves.
        for moment in ["moving-1", "moving-2"] {
            set(&mut cx, Box::new(|_, cx| cx.notify()));
            shot(&mut cx, moment);
            std::thread::sleep(Duration::from_millis(230));
        }
        return;
    }
    for (name, step) in steps {
        set(&mut cx, step);
        shot(&mut cx, name);
    }

    set(
        &mut cx,
        Box::new(|v, _| {
            v.filter_menu = false;
            for task in v.board.groups.values_mut().flatten() {
                task.labels = vec!["area: auth".into(), "type: bug".into()];
                task.projects = vec!["Platform".into()];
                task.priority = Some(crate::model::Priority { rank: 2, name: "High".into() });
            }
        }),
    );
    shot(&mut cx, "tags");
    set(
        &mut cx,
        Box::new(|v, _| {
            v.scanning = true;
            v.help = true;
        }),
    );
    // The dialog fades in.
    for _ in 0..8 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(50));
        let _ = cx.capture_screenshot(window.into());
    }
    shot(&mut cx, "help");
    set(
        &mut cx,
        Box::new(|v, cx| {
            v.help = false;
            v.scanning = false;
            v.say("copied the selection", cx);
        }),
    );
    // The notification slides in over 400ms.
    for _ in 0..10 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(50));
        let _ = cx.capture_screenshot(window.into());
    }
    shot(&mut cx, "toast");

    // The pointer. These places are where the 1440 by 900 window draws each thing.
    let (left, bare) = (gpui::MouseButton::Left, gpui::Modifiers::none());
    let (refetch, away) = (point(px(416.), px(729.)), point(px(700.), px(700.)));
    set(
        &mut cx,
        Box::new(|v, cx| {
            v.filter_menu = false;
            v.open_detail("t-acme-api-2", cx);
        }),
    );
    shot(&mut cx, "pointer-rest");
    cx.simulate_mouse_move(window.into(), refetch, None, bare);
    shot(&mut cx, "pointer-hover");
    cx.simulate_mouse_down(window.into(), refetch, left, bare);
    shot(&mut cx, "pointer-press");
    cx.simulate_mouse_move(window.into(), away, left, bare);
    cx.simulate_mouse_up(window.into(), away, left, bare);

    // A drag from the title into the note selects across the two.
    let (title, note) = (point(px(384.), px(167.)), point(px(640.), px(266.)));
    cx.simulate_mouse_down(window.into(), title, left, bare);
    cx.simulate_mouse_move(window.into(), note, left, bare);
    shot(&mut cx, "pointer-select");
    cx.simulate_mouse_up(window.into(), note, left, bare);

    // A press a quarter of the way along a slider sets it there.
    let quarter = point(px(812.), px(319.));
    set(
        &mut cx,
        Box::new(|v, _| {
            v.close_overlays();
            v.mixing = true;
        }),
    );
    shot(&mut cx, "pointer-rest-mixer");
    cx.simulate_mouse_down(window.into(), quarter, left, bare);
    shot(&mut cx, "pointer-slide-press");
    // The first move starts the drag, and the slider follows it from the next frame.
    let (near, far) = (point(px(830.), px(319.)), point(px(878.), px(319.)));
    cx.simulate_mouse_move(window.into(), near, left, bare);
    cx.run_until_parked();
    let _ = cx.capture_screenshot(window.into());
    cx.simulate_mouse_move(window.into(), far, left, bare);
    shot(&mut cx, "pointer-slide-drag");
    cx.simulate_mouse_up(window.into(), far, left, bare);

    // A draft beside its task, and the seam between them dragged to the right.
    set(
        &mut cx,
        Box::new(|v, cx| {
            v.close_overlays();
            v.drafts[0].preview.task = Some("t-acme-api-2".to_string());
            v.open_detail("t-acme-api-2", cx);
        }),
    );
    shot(&mut cx, "beside");
    let (seam, on, to) = (point(px(722.), px(450.)), point(px(760.), px(450.)), point(px(900.), px(450.)));
    cx.simulate_mouse_move(window.into(), seam, None, bare);
    shot(&mut cx, "beside-hover");
    cx.simulate_mouse_down(window.into(), seam, left, bare);
    cx.simulate_mouse_move(window.into(), on, left, bare);
    cx.run_until_parked();
    let _ = cx.capture_screenshot(window.into());
    cx.simulate_mouse_move(window.into(), to, left, bare);
    shot(&mut cx, "beside-dragged");
    cx.simulate_mouse_up(window.into(), to, left, bare);
    set(
        &mut cx,
        Box::new(|v, cx| {
            v.close_detail();
            v.toggle_inbox(cx);
            v.show_draft_beside(false);
        }),
    );
    shot(&mut cx, "beside-inbox");

    for (name, step) in dialogs() {
        set(
            &mut cx,
            Box::new(|v, cx| {
                close_all(v);
                step(v, cx);
            }),
        );
        shot(&mut cx, name);
        // Pointing at a row that opens a menu shows it.
        if name == "busy-menu" {
            let row = cx
                .update_window(window.into(), |_, window, _| {
                    let all = gpui::base::test_support::snapshots(window);
                    all.iter().find(|one| one.label() == Some("review")).map(|one| one.bounds().center())
                })
                .expect("the window is open")
                .expect("the menu has a review row");
            cx.simulate_mouse_move(window.into(), row, None, bare);
            shot(&mut cx, "busy-menu-open");
        }
    }

    // The menus as Linux and Windows have them, along the top of the window.
    set(&mut cx, Box::new(|v, _| v.close_overlays()));
    cx.update(|cx| {
        let shown = crate::menubar::Shown::of(board.read(cx));
        crate::menubar::show_strip(&shown, &board, cx);
    });
    shot(&mut cx, "menu-strip");
    let menu = cx
        .update_window(window.into(), |_, window, _| {
            let all = gpui::base::test_support::snapshots(window);
            all.iter().find(|one| one.label() == Some("Board")).map(|one| one.bounds().center())
        })
        .expect("the window is open")
        .expect("the strip has a Board menu");
    cx.simulate_mouse_down(window.into(), menu, left, bare);
    cx.simulate_mouse_up(window.into(), menu, left, bare);
    shot(&mut cx, "menu-strip-open");
}

/// Close whatever the last picture left open.
fn close_all(v: &mut BoardView) {
    v.close_overlays();
    v.drafts.clear();
    v.reading = None;
    v.creating = None;
    v.launching = None;
    v.adding = None;
    v.reviewing = None;
    v.closing = None;
    v.choosing = None;
    v.working_in = None;
    v.configuring = None;
}

/// The dialogs that need agents to be on, and a card with one of everything.
/// No agent starts, since nothing here presses a button.
fn dialogs() -> Vec<(&'static str, Step)> {
    let section = |name: &'static str| -> Step {
        Box::new(move |v, cx| {
            v.open_config(cx);
            v.show_section(name, cx);
        })
    };
    vec![
        (
            "busy-board",
            Box::new(|v, _| {
                v.inbox = false;
                v.can_spawn = true;
                v.board.repos = vec!["acme/api".into(), "acme/web".into(), "acme/cli".into()];
                v.board.default_repo = Some("acme/api".into());
                let mut staged: Vec<Task> = v
                    .board
                    .groups
                    .values_mut()
                    .flat_map(|lane| lane.extract_if(.., |t| t.id == "t-acme-api-4").collect::<Vec<_>>())
                    .collect();
                staged.iter_mut().for_each(stage);
                v.board.groups.entry("mine".into()).or_default().extend(staged);
                v.sync_lists();
            }),
        ),
        ("busy-menu", Box::new(|v, _| v.menu = Some(("t-acme-api-4".into(), point(px(420.), px(200.)))))),
        ("busy-detail", Box::new(|v, cx| v.open_detail("t-acme-api-4", cx))),
        ("launch", Box::new(|v, cx| v.open_launch("t-acme-api-1", cx))),
        ("add-agent", Box::new(|v, cx| v.open_add_agent("t-acme-api-4", cx))),
        ("review", Box::new(|v, cx| v.open_review(cx))),
        ("work-in", Box::new(|v, cx| v.open_work_in("t-acme-api-1", cx))),
        ("checkout", Box::new(|v, cx| v.open_checkout_picker(None, "acme/api", cx))),
        ("close-issue", Box::new(|v, cx| v.ask_close("t-acme-api-1", "acme/api#1", cx))),
        ("new-task-repos", Box::new(|v, cx| v.open_new_task(cx))),
        ("settings-repos", section("repos")),
        ("settings-agents", section("agents")),
        ("settings-board", section("board")),
        ("settings-plugins", section("plugins")),
        (
            "ask",
            Box::new(|v, cx| {
                let choice = |label: &str, about: &str| Choice { label: label.into(), description: Some(about.into()) };
                let base = Question {
                    question: "Which base should the fix go on?".into(),
                    header: Some("Base".into()),
                    options: vec![choice("master", "ships in the next minor"), choice("22.x", "ships as a patch")],
                    multi_select: false,
                };
                let skip = Question { question: "Anything to skip?".into(), ..Question::default() };
                asks::put(&cli::store_dir(), "t-acme-api-1", None, vec![base, skip]).expect("the question is kept");
                v.reload(cx);
            }),
        ),
        ("ask-detail", Box::new(|v, cx| v.open_detail("t-acme-api-1", cx))),
    ]
}

/// What shows only when something goes wrong or waits on a second press.
fn states() -> Vec<(&'static str, Step)> {
    vec![
        (
            "their-ci-menu",
            Box::new(|v, _| {
                let mut theirs = v.task("s8").expect("the sample has a red PR").clone();
                theirs.lane = "reading".into();
                theirs.prs.iter_mut().for_each(|pr| pr.theirs = true);
                theirs.id = "theirs".into();
                v.board.groups.entry("reading".into()).or_default().push(theirs);
                v.menu = Some(("theirs".into(), point(px(420.), px(90.))));
            }),
        ),
        (
            "palette-task",
            Box::new(|v, cx| {
                v.selected = Some("s8".into());
                v.open_spotlight(cx);
            }),
        ),
        ("review-board", Box::new(show_reviews)),
        ("card-chips", Box::new(show_chips)),
        ("their-ci-detail", Box::new(|v, cx| v.open_detail("theirs", cx))),
        (
            "failures",
            Box::new(|v, _| {
                let failure = |text: &str| cli::Failure { text: text.into(), kind: cli::Kind::Other };
                v.failed.insert("s1".into(), failure("gh: could not resolve to a PullRequest"));
                let kind = cli::Kind::NoCheckout { slug: "acme/web".into() };
                v.failed.insert("".into(), cli::Failure { text: "no checkout of acme/web was found".into(), kind });
            }),
        ),
        (
            "failure-offer",
            Box::new(|v, _| {
                v.failed.remove("");
                v.offer = Some(crate::overlay::Offer {
                    text: "the agent's tab is gone".into(),
                    label: "resume",
                    run: crate::overlay::OfferRun::Resume { id: "s1".into() },
                });
            }),
        ),
        (
            "marks",
            Box::new(|v, _| {
                v.failed.clear();
                v.offer = None;
                v.newer_build = true;
                v.notices = true;
                crate::notice::pretend_refused();
                v.scan_linear = Some("linear skipped: the token was refused".into());
                if let Some(agent) = v.board.groups.values_mut().flatten().find_map(|t| t.agents.first_mut()) {
                    agent.status = Some("blocked".into());
                }
            }),
        ),
        (
            "composer-link",
            Box::new(|v, cx| {
                v.newer_build = false;
                v.notices = false;
                v.scan_linear = None;
                v.open_composer(cx);
                if let Some(composer) = v.composing.as_mut() {
                    composer.linking = Some(crate::field::Field::line("https://github.com/acme/api/issues/412"));
                }
            }),
        ),
        (
            "filters",
            Box::new(|v, _| {
                v.composing = None;
                v.filter_menu = true;
            }),
        ),
        (
            "checkout-use",
            Box::new(|v, cx| {
                v.composing = None;
                v.open_checkout_picker(None, "acme/api", cx);
            }),
        ),
        (
            "confirm",
            Box::new(|v, _| {
                for task in v.board.groups.values_mut().flatten() {
                    let (id, theirs) = (task.id.clone(), task.prs.iter().any(|pr| pr.theirs));
                    if let Some(pr) = task.prs.first_mut().filter(|_| !theirs) {
                        pr.state = Some("draft".into());
                        if pr.label == "acme/web#94" {
                            v.confirming = Some((id, crate::menu::Action::AskReady(pr.label.clone())));
                        }
                    }
                }
            }),
        ),
        (
            "terminals",
            Box::new(|v, cx| {
                let shown =
                    b"~/repos/api $ cargo test export\r\ntest result: ok. 12 passed; 0 failed\r\n~/repos/api $ ";
                v.hub.update(cx, |hub, cx| {
                    hub.seed("api", None, shown, cx);
                    hub.seed("web", None, b"~/repos/web $ ", cx);
                });
                v.terminals.update(cx, |pane, cx| pane.show("term-api", cx));
            }),
        ),
    ]
}

/// The review board with a card in each state it tends to hold.
fn show_reviews(v: &mut BoardView, cx: &mut Context<BoardView>) {
    let sample = v.task("s4").expect("the sample has somebody else's PR").clone();
    let card = |number: u32, column: &str, author: &str, title: &str, change: &dyn Fn(&mut Task)| {
        let mut t = sample.clone();
        t.id = format!("r{number}");
        t.title = title.into();
        t.reading = Some(crate::model::Reading { column: column.into(), ..Default::default() });
        t.issues.clear();
        let pr = &mut t.prs[0];
        pr.label = format!("acme/api#{number}");
        pr.title = Some(title.into());
        pr.author = Some(author.into());
        pr.review_decision = None;
        change(&mut t);
        t
    };
    let agent = |status: &str| {
        let action = Some("review".to_string());
        Herdr { kind: Some("codex".into()), action, status: Some(status.into()), ..Herdr::default() }
    };
    let verdict = |word: &str, stale| crate::model::Review { verdict: word.into(), stale, ..Default::default() };
    let tasks = vec![
        card(441, "queued", "sam-ode", "Cache the parsed schema between runs", &|t| t.auto_review = true),
        card(438, "queued", "lin-w", "Log which rule rejected a request", &|_| {}),
        card(436, "agent", "mira-k", "Accept IPv6 ranges in the allow list", &|t| t.agents = vec![agent("working")]),
        card(429, "human", "jo-park", "Stream large exports to disk", &|t| {
            t.review = Some(verdict("changes-needed", false));
        }),
        card(425, "human", "sam-ode", "Retry a webhook after a timeout", &|t| {
            t.review = Some(verdict("passed", true));
            t.prs[0].review_decision = Some("CHANGES_REQUESTED".into());
            t.prs[0].pushed_since_review = Some(true);
        }),
        card(417, "human", "new-here", "Fix a typo in the rate limit error", &|t| {
            t.prs[0].ci = Some("approval".into());
            t.prs[0].read_only = true;
        }),
    ];
    v.board.groups.entry("review".into()).or_default().extend(tasks);
    v.board.fill_reading();
    v.sync_lists();
    v.toggle_reads(cx);
}

/// The chips that a stopped, failed or queued agent leaves on a card.
fn show_chips(v: &mut BoardView, cx: &mut Context<BoardView>) {
    v.toggle_reads(cx);
    v.menu = None;
    let sample = v.task("s7").expect("the sample has a task of yours").clone();
    let card = |id: &str, status: &str, reason: &str, agent: &str| {
        let mut t = sample.clone();
        t.id = id.into();
        t.status = Some(status.into());
        t.reasons = Some(reason).filter(|why| !why.is_empty()).map(str::to_string).into_iter().collect();
        t.agents[0].status = Some(agent.into());
        t
    };
    let mut queued = card("c5", "triaged", "", "gone");
    queued.agents.clear();
    queued.request = Some(crate::model::Request { action: "review".into(), ..Default::default() });
    let tasks = vec![
        card("c1", "needs-input", "agent is waiting on you", "blocked"),
        card("c2", "needs-input", "agent is waiting on you", "idle"),
        card("c3", "failed", "agent failed (no space left on device)", "gone"),
        card("c4", "failed", "agent failed", "gone"),
        queued,
    ];
    v.board.groups.insert("mine".into(), tasks);
    v.sync_lists();
}

/// Give a task an agent, a review loop, failing checks and a comment that waits.
fn stage(t: &mut Task) {
    t.lane = "mine".into();
    t.job = "review".into();
    t.feedback = vec![Feedback {
        on: "github:acme/api#9".into(),
        kind: "review".into(),
        author: "ada".into(),
        body: "The token is read before the reload finishes. Can it wait **until after**?".into(),
        ..Feedback::default()
    }];
    t.agents = vec![Herdr {
        kind: Some("claude".into()),
        action: Some("work".into()),
        driver: Some("tmux".into()),
        status: Some("idle".into()),
        ..Herdr::default()
    }];
    t.review_loop = Some(Loop { round: 2, max: 5, last: Some("review".into()), ..Loop::default() });
    if let Some(pr) = t.prs.first_mut() {
        pr.state = Some("open".into());
        pr.ci = Some("failing".into());
        pr.review_decision = Some("CHANGES_REQUESTED".into());
    }
}

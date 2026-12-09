//! The board, driven the way a person drives it: keys and clicks go through
//! gpui's own event dispatch, against a real store and the library the
//! `skbd` CLI is built on.
//!
//! The store is a throwaway directory, herdr is left out, and no sound device
//! is opened.

use std::path::PathBuf;

use std::sync::{Mutex, MutexGuard};

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use skbd_ops::edit::{self, Attach, New, SetStatus, Verdict};
use skbd_ops::view::{self, List};
use skbd_ops::{Ops, Store};
use skbd_worktrees::worktrees;

use crate::menubar::{self, Command, Run, Shown};
use crate::state::{PriorityFilter, Sort};
use crate::{BoardView, cli};

/// The store is named by an environment variable, so one test runs at a time.
static STORE: Mutex<()> = Mutex::new(());

struct Fixture {
    dir: PathBuf,
    _lock: MutexGuard<'static, ()>,
}

impl Fixture {
    /// Three issues to start, and one PR of yours out for review.
    fn new(name: &str) -> Self {
        let lock = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("skeinboard-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: the lock above means no other test is reading these.
        unsafe {
            std::env::set_var("SKBD_DIR", &dir);
            std::env::set_var("SKBD_NO_SPAWN", "1");
            // A fixture store gets no daemon of its own.
            std::env::set_var("SKBD_NO_DAEMON", "1");
            // This machine's Codex sessions are not the fixture's.
            std::env::set_var("SKBD_CODEX_SESSIONS", "/nonexistent/skeinboard-ui");
            std::env::set_var("SKBD_CLAUDE_BIN", "/nonexistent/claude");
            // No test may reach a real herdr and open a tab in it.
            std::env::set_var("SKBD_HERDR_BIN", "/nonexistent/herdr");
            std::env::set_var("SKBD_GH_BIN", "/nonexistent/gh");
            std::env::remove_var("SKBD_THEME");
        }
        let fixture = Self { dir, _lock: lock };
        fixture.new_task("https://github.com/o/r/issues/1", "first issue");
        fixture.new_task("https://github.com/o/r/issues/2", "second issue");
        fixture.new_task("https://github.com/o/r/issues/3", "third issue");
        fixture.new_task("https://github.com/o/r/issues/4", "reviewed issue");
        fixture.run(|ops| {
            let pr = Attach {
                id: "t-o-r-4".into(),
                url: "https://github.com/o/r/pull/9".into(),
                title: Some("the fix".into()),
                ..Attach::default()
            };
            edit::attach(ops, &pr)
        });
        fixture
    }

    /// Run one operation on the fixture's store, which is named outright
    /// so that nothing here leans on the environment.
    fn run<T>(&self, job: impl FnOnce(&Ops) -> skbd_ops::Result<T>) -> T {
        let done = cli::on(&Ops::at(Store::at(&self.dir)), job).unwrap_or_else(|failure| panic!("{failure}"));
        // Columns order by time to the millisecond, so no two writes here share one.
        std::thread::sleep(std::time::Duration::from_millis(2));
        done
    }

    fn new_task(&self, url: &str, title: &str) {
        self.run(|ops| edit::new(ops, &New { url: url.into(), title: Some(title.into()), ..New::default() }));
    }

    fn set(&self, id: &str, status: &str, note: Option<&str>) {
        let set = SetStatus { id: id.into(), status: status.into(), note: note.map(str::to_string) };
        self.run(|ops| edit::set_status(ops, &set));
    }

    /// A task as `skbd show --json` prints it.
    fn show(&self, id: &str) -> serde_json::Value {
        serde_json::to_value(self.run(|ops| view::show(ops, Some(id)))).unwrap()
    }

    fn status(&self, id: &str) -> String {
        self.show(id)["status"].as_str().unwrap_or_default().to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // A sweep asked for through the board started a daemon for this store.
        if let Ok(mut daemon) = skbd_daemon_client::daemon::Client::connect(&self.dir) {
            let _ = daemon.request(&skbd_daemon_client::daemon::Request::Shutdown);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<BoardView>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(|window, cx| {
        let view = BoardView::new(cx);
        window.focus(&view.focus);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> gpui::Bounds<gpui::Pixels> {
    let name: &'static str = Box::leak(selector.to_string().into_boxed_str());
    cx.debug_bounds(name).unwrap_or_else(|| panic!("nothing on screen is named {name}"))
}

/// A point on a card's title. The middle of a card is usually one of its
/// links, and a click there opens the link instead.
fn title_of(cx: &mut VisualTestContext, card: &str) -> gpui::Point<gpui::Pixels> {
    bounds(cx, card).origin + point(px(24.), px(14.))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = if selector.starts_with("card-") { title_of(cx, selector) } else { bounds(cx, selector).center() };
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn keys_move_the_selection_and_change_the_filters(cx: &mut TestAppContext) {
    let _store = Fixture::new("keys");
    let (view, cx) = open(cx);

    let ids = |view: &Entity<BoardView>, cx: &mut VisualTestContext, lane: &'static str| {
        view.read_with(cx, |v, _| v.visible_tasks(lane).iter().map(|t| t.id.clone()).collect::<Vec<_>>())
    };
    assert_eq!(ids(&view, cx, "todo").len(), 3);
    view.read_with(cx, |v, _| assert_eq!(v.count_label("todo"), "3"));
    assert_eq!(ids(&view, cx, "review"), ["t-o-r-4"]);

    // `1` goes to the first column and lands on its first card.
    cx.simulate_keystrokes("1");
    let first = ids(&view, cx, "todo")[0].clone();
    view.read_with(cx, |v, _| assert_eq!((v.lane, v.selected.clone()), ("todo", Some(first.clone()))));

    cx.simulate_keystrokes("j j");
    let third = ids(&view, cx, "todo")[2].clone();
    view.read_with(cx, |v, _| assert_eq!(v.selected, Some(third.clone())));
    cx.simulate_keystrokes("j");
    view.read_with(cx, |v, _| assert_eq!(v.selected, Some(third.clone()), "the selection stops at the last card"));
    cx.simulate_keystrokes("k");
    view.read_with(cx, |v, _| assert_ne!(v.selected, Some(third.clone())));

    // `h` wraps round to the last column on screen.
    cx.simulate_keystrokes("h");
    view.read_with(cx, |v, _| assert_eq!(v.lane, "review"));
    cx.simulate_keystrokes("l");
    view.read_with(cx, |v, _| assert_eq!(v.lane, "todo"));

    // `/` takes typing into the filter until enter, and escape clears it.
    cx.simulate_keystrokes("/");
    cx.simulate_input("second");
    view.read_with(cx, |v, _| assert!(v.filtering && v.filters.text == "second"));
    assert_eq!(ids(&view, cx, "todo"), ["t-o-r-2"]);
    // A filtered column counts what it shows over what it holds.
    view.read_with(cx, |v, _| assert_eq!(v.count_label("todo"), "1/3"));
    cx.simulate_keystrokes("backspace enter");
    view.read_with(cx, |v, _| assert!(!v.filtering && v.filters.text == "secon"));
    cx.simulate_keystrokes("escape");
    assert_eq!(ids(&view, cx, "todo").len(), 3);

    // A key typed into the filter is text, not a command.
    cx.simulate_keystrokes("/");
    cx.simulate_input("d");
    view.read_with(cx, |v, _| assert!(!v.drawer && v.filters.text == "d"));
    cx.simulate_keystrokes("escape");

    // `a` keeps only tasks holding a PR of yours.
    cx.simulate_keystrokes("a");
    assert!(ids(&view, cx, "todo").is_empty());
    assert_eq!(ids(&view, cx, "review"), ["t-o-r-4"]);
    cx.simulate_keystrokes("a");

    // `p` opens the priority dropdown, and the keys choose in it. Nothing
    // here has a priority.
    cx.simulate_keystrokes("p");
    view.read_with(cx, |v, _| assert_eq!(v.choosing_priority, Some(0)));
    cx.simulate_keystrokes("down enter");
    view.read_with(cx, |v, _| {
        assert_eq!(v.filters.priority.label(), "urgent");
        assert!(v.choosing_priority.is_none());
    });
    assert!(ids(&view, cx, "todo").is_empty());
    // The button opens it too, and a row picks with a click.
    click(cx, "btn-priority");
    click(cx, "priority-any priority");
    view.read_with(cx, |v, _| {
        assert_eq!(v.filters.priority.label(), "any priority");
        assert!(v.choosing_priority.is_none());
    });
    // Escape closes it and changes nothing.
    cx.simulate_keystrokes("p down escape");
    view.read_with(cx, |v, _| assert!(v.choosing_priority.is_none() && v.filters.priority.label() == "any priority"));

    cx.simulate_keystrokes("o");
    view.read_with(cx, |v, _| assert_eq!(v.filters.sort.label(), "last update"));

    cx.simulate_keystrokes("d");
    view.read_with(cx, |v, _| assert!(v.drawer));
    cx.simulate_keystrokes("?");
    view.read_with(cx, |v, _| assert!(v.help));
    cx.simulate_keystrokes("j");
    view.read_with(cx, |v, _| assert!(v.help, "the help sheet owns the keyboard while it is open"));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(!v.help));

    cx.simulate_keystrokes("c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied, view.read_with(cx, |v, _| v.selected.clone()));
}

#[gpui::test]
fn a_failure_for_want_of_a_checkout_offers_to_choose_one(cx: &mut TestAppContext) {
    let _store = Fixture::new("checkout");
    let (view, cx) = open(cx);
    // The failure is the library's own error, and the words in it decide nothing.
    let why = cli::Failure::from(skbd_ops::Error::from(worktrees::Error::NoCheckout {
        slug: "o/r".into(),
        looked_at: Some("/nowhere/r".into()),
    }));
    assert_eq!(why.kind, cli::Kind::NoCheckout { slug: "o/r".into() });
    // Any other failure has nothing to choose, whatever it says.
    view.update(cx, |v, cx| v.fail("t-o-r-2", "no checkout of o/r at /nowhere/r", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-checkout").is_none());
    view.update(cx, |v, cx| v.fail("t-o-r-2", why, cx));
    cx.run_until_parked();
    // The button opens the picker for that repo. Typing goes to its path, and escape puts it away.
    click(cx, "choose-checkout");
    bounds(cx, "checkout-box");
    view.read_with(cx, |v, _| assert_eq!(v.choosing.as_ref().map(|picker| picker.slug.as_str()), Some("o/r")));
    view.update(cx, |v, _| v.choosing.as_mut().unwrap().text = "~/".to_string());
    cx.simulate_keystrokes("x y");
    view.read_with(cx, |v, _| assert_eq!(v.choosing.as_ref().map(|picker| picker.text.as_str()), Some("~/xy")));
    cx.simulate_keystrokes("alt-backspace escape");
    view.read_with(cx, |v, _| assert!(v.choosing.is_none() && v.failed.contains_key("t-o-r-2")));
}

#[gpui::test]
fn clicks_select_open_the_menu_and_run_its_actions(cx: &mut TestAppContext) {
    let store = Fixture::new("clicks");
    let (view, cx) = open(cx);

    // A click selects the card and opens its details. Escape closes them.
    click(cx, "card-t-o-r-2");
    view.read_with(cx, |v, _| {
        assert_eq!((v.lane, v.selected.as_deref()), ("todo", Some("t-o-r-2")));
        assert_eq!(v.detail.as_deref(), Some("t-o-r-2"));
    });
    bounds(cx, "detail-box");
    // Each action sits by what it acts on. Copying the id leaves the view open.
    click(cx, "detail-copy task id");
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("t-o-r-2"));
    // A refetch cannot reach GitHub here. The failure stays on the task, in
    // full, and the details stay open to show it.
    click(cx, "detail-refetch");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.detail.is_some() && v.doing.is_empty());
        assert!(v.failed.contains_key("t-o-r-2"), "the failure is kept: {:?}", v.failed);
    });
    bounds(cx, "detail-failed");
    click(cx, "detail-failed-copy");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    view.read_with(cx, |v, _| {
        assert_eq!(Some(&copied), v.failed.get("t-o-r-2").map(|f| &f.text), "the whole error is copied")
    });
    click(cx, "detail-failed-dismiss");
    view.read_with(cx, |v, _| assert!(v.failed.is_empty()));
    // The status pill lays the other statuses out beside it.
    click(cx, "detail-status");
    view.read_with(cx, |v, _| assert!(v.marking));
    bounds(cx, "detail-mark done");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.detail.is_none() && v.selected.is_some()));

    // Header buttons.
    click(cx, "btn-ownprs");
    view.read_with(cx, |v, _| assert!(v.filters.own_prs));
    click(cx, "btn-ownprs");
    click(cx, "btn-sort");
    view.read_with(cx, |v, _| assert_eq!(v.filters.sort.label(), "last update"));
    click(cx, "btn-help");
    view.read_with(cx, |v, _| assert!(v.help));
    cx.simulate_keystrokes("escape");

    // A right-click opens that card's menu, and the keyboard works inside it.
    let at = title_of(cx, "card-t-o-r-3");
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.menu.as_ref().map(|(id, _)| id.as_str()), Some("t-o-r-3")));
    let rows = view.read_with(cx, |v, _| {
        crate::menu::items(v.task("t-o-r-3").unwrap(), v.can_spawn)
            .into_iter()
            .flatten()
            .map(|i| i.label)
            .collect::<Vec<_>>()
    });
    let down = rows.iter().position(|label| label == "mark done").expect("the menu offers mark done");
    for _ in 0..down {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.menu.is_none()));
    assert_eq!(store.status("t-o-r-3"), "done", "the menu ran `skbd set` on the real store");

    // The board reloads after an action, so the card has left its column.
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.task("t-o-r-3").is_none());
        assert_eq!(v.board.lane("done").len(), 1);
    });

    // A click on an item runs it. The press must not close the menu first.
    let at = title_of(cx, "card-t-o-r-1");
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    click(cx, "menu-copy task id");
    view.read_with(cx, |v, _| assert!(v.menu.is_none()));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("t-o-r-1"));

    // Escape closes a menu without running anything.
    let at = title_of(cx, "card-t-o-r-1");
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.menu.is_none()));
    assert_eq!(store.status("t-o-r-1"), "triaged");
}

#[gpui::test]
fn the_draft_and_the_close_button_work(cx: &mut TestAppContext) {
    let _store = Fixture::new("close");
    let (view, cx) = open(cx);

    // `s` drafts a message for the PR in review.
    cx.simulate_keystrokes("s");
    let draft = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.composing.as_ref().expect("the composer is open").draft.markdown())
    };
    assert_eq!(
        draft(&view, cx),
        "Could I get some eyes on this PR?\n\u{2022} [#9](https://github.com/o/r/pull/9) the fix"
    );

    // It is an editor: typing lands at the cursor, and the board's own keys
    // are text here, not commands.
    cx.simulate_input(" please");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("docs");
    assert!(draft(&view, cx).ends_with("the fix please\ndocs"));
    view.read_with(cx, |v, _| assert!(!v.drawer, "typing a d in the draft does not open the drawer"));

    // Select the last word with shift and the arrows, then link it with cmd-k.
    cx.simulate_keystrokes("shift-left shift-left shift-left shift-left");
    view.read_with(cx, |v, _| assert_eq!(v.composing.as_ref().unwrap().draft.selected_text(), "docs"));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("not a link".into()));
    cx.simulate_keystrokes("cmd-k");
    view.read_with(cx, |v, _| assert_eq!(v.composing.as_ref().unwrap().linking.as_deref(), Some("")));
    cx.simulate_input("https://example.com/d");
    cx.simulate_keystrokes("enter");
    assert!(draft(&view, cx).ends_with("\n[docs](https://example.com/d)"));

    // A press puts the cursor before the character under it, and a
    // shift-press selects up to there.
    click(cx, "draft-ch-6");
    view.read_with(cx, |v, _| assert_eq!(v.composing.as_ref().unwrap().draft.cursor, "Could ".len()));
    let seventh = bounds(cx, "draft-ch-7").center();
    cx.simulate_click(seventh, Modifiers::shift());
    view.read_with(cx, |v, _| assert_eq!(v.composing.as_ref().unwrap().draft.selected_text(), "I"));
    // Alt-right goes a word on, and alt-backspace deletes one back.
    cx.simulate_keystrokes("alt-right alt-backspace");
    assert!(draft(&view, cx).starts_with("Could I  some eyes"));

    // Clicking a PR takes its line out, and copying remembers only the picked ones.
    click(cx, "pick-0");
    assert!(!draft(&view, cx).contains("/pull/9"));
    cx.simulate_keystrokes("cmd-enter");
    view.read_with(cx, |v, _| assert_eq!(v.settings.get("asked:o/r#9"), None));
    click(cx, "pick-0");
    assert!(draft(&view, cx).ends_with("\n\u{2022} [#9](https://github.com/o/r/pull/9) the fix"));
    cx.simulate_keystrokes("cmd-enter");
    view.read_with(cx, |v, _| assert!(v.settings.get("asked:o/r#9").is_some()));

    // Asked about a moment ago, it starts unpicked the next time.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("s");
    view.read_with(cx, |v, _| assert!(!v.composing.as_ref().unwrap().picks[0].on));

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.composing.is_none()));

    // Dragging the window by its header is not driven here: gpui's test
    // window has no window to move.
    click(cx, "btn-close");
    assert!(cx.windows().is_empty(), "the close button closes the window");
}

#[gpui::test]
fn the_picker_pins_and_clears(cx: &mut TestAppContext) {
    let _store = Fixture::new("picker");
    let (view, cx) = open(cx);
    let (first, other) = view.read_with(cx, |v, _| {
        let now = v.pack.as_ref().expect("a built-in pack is loaded").id.clone();
        let other = v.packs.iter().find(|p| p.id != now).expect("there is a second pack").id.clone();
        (now, other)
    });
    let pinned = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.settings.get("pinnedTheme").map(str::to_string))
    };
    assert_eq!(pinned(&view, cx), None);

    view.update(cx, |v, cx| {
        v.picking = true;
        cx.notify();
    });
    cx.run_until_parked();

    // Pressing a pack pins it and switches to it.
    click(cx, &format!("pack-{other}"));
    assert_eq!(pinned(&view, cx).as_deref(), Some(other.as_str()));
    view.read_with(cx, |v, _| assert_eq!(v.pack.as_ref().unwrap().id, other));
    assert_ne!(first, other);

    // Pressing it again lets chance choose, and so does `clear`.
    click(cx, &format!("pack-{other}"));
    assert_eq!(pinned(&view, cx), None);
    click(cx, &format!("pack-{other}"));
    click(cx, "btn-theme-clear");
    assert_eq!(pinned(&view, cx), None);

    // The switches say what they did.
    let shown = view.read_with(cx, |v, _| v.backdrop_on);
    click(cx, "btn-backdrop-switch");
    view.read_with(cx, |v, _| assert_eq!(v.backdrop_on, !shown));
    let muted = view.read_with(cx, |v, _| v.audio.muted());
    click(cx, "btn-sound-switch");
    view.read_with(cx, |v, _| assert_eq!(v.audio.muted(), !muted));

    click(cx, "btn-picker-done");
    view.read_with(cx, |v, _| assert!(!v.picking));
}

#[gpui::test]
fn the_mixer_stores_a_switch_and_a_level(cx: &mut TestAppContext) {
    let _store = Fixture::new("mixer");
    let (view, cx) = open(cx);
    install_menus(&view, cx);
    let name = view.read_with(cx, |v, _| v.audio.sounds().first().cloned().expect("the pack has a sound"));
    let key = crate::mixer::sfx_key(&name);
    let stored = |view: &Entity<BoardView>, cx: &mut VisualTestContext, key: &str| {
        view.read_with(cx, |v, _| v.settings.get(key).map(str::to_string))
    };

    // The picker's button swaps the picker for the mixer.
    cx.dispatch_action(Run(Command::Themes));
    cx.run_until_parked();
    click(cx, "btn-mixer-open");
    view.read_with(cx, |v, _| assert!(v.mixing && !v.picking));

    click(cx, &format!("btn-mix-on-sfx-{name}"));
    assert_eq!(stored(&view, cx, &key).as_deref(), Some("100,off"));
    view.read_with(cx, |v, _| assert_eq!(v.audio.mix().sfx_gain(&name), 0.0));
    click(cx, &format!("btn-mix-on-sfx-{name}"));
    assert_eq!(stored(&view, cx, &key), None, "a channel back at its default is not stored");

    // A press a quarter of the way along the bar is 25%, and a drag moves it.
    let bar = bounds(cx, &format!("mix-level-sfx-{name}"));
    let along = |part: f32| point(bar.left() + bar.size.width * part, bar.center().y);
    cx.simulate_click(along(0.25), Modifiers::none());
    assert_eq!(stored(&view, cx, &key).as_deref(), Some("25,on"));
    cx.simulate_mouse_down(along(0.25), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(along(0.6), MouseButton::Left, Modifiers::none());
    // Past the end of the bar and outside the box, the drag still holds.
    cx.simulate_mouse_move(point(px(4.), px(4.)), MouseButton::Left, Modifiers::none());
    assert_eq!(stored(&view, cx, &key).as_deref(), Some("0,on"));
    cx.simulate_mouse_move(along(0.6), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(along(0.6), MouseButton::Left, Modifiers::none());
    assert_eq!(stored(&view, cx, &key).as_deref(), Some("60,on"));
    cx.simulate_mouse_move(along(0.9), None, Modifiers::none());
    assert_eq!(stored(&view, cx, &key).as_deref(), Some("60,on"), "the bar is let go when the button comes up");
    view.read_with(cx, |v, _| assert!(v.mixing && (v.audio.mix().sfx_gain(&name) - 0.6).abs() < 1e-6));

    click(cx, "btn-mix-on-master-music");
    assert_eq!(stored(&view, cx, crate::mixer::MASTER_MUSIC).as_deref(), Some("100,off"));

    // What was set is read back by the next launch.
    let again = crate::mixer::Mix::load(&crate::settings::Settings::load(cli::settings_file()));
    assert!((again.sfx_gain(&name) - 0.6).abs() < 1e-6);

    click(cx, "btn-mixer-done");
    view.read_with(cx, |v, _| assert!(!v.mixing));
    cx.dispatch_action(Run(Command::Mixer));
    view.read_with(cx, |v, _| assert!(v.mixing));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(!v.mixing));

    // A press on the shade closes it, and the composer keeps it from opening.
    cx.dispatch_action(Run(Command::Mixer));
    cx.run_until_parked();
    cx.simulate_click(point(px(6.), px(6.)), Modifiers::none());
    view.read_with(cx, |v, _| assert!(!v.mixing));
    cx.simulate_keystrokes("s");
    cx.dispatch_action(Run(Command::Mixer));
    view.read_with(cx, |v, _| assert!(v.composing.is_some() && !v.mixing));
}

/// Pressing the header's empty stretch asks the window system to start moving
/// the window. gpui's test window cannot be moved and says so by panicking in
/// `start_window_move`, so reaching that panic is the proof the press got there.
#[gpui::test]
#[should_panic(expected = "not implemented")]
fn pressing_the_header_starts_a_window_move(cx: &mut TestAppContext) {
    let _store = Fixture::new("drag");
    let (_view, cx) = open(cx);
    let grip = bounds(cx, "grip").center();
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn the_pointer_arriving_in_a_column_is_rate_limited(cx: &mut TestAppContext) {
    let _store = Fixture::new("enter");
    let (view, cx) = open(cx);
    view.update(cx, |v, _| {
        assert!(v.last_enter.is_none());
        v.enter_column("todo");
        let first = v.last_enter.expect("the first arrival is taken");
        // A second arrival straight after is dropped, so a sweep across the
        // columns does not play all of them at once.
        v.enter_column("mine");
        assert_eq!(v.last_enter, Some(first));
    });
    // Moving the pointer onto a column is what triggers it.
    view.update(cx, |v, _| v.last_enter = None);
    let column = bounds(cx, "btn-help").origin + point(px(0.), px(300.));
    cx.simulate_mouse_move(column, None, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.last_enter.is_some(), "hovering a column plays its sound"));
}

fn install_menus(view: &Entity<BoardView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| menubar::install(cx, view, window.window_handle()));
}

/// Every item's wording, submenus included.
fn wording(view: &Entity<BoardView>, cx: &mut VisualTestContext) -> Vec<String> {
    fn names(menu: &gpui::Menu, into: &mut Vec<String>) {
        into.push(menu.name.to_string());
        for item in &menu.items {
            match item {
                gpui::MenuItem::Action { name, .. } => into.push(name.to_string()),
                gpui::MenuItem::Submenu(menu) => names(menu, into),
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    for menu in view.read_with(cx, |v, _| menubar::menus(&Shown::of(v))) {
        names(&menu, &mut all);
    }
    all
}

#[gpui::test]
fn menu_items_run_the_boards_commands(cx: &mut TestAppContext) {
    let _store = Fixture::new("menubar");
    let (view, cx) = open(cx);
    install_menus(&view, cx);

    cx.dispatch_action(Run(Command::Priority(PriorityFilter::High)));
    cx.dispatch_action(Run(Command::Order(Sort::Updated)));
    view.read_with(cx, |v, _| assert_eq!((v.filters.priority, v.filters.sort), (PriorityFilter::High, Sort::Updated)));
    cx.dispatch_action(Run(Command::Priority(PriorityFilter::Any)));

    cx.dispatch_action(Run(Command::Themes));
    view.read_with(cx, |v, _| assert!(v.picking));
    // One overlay at a time: help takes the picker's place.
    cx.dispatch_action(Run(Command::Help));
    view.read_with(cx, |v, _| assert!(v.help && !v.picking));
    cx.dispatch_action(Run(Command::Help));
    view.read_with(cx, |v, _| assert!(!v.help));

    // A task command with nothing selected says so and does nothing else.
    view.update(cx, |v, _| v.selected = None);
    cx.dispatch_action(Run(Command::CopyId));
    cx.run_until_parked();
    cx.simulate_keystrokes("1");
    let first = view.read_with(cx, |v, _| v.selected.clone().unwrap());
    cx.dispatch_action(Run(Command::CopyId));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(first));
}

#[gpui::test]
fn menu_keys_reach_the_board_but_not_past_the_composer(cx: &mut TestAppContext) {
    let _store = Fixture::new("menukeys");
    let (view, cx) = open(cx);
    install_menus(&view, cx);

    cx.simulate_keystrokes("cmd-f");
    view.read_with(cx, |v, _| assert!(v.filtering));
    cx.simulate_keystrokes("g escape");
    view.read_with(cx, |v, _| assert!(!v.filtering && !v.scanning, "a letter typed into the filter is only a letter"));

    cx.simulate_keystrokes("cmd-,");
    view.read_with(cx, |v, _| assert!(v.configuring.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.configuring.is_none()));

    cx.simulate_keystrokes("s");
    view.read_with(cx, |v, _| assert!(v.composing.is_some()));
    cx.simulate_keystrokes("cmd-f cmd-,");
    view.read_with(cx, |v, _| assert!(v.composing.is_some() && !v.filtering && v.configuring.is_none()));
}

#[gpui::test]
fn menu_wording_follows_the_board(cx: &mut TestAppContext) {
    let _store = Fixture::new("menuwords");
    let (view, cx) = open(cx);
    install_menus(&view, cx);

    let words = wording(&view, cx);
    for expected in ["Priority: any priority", "Order: smart order", "Show Only My PRs", "Show Done", "Quit Skeinboard"]
    {
        assert!(words.iter().any(|w| w == expected), "no item reads {expected:?} in {words:?}");
    }

    let muted = view.read_with(cx, |v, _| v.audio.muted());
    cx.dispatch_action(Run(Command::Priority(PriorityFilter::High)));
    cx.dispatch_action(Run(Command::OwnPrs));
    cx.dispatch_action(Run(Command::Drawer));
    cx.dispatch_action(Run(Command::Mute));
    let words = wording(&view, cx);
    let sound = if muted { "Mute Sound" } else { "Unmute Sound" };
    for expected in ["Priority: high and up", "Show Everyone's Tasks", "Hide Done", sound] {
        assert!(words.iter().any(|w| w == expected), "no item reads {expected:?} in {words:?}");
    }
}

#[gpui::test]
fn held_workflow_runs_are_approved_only_on_a_second_press(cx: &mut TestAppContext) {
    let store = Fixture::new("approve");
    // A `gh` that answers the one read and records every call.
    let (gh, calls) = (store.dir.join("fake-gh"), store.dir.join("gh.log"));
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\ncase \"$*\" in\n  *\"-X POST\"*) ;;\n  *graphql*) echo {}; echo 11 ;;\nesac\n",
        calls.display(),
        "a".repeat(40)
    );
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // SAFETY: the fixture's lock means no other test is reading the environment.
    unsafe { std::env::set_var("SKBD_GH_BIN", &gh) };
    let record = store.dir.join("tasks").join("t-o-r-4.md");
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains("  kind: pr\n"), "the fixture's PR is not where the test expects it");
    std::fs::write(&record, text.replacen("  kind: pr\n", "  kind: pr\n  ci: approval\n  theirs: true\n", 1)).unwrap();

    let (view, cx) = open(cx);
    let lane = view.read_with(cx, |v, _| v.task("t-o-r-4").map(|t| t.lane.clone()));
    assert_eq!(lane.as_deref(), Some("mine"), "a held PR is yours to act on");
    let made = |calls: &std::path::Path| std::fs::read_to_string(calls).unwrap_or_default();

    // One press arms the button, and escape disarms it with nothing called.
    click(cx, "btn-approve");
    view.read_with(cx, |v, _| assert!(v.asked("t-o-r-4", "approve").is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.confirming.is_none()));
    assert_eq!(made(&calls), "");

    click(cx, "btn-approve");
    click(cx, "btn-approve");
    cx.run_until_parked();
    assert!(made(&calls).ends_with("api -X POST repos/o/r/actions/runs/11/approve\n"), "calls were: {}", made(&calls));
}

#[gpui::test]
fn a_community_pr_can_be_reviewed_and_shows_its_verdict(cx: &mut TestAppContext) {
    let store = Fixture::new("verdict");
    let record = store.dir.join("tasks").join("t-o-r-4.md");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replacen("  kind: pr\n", "  kind: pr\n  theirs: true\n", 1)).unwrap();

    let (view, cx) = open(cx);
    assert!(cx.debug_bounds("verdict").is_none(), "nothing has reviewed it yet");
    click(cx, "btn-review");
    cx.run_until_parked();
    let queued =
        view.read_with(cx, |v, _| v.task("t-o-r-4").and_then(|t| t.request.as_ref().map(|r| r.action.clone())));
    assert_eq!(queued.as_deref(), Some("review"), "with no multiplexer the review is queued");

    store.run(|ops| {
        let verdict = Verdict {
            id: "t-o-r-4".into(),
            verdict: "changes-needed".into(),
            note: Some("no test fails without it".into()),
            ..Verdict::default()
        };
        edit::verdict(ops, &verdict)
    });
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    let review = view.read_with(cx, |v, _| v.task("t-o-r-4").and_then(|t| t.review.clone())).expect("a verdict");
    assert_eq!(review.label(), "\u{2715} changes needed");
    assert_eq!(review.note.as_deref(), Some("no test fails without it"));
    bounds(cx, "verdict");
}

#[gpui::test]
fn your_own_pr_can_be_reviewed_from_its_details(cx: &mut TestAppContext) {
    let _store = Fixture::new("own-review");
    let (view, cx) = open(cx);
    assert!(cx.debug_bounds("btn-review").is_none(), "the card offers a review only of somebody else's PR");
    click(cx, "card-t-o-r-4");
    click(cx, "detail-review");
    cx.run_until_parked();
    let queued =
        view.read_with(cx, |v, _| v.task("t-o-r-4").and_then(|t| t.request.as_ref().map(|r| r.action.clone())));
    assert_eq!(queued.as_deref(), Some("review"), "with no multiplexer the review is queued");
}

#[gpui::test]
fn a_new_task_is_started_from_what_is_typed(cx: &mut TestAppContext) {
    let _store = Fixture::new("new-task");
    let (view, cx) = open(cx);
    click(cx, "btn-new-task");
    bounds(cx, "new-task-box");

    // Nothing typed starts nothing, and says why.
    cx.simulate_keystrokes("cmd-enter");
    view.read_with(cx, |v, _| assert!(v.creating.as_ref().is_some_and(|new| new.error.is_some())));

    cx.simulate_input("Tidy the widget");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and its tests");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.creating.is_none(), "the dialog closes once the task is made");
        let made = v.task("t-tidy-the-widget").expect("the new task");
        assert_eq!(made.title, "Tidy the widget");
        assert!(made.body.contains("and its tests"), "what was asked is kept on the task");
        assert_eq!(v.selected.as_deref(), Some("t-tidy-the-widget"));
    });
}

#[gpui::test]
fn a_pasted_pr_link_becomes_a_task_to_review(cx: &mut TestAppContext) {
    let store = Fixture::new("review");
    let (view, cx) = open(cx);

    // With herdr left out there is no tab to open, and the board says so.
    cx.simulate_keystrokes("shift-r");
    view.read_with(cx, |v, _| assert!(v.reviewing.is_none()));

    // The prompt opens with the link that is on the clipboard.
    view.update(cx, |v, _| v.can_spawn = true);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("look at https://github.com/o/r/pull/77/files".into()));
    click(cx, "btn-review-pr");
    view.read_with(cx, |v, _| {
        assert_eq!(v.reviewing.as_ref().map(|d| d.text()).as_deref(), Some("https://github.com/o/r/pull/77/files"))
    });

    // It is a text box: the board's keys are letters here, enter starts a
    // new line, and escape closes it.
    cx.simulate_input(" d");
    view.read_with(cx, |v, _| assert!(!v.drawer && v.reviewing.as_ref().is_some_and(|d| d.text().ends_with(" d"))));
    cx.simulate_keystrokes("backspace backspace enter");
    cx.simulate_input("o/r#78");
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.reviewing.as_ref().map(|d| d.text()).as_deref(),
            Some("https://github.com/o/r/pull/77/files\no/r#78")
        );
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.reviewing.is_none()));
    let listed = |store: &Fixture| store.run(|ops| view::list(ops, &List::default()));
    assert!(!listed(&store).iter().any(|task| task.id == "t-o-r-77"));

    // Cmd-enter queues the link and the task is made at once. The reload
    // that follows finds no herdr, so the review waits in the queue.
    click(cx, "btn-review-pr");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.reviewing.is_none() && v.starting.is_empty()));
    let show = |store: &Fixture| store.show("t-o-r-77");
    assert_eq!(show(&store)["refs"][0]["ref"], "github:o/r#77");
    assert_eq!(show(&store)["request"]["action"], "review");
    view.read_with(cx, |v, _| {
        let waiting = v.task("t-o-r-77").and_then(|t| t.request.as_ref()).map(|r| r.action.clone());
        assert_eq!(waiting.as_deref(), Some("review"), "the card shows it is queued");
    });

    // With herdr back the board tries to open the tab. It cannot here, and a
    // review that cannot start leaves the queue instead of being tried forever.
    view.update(cx, |v, cx| {
        v.can_spawn = true;
        v.drain_reviews(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.starting.is_empty()));
    assert!(show(&store)["request"].is_null(), "a review that could not start is not left queued");
}

#[gpui::test]
fn an_agent_is_launched_from_a_card_with_typed_instructions(cx: &mut TestAppContext) {
    let _store = Fixture::new("launch");
    let (view, cx) = open(cx);

    // The menu offers it only while agents can be started.
    let offered = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            crate::menu::items(v.task("t-o-r-3").unwrap(), v.can_spawn)
                .concat()
                .iter()
                .any(|item| item.action == crate::menu::Action::Launch)
        })
    };
    assert!(!offered(&view, cx));
    view.update(cx, |v, _| v.can_spawn = true);
    assert!(offered(&view, cx));

    // It is a text box: letters are text, enter is a new line, escape closes.
    view.update(cx, |v, cx| v.open_launch("t-o-r-3", cx));
    cx.simulate_input("check d");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("--then say why");
    view.read_with(cx, |v, _| {
        assert!(!v.drawer);
        assert_eq!(v.launching.as_ref().map(|(_, d)| d.text()).as_deref(), Some("check d\n--then say why"));
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.launching.is_none()));

    // Cmd-enter hands it to `skbd spawn`, which cannot reach a multiplexer here.
    view.update(cx, |v, cx| v.open_launch("t-o-r-3", cx));
    cx.simulate_input("look");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.launching.is_none() && v.starting.is_empty()));
}

#[gpui::test]
fn the_multiplexer_can_be_chosen_from_the_board(cx: &mut TestAppContext) {
    let _store = Fixture::new("agents");
    // SAFETY: the fixture's lock means no other test is reading the environment.
    unsafe { std::env::remove_var("SKBD_MUX") };
    let (view, cx) = open(cx);
    install_menus(&view, cx);
    let state = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| (v.board.herdr.driver.clone(), v.board.herdr.saved.clone()))
    };
    let (first, saved) = state(&view, cx);
    assert_eq!(saved, None, "nothing is chosen in a new store");
    let offered = view.read_with(cx, |v, _| v.board.herdr.drivers.clone());
    assert_eq!(offered, ["builtin", "herdr", "tmux", "orca"]);
    assert!(wording(&view, cx).iter().any(|w| w.starts_with(&format!("Agents Run In: {first}"))));

    // The footer steps to the next one and the choice is saved.
    click(cx, "agents-in");
    cx.run_until_parked();
    let at = offered.iter().position(|d| *d == first).unwrap();
    let next = offered[(at + 1) % offered.len()].clone();
    assert_eq!(state(&view, cx), (next.clone(), Some(next)));

    // The menu picks one by name, or hands the choice back to the surroundings.
    cx.dispatch_action(Run(Command::Agents(Some("orca".into()))));
    cx.run_until_parked();
    assert_eq!(state(&view, cx), ("orca".to_string(), Some("orca".to_string())));
    assert!(wording(&view, cx).iter().any(|w| w == "Agents Run In: orca"));
    cx.dispatch_action(Run(Command::Agents(None)));
    cx.run_until_parked();
    assert_eq!(state(&view, cx).1, None);
}

#[gpui::test]
fn waiting_comments_show_in_the_details_and_can_be_set_aside(cx: &mut TestAppContext) {
    let store = Fixture::new("feedback");
    std::fs::create_dir_all(store.dir.join("feedback")).unwrap();
    std::fs::write(
        store.dir.join("feedback").join("github-o-r-9.json"),
        r#"{"stamp":null,"items":[{"kind":"review","author":"ada","at":"2026-11-11T00:00:00Z","url":null,"body":"this races on Windows"}]}"#,
    )
    .unwrap();

    let (view, cx) = open(cx);
    let waiting = |v: &BoardView| v.task("t-o-r-4").map_or(0, |t| t.feedback.len());
    view.read_with(cx, |v, _| assert_eq!(waiting(v), 1));
    bounds(cx, "btn-address");

    click(cx, "card-t-o-r-4");
    bounds(cx, "detail-feedback-0");
    click(cx, "detail-dismiss");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(waiting(v), 0, "dismissing sets the comment aside"));
}

#[gpui::test]
fn text_in_the_details_is_selected_by_a_drag_and_copied(cx: &mut TestAppContext) {
    let _store = Fixture::new("select");
    let (view, cx) = open(cx);
    click(cx, "card-t-o-r-2");
    let title = bounds(cx, "select-detail-title");
    let (from, to) = (title.origin + point(px(1.), px(6.)), title.top_right() + point(px(-1.), px(6.)));
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.selected_text(), Some("second issue")));

    // Copying leaves the details open, and a press elsewhere drops the selection.
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("second issue"));
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
    click(cx, "detail-box");
    view.read_with(cx, |v, _| assert_eq!((v.selected_text(), v.detail.is_some()), (None, true)));
}

#[gpui::test]
fn a_long_fact_in_the_details_wraps_inside_its_own_row(cx: &mut TestAppContext) {
    let store = Fixture::new("facts");
    let long = "split leaves inherit debug and release configs whose args drop the filter; ".repeat(40);
    store.run(|ops| {
        let fields = [("agent".to_string(), "tab-1".to_string()), ("branch".to_string(), "feat/a-branch".to_string())];
        edit::start(ops, "t-o-r-2", &fields)
    });
    store.set("t-o-r-2", "needs-input", Some(long.trim()));
    let (_view, cx) = open(cx);
    click(cx, "card-t-o-r-2");
    let (branch, note) = (bounds(cx, "select-fact-branch"), bounds(cx, "select-fact-note"));
    assert!(note.size.height > branch.size.height * 3., "the note wraps onto several lines");
    assert!(note.top() >= branch.bottom(), "the note starts below the row above it: {note:?} against {branch:?}");
}

#[gpui::test]
fn a_column_stays_where_it_was_scrolled_when_its_cards_are_redrawn(cx: &mut TestAppContext) {
    let store = Fixture::new("scroll");
    // Enough cards that the column is taller than the window.
    for n in 20..50 {
        store.new_task(&format!("https://github.com/o/r/issues/{n}"), "one more issue");
    }
    let (view, cx) = open(cx);
    let lane = "todo";
    let place = |v: &BoardView| {
        let top = v.lists[lane].logical_scroll_top();
        (v.visible_tasks(lane)[top.item_ix].id.clone(), top.offset_in_item)
    };
    view.update(cx, |v, cx| {
        v.lists[lane].scroll_to(gpui::ListOffset { item_ix: 5, offset_in_item: px(3.) });
        cx.notify();
    });
    cx.run_until_parked();
    let before = view.read_with(cx, |v, _| place(v));
    assert_eq!(before.1, px(3.), "the column is tall enough to scroll");

    view.update(cx, |v, cx| {
        v.remeasure = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| place(v)), before, "a redraw leaves the column where it was");

    // A card arriving above the one at the top moves the list, not the view.
    store.new_task("https://github.com/o/r/issues/99", "a newcomer");
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| place(v)), before, "a reload keeps the card that was at the top there");
}

#[gpui::test]
fn a_newer_build_offers_a_relaunch(cx: &mut TestAppContext) {
    let _store = Fixture::new("relaunch");
    let (view, cx) = open(cx);
    view.read_with(cx, |v, _| assert!(!v.newer_build, "a fresh start has nothing newer"));
    view.update(cx, |v, cx| {
        v.newer_build = true;
        cx.notify();
    });
    cx.run_until_parked();
    bounds(cx, "relaunch");
}

#[gpui::test]
fn the_footer_shows_the_api_allowance_and_a_toast_takes_its_own_clicks(cx: &mut TestAppContext) {
    let store = Fixture::new("footer");
    std::fs::create_dir_all(store.dir.join("cache")).unwrap();
    let limit = r#"{"limit":5000,"remaining":0,"resetAt":"2999-01-01T00:00:00Z"}"#;
    std::fs::write(
        store.dir.join("cache").join("rate.json"),
        format!(r#"{{"at":"2026-12-02T19:00:00Z","graphql":{limit},"core":{limit}}}"#),
    )
    .unwrap();

    std::fs::write(
        store.dir.join("cache").join("copilot.json"),
        r#"{"at":"2026-12-02T19:00:00Z","plan":"individual","unlimited":false,"percent":12.4,"remaining":186,"entitlement":1500,"resetAt":"2999-01-01T00:00:00Z"}"#,
    )
    .unwrap();

    let (view, cx) = open(cx);
    view.read_with(cx, |v, _| {
        let plans: Vec<_> = v.board.usage.iter().map(|u| (u.id.as_str(), u.label.as_str(), u.level.as_str())).collect();
        assert_eq!(plans, vec![("copilot", "copilot 12%", "low")], "a plan with a reading gets a chip");
    });
    bounds(cx, "usage-copilot");
    view.read_with(cx, |v, _| {
        let rate = v.board.rate.as_ref().expect("the board reports the allowance");
        assert_eq!(rate.level, "out");
        assert!(rate.label.starts_with("github limit hit"), "label was {}", rate.label);
    });
    click(cx, "rate");
    view.read_with(cx, |v, _| assert!(!v.drawer, "the allowance is not the done bar"));

    view.update(cx, |v, cx| v.say("something happened", cx));
    cx.run_until_parked();
    click(cx, "toast");
    view.read_with(cx, |v, _| {
        assert!(v.toast.is_none(), "a pressed toast goes away");
        assert!(!v.drawer, "and the press does not reach the done bar");
    });
}

#[gpui::test]
fn done_tasks_open_their_details_and_follow_the_filter(cx: &mut TestAppContext) {
    let store = Fixture::new("done");
    store.set("t-o-r-1", "done", None);
    store.set("t-o-r-2", "done", None);

    let (view, cx) = open(cx);
    cx.simulate_keystrokes("d");
    click(cx, "done-row");
    view.read_with(cx, |v, _| {
        assert_eq!(v.detail.as_deref(), Some("t-o-r-1"), "a done row opens its details");
        assert!(v.drawer, "and the press does not close the drawer");
    });
    // Panics unless the details were drawn for the done task.
    bounds(cx, "detail-status");
    cx.simulate_keystrokes("escape");

    cx.simulate_keystrokes("/ s e c o n d");
    view.read_with(cx, |v, _| {
        assert!(v.filtering);
        let shown: Vec<&str> = v.filters.lane(&v.board, "done").iter().map(|t| t.id.as_str()).collect();
        assert_eq!(shown, ["t-o-r-2"], "the filter narrows the done list");
    });
    click(cx, "done-row");
    view.read_with(cx, |v, _| {
        assert_eq!(v.detail.as_deref(), Some("t-o-r-2"), "the row shown is the one that matched");
        assert!(!v.filtering, "a press outside the filter box ends typing in it");
        assert_eq!(v.filters.text, "second", "and keeps what was typed");
    });
    cx.simulate_keystrokes("escape");
    click(cx, "filter");
    view.read_with(cx, |v, _| assert!(v.filtering, "a click on the box starts typing again"));
}

#[gpui::test]
fn the_filter_is_edited_like_any_text_box(cx: &mut TestAppContext) {
    let _store = Fixture::new("filterbox");
    let (view, cx) = open(cx);
    cx.simulate_keystrokes("/");
    cx.simulate_input("scond");
    // The cursor moves, so a letter can go in the middle.
    cx.simulate_keystrokes("left left left left");
    cx.simulate_input("e");
    view.read_with(cx, |v, _| assert_eq!(v.filters.text, "second"));
    view.read_with(cx, |v, _| {
        let shown: Vec<&str> = v.visible_tasks("todo").iter().map(|t| t.id.as_str()).collect();
        assert_eq!(shown, ["t-o-r-2"]);
    });

    cx.simulate_keystrokes("cmd-a cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("second"));
    cx.simulate_input("first");
    view.read_with(cx, |v, _| assert_eq!(v.filters.text, "first", "typing replaces the selection"));

    // A press on a letter puts the cursor before it and keeps the box in use.
    let at = bounds(cx, "filter-ch-1").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    view.read_with(cx, |v, _| assert!(v.filtering && v.filter_draft.cursor == 1));

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
    cx.simulate_keystrokes("cmd-a cmd-v enter");
    view.read_with(cx, |v, _| assert!(!v.filtering && v.filters.text == "one", "a paste keeps its first line"));
    cx.simulate_keystrokes("/ escape");
    view.read_with(cx, |v, _| assert!(!v.filtering && v.filters.text.is_empty()));
}

#[gpui::test]
fn a_setting_changed_in_the_window_is_written_to_the_file(cx: &mut TestAppContext) {
    let store = Fixture::new("config");
    let (view, cx) = open(cx);
    let file = store.dir.join("config.json");
    let stored = |key: &str| {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|_| "{}".into());
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        key.split('.').try_fold(&json, |at, part| at.get(part)).cloned()
    };

    view.update(cx, |v, cx| v.run(Command::Settings, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.configuring.as_ref().is_some_and(|c| c.rows.iter().any(|r| r.key == "mux"))));

    // Typing a value and pressing enter writes it.
    click(cx, "config-row-github.org");
    cx.simulate_input("acme");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(stored("github.org"), Some("acme".into()));
    view.read_with(cx, |v, _| {
        let config = v.configuring.as_ref().unwrap();
        assert!(config.editing.is_none());
        assert_eq!(config.rows.iter().find(|r| r.key == "github.org").map(|r| r.from.as_str()), Some("config"));
    });

    // A value of the wrong kind is refused, and says why where it was typed.
    click(cx, "config-row-github.limit");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("lots");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let config = v.configuring.as_ref().unwrap();
        assert!(config.error.as_ref().is_some_and(|e| e.contains("wants a number")), "{:?}", config.error);
        assert!(config.editing.is_some());
    });
    cx.simulate_keystrokes("escape");

    // A switch flips on a press, and reset takes a setting back out of the file.
    click(cx, "config-row-ui.scan");
    cx.run_until_parked();
    assert_eq!(stored("ui.scan"), Some(false.into()));
    click(cx, "btn-config-reset-github.org");
    cx.run_until_parked();
    assert_eq!(stored("github.org"), None);

    // Each section lists its own settings, and the sidebar moves between them.
    assert!(cx.debug_bounds("config-row-reposDir").is_none(), "repos are another section");
    click(cx, "config-tab-repos");
    bounds(cx, "config-row-reposDir");
    view.read_with(cx, |v, _| assert_eq!(v.configuring.as_ref().unwrap().section, "repos"));

    // Instructions for a repo's briefs are written in the prompts section.
    click(cx, "config-tab-prompts");
    click(cx, "prompt-repo-*");
    click(cx, "prompt-review-mine");
    cx.simulate_input("check the changelog");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and the docs");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        stored("prompts").and_then(|all| all["*"]["review-mine"].as_str().map(String::from)).as_deref(),
        Some("check the changelog\nand the docs")
    );
    view.read_with(cx, |v, _| assert!(v.configuring.as_ref().unwrap().editing.is_none()));
    click(cx, "btn-prompt-clear-review-mine");
    cx.run_until_parked();
    assert_eq!(stored("prompts"), None);

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.configuring.is_none()));
}

/// Put agents on a task's record. Each is a name, a multiplexer, a job and
/// a kind, and its terminal is `term-<name>`.
fn give_agents(store: &Fixture, id: &str, agents: &[(&str, &str, &str, &str)]) {
    let record = store.dir.join("tasks").join(format!("{id}.md"));
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.starts_with("---\n") && !text.contains("\nagents:"), "the record is not as the test expects");
    let mut yaml = String::from("---\nagents:\n");
    for (name, driver, action, kind) in agents {
        yaml.push_str(&format!(
            "- name: {name}\n  mux:\n    driver: {driver}\n    term: term-{name}\n    action: {action}\n    kind: {kind}\n"
        ));
    }
    std::fs::write(&record, text.replacen("---\n", &yaml, 1)).unwrap();
}

/// A terminal with no daemon behind it, named `term-<name>`.
fn seed(
    view: &Entity<BoardView>,
    cx: &mut VisualTestContext,
    name: &str,
    state: Option<&str>,
) -> std::sync::Arc<crate::term::Session> {
    let session = view.update(cx, |view, cx| view.hub.update(cx, |hub, cx| hub.seed(name, state, b"$ ready", cx)));
    cx.run_until_parked();
    session
}

/// A task with a working and an asking agent in built-in terminals, and a third in herdr.
fn three_agents(store: &Fixture) {
    give_agents(
        store,
        "t-o-r-1",
        &[
            ("lead", "builtin", "work", "claude"),
            ("second", "builtin", "review", "codex"),
            ("far", "herdr", "rebase", "claude"),
        ],
    );
}

fn typed(session: &crate::term::Session) -> Vec<u8> {
    session.typed.lock().unwrap().clone()
}

#[gpui::test]
fn the_details_have_a_tab_for_each_agent_in_a_built_in_terminal(cx: &mut TestAppContext) {
    let store = Fixture::new("tabs");
    three_agents(&store);
    let (view, cx) = open(cx);
    seed(&view, cx, "lead", Some("working"));
    seed(&view, cx, "second", Some("blocked"));

    click(cx, "card-t-o-r-1");
    view.read_with(cx, |v, cx| {
        assert_eq!((v.detail.as_deref(), v.detail_tab.as_deref()), (Some("t-o-r-1"), None), "the details come first");
        let tabs: Vec<(String, &str)> = v.detail_tabs(cx).into_iter().map(|tab| (tab.label, tab.state)).collect();
        assert_eq!(
            tabs,
            [("work \u{b7} claude".to_string(), "working"), ("review \u{b7} codex".to_string(), "asking")]
        );
        // Every agent has a row, the one in herdr included.
        assert_eq!(
            v.agent_rows(v.task("t-o-r-1").unwrap(), cx),
            [
                "working \u{b7} work \u{b7} claude \u{b7} in builtin",
                "blocked \u{b7} review \u{b7} codex \u{b7} in builtin",
                "its tab is gone \u{b7} rebase \u{b7} claude \u{b7} in herdr",
            ]
        );
    });
    for shown in ["detail-tab-details", "detail-tab-1", "detail-tab-2", "select-fact-agent-2"] {
        bounds(cx, shown);
    }
    assert!(cx.debug_bounds("detail-tab-3").is_none(), "an agent in another multiplexer has no terminal tab");
    assert!(cx.debug_bounds("terminal").is_none(), "the details tab shows no terminal");
    let narrow = bounds(cx, "detail-box").size.width;

    // A tab shows its terminal, in a box as big as the window allows.
    click(cx, "detail-tab-2");
    view.read_with(cx, |v, _| assert_eq!(v.detail_tab.as_deref(), Some("term-second")));
    bounds(cx, "terminal");
    let (wide, window) = (bounds(cx, "detail-box").size, cx.update(|window, _| window.viewport_size()));
    assert!(wide.width > narrow && wide.width == window.width - px(20.), "the box fills the window: {wide:?}");
    assert_eq!(wide.height, window.height - px(90.));

    // A task with no agent in a built-in terminal has no tabs at all.
    click(cx, "detail-tab-details");
    cx.simulate_keystrokes("escape");
    click(cx, "card-t-o-r-2");
    view.read_with(cx, |v, cx| assert!(v.detail.is_some() && v.detail_tabs(cx).is_empty()));
}

#[gpui::test]
fn focusing_an_agent_opens_its_tab_and_typing_reaches_only_its_terminal(cx: &mut TestAppContext) {
    let store = Fixture::new("focus-tab");
    three_agents(&store);
    give_agents(&store, "t-o-r-2", &[("far-only", "herdr", "work", "claude")]);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    let second = seed(&view, cx, "second", Some("blocked"));

    // `f` on the card goes to the agent that is asking.
    click(cx, "card-t-o-r-1");
    cx.simulate_keystrokes("escape f");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!((v.detail.as_deref(), v.detail_tab.as_deref()), (Some("t-o-r-1"), Some("term-second")));
    });

    // Typed keys go to the program. `/` would open the filter, `w` would work
    // the task, and escape would close the details.
    cx.simulate_input("ls /");
    cx.simulate_keystrokes("enter ctrl-c up escape w");
    cx.run_until_parked();
    assert_eq!(typed(&second), b"ls /\r\x03\x1b[A\x1bw");
    assert!(typed(&lead).is_empty(), "the other terminal heard nothing");
    view.read_with(cx, |v, _| {
        assert!(!v.filtering && v.starting.is_empty(), "the board heard a key meant for the terminal");
        assert_eq!(v.detail_tab.as_deref(), Some("term-second"), "escape is the program's");
    });
    assert_eq!(store.status("t-o-r-1"), "triaged");

    // The grid was fitted to the tab, and the program told.
    let (cols, rows) = second.frame_size();
    assert!(cols > 60 && cols != 80 && rows > 10 && rows != 24, "the grid follows the tab: {cols}x{rows}");

    // Copy and paste are the terminal's own.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    cx.simulate_keystrokes("cmd-v");
    assert!(typed(&second).ends_with(b"pasted"));

    // An agent in another multiplexer is focused there, and opens nothing here.
    cx.simulate_keystrokes("cmd-j");
    view.update(cx, |v, cx| v.focus_agent("t-o-r-2", cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.detail.is_none() && v.detail_tab.is_none()));
}

#[gpui::test]
fn keys_move_between_the_tabs_of_the_details(cx: &mut TestAppContext) {
    let store = Fixture::new("tab-keys");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    let second = seed(&view, cx, "second", Some("blocked"));
    let tab = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, _| (v.detail.is_some(), v.detail_tab.clone()))
    };

    click(cx, "card-t-o-r-1");
    cx.simulate_keystrokes("cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())), "from the details to the first terminal");
    cx.simulate_input("a");
    cx.simulate_keystrokes("cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("term-second".into())));
    cx.simulate_input("b");
    cx.simulate_keystrokes("cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, None), "stepping wraps round to the details");
    cx.simulate_keystrokes("cmd-shift-[");
    assert_eq!(tab(&view, cx), (true, Some("term-second".into())));
    cx.simulate_keystrokes("cmd-2");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())));
    cx.simulate_keystrokes("cmd-9");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())), "a number past the last tab does nothing");
    cx.simulate_keystrokes("cmd-3");
    cx.simulate_input("c");
    cx.simulate_keystrokes("cmd-1");
    assert_eq!(tab(&view, cx), (true, None));
    assert_eq!((typed(&lead), typed(&second)), (b"a".to_vec(), b"bc".to_vec()), "each tab types into its own terminal");

    // Back on the details, the board's keys work again.
    cx.simulate_keystrokes("escape");
    assert_eq!(tab(&view, cx), (false, None));
    cx.simulate_keystrokes("/");
    view.read_with(cx, |v, _| assert!(v.filtering, "the board has the keyboard back"));
}

#[gpui::test]
fn cmd_j_opens_the_agent_that_most_needs_a_look_and_closes_it_again(cx: &mut TestAppContext) {
    let store = Fixture::new("cmd-j");
    three_agents(&store);
    give_agents(&store, "t-o-r-2", &[("idler", "builtin", "work", "claude")]);
    let (view, cx) = open(cx);
    seed(&view, cx, "idler", Some("idle"));
    seed(&view, cx, "lead", Some("working"));
    let shown = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, _| (v.detail.clone(), v.detail_tab.clone()))
    };

    // An idle agent comes before a working one, and an asking one before both.
    cx.simulate_keystrokes("cmd-j");
    assert_eq!(shown(&view, cx), (Some("t-o-r-2".into()), Some("term-idler".into())));
    cx.simulate_keystrokes("cmd-j");
    assert_eq!(shown(&view, cx), (None, None), "a second press closes the details");
    let second = seed(&view, cx, "second", Some("blocked"));
    cx.simulate_keystrokes("cmd-j");
    assert_eq!(shown(&view, cx), (Some("t-o-r-1".into()), Some("term-second".into())));
    cx.simulate_input("y");
    assert_eq!(typed(&second), b"y");
    view.read_with(cx, |v, cx| assert!(!v.terminals.read(cx).open, "the pane stays out of it"));

    // The hide button closes the details too, and the board has the keyboard back.
    click(cx, "detail-hide");
    assert_eq!(shown(&view, cx), (None, None));
    cx.simulate_keystrokes("/");
    view.read_with(cx, |v, _| assert!(v.filtering));
    cx.simulate_keystrokes("escape");

    // The chip does what the key does, and counts every terminal.
    click(cx, "terminals-chip");
    assert_eq!(shown(&view, cx), (Some("t-o-r-1".into()), Some("term-second".into())));
    view.read_with(cx, |v, cx| assert_eq!((v.hub.read(cx).live(), v.hub.read(cx).asking()), (3, 1)));
}

#[gpui::test]
fn a_press_outside_the_details_closes_them_on_a_terminal_tab(cx: &mut TestAppContext) {
    let store = Fixture::new("press-out");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    cx.simulate_keystrokes("cmd-j");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.detail_tab.as_deref(), Some("term-lead")));

    // A press inside is the terminal's, and leaves the details open.
    click(cx, "terminal");
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
    cx.simulate_click(point(px(4.), px(4.)), Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.detail.is_none() && v.detail_tab.is_none()));
    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.filtering, "the board has the keyboard back"));
    assert!(typed(&lead).is_empty());
}

#[gpui::test]
fn a_tab_whose_terminal_is_gone_gives_way_to_the_details(cx: &mut TestAppContext) {
    let store = Fixture::new("tab-gone");
    three_agents(&store);
    let (view, cx) = open(cx);
    seed(&view, cx, "lead", Some("working"));
    cx.simulate_keystrokes("cmd-j");
    cx.run_until_parked();
    view.update(cx, |v, cx| v.hub.update(cx, |hub, cx| hub.forget("term-lead", cx)));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!((v.detail.as_deref(), v.detail_tab.as_deref()), (Some("t-o-r-1"), None)));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.detail.is_none(), "the details have the keyboard"));
}

#[gpui::test]
fn the_pane_lists_only_the_terminals_no_task_owns(cx: &mut TestAppContext) {
    let store = Fixture::new("loose");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    assert!(cx.debug_bounds("shells-chip").is_none(), "there is no shell yet");
    let shell = seed(&view, cx, "shell", None);
    view.read_with(cx, |v, cx| {
        let loose: Vec<String> = v.terminals.read(cx).loose(cx).into_iter().map(|t| t.name).collect();
        assert_eq!(loose, ["shell"]);
    });

    // With an agent in a built-in terminal, cmd-j goes to the agent. The shells have a chip of their own.
    click(cx, "shells-chip");
    bounds(cx, "terminals");
    bounds(cx, "term-tab-0");
    assert!(cx.debug_bounds("term-tab-1").is_none(), "a task's terminal is not a tab of the pane");
    cx.simulate_input("pwd");
    assert_eq!((typed(&shell), typed(&lead)), (b"pwd".to_vec(), Vec::new()));

    // A press outside puts the pane away.
    cx.simulate_click(point(px(4.), px(300.)), Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert!(!v.terminals.read(cx).open));
}

#[gpui::test]
fn the_terminal_pane_takes_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let _store = Fixture::new("terminal");
    let (view, cx) = open(cx);
    let session = view
        .update(cx, |view, cx| view.hub.update(cx, |hub, cx| hub.seed("shell", None, b"$ \x1b[32mready\x1b[0m", cx)));
    assert!(cx.debug_bounds("terminals").is_none(), "the pane starts hidden");

    // No task has an agent in a built-in terminal, so cmd-j opens the pane.
    cx.simulate_keystrokes("cmd-j");
    cx.run_until_parked();
    let pane = bounds(cx, "terminals");
    assert!(f32::from(pane.size.width) > 600., "the pane is wide enough to read: {pane:?}");
    assert_eq!(session.text(), "$ ready");
    view.read_with(cx, |v, _| assert!(v.detail.is_none()));

    // Typed keys go to the program. `/` would otherwise open the board's filter.
    cx.simulate_input("ls /");
    cx.simulate_keystrokes("enter ctrl-c up");
    cx.run_until_parked();
    assert_eq!(*session.typed.lock().unwrap(), b"ls /\r\x03\x1b[A");
    view.update(cx, |view, _| assert!(!view.filtering, "the board heard a key meant for the terminal"));

    // The grid was fitted to the pane, and the program told.
    let frame_cols = session.frame_size().0;
    assert!(frame_cols > 60 && frame_cols != 80, "the grid follows the pane's width: {frame_cols}");

    cx.simulate_keystrokes("cmd-j");
    cx.run_until_parked();
    view.update(cx, |view, cx| assert!(!view.terminals.read(cx).open, "cmd-j hides it again"));
    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    view.update(cx, |view, _| assert!(view.filtering, "the board has the keyboard back"));
}

#[gpui::test]
fn the_settings_list_each_repos_checkouts_and_let_one_be_made_main(cx: &mut TestAppContext) {
    let store = Fixture::new("checkouts");
    let repos = store.dir.join("repos");
    let checkout = |name: &str, remote: &str| {
        let dir = repos.join(name);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/config"), format!("[remote \"{remote}\"]\n\turl = git@github.com:o/r.git\n"))
            .unwrap();
        dir.canonicalize().unwrap().to_string_lossy().into_owned()
    };
    let (_main, fork) = (checkout("r", "origin"), checkout("r-fork", "upstream"));
    store.run(|_| skbd_ops::view::set_setting("reposDir", &repos.to_string_lossy()));
    let named = || {
        let text = std::fs::read_to_string(store.dir.join("config.json")).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["checkouts"]["o/r"].clone()
    };
    let (view, cx) = open(cx);
    view.update(cx, |v, cx| v.run(Command::Settings, cx));
    cx.run_until_parked();
    click(cx, "config-tab-repos");
    cx.run_until_parked();

    // The repo the board has work for is where `reposDir` has it, and its other checkout is offered.
    bounds(cx, "checkout-repo-o/r");
    assert!(cx.debug_bounds("config-row-checkouts").is_none(), "the list stands in for the row of JSON");
    view.read_with(cx, |v, _| {
        let repo = v.configuring.as_ref().unwrap().checkouts.as_ref().unwrap()[0].clone();
        assert_eq!((repo.slug.as_str(), repo.from.as_str()), ("o/r", "reposDir"));
        assert!(repo.path.as_ref().is_some_and(|path| path.ends_with("/repos/r")), "{:?}", repo.path);
        assert!(repo.found.len() == 1 && repo.found[0].ends_with("/repos/r-fork"), "{:?}", repo.found);
    });

    // The other one is made the main checkout with a press, and the first is then the one offered.
    click(cx, "btn-checkout-use-o/r-0");
    cx.run_until_parked();
    assert_eq!(named()["path"], fork.as_str());
    view.read_with(cx, |v, _| {
        let found = v.configuring.as_ref().unwrap().checkouts.as_ref().unwrap()[0].found.clone();
        assert!(found.len() == 1 && found[0].ends_with("/repos/r"), "{found:?}");
    });

    // The ref its new work is cut from is typed where it is shown.
    click(cx, "checkout-base-o/r");
    cx.simulate_input("origin/next");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(named()["baseRef"], "origin/next");

    // Choosing opens the path picker over the settings, and escape closes only the picker.
    click(cx, "btn-checkout-choose-o/r");
    view.read_with(cx, |v, _| assert!(v.choosing.as_ref().is_some_and(|picker| picker.failure.is_none())));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.choosing.is_none() && v.configuring.is_some()));

    click(cx, "btn-checkout-forget-o/r");
    cx.run_until_parked();
    assert!(named().is_null());
}

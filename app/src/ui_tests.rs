//! The board, driven the way a person drives it: keys and clicks go through
//! gpui's own event dispatch, against a real store and the library the
//! `skbd` CLI is built on.
//!
//! The store is a throwaway directory, herdr is left out, and no sound device
//! is opened.

use std::path::{Path, PathBuf};

use std::sync::{Mutex, MutexGuard};

use gpui::{AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use skbd_ops::edit::{self, Attach, New, SetStatus, Verdict};
use skbd_ops::view::{self, List};
use skbd_ops::{Ops, Store};
use skbd_worktrees::worktrees;

use crate::keys::MAC;
use crate::menubar::{self, Command, Run, Shown};
use crate::state::{Facet, Sort};
use crate::{BoardView, cli};

/// The store is named by an environment variable, so one test runs at a time.
pub(crate) static STORE: Mutex<()> = Mutex::new(());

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
    cx.update(|cx| {
        gpui::init(cx);
        crate::kit::init(cx);
        crate::bind_tab(cx);
    });
    // The kit's controls need its root around the board, as the app's own window has.
    let mut board = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(BoardView::new);
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        board = Some(view.clone());
        gpui::base::Root::new(view, window, cx)
    });
    let cx = Box::leak(Box::new(VisualTestContext::from_window(window.into(), cx)));
    cx.run_until_parked();
    (board.expect("the window was built"), cx)
}

pub(crate) fn bounds(cx: &mut VisualTestContext, selector: &str) -> gpui::Bounds<gpui::Pixels> {
    let name: &'static str = Box::leak(selector.to_string().into_boxed_str());
    cx.debug_bounds(name).unwrap_or_else(|| panic!("nothing on screen is named {name}"))
}

/// Press keys written as a Mac names them. Elsewhere `cmd` is ctrl, and ctrl with shift inside a terminal.
pub(crate) fn press(cx: &mut VisualTestContext, keys: &str) {
    for key in keys.split(' ') {
        let typing = |context: &gpui::KeyContext| context.contains(menubar::TERMINAL);
        let in_terminal = cx.update(|window, _| window.context_stack().iter().any(typing));
        let key = match key.split_once("cmd-") {
            Some((_, last))
                if !MAC && in_terminal && !last.contains("shift-") && !last.starts_with(char::is_numeric) =>
            {
                format!("ctrl-shift-{last}")
            }
            Some(_) if !MAC => key.replace("cmd-", "ctrl-"),
            _ => key.to_string(),
        };
        cx.simulate_keystrokes(&key);
    }
}

/// A point on a card's title. The middle of a card is usually one of its
/// links, and a click there opens the link instead.
fn title_of(cx: &mut VisualTestContext, card: &str) -> gpui::Point<gpui::Pixels> {
    bounds(cx, card).origin + point(px(24.), px(14.))
}

pub(crate) fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = if selector.starts_with("card-") { title_of(cx, selector) } else { bounds(cx, selector).center() };
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// The fixture's four tasks in `o/r`, with one more in `acme/app` and one Linear ticket.
fn faceted(name: &str) -> Fixture {
    let store = Fixture::new(name);
    store.new_task("https://github.com/acme/app/issues/1", "an acme issue");
    store.new_task("https://linear.app/acme/issue/NXC-9/a-ticket", "a ticket");
    store
}

fn option_click(cx: &mut VisualTestContext, selector: &str) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, Modifiers::alt());
    cx.run_until_parked();
}

#[gpui::test]
fn the_filter_menu_turns_values_off_one_at_a_time(cx: &mut TestAppContext) {
    let _store = faceted("facets");
    let (view, cx) = open(cx);
    let todo = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        let mut titles =
            view.read_with(cx, |v, _| v.visible_tasks("todo").iter().map(|t| t.title.clone()).collect::<Vec<_>>());
        titles.sort();
        titles
    };
    let label = |view: &Entity<BoardView>, cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.filter_label());
    assert_eq!(todo(&view, cx).len(), 5);
    assert_eq!(label(&view, cx), "filter");

    // The menu hangs under its button and stays inside the window.
    click(cx, "btn-filters");
    view.read_with(cx, |v, _| assert!(v.filter_menu));
    let (menu, button) = (bounds(cx, "filter-menu"), bounds(cx, "btn-filters"));
    let window = cx.update(|window, _| window.viewport_size());
    assert!(menu.top() >= button.bottom() && menu.left() >= px(0.), "{menu:?} under {button:?}");
    assert!(menu.right() <= window.width && menu.bottom() <= window.height, "{menu:?} in {window:?}");
    assert!(cx.debug_bounds("filters-clear").is_none(), "nothing is off, so there is nothing to clear");

    // A row goes off with a click, its cards go, and the menu stays open.
    click(cx, "facet-org-acme");
    assert_eq!(bounds(cx, "filter-menu"), menu, "the menu stayed where it was");
    view.read_with(cx, |v, _| {
        assert!(v.filter_menu && v.filters.is_off(Facet::Of("org"), "acme"));
        assert_eq!(v.count_label("todo"), "4/5");
    });
    assert!(!todo(&view, cx).contains(&"an acme issue".to_string()));
    assert_eq!(label(&view, cx), "filter \u{b7} 1 off");

    // A task with no repository is not judged by the repositories.
    click(cx, "facet-repo-o/r");
    assert_eq!(todo(&view, cx), ["a ticket"]);
    view.read_with(cx, |v, _| {
        assert_eq!((v.count_label("review").as_str(), v.filter_label().as_str()), ("0/1", "filter \u{b7} 2 off"))
    });
    click(cx, "facet-team-NXC");
    assert!(todo(&view, cx).is_empty());

    // What is off is in the settings file, where the next launch reads it.
    let saved = BoardView::saved_hidden(&crate::settings::Settings::load(cli::settings_file()));
    view.read_with(cx, |v, _| assert_eq!((v.filters.off(), &saved), (3, &v.filters.hidden)));

    click(cx, "filters-clear");
    view.read_with(cx, |v, _| assert!(v.filter_menu && !v.filters_narrowed()));
    assert_eq!(todo(&view, cx).len(), 5);
    assert!(BoardView::saved_hidden(&crate::settings::Settings::load(cli::settings_file())).is_empty());

    // A section's `none` and `all` set every row of it.
    click(cx, "facet-none-org");
    assert_eq!(todo(&view, cx), ["a ticket"]);
    view.read_with(cx, |v, _| {
        assert!(v.filters.is_off(Facet::Of("org"), "o") && !v.filters.is_off(Facet::Of("repo"), "o/r"))
    });
    click(cx, "facet-all-org");
    assert_eq!(todo(&view, cx).len(), 5);

    // A row's `only`, or option-click, leaves only that row of its facet on. A repository brings its organization back.
    click(cx, "only-org-acme");
    assert_eq!(todo(&view, cx), ["a ticket", "an acme issue"]);
    option_click(cx, "facet-repo-o/r");
    view.read_with(cx, |v, _| {
        assert!(!v.filters.is_off(Facet::Of("org"), "o") && !v.filters.is_off(Facet::Of("org"), "acme"));
        assert!(v.filters.is_off(Facet::Of("repo"), "acme/app") && !v.filters.is_off(Facet::Of("repo"), "o/r"));
    });
    assert_eq!(todo(&view, cx).len(), 4);

    // A press outside the menu closes it and keeps what was chosen.
    cx.simulate_mouse_down(point(px(5.), px(300.)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(!v.filter_menu && v.filters.off() == 1));

    // In a window shorter than the menu, the menu ends inside it and its rows scroll.
    cx.simulate_resize(gpui::size(px(1200.), px(240.)));
    cx.run_until_parked();
    click(cx, "btn-filters");
    let (menu, rows) = (bounds(cx, "filter-menu"), bounds(cx, "filter-rows"));
    assert!(menu.bottom() <= px(240.) && menu.right() <= px(1200.), "{menu:?}");
    assert!(rows.size.height < px(150.) && rows.bottom() < menu.bottom(), "{rows:?} in {menu:?}");
}

#[gpui::test]
fn the_filter_menu_takes_the_keys_while_it_is_open(cx: &mut TestAppContext) {
    let _store = faceted("facet-keys");
    let (view, cx) = open(cx);
    cx.simulate_keystrokes("shift-f");
    view.read_with(cx, |v, _| assert!(v.filter_menu && v.filter_at == 0));

    // The first row is the PRs of yours. The keys step over a section's heading.
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert!(v.filters.own_prs && v.filter_label() == "filter \u{b7} my PRs"));
    cx.simulate_keystrokes("enter j");
    let row = view.read_with(cx, |v, _| v.filter_rows()[v.filter_at].clone());
    assert!(
        matches!(&row, crate::filtermenu::Row::Value { facet: Facet::Of("org"), value, .. } if value == "o"),
        "{row:?}"
    );
    cx.simulate_keystrokes("space");
    view.read_with(cx, |v, _| assert!(v.filters.is_off(Facet::Of("org"), "o") && !v.drawer && v.lane == "mine"));
    cx.simulate_keystrokes("k k");
    let last = view.read_with(cx, |v, _| (v.filter_at, v.filter_rows().len()));
    assert_eq!(last.0, last.1 - 1, "stepping up from the top wraps to the last row");

    // Option-enter shows only the row the keys are on.
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| assert!(!v.filters.is_off(Facet::Of("team"), "NXC") && v.filters.off() == 1));

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(!v.filter_menu && v.filters.is_off(Facet::Of("org"), "o"), "escape only closes"));
    cx.simulate_keystrokes("shift-f shift-f");
    view.read_with(cx, |v, _| assert!(!v.filter_menu, "the key that opens it shuts it"));
    cx.simulate_keystrokes("shift-f /");
    view.read_with(cx, |v, _| assert!(!v.filter_menu && v.filtering, "`/` leaves the menu for the search box"));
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
    click(cx, "btn-checkout-up");
    view.read_with(cx, |v, _| assert_eq!(v.choosing.as_ref().map(|picker| picker.text.as_str()), Some("~/")));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.choosing.is_none() && v.failed.contains_key("t-o-r-2")));
}

/// Press down in a card's open menu until the row that opens `sub` is lit, which shows it.
fn to_submenu(view: &Entity<BoardView>, cx: &mut VisualTestContext, id: &str, sub: crate::menu::Sub) {
    let rows = view.read_with(cx, |v, _| crate::menu::grouped(v.task(id).unwrap(), v.can_spawn).concat());
    let is = |entry: &crate::menu::Entry| matches!(entry, crate::menu::Entry::Sub(at, _) if *at == sub);
    // Nothing is lit until the first arrow, which lights the first row.
    for _ in 0..=rows.iter().position(is).expect("the menu has that row") {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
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
    click(cx, "btn-filters");
    view.read_with(cx, |v, _| assert!(v.filter_menu));
    click(cx, "btn-filters");
    view.read_with(cx, |v, _| assert!(!v.filter_menu, "a press on the button shuts the open menu"));
    click(cx, "btn-sort");
    view.read_with(cx, |v, _| assert_eq!(v.filters.sort.label(), "last update"));

    // A right-click opens that card's menu, and the keyboard works inside it.
    let at = title_of(cx, "card-t-o-r-3");
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.menu.as_ref().map(|(id, _)| id.as_str()), Some("t-o-r-3")));
    to_submenu(&view, cx, "t-o-r-3", crate::menu::Sub::Mark);
    // The right arrow goes into the menu beside it and lights its first item, "done".
    cx.simulate_keystrokes("right");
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
    to_submenu(&view, cx, "t-o-r-1", crate::menu::Sub::Copy);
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
    assert_eq!(draft(&view, cx), "Could I get some eyes on this PR?\n- [#9](https://github.com/o/r/pull/9) the fix");

    // It is an editor: typing lands at the cursor, and the board's own keys
    // are text here, not commands.
    cx.simulate_input(" please");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("docs");
    assert!(draft(&view, cx).ends_with("the fix please\ndocs"));
    view.read_with(cx, |v, _| assert!(!v.drawer, "typing a d in the draft does not open the drawer"));

    // Select the last word with shift and the arrows, then link it with cmd-k.
    cx.simulate_keystrokes("shift-left shift-left shift-left shift-left");
    view.read_with(cx, |v, cx| assert_eq!(v.composing.as_ref().unwrap().draft.selected(cx).as_deref(), Some("docs")));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("not a link".into()));
    press(cx, "cmd-k");
    view.read_with(cx, |v, _| assert_eq!(v.composing.as_ref().unwrap().linking.as_ref().map(|to| to.text()), Some("")));
    // Its buttons do what enter and escape do, and the one that opened it is away meanwhile.
    assert!(cx.debug_bounds("btn-draft-link").is_none() && cx.debug_bounds("btn-draft-link-done").is_some());
    click(cx, "btn-draft-link-cancel");
    view.read_with(cx, |v, _| assert!(v.composing.as_ref().unwrap().linking.is_none()));
    press(cx, "cmd-k");
    cx.simulate_input("https://example.com/d");
    click(cx, "btn-draft-link-done");
    assert!(draft(&view, cx).ends_with("\n[docs](https://example.com/d)"));

    // A link is one piece: a single backspace takes the whole of it, and undo brings it back.
    cx.simulate_keystrokes("backspace");
    assert!(draft(&view, cx).ends_with("the fix please\n"));
    press(cx, "cmd-z");
    assert!(draft(&view, cx).ends_with("\n[docs](https://example.com/d)"));

    // Clicking a PR takes its line out, and copying remembers only the picked ones.
    click(cx, "pick-0");
    assert!(!draft(&view, cx).contains("/pull/9"));
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert_eq!(v.settings.get("asked:o/r#9"), None));
    click(cx, "pick-0");
    assert!(draft(&view, cx).ends_with("\n- [#9](https://github.com/o/r/pull/9) the fix"));
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert!(v.settings.get("asked:o/r#9").is_some()));

    // Asked about a moment ago, it starts unpicked the next time.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("s");
    view.read_with(cx, |v, _| assert!(!v.composing.as_ref().unwrap().picks[0].on));

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.composing.is_none()));

    // Dragging the window by its header is not driven here: gpui's test
    // window has no window to move.
    if MAC {
        click(cx, "btn-close");
        assert!(cx.windows().is_empty(), "the close button closes the window");
    } else {
        assert!(cx.debug_bounds("btn-close").is_none(), "the system's own button closes the window");
    }
}

#[gpui::test]
fn the_picker_folds_a_collection(cx: &mut TestAppContext) {
    let _store = Fixture::new("picker-folds");
    let (view, cx) = open(cx);
    let (now, other) = view.update(cx, |v, cx| {
        let now = v.pack.as_ref().expect("a built-in pack is loaded").id.clone();
        let other = v.packs.iter().find(|p| p.id != now).expect("there is a second pack").id.clone();
        let pack = v.packs.iter_mut().find(|p| p.id == other).unwrap();
        pack.manifest.collection = Some("Shelf".into());
        v.picking = true;
        cx.notify();
        (now, other)
    });
    cx.run_until_parked();

    // A collection that does not hold the theme in use starts shut, and a press opens it.
    bounds(cx, &format!("pack-{now}"));
    assert!(cx.debug_bounds(Box::leak(format!("pack-{other}").into_boxed_str())).is_none());
    click(cx, "shelf-Shelf");
    cx.run_until_parked();

    // Choosing a pack in it keeps it open, and a press on its heading shuts it.
    click(cx, &format!("pack-{other}"));
    view.read_with(cx, |v, _| assert_eq!(v.pack.as_ref().unwrap().id, other));
    click(cx, "shelf-Shelf");
    cx.run_until_parked();
    assert!(cx.debug_bounds(Box::leak(format!("pack-{other}").into_boxed_str())).is_none());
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
    // The kit leaves the strip along the top for dragging the window.
    cx.dispatch_action(Run(Command::Mixer));
    cx.run_until_parked();
    cx.simulate_click(point(px(6.), px(300.)), Modifiers::none());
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
    let column = bounds(cx, "btn-filters").origin + point(px(0.), px(300.));
    cx.simulate_mouse_move(column, None, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.last_enter.is_some(), "hovering a column plays its sound"));
}

fn install_menus(view: &Entity<BoardView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| menubar::install(cx, view, window.window_handle()));
}

/// Where the kit's control with this accessible name is.
fn named(cx: &mut VisualTestContext, name: &str) -> gpui::Bounds<gpui::Pixels> {
    cx.run_until_parked();
    cx.update(|window, _| {
        let all = gpui::base::test_support::snapshots(window);
        let found: Vec<_> = all.iter().filter(|one| one.visible() && one.label() == Some(name)).collect();
        let [one] = found.as_slice() else {
            let names: Vec<_> = all.iter().filter_map(|one| one.label()).collect();
            panic!("{} controls are named {name}, among {names:?}", found.len());
        };
        one.bounds()
    })
}

#[gpui::test]
fn a_system_with_no_menu_bar_has_the_menus_along_the_top_of_the_window(cx: &mut TestAppContext) {
    let _store = Fixture::new("menustrip");
    let (view, cx) = open(cx);
    install_menus(&view, cx);
    // Installing does this itself everywhere but on a Mac.
    cx.update(|_, cx| {
        let shown = Shown::of(view.read(cx));
        menubar::show_strip(&shown, &view, cx);
    });

    let header = bounds(cx, "tab-board");
    let mut left = px(0.);
    for name in ["Skeinboard", "Board", "Task", "View", "Window", "Help"] {
        let menu = named(cx, name);
        assert!(menu.left() >= left && menu.bottom() <= header.top(), "{name} at {menu:?}, over {header:?}");
        left = menu.right();
    }

    let help = named(cx, "Help").center();
    cx.simulate_click(help, Modifiers::none());
    let item = named(cx, "Keyboard Shortcuts").center();
    cx.simulate_click(item, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.help, "the item opens the list of keys"));

    // The menu is gone and the board has its keys back.
    press(cx, "escape");
    view.read_with(cx, |v, _| assert!(!v.help));
    press(cx, "/");
    view.read_with(cx, |v, _| assert!(v.filtering));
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

    cx.dispatch_action(Run(Command::Order(Sort::Updated)));
    view.read_with(cx, |v, _| assert_eq!(v.filters.sort, Sort::Updated));
    cx.dispatch_action(Run(Command::Filters));
    view.read_with(cx, |v, _| assert!(v.filter_menu));
    cx.dispatch_action(Run(Command::Filters));
    view.update(cx, |v, _| v.toggle_value(Facet::Of("org"), "o"));
    cx.dispatch_action(Run(Command::OwnPrs));
    cx.dispatch_action(Run(Command::ClearFilters));
    view.read_with(cx, |v, _| assert!(!v.filter_menu && !v.filters_narrowed()));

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

    press(cx, "cmd-f");
    view.read_with(cx, |v, _| assert!(v.filtering));
    cx.simulate_keystrokes("g escape");
    view.read_with(cx, |v, _| assert!(!v.filtering && !v.scanning, "a letter typed into the filter is only a letter"));

    press(cx, "cmd-,");
    view.read_with(cx, |v, _| assert!(v.configuring.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.configuring.is_none()));

    cx.simulate_keystrokes("s");
    view.read_with(cx, |v, _| assert!(v.composing.is_some()));
    press(cx, "cmd-f cmd-,");
    view.read_with(cx, |v, _| assert!(v.composing.is_some() && !v.filtering && v.configuring.is_none()));
}

#[gpui::test]
fn menu_wording_follows_the_board(cx: &mut TestAppContext) {
    let _store = Fixture::new("menuwords");
    let (view, cx) = open(cx);
    install_menus(&view, cx);

    let words = wording(&view, cx);
    for expected in ["Filters\u{2026}", "Order: smart order", "Show Only My PRs", "Show Done", "Quit Skeinboard"] {
        assert!(words.iter().any(|w| w == expected), "no item reads {expected:?} in {words:?}");
    }

    let muted = view.read_with(cx, |v, _| v.audio.muted());
    view.update(cx, |v, _| v.toggle_value(Facet::Of("org"), "o"));
    cx.dispatch_action(Run(Command::OwnPrs));
    cx.dispatch_action(Run(Command::Drawer));
    cx.dispatch_action(Run(Command::Mute));
    let words = wording(&view, cx);
    let sound = if muted { "Mute Sound" } else { "Unmute Sound" };
    for expected in ["Filters\u{2026} (my PRs \u{b7} 1 off)", "Show Everyone's Tasks", "Hide Done", sound] {
        assert!(words.iter().any(|w| w == expected), "no item reads {expected:?} in {words:?}");
    }
}

#[gpui::test]
fn held_workflow_runs_are_approved_only_on_a_second_press(cx: &mut TestAppContext) {
    let store = Fixture::new("approve");
    // A `gh` that answers the one read and records every call.
    let (gh, calls) = (store.dir.join(if cfg!(windows) { "gh.cmd" } else { "fake-gh" }), store.dir.join("gh.log"));
    #[cfg(windows)]
    let script = format!(
        "@echo off\r\nif \"%2\"==\"-X\" (echo %1 %2 %3 %4>>\"{0}\"& exit /b 0)\r\necho read>>\"{0}\"\r\necho {1}\r\necho 11\r\n",
        calls.display(),
        "a".repeat(40)
    );
    #[cfg(unix)]
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\ncase \"$*\" in\n  *\"-X POST\"*) ;;\n  *graphql*) echo {}; echo 11 ;;\nesac\n",
        calls.display(),
        "a".repeat(40)
    );
    std::fs::write(&gh, script).unwrap();
    #[cfg(unix)]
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
    let made = |calls: &std::path::Path| std::fs::read_to_string(calls).unwrap_or_default().replace("\r\n", "\n");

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
fn a_clicked_notification_opens_what_it_was_about(cx: &mut TestAppContext) {
    let _store = Fixture::new("notice-click");
    let (view, cx) = open(cx);
    view.update(cx, |v, cx| v.open_noticed(&crate::notice::Opens::Task("t-o-r-4".into()), cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.detail.as_deref(), Some("t-o-r-4"), "the task's details are open");
        assert_eq!(v.selected.as_deref(), Some("t-o-r-4"), "and its card is the one selected");
    });
    assert!(cx.debug_bounds("btn-detail-close").is_some());

    // A notice about several tasks names no one of them, so the board stays as it is.
    view.update(cx, |v, cx| {
        v.detail = None;
        v.open_noticed(&crate::notice::Opens::Board, cx);
    });
    view.read_with(cx, |v, _| assert_eq!(v.detail, None));
}

#[gpui::test]
fn what_moves_a_task_on_is_at_the_foot_of_its_details(cx: &mut TestAppContext) {
    let store = Fixture::new("detail-moves");
    let record = store.dir.join("tasks").join("t-o-r-4.md");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replacen("  kind: pr\n", "  kind: pr\n  ci: approval\n  theirs: true\n", 1)).unwrap();

    let (view, cx) = open(cx);
    assert!(cx.debug_bounds("btn-approve").is_some(), "the card offers it");
    view.update(cx, |v, cx| v.open_detail("t-o-r-4", cx));
    cx.run_until_parked();
    // The button is in the row of the foot, beside close, and not only on the PR's own row.
    let (approve, close) = (bounds(cx, "btn-detail-foot-approve"), bounds(cx, "btn-detail-close"));
    assert!((approve.center().y - close.center().y).abs() < px(2.), "{approve:?} {close:?}");
    assert!(cx.debug_bounds("btn-detail-foot-merge").is_none(), "nothing here can be merged");

    // It asks before it acts, as the card's button does.
    click(cx, "btn-detail-foot-approve");
    view.read_with(cx, |v, _| assert!(v.asked("t-o-r-4", "approve").is_some()));
}

#[gpui::test]
fn a_job_that_is_starting_is_said_by_its_button_and_by_a_chip_only_without_one(cx: &mut TestAppContext) {
    let store = Fixture::new("starting-chip");
    store.new_task("https://github.com/o/r/issues/7", "Work me");
    let (view, cx) = open(cx);
    let (id, lane) = view.read_with(cx, |v, _| {
        let t = v.board.groups.values().flatten().find(|t| t.title == "Work me").unwrap();
        (t.id.clone(), t.lane.clone())
    });
    assert!(cx.debug_bounds("btn-work").is_some(), "the card offers the job");
    let said = |action: &'static str, cx: &mut gpui::VisualTestContext| {
        view.update(cx, |v, cx| {
            v.starting.insert(id.clone(), action);
            let t = v.task(&id).unwrap().clone();
            let (_, on_button) = v.card_buttons(&t, &lane, cx);
            (on_button, v.wait_on(&t, on_button).map(|(chip, _)| chip))
        })
    };
    assert_eq!(said("work", cx), (true, None), "the work button throbs, so no chip repeats it");
    assert_eq!(said("ask", cx), (false, Some("ask starting".to_string())), "no button stands for it");
}

#[gpui::test]
fn a_busy_or_finished_button_does_not_light_its_words_under_the_pointer(cx: &mut TestAppContext) {
    use crate::throb::Face;
    use gpui::InteractiveElement as _;
    let _store = Fixture::new("busy-hover");
    let (view, cx) = open(cx);
    view.read_with(cx, |v, _| {
        for face in [Face::Busy, Face::Done] {
            // gpui refuses a second hover style, so taking one here means there was none.
            let _ = v.button_as(face, "a", "words").hover(|b| b);
            let _ = v.gold_as(face, "b", "words").hover(|b| b);
        }
    });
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
        edit::clear_request(ops, "t-o-r-4")?;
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
    assert_eq!(review.label(), "changes needed");
    assert_eq!(review.note.as_deref(), Some("no test fails without it"));

    // Reading it is yours to do, so it waits on the review board and not on the main one.
    assert!(cx.debug_bounds("card-t-o-r-4").is_none());
    view.read_with(cx, |v, _| assert_eq!(v.visible_tasks(crate::model::FOR_YOU).len(), 1));
    click(cx, "tab-reviews");
    bounds(cx, "verdict");

    // Its review opens in a tab, once however often it is asked for.
    click(cx, "btn-open-review");
    bounds(cx, "review-pane");
    click(cx, "tab-reviews");
    assert!(cx.debug_bounds("review-pane").is_none());
    click(cx, "btn-open-review");
    view.read_with(cx, |v, _| assert_eq!(v.pane_tabs(), ["t-o-r-4"]));
    // Closing it goes back to where it was opened from.
    click(cx, "shut-t-o-r-4");
    bounds(cx, "verdict");
    view.read_with(cx, |v, _| assert!(v.pane_tabs().is_empty()));

    // The choice of board is kept, and going to a task goes to the board it is on.
    cx.simulate_keystrokes("p");
    view.update(cx, |v, cx| v.jump_to("t-o-r-4", cx));
    cx.run_until_parked();
    bounds(cx, "card-t-o-r-4");
    view.update(cx, |v, cx| v.jump_to("t-o-r-1", cx));
    cx.run_until_parked();
    bounds(cx, "card-t-o-r-1");
}

#[gpui::test]
fn the_header_has_a_tab_for_the_board_the_inbox_and_the_reviews(cx: &mut TestAppContext) {
    let _store = Fixture::new("tabs");
    let (view, cx) = open(cx);
    // Pressing the tab that is open stays on it.
    for (tab, shows) in [
        ("tab-inbox", (true, false)),
        ("tab-inbox", (true, false)),
        ("tab-reviews", (false, true)),
        ("tab-reviews", (false, true)),
        ("tab-inbox", (true, true)),
        ("tab-board", (false, false)),
        ("tab-board", (false, false)),
        ("tab-reviews", (false, true)),
        ("tab-board", (false, false)),
    ] {
        click(cx, tab);
        let (mark, pressed) = (bounds(cx, "tab-on"), bounds(cx, tab));
        assert!(mark.left() >= pressed.left() && mark.right() <= pressed.right(), "{tab} is marked");
        assert_eq!(view.read_with(cx, |v, _| (v.inbox, v.reads)), shows, "{tab}");
    }
}

#[gpui::test]
fn reviews_are_tabs_that_open_beside_the_fixed_ones_and_close(cx: &mut TestAppContext) {
    let _store = Fixture::new("review-tabs");
    let (view, cx) = open(cx);
    let tab = |cx: &mut VisualTestContext| match view.read_with(cx, |v, _| v.tab()) {
        crate::Tab::Board => "board".to_string(),
        crate::Tab::Inbox => "inbox".to_string(),
        crate::Tab::Reviews => "reviews".to_string(),
        crate::Tab::Pane(id) => id,
    };
    click(cx, "tab-inbox");
    for id in ["t-o-r-1", "t-o-r-2", "t-o-r-4"] {
        view.update(cx, |v, cx| v.open_pane(id, None, cx));
        cx.run_until_parked();
        assert_eq!(tab(cx), id);
        bounds(cx, "review-pane");
    }
    // The pane has the keyboard, so a key of the board does nothing there.
    press(cx, "n");
    view.read_with(cx, |v, _| assert!(v.creating.is_none()));
    // What opens over it takes the keyboard, and gives it back.
    press(cx, "cmd-k");
    view.read_with(cx, |v, _| assert!(v.spotlight.is_some()));
    cx.simulate_input("j");
    press(cx, "escape");
    view.read_with(cx, |v, _| assert!(v.spotlight.is_none()));
    let held = view.update_in(cx, |v, window, cx| {
        let pane = v.front_pane(window, cx).unwrap();
        gpui::Focusable::focus_handle(pane.read(cx), cx).is_focused(window)
    });
    assert!(held, "the pane has the keyboard again");

    press(cx, "cmd-1");
    assert_eq!(tab(cx), "board");
    press(cx, "cmd-5");
    assert_eq!(tab(cx), "t-o-r-2");
    press(cx, "cmd-}");
    assert_eq!(tab(cx), "t-o-r-4");
    press(cx, "cmd-}");
    assert_eq!(tab(cx), "board");
    press(cx, "cmd-{");
    assert_eq!(tab(cx), "t-o-r-4");

    // Closing the one in front shows the one beside it, and another stays as it is.
    click(cx, "shut-t-o-r-4");
    assert_eq!(tab(cx), "t-o-r-2");
    click(cx, "shut-t-o-r-1");
    assert_eq!(tab(cx), "t-o-r-2");
    // The tabs come back with the board.
    let kept = view.read_with(cx, |v, _| v.settings.get("panes").map(str::to_string));
    assert_eq!(kept.as_deref(), Some("t-o-r-2"));
    assert!(view.update(cx, |v, cx| v.close_front(cx)));
    assert_eq!(tab(cx), "board");
    assert!(!view.update(cx, |v, cx| v.close_front(cx)), "with no review in front it is the window that closes");
}

#[gpui::test]
fn many_tabs_leave_the_header_its_buttons_in_the_narrowest_window(cx: &mut TestAppContext) {
    let _store = Fixture::new("narrow-tabs");
    let (view, cx) = open(cx);
    for id in ["t-o-r-1", "t-o-r-2", "t-o-r-4"] {
        view.update(cx, |v, cx| v.open_pane(id, None, cx));
    }
    view.update(cx, |v, cx| {
        v.newer_build = true;
        cx.notify();
    });
    for tab in ["tab-board", "tab-t-o-r-4"] {
        click(cx, tab);
        cx.simulate_resize(gpui::size(px(1190.), px(560.)));
        cx.run_until_parked();
        let (fixed, opened, marks) = (bounds(cx, "tab-reviews"), bounds(cx, "review-tabs"), bounds(cx, "marks"));
        assert!(fixed.right() <= opened.left() && opened.right() <= marks.left(), "{fixed:?} {opened:?} {marks:?}");
        assert!(opened.size.width >= px(250.), "two of them are in sight");
        assert!(
            bounds(cx, "relaunch").right() <= marks.right() + px(1.),
            "the marks are whole on {tab}: {marks:?} {:?}",
            bounds(cx, "relaunch")
        );
        assert!(bounds(cx, "scan").right() <= px(1190.));
        cx.simulate_resize(gpui::size(px(1900.), px(560.)));
        cx.run_until_parked();
        bounds(cx, "btn-review-pr");
    }
}

#[gpui::test]
fn your_draft_is_on_both_boards_and_its_comments_are_lines_in_the_inbox(cx: &mut TestAppContext) {
    use skbd_ops::comments::{self, By, Comment, Reply};
    let store = Fixture::new("reads-inbox");
    let record = store.dir.join("tasks").join("t-o-r-4.md");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replace("title: the fix\n  state: open", "title: the fix\n  state: draft")).unwrap();
    let asks = Reply {
        id: "r-1".into(),
        by: By::Agent("claude".into()),
        at: "2027-01-01T00:00:00Z".into(),
        text: "Which of the two?".into(),
        needs_you: true,
        ..Reply::default()
    };
    comments::change(&store.dir, "t-o-r-4", |book| {
        let place = comments::parse_place("src/a.rs:3");
        let text = "this can fail".to_string();
        book.comments.push(Comment { id: "c1".into(), place, text, replies: vec![asks], ..Comment::default() });
        Ok(())
    })
    .unwrap();
    let (view, cx) = open(cx);
    bounds(cx, "card-t-o-r-4");
    click(cx, "tab-reviews");
    bounds(cx, "card-t-o-r-4");
    let counted = view.read_with(cx, |v, _| v.inbox_count());
    view.update(cx, |v, cx| {
        v.toggle_inbox(cx);
        v.open_thread("t-o-r-4", cx);
    });
    cx.run_until_parked();
    bounds(cx, "comment-c1");
    // A plain answer shows and is not counted.
    comments::change(&store.dir, "t-o-r-4", |book| {
        book.comments[0].replies[0].needs_you = false;
        Ok(())
    })
    .unwrap();
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.inbox_count()), counted - 1);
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
fn a_new_tasks_repos_are_found_by_typing(cx: &mut TestAppContext) {
    let _store = Fixture::new("new-task-repos");
    let (view, cx) = open(cx);
    view.update(cx, |v, cx| {
        v.board.repos = vec!["o/web".into(), "o/r".into(), "o/api".into()];
        cx.notify();
    });
    click(cx, "btn-new-task");
    let picked = |v: &BoardView| v.creating.as_ref().map(|new| new.repos.picked.clone()).unwrap_or_default();
    let on_repos = |v: &BoardView| v.creating.as_ref().is_some_and(|new| new.on_repos);

    // What is typed first is the task. Tab moves to the repos, where typing finds one and enter picks it.
    cx.simulate_input("Tidy");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(on_repos(v) && v.new_task_matches().len() == 3, "every repo is on offer"));
    cx.simulate_input("ap");
    cx.run_until_parked();
    bounds(cx, "new-task-repo-match-o/api");
    view.read_with(cx, |v, _| {
        let found: Vec<String> = v.new_task_matches().into_iter().map(|row| row.key).collect();
        assert_eq!(found, ["o/api"], "only what matches is offered");
        assert_eq!(v.creating.as_ref().unwrap().draft.text(), "Tidy", "and the task's text is left alone");
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(picked(v), ["o/api"]));

    // A click on a match picks it, a click on a pick takes it back, and so does backspace in the empty box.
    click(cx, "new-task-repo-match-o/web");
    view.read_with(cx, |v, _| assert_eq!(picked(v), ["o/api", "o/web"]));
    click(cx, "new-task-repo-picked-o/api");
    view.read_with(cx, |v, _| assert_eq!(picked(v), ["o/web"]));
    cx.simulate_keystrokes("backspace");
    view.read_with(cx, |v, _| assert!(picked(v).is_empty()));

    // A repo with no checkout known is taken when it is typed in full.
    cx.simulate_input("x/y");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter backspace");
    view.read_with(cx, |v, _| assert!(picked(v).is_empty() && on_repos(v)));

    // Tab goes back to the task's text, and a click on the repos returns to them.
    cx.simulate_keystrokes("tab");
    cx.simulate_input(" up");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let new = v.creating.as_ref().unwrap();
        assert_eq!((new.draft.text(), new.on_repos, new.repos.text.as_str()), ("Tidy up", false, ""));
    });
    click(cx, "new-task-repos");
    view.read_with(cx, |v, _| assert!(on_repos(v)));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.creating.is_none()));
}

#[gpui::test]
fn a_new_task_is_started_from_what_is_typed(cx: &mut TestAppContext) {
    let _store = Fixture::new("new-task");
    let (view, cx) = open(cx);
    click(cx, "btn-new-task");
    bounds(cx, "new-task-box");

    // Nothing typed starts nothing, and says why.
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert!(v.creating.as_ref().is_some_and(|new| new.error.is_some())));

    cx.simulate_input("Tidy the widget");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and its tests");
    press(cx, "cmd-enter");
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
    press(cx, "cmd-enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.reviewing.is_none() && v.starting.is_empty()));
    let show = |store: &Fixture| store.show("t-o-r-77");
    assert_eq!(show(&store)["refs"][0]["ref"], "github:o/r#77");
    assert_eq!(show(&store)["request"]["action"], "review");
    view.read_with(cx, |v, _| {
        let waiting = v.task("t-o-r-77").and_then(|t| t.request.as_ref()).map(|r| r.action.clone());
        assert_eq!(waiting.as_deref(), Some("review"), "the card shows it is queued");
        let chip = v.wait_on(v.task("t-o-r-77").unwrap(), false).map(|(chip, _)| chip);
        assert_eq!(chip.as_deref(), Some("review queued"), "and says the queue is not moving");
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

    // Adding an agent asks which kind and what for, before what to tell it.
    view.update(cx, |v, cx| {
        v.open_add_agent("t-o-r-3", cx);
        let kinds = vec!["claude".to_string(), "codex".to_string()];
        v.adding = Some(crate::launch::Adding { kinds, kind: 0, role: String::new(), naming: true });
        cx.notify();
    });
    cx.run_until_parked();
    bounds(cx, "add-agent-role");
    // The role shows a caret while it has the keyboard, and not once the instructions have it.
    bounds(cx, "add-agent-caret");
    cx.simulate_keystrokes("right");
    cx.simulate_input("Review!");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(cx.debug_bounds("add-agent-caret").is_none());
    cx.simulate_input("look again");
    view.read_with(cx, |v, _| {
        let adding = v.adding.as_ref().unwrap();
        assert_eq!((adding.kind, adding.role.as_str(), adding.naming), (1, "review", false));
        assert_eq!(v.launching.as_ref().map(|(_, d)| d.text()).as_deref(), Some("look again"));
    });
    click(cx, "add-agent-kind-claude");
    view.read_with(cx, |v, _| assert_eq!(v.adding.as_ref().unwrap().kind, 0));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.launching.is_none()));

    // Cmd-enter hands it to `skbd spawn`, which cannot reach a multiplexer here.
    view.update(cx, |v, cx| v.open_launch("t-o-r-3", cx));
    cx.simulate_input("look");
    press(cx, "cmd-enter");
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
fn the_details_show_each_dated_note_apart(cx: &mut TestAppContext) {
    let store = Fixture::new("detail-notes");
    store.run(|ops| skbd_ops::edit::note(ops, "t-o-r-4", "**Halfway.**\n\n- one"));
    store.run(|ops| skbd_ops::edit::note(ops, "t-o-r-4", "Done."));
    let (view, cx) = open(cx);
    let count = view.read_with(cx, |v, _| skbd_ops::thread::of(&v.task("t-o-r-4").unwrap().body).len());

    click(cx, "card-t-o-r-4");
    let (first, last) =
        (bounds(cx, &format!("detail-note-{}", count - 2)), bounds(cx, &format!("detail-note-{}", count - 1)));
    assert!(last.top() >= first.bottom(), "a note starts below the one before it");
}

#[gpui::test]
fn a_closing_overlay_leaves_no_empty_dialog(cx: &mut TestAppContext) {
    let _store = Fixture::new("sheet-closing");
    let (view, cx) = open(cx);
    let pass = |cx: &mut VisualTestContext, millis: u64| {
        cx.executor().advance_clock(std::time::Duration::from_millis(millis));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    click(cx, "card-t-o-r-4");
    for _ in 0..10 {
        pass(cx, 50);
    }
    view.update(cx, |v, cx| {
        v.close_overlays();
        cx.notify();
    });
    cx.run_until_parked();
    pass(cx, 20);

    // The backdrop still fades here. An empty box would have the kit's own close button in it.
    assert!(cx.debug_bounds("dialog-0").is_some(), "the dialog is still closing");
    let drawn = cx.update(|window, _| gpui::base::test_support::snapshots(window));
    let labels: Vec<_> = drawn.iter().filter_map(|element| element.label()).collect();
    assert!(!labels.contains(&"Close"), "{labels:?}");
}

#[gpui::test]
fn what_opens_from_elsewhere_closes_the_palette(cx: &mut TestAppContext) {
    let _store = Fixture::new("spotlight-closes");
    let (view, cx) = open(cx);
    let shut = |cx: &mut VisualTestContext, how: &str, open: &dyn Fn(&mut BoardView, &mut gpui::Context<BoardView>)| {
        view.update(cx, |v, cx| v.open_spotlight(cx));
        view.update(cx, |v, cx| open(v, cx));
        view.read_with(cx, |v, _| assert!(v.spotlight.is_none(), "{how}"));
    };
    shut(cx, "a notification", &|v, cx| v.open_noticed(&crate::notice::Opens::Task("t-o-r-4".into()), cx));
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
    shut(cx, "the menu bar", &|v, cx| v.run(crate::menubar::Command::Themes, cx));
    view.read_with(cx, |v, _| assert!(v.picking));
}

#[gpui::test]
fn the_command_palette_runs_what_is_typed_for_the_task_at_hand(cx: &mut TestAppContext) {
    let _store = Fixture::new("spotlight");
    let (view, cx) = open(cx);

    // Over a task's details, it offers that task's actions.
    click(cx, "card-t-o-r-4");
    press(cx, "cmd-k");
    bounds(cx, "spotlight-box");
    view.read_with(cx, |v, _| assert_eq!(v.spotlight.as_ref().unwrap().task.as_deref(), Some("t-o-r-4")));
    cx.simulate_input("copy id");
    bounds(cx, "spotlight-row-0");
    cx.simulate_keystrokes("enter");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("t-o-r-4"));
    view.read_with(cx, |v, _| assert!(v.spotlight.is_none()));

    // Escape and a second cmd-k both close it, and neither runs anything.
    press(cx, "cmd-k");
    cx.simulate_input("reload");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.spotlight.is_none() && v.detail.is_some()));
    press(cx, "cmd-k cmd-k");
    view.read_with(cx, |v, _| assert!(v.spotlight.is_none()));

    // The menu bar's commands are in it under their own wording.
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.detail.is_none(), "escape closed the details"));
    press(cx, "cmd-k");
    view.read_with(cx, |v, _| assert!(v.spotlight.is_some(), "cmd-k opened it on the bare board"));
    cx.simulate_input("show inbox");
    view.read_with(cx, |v, _| {
        let open = v.spotlight.as_ref().expect("typing kept it open");
        assert_eq!((open.text.as_str(), open.at), ("show inbox", 0));
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert!(v.inbox && v.spotlight.is_none()));

    // A task is found by its name, and in the inbox it opens as a thread.
    press(cx, "cmd-k");
    cx.simulate_input("reviewed iss");
    cx.simulate_keystrokes("down up enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.inbox_at.as_deref(), Some("t-o-r-4")));

    // Its open PR has a button beside the details, and a task with no PR has none.
    bounds(cx, "btn-thread-pr");
    view.update(cx, |v, cx| v.open_thread("t-o-r-2", cx));
    cx.run_until_parked();
    bounds(cx, "btn-thread-details");
    assert!(cx.debug_bounds("btn-thread-pr").is_none());
}

#[gpui::test]
fn a_link_in_the_command_palette_finds_its_task_or_makes_one(cx: &mut TestAppContext) {
    let _store = Fixture::new("spotlight-link");
    let (view, cx) = open(cx);
    let paste = |text: &str, cx: &mut VisualTestContext| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        press(cx, "cmd-k cmd-v");
    };
    let rows = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.spotlight_entries().into_iter().map(|entry| entry.label).collect::<Vec<_>>())
    };

    // A link to a PR that a task holds offers that task and what it can do.
    paste("https://github.com/o/r/pull/9\n", cx);
    let found = rows(&view, cx);
    assert_eq!(found[0], "open reviewed issue");
    assert!(found.contains(&"refetch".to_string()) && !found.contains(&"track as a task".to_string()));
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.detail.as_deref(), Some("t-o-r-4")));
    cx.simulate_keystrokes("escape");

    // An id written the way its plugin says is read the same way.
    paste("o/r#2", cx);
    assert_eq!(rows(&view, cx)[0], "open second issue");
    cx.simulate_keystrokes("escape");

    // A link that nothing holds offers to make its task. Agents are off here, so there is no "start work".
    paste("https://github.com/o/r/issues/77", cx);
    let found = rows(&view, cx);
    assert_eq!(found, ["track as a task", "open in browser"]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.spotlight.is_none());
        assert_eq!(v.detail.as_deref(), Some("t-o-r-77"));
        assert!(v.task("t-o-r-77").is_some_and(|t| t.issues.iter().any(|r| r.label == "o/r#77")));
    });
    cx.simulate_keystrokes("escape");

    // Text that is no link gets no such rows.
    paste("https://example.com/o/r/issues/77", cx);
    assert!(rows(&view, cx).is_empty());
}

#[gpui::test]
fn a_push_by_a_finished_agent_queues_the_tasks_stacked_on_it(cx: &mut TestAppContext) {
    let _store = Fixture::new("restack");
    let (view, cx) = open(cx);
    fn task<'a>(v: &'a mut BoardView, id: &str) -> &'a mut crate::model::Task {
        v.board.groups.values_mut().flatten().find(|t| t.id == id).unwrap()
    }

    // An agent takes the task up, and its PR's last commit is noted.
    view.update(cx, |v, _| {
        let running = task(v, "t-o-r-4");
        running.status = Some("running".into());
        running.prs[0].state = Some("open".into());
        running.prs[0].last_commit_at = Some("2026-12-17T09:00:00Z".into());
        v.note_runs();
        assert!(v.ran.contains_key("t-o-r-4"));

        // Still at work, it has handed nothing back.
        v.note_push("t-o-r-4");
        assert!(v.restacks.is_empty() && v.ran.contains_key("t-o-r-4"));
    });

    // It pushes and lets go. A task sits on this one, and one that has since left the board did too.
    view.update(cx, |v, _| {
        let link = |id: &str| crate::model::StackLink { id: id.into(), ..Default::default() };
        let done = task(v, "t-o-r-4");
        done.status = Some("pr-open".into());
        done.prs[0].last_commit_at = Some("2026-12-17T10:00:00Z".into());
        done.stack = Some(crate::model::Stack { under: vec![link("t-o-r-3"), link("t-gone")], ..Default::default() });
        v.note_push("t-o-r-4");
        assert_eq!(v.restacks.keys().collect::<Vec<_>>(), ["t-gone", "t-o-r-3"]);
        assert!(!v.ran.contains_key("t-o-r-4"), "one push is told of once");
    });

    // With agents up, a task that cannot be restacked leaves the queue and starts nothing.
    view.update(cx, |v, cx| {
        v.can_spawn = true;
        v.drain_reviews(cx);
        assert!(v.restacks.is_empty() && v.starting.is_empty());
    });
}

#[gpui::test]
fn a_start_shows_as_under_way_until_the_board_has_what_it_did(cx: &mut TestAppContext) {
    let store = Fixture::new("settle");
    let (view, cx) = open(cx);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _watching = cx.update(|_, cx| {
        let seen = seen.clone();
        cx.observe(&view, move |view, cx| {
            let v = view.read(cx);
            let status = v.task("t-o-r-4").and_then(|t| t.status.clone());
            seen.borrow_mut().push((v.starting.contains_key("t-o-r-4"), status));
        })
    });

    // The record moves on while the agent is starting, as a start itself moves it.
    view.update(cx, |v, cx| {
        v.can_spawn = true;
        v.spawn_agent("t-o-r-4", "address", cx);
    });
    store.set("t-o-r-4", "needs-input", None);
    cx.run_until_parked();

    let seen = seen.borrow();
    assert_eq!(seen.first(), Some(&(true, Some("triaged".to_string()))), "the press shows at once");
    assert_eq!(seen.last(), Some(&(false, Some("needs-input".to_string()))), "the start ends");
    let idle_on_the_old_board = seen.iter().any(|(busy, status)| !busy && status.as_deref() == Some("triaged"));
    assert!(!idle_on_the_old_board, "its button was free again before the board had the result: {seen:?}");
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
    let selected = |cx: &mut VisualTestContext| cx.update(gpui::base::TextSelection::selected_text);
    assert_eq!(selected(cx), "second issue");
    view.read_with(cx, |v, _| assert!(v.renaming.is_none(), "a drag selects the title and does not edit it"));

    // Copying leaves the details open, and a press elsewhere drops the selection.
    press(cx, "cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("second issue"));
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
    click(cx, "detail-box");
    assert_eq!(selected(cx), "", "a press elsewhere drops the selection");
    view.read_with(cx, |v, _| assert!(v.detail.is_some()));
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
fn a_relaunch_comes_back_to_what_was_open(cx: &mut TestAppContext) {
    let store = Fixture::new("place");
    let (view, cx) = open(cx);
    let again = |cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| v.keep_place(cx));
        cx.update(|_, cx| cx.new(BoardView::new))
    };

    // The review in front is in front again, and closing it goes to the view it was opened from.
    for id in ["t-o-r-1", "t-o-r-4"] {
        view.update(cx, |v, cx| v.open_pane(id, None, cx));
    }
    cx.run_until_parked();
    view.update(cx, |v, cx| v.turn_to(crate::Tab::Pane("t-o-r-1".into()), cx));
    let back = again(cx);
    back.read_with(cx, |v, _| assert_eq!(v.tab(), crate::Tab::Pane("t-o-r-1".into())));

    // So are the details, over the card that was selected.
    view.update(cx, |v, cx| {
        v.turn_to(crate::Tab::Board, cx);
        v.selected = Some("t-o-r-2".into());
        v.open_detail("t-o-r-3", cx);
    });
    let back = again(cx);
    back.read_with(cx, |v, _| {
        assert!(v.tab() == crate::Tab::Board && v.detail.as_deref() == Some("t-o-r-3"));
        assert_eq!(v.selected.as_deref(), Some("t-o-r-2"));
    });

    // A task that has gone leaves the board as it is.
    view.update(cx, |v, cx| v.keep_place(cx));
    store.run(|ops| edit::rm(ops, "t-o-r-3"));
    let back = cx.update(|_, cx| cx.new(BoardView::new));
    back.read_with(cx, |v, _| assert!(v.detail.is_none()));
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

    std::fs::create_dir_all(store.dir.join("cache").join("plans")).unwrap();
    std::fs::write(
        store.dir.join("cache").join("plans").join("copilot.json"),
        r#"{"at":"2026-12-02T19:00:00Z","plan":{"id":"copilot","title":"Copilot","plan":"individual","limits":[{"name":"premium requests","used":88,"remaining":186,"entitlement":1500,"resetsAt":"2999-01-01T00:00:00Z"}]}}"#,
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
    // The kit's notification takes a press once it has slid in.
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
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
fn the_search_is_an_icon_until_it_is_used(cx: &mut TestAppContext) {
    let _store = Fixture::new("searchicon");
    let (view, cx) = open(cx);
    assert!(cx.debug_bounds("filter").is_none());
    click(cx, "btn-search");
    view.read_with(cx, |v, _| assert!(v.filtering));
    click(cx, "filter");
    view.read_with(cx, |v, _| assert!(v.filtering, "a press on the empty box keeps it open"));
    cx.simulate_input("second");
    press(cx, "enter");
    assert!(cx.debug_bounds("btn-search").is_none(), "the box stays while it narrows the board");
    click(cx, "filter");
    press(cx, "escape");
    assert!(cx.debug_bounds("filter").is_none());
    bounds(cx, "btn-search");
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

    press(cx, "cmd-a cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("second"));
    cx.simulate_input("first");
    view.read_with(cx, |v, _| assert_eq!(v.filters.text, "first", "typing replaces the selection"));

    // A press on the box keeps it in use.
    let at = bounds(cx, "filter").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    view.read_with(cx, |v, _| assert!(v.filtering));

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
    press(cx, "cmd-a cmd-v enter");
    view.read_with(cx, |v, _| assert!(!v.filtering && v.filters.text == "one", "a paste keeps its first line"));
    cx.simulate_keystrokes("/ escape");
    view.read_with(cx, |v, _| assert!(!v.filtering && v.filters.text.is_empty()));
}

#[gpui::test]
fn plugins_are_switched_installed_and_removed_in_the_window(cx: &mut TestAppContext) {
    let store = Fixture::new("plugins");
    let (view, cx) = open(cx);
    let off = || {
        let text = std::fs::read_to_string(store.dir.join("config.json")).unwrap_or_else(|_| "{}".into());
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["plugins"]["off"].clone()
    };
    let from = store.dir.join("found/tracker");
    std::fs::create_dir_all(&from).unwrap();
    let manifest = serde_json::json!({
        "name": "tracker", "version": "0.2.0", "api": 1, "capabilities": ["agent"],
        "permissions": { "exec": ["jira"] },
        "settings": [{ "key": "site", "about": "the tracker's address", "default": "tracker.example" }],
    });
    std::fs::write(from.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(from.join("plugin.wasm"), b"\0asm\x01\0\0\0").unwrap();

    view.update(cx, |v, cx| v.run(Command::Settings, cx));
    cx.run_until_parked();
    click(cx, "config-tab-plugins");
    view.read_with(cx, |v, _| {
        let config = v.configuring.as_ref().unwrap();
        let names: Vec<&str> = config.plugins.iter().map(|plugin| plugin.name.as_str()).collect();
        assert_eq!(names, ["github", "linear", "claude", "codex", "git"]);
        assert_eq!(config.plugin, "github", "the first plugin is on show");
    });
    assert!(cx.debug_bounds("btn-plugin-remove-github").is_none(), "a built-in plugin cannot be removed");

    // A plugin's switch turns it off and on.
    click(cx, "btn-plugin-turn-linear");
    assert_eq!(off(), serde_json::json!(["linear"]));
    view.read_with(cx, |v, _| assert!(!v.configuring.as_ref().unwrap().plugins[1].on));
    click(cx, "btn-plugin-turn-linear");
    assert_eq!(off(), serde_json::Value::Null);

    // A folder is looked at first, and what it holds is installed on a second press.
    click(cx, "btn-plugin-add");
    cx.simulate_input(&store.dir.join("found").to_string_lossy());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    bounds(cx, "plugin-offer");
    let installed = store.dir.join("plugins/tracker/plugin.wasm");
    assert!(!installed.exists(), "looking installs nothing");
    click(cx, "btn-plugin-install");
    assert!(installed.is_file());
    view.read_with(cx, |v, _| {
        let config = v.configuring.as_ref().unwrap();
        assert!(config.offer.is_none() && config.error.is_none(), "{:?}", config.error);
        assert_eq!(
            config.plugins.last().map(|plugin| (plugin.name.as_str(), plugin.built_in)),
            Some(("tracker", false))
        );
    });

    // Its settings are listed under it, and removing it asks first.
    click(cx, "plugin-row-tracker");
    bounds(cx, "config-row-tracker.site");
    click(cx, "btn-plugin-remove-tracker");
    assert!(installed.is_file(), "the first press only asks");
    click(cx, "btn-plugin-remove-tracker");
    assert!(!installed.exists());

    // A folder that holds no plugin says so.
    click(cx, "btn-plugin-add");
    cx.simulate_input(&store.dir.join("plugins").to_string_lossy());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let error = v.configuring.as_ref().unwrap().error.clone().unwrap_or_default();
        assert!(error.ends_with("holds no plugin: no folder in it has a plugin.json"), "{error}");
    });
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

    // A plugin's settings are listed under it. Typing a value and pressing enter writes it.
    assert!(cx.debug_bounds("config-row-github.org").is_none(), "a plugin's settings are in the plugins section");
    click(cx, "config-tab-plugins");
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
    press(cx, "cmd-a");
    cx.simulate_input("lots");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let config = v.configuring.as_ref().unwrap();
        assert!(config.error.as_ref().is_some_and(|e| e.contains("wants a number")), "{:?}", config.error);
        assert!(config.editing.is_some());
    });
    cx.simulate_keystrokes("escape");

    // Reset takes a setting back out of the file, and a switch flips on a press.
    click(cx, "btn-config-reset-github.org");
    cx.run_until_parked();
    assert_eq!(stored("github.org"), None);
    click(cx, "config-tab-sweeps");
    click(cx, "config-row-ui.scan");
    cx.run_until_parked();
    assert_eq!(stored("ui.scan"), Some(false.into()));
    // The switch is inside the row that flips it, and one press flips it once.
    click(cx, "btn-config-switch-ui.scan");
    cx.run_until_parked();
    assert_eq!(stored("ui.scan"), Some(true.into()));

    // A setting kept as on or off is a switch too, and is written in those words.
    click(cx, "config-tab-agents");
    click(cx, "btn-config-switch-work.fixCi");
    cx.run_until_parked();
    assert_eq!(stored("work.fixCi"), Some("off".into()));

    // Each section lists its own settings, and the sidebar moves between them.
    assert!(cx.debug_bounds("config-row-reposDir").is_none(), "repos are another section");
    click(cx, "config-tab-repos");
    bounds(cx, "config-row-reposDir");
    view.read_with(cx, |v, _| assert_eq!(v.configuring.as_ref().unwrap().section, "repos"));

    // Prompts unfolds to the repos, a repo unfolds to its briefs, and a brief opens in the editor.
    assert!(cx.debug_bounds("prompt-repo-*").is_none(), "the repos are folded away");
    click(cx, "config-tab-prompts");
    click(cx, "prompt-repo-*");
    click(cx, "prompt-brief-*-review");
    cx.simulate_input("check the changelog");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and the docs");
    press(cx, "cmd-s");
    cx.run_until_parked();
    let kept = store.dir.join("prompts/every-repo/review.md");
    let named = || stored("prompts").and_then(|all| all["*"]["review"]["file"].as_str().map(String::from));
    assert_eq!(named().as_deref(), Some("prompts/every-repo/review.md"), "the setting names a file");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "check the changelog\nand the docs\n");
    view.read_with(cx, |v, _| assert!(v.configuring.as_ref().unwrap().editing.is_some(), "the editor stays open"));

    // Leaving the editor saves what was typed.
    cx.simulate_input("!");
    click(cx, "prompt-brief-*-work");
    assert!(std::fs::read_to_string(&kept).unwrap().contains('!'), "a press elsewhere saved it");
    view.read_with(cx, |v, _| assert_eq!(v.configuring.as_ref().unwrap().brief.as_deref(), Some("work")));

    // Clear takes the entry and its file away.
    click(cx, "prompt-brief-*-review");
    click(cx, "btn-prompt-clear");
    cx.run_until_parked();
    assert_eq!(stored("prompts"), None);
    assert!(!kept.exists());

    // A brief with a template opens on the board's own, and a changed one is kept for every repo.
    click(cx, "prompt-brief-*-rebase");
    let typed = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.configuring.as_ref().unwrap().editing.as_ref().unwrap().1.text().to_string())
    };
    assert!(typed(cx).starts_with("Task {{task}}: get these pull requests rebased"), "{}", typed(cx));
    assert_eq!(stored("prompts"), None, "opening it writes nothing");
    cx.simulate_input("Mind the stack. ");
    press(cx, "cmd-s");
    cx.run_until_parked();
    let template = store.dir.join("prompts/every-repo/rebase.md");
    assert!(std::fs::read_to_string(&template).unwrap().starts_with("Mind the stack. Task {{task}}"));
    click(cx, "btn-prompt-clear");
    cx.run_until_parked();
    assert_eq!(stored("prompts"), None);
    assert!(typed(cx).starts_with("Task {{task}}"), "a reset template is the board's own again");

    // A repo's entry is added to the brief, or used in place of it.
    click(cx, "prompt-repo-*");
    click(cx, "prompt-repo-*");
    click(cx, "prompt-repo-o/r");
    click(cx, "prompt-brief-o/r-rebase");
    assert_eq!(typed(cx), "", "a repo's entry starts empty");
    bounds(cx, "prompt-sent");
    click(cx, "prompt-replace");
    cx.simulate_input("Rebase {{task}} by hand.");
    press(cx, "cmd-s");
    cx.run_until_parked();
    let mode = || stored("prompts").map(|all| all["o/r"]["rebase"]["replace"].clone());
    assert_eq!(mode(), Some(true.into()), "the mode goes with the save");
    click(cx, "prompt-extend");
    cx.run_until_parked();
    assert_eq!(mode(), Some(serde_json::Value::Null), "and extend is what an entry does unless told");
    click(cx, "btn-prompt-clear");
    cx.run_until_parked();
    assert_eq!(stored("prompts"), None);

    // Escape leaves the editor, and again closes the settings.
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.configuring.as_ref().unwrap().brief.is_none()));
    click(cx, "prompt-repo-o/r");
    click(cx, "prompt-repo-*");

    // An entry whose file was deleted is marked, and clear takes it out from the list.
    click(cx, "prompt-brief-*-ci");
    cx.simulate_input("wait for green");
    press(cx, "cmd-s");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    std::fs::remove_file(store.dir.join("prompts/every-repo/ci.md")).unwrap();
    view.update(cx, |v, cx| v.refresh_config(cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.configuring.as_ref().unwrap().missing.len(), 1));
    click(cx, "btn-prompt-clear-ci");
    cx.run_until_parked();
    assert_eq!(stored("prompts"), None);
    view.read_with(cx, |v, _| assert!(v.configuring.as_ref().unwrap().missing.is_empty()));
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
            [
                ("work \u{b7} claude".to_string(), "working"),
                ("review \u{b7} codex".to_string(), "asking"),
                // The one in herdr has a tab too.
                ("rebase \u{b7} claude".to_string(), "gone"),
            ]
        );
    });
    for shown in ["detail-tab-details", "detail-tab-1", "detail-tab-2", "detail-tab-3"] {
        bounds(cx, shown);
    }
    assert!(cx.debug_bounds("select-fact-agent-0").is_none(), "the details list no agents");

    // The tab of an agent in another multiplexer shows the way there and no terminal.
    click(cx, "detail-tab-3");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.detail_tab.as_deref(), Some("agent-2"));
        assert_eq!(v.tab_terminal(cx), None);
    });
    // Nothing answers for it and it left no session, so there is nothing to press.
    assert!(cx.debug_bounds("btn-detail-open-elsewhere").is_none());
    assert!(cx.debug_bounds("btn-detail-resume-here").is_none());

    // While it answers, the tab offers the way to it.
    let far = |view: &mut BoardView, change: fn(&mut crate::model::Herdr)| {
        let tasks = view.board.groups.values_mut().flatten();
        change(tasks.flat_map(|t| &mut t.agents).find(|a| a.name.as_deref() == Some("far")).unwrap());
    };
    view.update(cx, |view, cx| {
        far(view, |a| a.status = Some("idle".into()));
        cx.notify();
    });
    cx.run_until_parked();
    bounds(cx, "btn-detail-open-elsewhere");

    // Gone with a session, it can be resumed in the multiplexer picked, the chosen one first.
    view.update(cx, |view, cx| {
        far(view, |a| (a.status, a.resumable) = (None, true));
        view.board.herdr.drivers = vec!["builtin".into(), "herdr".into()];
        view.board.herdr.driver = "builtin".into();
        view.can_spawn = true;
        cx.notify();
    });
    cx.run_until_parked();
    bounds(cx, "btn-detail-resume-here");
    assert!(cx.debug_bounds("btn-detail-open-elsewhere").is_none());
    click(cx, "detail-resume-mux-1");
    view.read_with(cx, |v, _| assert_eq!(v.resume_mux.as_deref(), Some("herdr")));

    // A right click on a tab opens that agent's menu, and a press outside closes it.
    let at = bounds(cx, "detail-tab-3").center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    for row in ["agent-menu-resume", "agent-menu-detach"] {
        bounds(cx, row);
    }
    assert!(cx.debug_bounds("agent-menu-end").is_none(), "it has no terminal here to end");
    cx.simulate_mouse_down(gpui::point(px(5.), px(5.)), MouseButton::Left, Modifiers::none());
    view.read_with(cx, |v, _| assert!(v.agent_menu.is_none() && v.detail.is_some()));

    // The dots on a tab open the same menu, and the strip starts another agent.
    click(cx, "detail-tab-menu-3");
    bounds(cx, "agent-menu-detach");
    click(cx, "agent-menu-add");
    view.read_with(cx, |v, _| assert!(v.agent_menu.is_none() && v.adding.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.launching.is_none() && v.detail.is_some()));
    cx.run_until_parked();
    click(cx, "detail-tab-add");
    view.read_with(cx, |v, _| {
        assert!(v.adding.is_some() && v.detail.is_some(), "{:?} {:?}", v.launching.is_some(), v.detail)
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.launching.is_none()));
    let at = bounds(cx, "detail-tab-1").center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    bounds(cx, "agent-menu-end");
    cx.simulate_mouse_down(gpui::point(px(5.), px(5.)), MouseButton::Left, Modifiers::none());
    click(cx, "detail-tab-details");
    assert!(cx.debug_bounds("terminal").is_none(), "the details tab shows no terminal");
    let before = bounds(cx, "detail-box").size;

    // A tab shows its terminal, and the box stays the size it was.
    click(cx, "detail-tab-2");
    view.read_with(cx, |v, _| assert_eq!(v.detail_tab.as_deref(), Some("term-second")));
    bounds(cx, "terminal");
    let (wide, window) = (bounds(cx, "detail-box").size, cx.update(|window, _| window.viewport_size()));
    assert_eq!(wide, before, "changing tabs does not resize the box");
    assert_eq!(wide.width, window.width - px(20.), "the box fills the window: {wide:?}");
    assert_eq!(wide.height, window.height - px(90.));
    let (tab, terminal) = (bounds(cx, "detail-tab-2"), bounds(cx, "terminal"));
    assert!(tab.right() <= terminal.left(), "the tabs are a column beside the terminal");
    assert!(bounds(cx, "detail-tab-1").bottom() <= tab.top(), "one under another");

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

    // Typed keys go to the program. `/` would open the filter and `w` would
    // work the task. Shift-escape is the program's escape.
    cx.simulate_input("ls /");
    cx.simulate_keystrokes("enter ctrl-c up shift-escape w");
    cx.run_until_parked();
    assert_eq!(typed(&second), b"ls /\r\x03\x1b[A\x1bw");
    assert!(typed(&lead).is_empty(), "the other terminal heard nothing");
    view.read_with(cx, |v, _| {
        assert!(!v.filtering && v.starting.is_empty(), "the board heard a key meant for the terminal");
        assert_eq!(v.detail_tab.as_deref(), Some("term-second"), "shift-escape is the program's");
    });
    assert_eq!(store.status("t-o-r-1"), "triaged");

    // The grid was fitted to the tab, and the program told.
    let (cols, rows) = second.frame_size();
    assert!(cols > 60 && cols != 80 && rows > 10 && rows != 24, "the grid follows the tab: {cols}x{rows}");

    // Copy and paste are the terminal's own.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    press(cx, "cmd-v");
    assert!(typed(&second).ends_with(b"pasted"));

    // An agent in another multiplexer is focused there, and opens nothing here.
    press(cx, "cmd-j");
    view.update(cx, |v, cx| v.focus_agent("t-o-r-2", cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.detail.is_none() && v.detail_tab.is_none()));
}

#[gpui::test]
fn a_draft_beside_a_terminal_tab_shares_the_keyboard_with_it(cx: &mut TestAppContext) {
    use skbd_ops::preview;
    let store = Fixture::new("draft-tab");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    let source = store.dir.join("body.md");
    std::fs::write(&source, "first line\n").unwrap();
    store.run(|ops| preview::ask(ops, &source, Some("PR body"), None));
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| v.drafts[0].preview.task = Some("t-o-r-1".into()));
    view.update(cx, |v, cx| v.open_terminal("t-o-r-1", "term-lead", cx));
    cx.run_until_parked();

    // The tab has the keyboard until the draft is pressed, and keeps showing after.
    cx.simulate_input("ls");
    assert_eq!(typed(&lead), b"ls");
    click(cx, "draft-note-0");
    cx.run_until_parked();
    cx.simulate_input("why?");
    press(cx, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(typed(&lead), b"ls", "the note is not typed at the agent");
    view.read_with(cx, |v, _| {
        assert_eq!(v.drafts[0].notes[0].text, "why?");
        assert_eq!(v.detail_tab.as_deref(), Some("term-lead"));
    });

    // Escape puts the draft away, and the terminal has the keyboard again.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_input("x");
    assert_eq!(typed(&lead), b"lsx");
    view.read_with(cx, |v, _| assert!(v.reading.is_none() && v.detail_tab.is_some()));
}

#[gpui::test]
fn a_new_draft_opens_beside_its_agents_terminal_unless_another_task_is_open(cx: &mut TestAppContext) {
    use skbd_ops::preview::{self, Preview};
    let store = Fixture::new("draft-opens");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    let shown = seed(&view, cx, "second", Some("working"));
    let source = store.dir.join("body.md");
    std::fs::write(&source, "first line\n").unwrap();
    // The agent in the second terminal puts a draft up.
    let put_up = |cx: &mut VisualTestContext| {
        let asked = store.run(|ops| preview::ask(ops, &source, Some("PR body"), None));
        let sent = Preview { task: Some("t-o-r-1".into()), term: Some("term-second".into()), ..asked };
        let file = preview::dir(&store.dir).join(format!("{}.json", sent.id));
        std::fs::write(file, serde_json::to_string(&sent).unwrap()).unwrap();
        view.update(cx, |v, cx| v.reload(cx));
        cx.run_until_parked();
        sent.id
    };
    let answered = |cx: &mut VisualTestContext, id: &str| {
        preview::discard(&store.dir, id);
        view.update(cx, |v, cx| {
            v.close_detail();
            v.reload(cx);
        });
        cx.run_until_parked();
    };

    // On the bare board it opens beside that terminal, and keys typed then go to neither agent.
    let first = put_up(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.reading.as_deref(), Some(first.as_str()));
        assert_eq!((v.detail.as_deref(), v.detail_tab.as_deref()), (Some("t-o-r-1"), Some("term-second")));
    });
    cx.simulate_keystrokes("j");
    assert!(typed(&lead).is_empty() && typed(&shown).is_empty());
    view.read_with(cx, |v, _| assert!(v.draft_has_keys()));
    answered(cx, &first);

    // With another task open it waits in the header.
    view.update(cx, |v, cx| v.open_detail("t-o-r-2", cx));
    cx.run_until_parked();
    let second = put_up(cx);
    view.read_with(cx, |v, _| assert!(v.reading.is_none() && v.detail.as_deref() == Some("t-o-r-2")));
    answered(cx, &second);

    // So it does while something is being typed.
    cx.simulate_keystrokes("/");
    put_up(cx);
    view.read_with(cx, |v, _| assert!(v.filtering && v.reading.is_none() && v.detail.is_none()));
    // Asked for from the header, it opens beside the terminal as well.
    cx.simulate_keystrokes("escape");
    click(cx, "drafts");
    view.read_with(cx, |v, _| assert_eq!(v.detail_tab.as_deref(), Some("term-second")));
}

#[gpui::test]
fn a_task_is_renamed_from_its_menu_and_takes_its_issues_title_back_when_emptied(cx: &mut TestAppContext) {
    let store = Fixture::new("rename");
    let (view, cx) = open(cx);
    let title = |cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| v.reload(cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.task("t-o-r-1").unwrap().title.clone())
    };
    let ask = |cx: &mut VisualTestContext| {
        let at = title_of(cx, "card-t-o-r-1");
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        click(cx, "menu-rename\u{2026}");
    };

    // The box starts with the name the task has, and a board key typed in it is text.
    ask(cx);
    view.read_with(cx, |v, _| assert_eq!(v.renaming.as_ref().map(|(_, d)| d.text()), Some("first issue")));
    cx.simulate_input(" j");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.renaming.is_none() && v.detail.is_none()));
    assert_eq!(title(cx), "first issue j");

    // Escape leaves the name alone.
    ask(cx);
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(title(cx), "first issue j");

    // In the open details the name is edited in the header, and escape ends only the edit.
    click(cx, "card-t-o-r-1");
    click(cx, "select-detail-title");
    view.read_with(cx, |v, _| assert!(v.renaming_inline() && !v.sheets.contains_key("rename")));
    bounds(cx, "rename-inline");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.renaming.is_none() && v.detail.as_deref() == Some("t-o-r-1")));
    click(cx, "select-detail-title");
    cx.simulate_input("k");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(title(cx), "first issue jk");
    view.read_with(cx, |v, _| assert_eq!(v.detail.as_deref(), Some("t-o-r-1")));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // Emptied, the task is named for its issue again.
    store.run(|ops| {
        edit::attach(
            ops,
            &Attach {
                id: "t-o-r-1".into(),
                url: "https://github.com/o/r/issues/1".into(),
                title: Some("from github".into()),
                ..Attach::default()
            },
        )
    });
    ask(cx);
    view.update(cx, |v, _| v.renaming.as_mut().unwrap().1.set(""));
    press(cx, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(title(cx), "from github");
}

#[gpui::test]
fn a_link_added_in_the_details_merges_with_the_task_that_holds_it(cx: &mut TestAppContext) {
    let store = Fixture::new("link");
    let (view, cx) = open(cx);
    let add = |cx: &mut VisualTestContext, link: &str| {
        click(cx, "detail-link-add");
        cx.simulate_input(link);
        cx.run_until_parked();
        bounds(cx, "link-would");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    click(cx, "card-t-o-r-1");

    // Escape closes the box and leaves the details open.
    click(cx, "detail-link-add");
    bounds(cx, "link-input");
    cx.simulate_keystrokes("j escape");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.linking.is_none() && v.detail.as_deref() == Some("t-o-r-1")));

    // A link no provider knows is kept, and its row takes it off.
    add(cx, "https://example.com/notes");
    assert_eq!(store.show("t-o-r-1")["links"], serde_json::json!(["https://example.com/notes"]));
    let row = bounds(cx, "detail-link-0").center();
    cx.simulate_mouse_move(row, None, Modifiers::none());
    click(cx, "detail-link-remove-0");
    cx.run_until_parked();
    assert!(store.show("t-o-r-1")["links"].is_null());

    // The other task is claimed by an agent, so it stays and the details move to it.
    store.set("t-o-r-2", "running", None);
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    add(cx, "https://github.com/o/r/issues/2");
    view.read_with(cx, |v, _| {
        assert_eq!(v.detail.as_deref(), Some("t-o-r-2"));
        assert!(v.linking.is_none() && v.task("t-o-r-1").is_none());
    });
    assert_eq!(store.status("t-o-r-1"), "dismissed");

    // With both claimed nothing is merged, and the box keeps the link.
    store.set("t-o-r-3", "running", None);
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    add(cx, "https://github.com/o/r/issues/3");
    view.read_with(cx, |v, _| {
        assert!(v.failed["t-o-r-2"].text.contains("each have an agent"), "{}", v.failed["t-o-r-2"].text);
        assert!(v.linking.as_ref().is_some_and(|linking| linking.draft.text().ends_with("/3")));
    });
    assert_eq!(store.status("t-o-r-3"), "running");
}

#[gpui::test]
fn an_agent_asked_for_on_a_finished_task_puts_the_task_back_on_the_board(cx: &mut TestAppContext) {
    let store = Fixture::new("done-agent");
    store.set("t-o-r-1", "dismissed", None);
    store.set("t-o-r-2", "dismissed", None);
    let (view, cx) = open(cx);
    let back = |cx: &mut VisualTestContext, id: &str| {
        cx.run_until_parked();
        view.update(cx, |v, cx| v.reload(cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.task(id).is_some())
    };

    // With no agents to start, the work is queued, and the board shows what waits.
    view.update(cx, |v, cx| v.run_menu("t-o-r-1", crate::menu::Action::Work, cx));
    assert!(back(cx, "t-o-r-1"));
    assert_eq!(store.status("t-o-r-1"), "triaged");

    // A resume is heard from the details of a task in the done drawer.
    view.update(cx, |v, cx| {
        v.can_spawn = true;
        v.run_menu("t-o-r-2", crate::menu::Action::Resume, cx);
        assert!(v.starting.contains_key("t-o-r-2"), "the press starts the agent");
    });
    assert!(back(cx, "t-o-r-2"));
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
    press(cx, "cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())), "from the details to the first terminal");
    cx.simulate_input("a");
    press(cx, "cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("term-second".into())));
    cx.simulate_input("b");
    press(cx, "cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("agent-2".into())), "the agent in herdr has the last tab");
    press(cx, "cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, None), "stepping wraps round to the details");
    press(cx, "cmd-shift-[ cmd-shift-[");
    assert_eq!(tab(&view, cx), (true, Some("term-second".into())));
    press(cx, "cmd-2");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())));
    press(cx, "cmd-9");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())), "a number past the last tab does nothing");
    press(cx, "cmd-4 escape");
    assert_eq!(tab(&view, cx), (false, None), "escape closes the details from a tab with no terminal");
    click(cx, "card-t-o-r-1");
    press(cx, "cmd-3");
    cx.simulate_input("c");
    press(cx, "cmd-1");
    assert_eq!(tab(&view, cx), (true, None));
    assert_eq!((typed(&lead), typed(&second)), (b"a".to_vec(), b"bc".to_vec()), "each tab types into its own terminal");

    // Back on the details, the board's keys work again.
    cx.simulate_keystrokes("escape");
    assert_eq!(tab(&view, cx), (false, None));
    cx.simulate_keystrokes("/");
    view.read_with(cx, |v, _| assert!(v.filtering, "the board has the keyboard back"));
}

#[gpui::test]
fn escape_closes_a_terminal_tab_and_shift_escape_goes_to_its_program(cx: &mut TestAppContext) {
    let store = Fixture::new("tab-escape");
    three_agents(&store);
    let (view, cx) = open(cx);
    let lead = seed(&view, cx, "lead", Some("working"));
    seed(&view, cx, "second", Some("blocked"));
    let tab = |view: &Entity<BoardView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, _| (v.detail.is_some(), v.detail_tab.clone()))
    };

    click(cx, "card-t-o-r-1");
    press(cx, "cmd-shift-]");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())));
    cx.simulate_keystrokes("escape");
    assert_eq!(tab(&view, cx), (false, None), "escape closes the details from a terminal tab");
    assert!(typed(&lead).is_empty(), "the program did not hear the escape");

    click(cx, "card-t-o-r-1");
    press(cx, "cmd-shift-]");
    cx.simulate_keystrokes("shift-escape");
    assert_eq!(tab(&view, cx), (true, Some("term-lead".into())), "shift-escape leaves the details open");
    assert_eq!(typed(&lead), b"\x1b");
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
    press(cx, "cmd-j");
    assert_eq!(shown(&view, cx), (Some("t-o-r-2".into()), Some("term-idler".into())));
    press(cx, "cmd-j");
    assert_eq!(shown(&view, cx), (None, None), "a second press closes the details");
    let second = seed(&view, cx, "second", Some("blocked"));
    press(cx, "cmd-j");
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
    press(cx, "cmd-j");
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
    press(cx, "cmd-j");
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
    press(cx, "cmd-j");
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

    // Shift-escape is the program's escape. Plain escape hides the pane and the program hears nothing.
    cx.simulate_keystrokes("shift-escape");
    cx.run_until_parked();
    assert_eq!(*session.typed.lock().unwrap(), b"ls /\r\x03\x1b[A\x1b");
    view.update(cx, |view, cx| assert!(view.terminals.read(cx).open));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(*session.typed.lock().unwrap(), b"ls /\r\x03\x1b[A\x1b");
    view.update(cx, |view, cx| assert!(!view.terminals.read(cx).open, "escape hides it"));
    press(cx, "cmd-j");
    cx.run_until_parked();

    // The grid was fitted to the pane, and the program told.
    let frame_cols = session.frame_size().0;
    assert!(frame_cols > 60 && frame_cols != 80, "the grid follows the pane's width: {frame_cols}");

    press(cx, "cmd-j");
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
        skbd_config::paths::real(dir).to_string_lossy().into_owned()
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
        assert!(repo.path.as_ref().is_some_and(|path| Path::new(path).ends_with("repos/r")), "{:?}", repo.path);
        assert!(repo.found.len() == 1 && Path::new(&repo.found[0]).ends_with("repos/r-fork"), "{:?}", repo.found);
    });

    // The other one is made the main checkout with a press, and the first is then the one offered.
    click(cx, "btn-checkout-use-o/r-0");
    cx.run_until_parked();
    assert_eq!(named()["path"], fork.as_str());
    view.read_with(cx, |v, _| {
        let found = v.configuring.as_ref().unwrap().checkouts.as_ref().unwrap()[0].found.clone();
        assert!(found.len() == 1 && Path::new(&found[0]).ends_with("repos/r"), "{found:?}");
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

#[gpui::test]
fn work_it_asks_which_repos_the_work_needs(cx: &mut TestAppContext) {
    let _store = Fixture::new("work-in");
    let (view, cx) = open(cx);

    // With no multiplexer the work is queued, and nothing is asked.
    view.update(cx, |v, cx| {
        v.selected = Some("t-o-r-1".into());
        assert!(!v.asks_repos("t-o-r-1"));
        v.can_spawn = true;
        v.board.repos = vec!["o/web".into(), "o/r".into(), "o/api".into()];
        cx.notify();
    });
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    bounds(cx, "work-in-box");
    let picked = |v: &BoardView| v.working_in.as_ref().map(|ask| ask.repos.picked.clone());
    view.read_with(cx, |v, _| assert_eq!(picked(v), Some(vec!["o/r".to_string()]), "the issue's repo is picked"));

    // Typing finds a repo, and enter adds the match.
    cx.simulate_input("ap");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.working_in.as_ref().and_then(|ask| ask.repos.at), Some(0)));
    bounds(cx, "work-in-match-o/api");
    view.read_with(cx, |v, _| {
        let found: Vec<String> = v.work_in_matches().into_iter().map(|row| row.key).collect();
        assert_eq!(found, ["o/api"], "only what matches is offered");
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(picked(v), Some(vec!["o/r".to_string(), "o/api".to_string()])));
    view.read_with(cx, |v, _| {
        assert!(v.working_in.as_ref().is_some_and(|ask| ask.repos.text.is_empty() && ask.repos.at.is_none()))
    });

    // A click on a match adds it too. Backspace in the empty box takes picks back, but never the issue's repo.
    click(cx, "work-in-match-o/web");
    view.read_with(cx, |v, _| assert_eq!(picked(v).map(|repos| repos.len()), Some(3)));
    cx.simulate_keystrokes("backspace backspace backspace");
    view.read_with(cx, |v, _| assert_eq!(picked(v), Some(vec!["o/r".to_string()])));

    // Tab moves on to the related tasks. Only work nobody has started is offered, and never the task itself.
    cx.simulate_keystrokes("tab");
    let offered = |v: &BoardView| v.work_in_matches().into_iter().map(|row| row.key).collect::<Vec<_>>();
    let related = |v: &BoardView| v.working_in.as_ref().unwrap().related.picked.clone();
    let first = view.read_with(cx, |v, _| {
        let offered = offered(v);
        assert!(!offered.is_empty() && !offered.contains(&"t-o-r-1".to_string()), "{offered:?}");
        assert!(!offered.contains(&"t-o-r-4".to_string()), "a task with an open PR is past joining: {offered:?}");
        offered[0].clone()
    });
    cx.simulate_keystrokes("down enter");
    view.read_with(cx, |v, _| {
        assert_eq!(related(v), [first.clone()]);
        assert!(!offered(v).contains(&first));
    });
    cx.simulate_keystrokes("backspace");
    view.read_with(cx, |v, _| assert!(related(v).is_empty(), "backspace takes it back"));

    // Tab moves on to the instructions, where typing is kept for the brief and enter is a new line.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("small diff");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("ap");
    cx.run_until_parked();
    bounds(cx, "work-in-say");
    view.read_with(cx, |v, _| {
        let ask = v.working_in.as_ref().unwrap();
        assert_eq!(ask.say.text(), "small diff\nap");
        assert!(ask.repos.text.is_empty() && ask.repos.picked.len() == 1, "the repos are left alone");
    });
    // Tab goes round to the repos, and a click on the instructions returns to them.
    cx.simulate_keystrokes("tab");
    view.read_with(cx, |v, _| assert_eq!(v.working_in.as_ref().unwrap().on, crate::workin::On::Repos));
    click(cx, "work-in-say");
    view.read_with(cx, |v, _| assert_eq!(v.working_in.as_ref().unwrap().on, crate::workin::On::Say));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.working_in.is_none() && v.starting.is_empty(), "esc starts nothing"));

    // A task with an open PR is past its first start, so its work asks nothing.
    view.read_with(cx, |v, _| assert!(!v.asks_repos("t-o-r-4")));
}

#[gpui::test]
fn several_cards_are_chosen_and_acted_on_together(cx: &mut TestAppContext) {
    let _store = Fixture::new("chosen");
    let (view, cx) = open(cx);
    let held = if MAC { Modifiers::command() } else { Modifiers::control() };
    let chosen = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.chosen.clone());
    let choose = |cx: &mut VisualTestContext, card: &str| {
        let at = title_of(cx, card);
        cx.simulate_click(at, held);
        cx.run_until_parked();
    };
    choose(cx, "card-t-o-r-2");
    choose(cx, "card-t-o-r-1");
    assert_eq!(chosen(cx), ["t-o-r-2", "t-o-r-1"], "in the order they were chosen");
    view.read_with(cx, |v, _| assert!(v.detail.is_none(), "choosing opens nothing"));
    bounds(cx, "chosen-bar");
    assert!(cx.debug_bounds("chosen-merge").is_none(), "with no multiplexer no agent can start");
    choose(cx, "card-t-o-r-1");
    assert_eq!(chosen(cx), ["t-o-r-2"], "a second press lets go");

    // A press on a card's own link chooses the card too.
    let row = bounds(cx, "card-t-o-r-3");
    cx.simulate_click(point(row.center().x, row.bottom() - px(18.)), held);
    cx.run_until_parked();
    assert_eq!(chosen(cx), ["t-o-r-2", "t-o-r-3"]);
    cx.simulate_keystrokes("escape");
    assert!(chosen(cx).is_empty());
    assert!(cx.debug_bounds("chosen-bar").is_none());

    // `w` on several opens one dialog, led by the first chosen, with the rest picked.
    view.update(cx, |v, cx| {
        v.can_spawn = true;
        v.selected = Some("t-o-r-3".into());
        cx.notify();
    });
    cx.simulate_keystrokes("x");
    choose(cx, "card-t-o-r-1");
    bounds(cx, "chosen-merge");
    cx.simulate_keystrokes("w");
    view.read_with(cx, |v, _| {
        let ask = v.working_in.as_ref().unwrap();
        assert_eq!((ask.id.as_str(), ask.related.picked.as_slice()), ("t-o-r-3", ["t-o-r-1".to_string()].as_slice()));
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(chosen(cx).len(), 2, "backing out keeps them chosen");

    // A PR of yours cannot join them, and has no first start to offer.
    choose(cx, "card-t-o-r-4");
    assert!(cx.debug_bounds("chosen-merge").is_none());
    choose(cx, "card-t-o-r-4");
    click(cx, "chosen-mark-dismissed");
    assert!(chosen(cx).is_empty());
    let left = view.read_with(cx, |v, _| v.visible_tasks("todo").iter().map(|t| t.id.clone()).collect::<Vec<_>>());
    assert_eq!(left, ["t-o-r-2"], "both were dismissed");
}

#[gpui::test]
fn a_draft_of_the_task_that_is_open_shows_beside_it(cx: &mut TestAppContext) {
    use skbd_ops::preview;
    let store = Fixture::new("draft-beside");
    store.new_task("https://github.com/o/r/issues/7", "Write the body");
    let (view, cx) = open(cx);
    let task = view.read_with(cx, |v, _| v.board.groups.values().flatten().next().unwrap().id.clone());
    let source = store.dir.join("body.md");
    std::fs::write(&source, "first line\n").unwrap();
    let asked = store.run(|ops| preview::ask(ops, &source, Some("PR body"), None));
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| v.drafts[0].preview.task = Some(task.clone()));

    // Opening the task's details opens its draft in the right half, and the details keep the left.
    view.update(cx, |v, cx| v.open_detail(&task, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.reading.as_deref(), Some(asked.id.as_str())));
    let shade = bounds(cx, "draft-shade");
    assert!(shade.origin.x > px(200.) && (shade.origin.x - shade.size.width).abs() < px(2.), "{shade:?}");
    let draft = bounds(cx, "draft-box");
    assert!(draft.origin.x >= shade.origin.x, "{draft:?}");

    // A drag of the seam between them gives the task more of the window.
    let seam = point(shade.origin.x + px(2.), shade.center().y);
    let to = point(shade.origin.x + px(120.), shade.center().y);
    cx.simulate_mouse_down(seam, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(seam + point(px(40.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.split > 0.55 && v.reading.is_some(), "{}", v.split));
    assert!(bounds(cx, "draft-shade").origin.x > shade.origin.x + px(60.));
    view.update(cx, |v, cx| {
        v.split = 0.5;
        cx.notify();
    });
    cx.run_until_parked();

    // Escape puts the draft away and leaves the details, and it does not open again by itself.
    cx.simulate_keystrokes("escape");
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.reading.is_none() && v.detail.as_deref() == Some(task.as_str())));

    // Asked for from the header with nothing open, it opens its task's details beside it.
    view.update(cx, |v, cx| {
        v.close_detail();
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "drafts");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.detail.as_deref() == Some(task.as_str()) && v.draft_beside()));
    assert!(bounds(cx, "draft-shade").origin.x > px(200.));

    // Closing the task puts its draft away, so it is never left over the board.
    view.update(cx, |v, cx| {
        v.close_detail();
        cx.notify();
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.reading.is_none()));

    // With the inbox open it is the task's thread that has the left half.
    click(cx, "tab-inbox");
    view.update(cx, |v, cx| {
        v.reading = None;
        v.inbox_at = None;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "drafts");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.inbox && v.detail.is_none() && v.draft_beside());
        assert_eq!(v.inbox_at.as_deref(), Some(task.as_str()));
    });
    assert!(bounds(cx, "draft-shade").origin.x > px(200.));

    // A press on the reply box types there, and a press on the draft takes the keys back.
    click(cx, "thread-say");
    cx.run_until_parked();
    cx.simulate_input("soon");
    view.read_with(cx, |v, _| assert_eq!(v.inbox_say.text(), "soon"));
    click(cx, "draft-note-0");
    cx.run_until_parked();
    cx.simulate_input("why?");
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| {
        assert_eq!((v.inbox_say.text(), v.drafts[0].notes[0].text.as_str()), ("soon", "why?"));
    });

    // A draft from no task on the board floats in the middle of the window.
    view.update(cx, |v, cx| {
        v.toggle_inbox(cx);
        v.drafts[0].preview.task = None;
        v.open_draft(&asked.id, cx);
    });
    cx.run_until_parked();
    let (draft, window) = (bounds(cx, "draft-box"), cx.update(|window, _| window.viewport_size()));
    assert!((draft.center().x - window.width / 2.).abs() < px(2.));
}

#[gpui::test]
fn a_draft_put_up_for_a_read_is_noted_on_and_answered(cx: &mut TestAppContext) {
    use skbd_ops::preview::{self, Preview};
    let store = Fixture::new("draft");
    let (view, cx) = open(cx);
    view.read_with(cx, |v, _| assert!(v.drafts.is_empty()));

    // An agent puts a draft up, and the header says one waits.
    let source = store.dir.join("body.md");
    std::fs::write(&source, "first line\n\nsecond line\n\nthird\n").unwrap();
    let asked = store.run(|ops| preview::ask(ops, &source, Some("PR body"), Some("post it as you")));
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    click(cx, "drafts");
    bounds(cx, "draft-box");
    bounds(cx, "draft-on-accept");
    view.read_with(cx, |v, _| assert_eq!(v.reading.as_deref(), Some(asked.id.as_str())));

    // `e` opens the block's source where the block was, and the edit is kept as a suggestion.
    cx.simulate_keystrokes("e");
    cx.run_until_parked();
    bounds(cx, "draft-edit-input");
    cx.simulate_input(" of two");
    press(cx, "cmd-enter");
    // A drag over some words is what `c` notes on, in a box under their block.
    let words = bounds(cx, "draft-body-1");
    let (from, to) = (words.origin + point(px(12.), px(9.)), words.origin + point(px(50.), px(9.)));
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("c");
    cx.run_until_parked();
    let (row, next, writing) =
        (bounds(cx, "draft-block-1"), bounds(cx, "draft-block-2"), bounds(cx, "draft-note-input"));
    assert!(writing.top() >= row.bottom() && writing.bottom() <= next.top(), "{row:?} {writing:?} {next:?}");
    cx.simulate_input("which one?");
    press(cx, "cmd-enter");
    // The mark beside a block notes on all of it.
    click(cx, "draft-note-2");
    cx.run_until_parked();
    cx.simulate_input("cut this");
    click(cx, "draft-keep");
    // Shift-cmd-k starts a note on the whole draft, and esc drops one being written.
    press(cx, "shift-cmd-k");
    cx.simulate_input("close");
    press(cx, "cmd-enter shift-cmd-k");
    cx.simulate_input("never mind");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    bounds(cx, "draft-card-1");
    bounds(cx, "draft-changed-0");
    view.read_with(cx, |v, _| {
        let reading = &v.drafts[0];
        let edits: Vec<_> = reading.edits().into_iter().map(|e| (e.lines, e.old, e.new)).collect();
        assert_eq!(edits, [((1, 1), "first line".to_string(), "first line of two".to_string())]);
        let noted: Vec<_> = reading.notes.iter().map(|n| (n.lines, n.text.as_str())).collect();
        assert_eq!(noted, [(None, "close"), (Some((3, 3)), "which one?"), (Some((5, 5)), "cut this")]);
        let quote = reading.notes[1].quote.as_deref().expect("the words are quoted");
        assert!("second line".contains(quote) && quote != "second line", "{quote}");
    });

    // A press on a kept note opens it again, and esc leaves it as it was.
    click(cx, "draft-card-1");
    cx.run_until_parked();
    cx.simulate_input(" or both");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert_eq!(v.drafts[0].notes[1].text, "which one?"));

    // Esc puts the draft away without answering, and it is still there to come back to.
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.reading.is_none() && v.drafts[0].notes.len() == 3));
    click(cx, "drafts");

    // With notes or edits on it, cmd-enter asks for changes, and whoever waits is told.
    view.update(cx, |v, _| v.toast = None);
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert!(v.reading.is_none() && v.drafts.is_empty()));
    view.read_with(cx, |v, _| assert!(v.toast.is_none(), "no toast repeats the verdict just given"));
    let told: Preview = preview::read(&store.dir, &asked.id).unwrap();
    assert_eq!(told.verdict.as_deref(), Some("changes"));
    assert_eq!(told.notes.len(), 3);
    assert_eq!(told.edits.len(), 1);
    assert_eq!(told.suggested.as_deref(), Some("first line of two\n\nsecond line\n\nthird\n"));
}

#[gpui::test]
fn what_an_agent_asks_is_answered_in_its_tasks_details(cx: &mut TestAppContext) {
    use skbd_ops::asks::{self, Choice, Question};
    let store = Fixture::new("asks");
    store.new_task("https://github.com/o/r/issues/7", "Pick a base");
    let (view, cx) = open(cx);
    let task = view.read_with(cx, |v, _| v.board.groups.values().flatten().next().unwrap().id.clone());

    // The task's agent asks two questions: one with choices, one to type an answer to.
    let long = "which costs a rerun of the analysis in every workspace that has variants ".repeat(6);
    let choice = |label: &str| Choice { label: label.into(), description: Some(format!("go on {label}, {long}")) };
    let base = Question {
        question: "Which base?".into(),
        header: Some("Base".into()),
        options: vec![choice("master"), choice("release")],
        multi_select: false,
    };
    let skip = Question { question: "Anything to skip?".into(), ..Question::default() };
    let asked = asks::put(&store.dir, &task, None, vec![base, skip]).unwrap();
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    // The card is yours to answer, and the header says a question waits.
    view.read_with(cx, |v, _| {
        let card = v.shown_task(&task).unwrap();
        assert_eq!(card.lane, "mine");
        assert!(card.reasons.iter().any(|why| why.contains("agent asks: Which base?")), "{:?}", card.reasons);
    });
    click(cx, "asks");
    let form = bounds(cx, "ask-form");
    bounds(cx, "ask-0-question");
    // A long description wraps inside the form and does not run off its edge.
    let row = bounds(cx, "ask-0-choice-0");
    assert!(row.right() <= form.right(), "{row:?} in {form:?}");
    assert!(row.size.height > px(40.), "{row:?}");

    // Sending with a question unanswered is refused.
    click(cx, "ask-0-choice-1");
    click(cx, "ask-send");
    assert!(asks::read(&store.dir, &asked.id).unwrap().replies.is_none());

    // A press in the box gives it the keyboard, and cmd-enter there sends.
    click(cx, "ask-text-1");
    cx.simulate_input("the e2e suite");
    view.update(cx, |v, _| v.toast = None);
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert!(v.toast.is_none(), "no toast repeats the answer just sent"));
    let told = asks::read(&store.dir, &asked.id).unwrap().replies.unwrap();
    assert_eq!(told[0].picked, ["release"]);
    assert_eq!(told[1].text.as_deref(), Some("the e2e suite"));
    view.read_with(cx, |v, _| assert!(v.asks.is_empty() && v.answering.is_none()));

    // No command reads the answer, so the board takes the question down itself.
    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert!(asks::read(&store.dir, &asked.id).is_none());
}

#[gpui::test]
fn a_thread_shows_what_was_last_read_of_its_sessions_as_it_opens(cx: &mut TestAppContext) {
    let store = Fixture::new("inbox-kept");
    store.new_task("https://github.com/o/r/issues/7", "Talked over");
    store.new_task("https://github.com/o/r/issues/8", "Another");
    let (view, cx) = open(cx);
    let id_of =
        |title: &str, v: &BoardView| v.board.groups.values().flatten().find(|t| t.title == title).unwrap().id.clone();
    let (talked, other) = view.read_with(cx, |v, _| (id_of("Talked over", v), id_of("Another", v)));
    let kept = serde_json::json!({ "s-1": { "kind": "claude", "title": "Claude", "shape": 8, "size": 1,
        "said": [{ "at": "2026-01-01T00:00:00Z", "agent": true, "text": "It is done." }] } });
    let said = skbd_ops::said::dir(&store.dir);
    std::fs::create_dir_all(&said).unwrap();
    std::fs::write(said.join(format!("{talked}.json")), kept.to_string()).unwrap();

    // No session is read in a test, so what shows is what the file held.
    let shown = |v: &BoardView| {
        let text = |part: &crate::inbox::Part| match part {
            crate::inbox::Part::Message { entry, .. } => Some(entry.text.clone()),
            _ => None,
        };
        v.inbox_parts.iter().filter_map(text).collect::<Vec<_>>()
    };
    view.update(cx, |v, cx| v.open_thread(&talked, cx));
    view.read_with(cx, |v, _| assert!(shown(v).contains(&"It is done.".to_string()), "{:?}", shown(v)));

    // Another thread and back again, and it is still there with the file gone.
    std::fs::remove_file(said.join(format!("{talked}.json"))).unwrap();
    view.update(cx, |v, cx| v.open_thread(&other, cx));
    view.read_with(cx, |v, _| assert!(!shown(v).contains(&"It is done.".to_string())));
    view.update(cx, |v, cx| v.open_thread(&talked, cx));
    view.read_with(cx, |v, _| assert!(shown(v).contains(&"It is done.".to_string())));
}

#[gpui::test]
fn the_inbox_shows_each_task_as_a_thread_with_what_waits_on_you_first(cx: &mut TestAppContext) {
    use skbd_ops::asks::{self, Question};
    let store = Fixture::new("inbox");
    store.new_task("https://github.com/o/r/issues/7", "Quiet task");
    store.new_task(
        "https://github.com/o/r/issues/8",
        "feat: control which parent options are inherited by subcommands of a command",
    );
    let (view, cx) = open(cx);
    let id_of =
        |title: &str, v: &BoardView| v.board.groups.values().flatten().find(|t| t.title == title).unwrap().id.clone();
    let (quiet, asking) = view.read_with(cx, |v, _| {
        (
            id_of("Quiet task", v),
            id_of("feat: control which parent options are inherited by subcommands of a command", v),
        )
    });

    // Nothing has been read or written yet.
    view.update(cx, |v, _| v.inbox_seen = Some(Default::default()));

    // An agent notes something on one task and asks a question on the other.
    store.run(|ops| edit::note(ops, &quiet, "Rebased onto main."));
    store.run(|ops| edit::note(ops, &asking, "Found two bases."));
    asks::put(&store.dir, &asking, None, vec![Question { question: "Which base?".into(), ..Question::default() }])
        .unwrap();
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();

    // The inbox opens in place of the columns, with the task that asks at the top and open.
    cx.simulate_keystrokes("i");
    bounds(cx, "inbox-view");
    let top = |cx: &mut VisualTestContext, id: &str| bounds(cx, &format!("thread-{id}")).origin.y;
    assert!(top(cx, &asking) < top(cx, &quiet), "what waits on an answer comes first");
    view.read_with(cx, |v, _| {
        assert_eq!(v.inbox_count(), 2, "one asks, and the other has a note nobody has read");
    });
    click(cx, &format!("thread-{asking}"));
    // A message is as wide as the thread allows, and only as tall as its text.
    let message = bounds(cx, "message-0");
    assert!(message.size.width > px(300.) && message.size.height < px(80.), "{message:?}");
    // A second note from the same sender follows the first without naming the sender again.
    store.run(|ops| edit::note(ops, &asking, "Trying master first."));
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    let (first, second) = (bounds(cx, "message-0"), bounds(cx, "message-1"));
    assert!(second.size.height < first.size.height, "{first:?} {second:?}");
    // A table in a message is drawn as its rows, one under the other.
    store.run(|ops| edit::note(ops, &asking, "| base | cost |\n|---|---|\n| master | none |"));
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    let (line, table) = (bounds(cx, "message-1"), bounds(cx, "message-2"));
    assert!(table.size.height > line.size.height * 1.8, "{line:?} {table:?}");
    bounds(cx, "ask-form");
    // A long title has the width the buttons beside it leave, and wraps to a few lines at most.
    let title = bounds(cx, "thread-title");
    assert!(title.size.width > px(300.) && title.size.height < px(70.), "{title:?}");

    // What happened to the task shows between its messages, as a line of its own.
    skbd_ops::timeline::note(&store.dir, &asking, "2999-01-01T00:00:00Z", &[("CI failed on o/r#9".into(), None)]);
    click(cx, &format!("thread-{asking}"));
    assert!(bounds(cx, "event-0").origin.y > bounds(cx, "message-0").origin.y);

    // Opening the other thread reads it, and j and k move between threads.
    cx.simulate_keystrokes("j");
    view.read_with(cx, |v, _| {
        assert_eq!(v.inbox_at.as_deref(), Some(quiet.as_str()));
        assert_eq!(v.inbox_count(), 1, "the note has been read now");
    });
    cx.simulate_keystrokes("k");
    view.read_with(cx, |v, _| assert_ne!(v.inbox_at.as_deref(), Some(quiet.as_str())));
    click(cx, &format!("thread-{asking}"));

    // r starts a message to the thread's agent, and esc leaves the box, then the inbox.
    cx.simulate_keystrokes("r");
    cx.simulate_input("try master first");
    view.read_with(cx, |v, _| assert!(v.inbox_typing && v.inbox_say.text() == "try master first"));

    // With no agent to take it, a message comes back to the box, above what was typed since.
    press(cx, "cmd-enter");
    view.read_with(cx, |v, _| assert!(v.inbox_sent.is_empty() && !v.failed.is_empty()));
    view.read_with(cx, |v, _| assert_eq!(v.inbox_say.text(), "try master first"));
    // One that fails after you moved on waits for you in its own thread.
    let entry = skbd_ops::thread::Entry { at: None, from: skbd_ops::thread::From::You, text: "and rebase".into() };
    view.update(cx, |v, _| {
        v.inbox_say = Default::default();
        v.unsend(&quiet, &entry);
        assert!(v.inbox_say.is_empty(), "another thread is open");
    });
    view.update(cx, |v, cx| v.open_thread(&quiet, cx));
    view.read_with(cx, |v, _| assert_eq!(v.inbox_say.text(), "and rebase"));

    cx.simulate_keystrokes("escape escape");
    view.read_with(cx, |v, _| assert!(!v.inbox));
}

#[cfg(unix)]
#[gpui::test]
fn a_long_message_reaches_the_agent_whole(cx: &mut TestAppContext) {
    let store = Fixture::new("long-message");
    let (herdr, calls) = (store.dir.join("fake-herdr"), store.dir.join("herdr.log"));
    let agents =
        r#"{"result":{"agents":[{"name":"t-o-r-1","pane_id":"w1:p1","tab_id":"w1:t1","agent_status":"idle"}]}}"#;
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$1 $2\" in 'agent list') echo '{agents}' ;; *) echo '{{\"result\":{{}}}}' ;; esac\n",
        calls.display()
    );
    std::fs::write(&herdr, script).unwrap();
    std::fs::set_permissions(&herdr, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // Sending is let through, and the only herdr it can reach is the one above.
    // SAFETY: the fixture's lock means no other test is reading the environment.
    unsafe {
        std::env::set_var("SKBD_HERDR_BIN", &herdr);
        std::env::remove_var("SKBD_NO_SPAWN");
    }
    let record = store.dir.join("tasks").join("t-o-r-1.md");
    let block = "\nagents:\n- mux:\n    driver: herdr\n    tabId: w1:t1\n    paneId: w1:p1\n    agent: t-o-r-1\n    action: work\nrefs:\n";
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replacen("\nrefs:\n", block, 1)).unwrap();

    let (view, cx) = open(cx);
    let long = format!("start {}end", "word ".repeat(2000));
    cx.simulate_keystrokes("i");
    view.update(cx, |v, cx| {
        v.open_thread("t-o-r-1", cx);
        v.inbox_typing = true;
        v.inbox_say.set(&long);
        cx.notify();
    });
    cx.run_until_parked();
    press(cx, "cmd-enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let failed: Vec<&String> = v.failed.values().map(|failure| &failure.text).collect();
        assert!(failed.is_empty(), "{failed:?}");
    });
    let sent = std::fs::read_to_string(&calls).unwrap_or_default();
    assert!(sent.contains(&format!("pane run w1:p1 {long}")), "herdr was called with: {:.300}", sent);
    view.read_with(cx, |v, _| assert!(v.inbox_say.is_empty()));
}

#[gpui::test]
fn a_text_box_that_takes_the_keyboard_starts_its_caret(cx: &mut TestAppContext) {
    let _store = Fixture::new("caret");
    let (view, cx) = open(cx);
    // The kit tells a box it gained focus only in an active window.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.caret_starts, 1, "the filter box"));

    cx.simulate_keystrokes("escape");
    click(cx, "btn-new-task");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.caret_starts, 2, "the box of a form in a dialog"));
}

#[gpui::test]
fn a_board_with_no_tickets_does_not_ask_for_linear(cx: &mut TestAppContext) {
    let fixture = Fixture::new("no-linear");
    let (view, cx) = open(cx);
    let mark = |cx: &mut VisualTestContext, note: &str| {
        view.update(cx, |v, _| {
            v.scan_linear = Some(note.to_string().into());
            v.scan_trouble().is_some()
        })
    };
    let unset = "linear skipped: LINEAR_TOKEN not set, so tickets are missing";
    assert!(!mark(cx, unset), "GitHub alone is a whole setup");
    assert!(mark(cx, "linear skipped: linear HTTP 401"), "a token Linear refused is worth a mark");

    fixture.new_task("https://linear.app/acme/issue/ENG-9/a-ticket", "a ticket");
    view.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    assert!(mark(cx, unset), "tickets on the board have stopped updating");
}

//! Skeinboard as a native app for macOS, Linux and Windows.

mod asking;
mod audio;
mod backdrop;
mod blocks;
mod card;
mod checkout;
mod chosen;
mod cli;
mod close;
mod config;
mod derive;
mod detail;
mod field;
mod filtermenu;
mod fonts;
mod icons;
mod inbox;
mod keys;
mod kit;
mod launch;
mod linked;
mod linking;
mod menu;
mod menubar;
mod mixer;
mod model;
#[cfg(not(target_os = "macos"))]
mod mp4;
mod newtask;
mod notice;
mod overlay;
mod pane;
mod picker;
#[cfg(feature = "pictures")]
pub mod pictures;
mod place;
mod popup;
mod prose;
mod rename;
mod review;
mod select;
mod settings;
mod skin;
mod slack;
mod spotlight;
mod state;
mod term;
mod theme;
mod throb;
#[cfg(test)]
mod ui_tests;
#[cfg_attr(target_os = "macos", path = "video/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "video/software.rs")]
mod video;
mod webm;
mod workin;

use std::collections::HashMap;
use std::time::Duration;

use gpui::component::scroll::ScrollableElement;
use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, FontWeight, KeyDownEvent, ListAlignment, ListState, SharedString,
    Window, WindowBounds, WindowOptions, div, img, linear_color_stop, linear_gradient, list, prelude::*, px, size,
};
use skbd_ops::agents::{self, Spawn};
use skbd_ops::{edit, github};

use card::MONO;
use gpui::assets::IconName;
use keys::MAC;
use menubar::Command;
use model::{Board, COLUMNS, OPEN, READING, Task};
use settings::Settings;
use state::{Filters, Sort};
use theme::{BLACK, CLEAR, Pack, Palette, WHITE, alpha, mix};
use throb::Face;

/// What fills the window under the header.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tab {
    Board,
    Inbox,
    Reviews,
    /// The review pane of a task.
    Pane(String),
}

struct BoardView {
    board: Board,
    palette: Palette,
    packs: Vec<Pack>,
    /// Packs that failed validation, listed in the picker with the reason.
    broken_packs: Vec<Pack>,
    /// The collections opened or shut by hand in the picker. The rest open when they hold the theme in use.
    folds: HashMap<String, bool>,
    pack: Option<Pack>,
    /// Icons drawn ahead of time: pixel art scaled with hard edges, and the
    /// frames of an icon that spins. Keyed by slot and size.
    drawn_icons: HashMap<(String, u32), std::sync::Arc<gpui::RenderImage>>,
    /// Icons that move, frame by frame. The board picks the frame by the clock.
    moving_icons: HashMap<(String, u32), icons::Moving>,
    /// The window is the active one. Nothing moves while it is not, so a
    /// board in the background costs no frames.
    active: bool,
    /// When the app started, which is what motion is timed from.
    started: std::time::Instant,
    settings: Settings,
    audio: audio::Audio,
    /// The still picture behind the board for this launch, when the pack has one.
    scene: Option<std::path::PathBuf>,
    /// Which of the pack's backdrops and tracks this launch landed on.
    backdrop_src: Option<String>,
    track_src: Option<String>,
    /// The video playing behind the board. When it ends, `scene` takes over.
    video: Option<video::Video>,
    scene_dim: f32,
    backdrop_on: bool,
    blurred: Option<backdrop::Blurred>,
    wash: Option<backdrop::Wash>,
    /// The wash as drawn for one window size.
    wash_image: Option<((u32, u32), std::sync::Arc<gpui::RenderImage>)>,
    /// Whether the still repeats at its own size, and it as drawn for one window size.
    scene_tiles: bool,
    tiled: Option<((u32, u32), std::sync::Arc<gpui::RenderImage>)>,
    /// The pictures the pack draws its chrome with.
    skin: std::rc::Rc<skin::Skin>,
    /// The font files already handed to the text system.
    fonts_loaded: std::collections::HashSet<std::path::PathBuf>,
    /// How many agents were blocked at the last look, so a new one can sound.
    blocked: usize,
    /// The tasks that waited on you at the last load. None before the first one.
    yours: Option<std::collections::HashSet<String>>,
    /// Whether a task that starts waiting on you raises a notification.
    notices: bool,
    /// The inbox shows in place of the columns.
    inbox: bool,
    /// The thread that is open in the inbox.
    inbox_at: Option<String>,
    /// What is typed to the open thread's agent, and whether the box has the keyboard.
    inbox_say: field::Field,
    inbox_typing: bool,
    /// For each task, the newest message that has been read. `None` until the inbox first runs.
    inbox_seen: Option<HashMap<String, String>>,
    /// What the inbox's list shows of each thread.
    threads: HashMap<String, inbox::Summary>,
    /// What happened to the open thread's task between its messages.
    inbox_events: Vec<skbd_ops::timeline::Event>,
    /// Where the list of threads is scrolled to.
    inbox_rows_scroll: gpui::ScrollHandle,
    /// What you sent from the inbox that no session has recorded yet, by task.
    inbox_sent: Vec<(String, skbd_ops::thread::Entry)>,
    /// Messages that could not be sent, by task, until their thread's box takes them back.
    inbox_unsent: HashMap<String, String>,
    /// What each task's agent is doing, read from its session while the inbox shows.
    agents_doing: HashMap<String, Vec<(usize, skbd_ops::said::Doing)>>,
    /// The agent the inbox's message box is aimed at, by task and place in its list. The lead without one.
    inbox_to: Option<(String, usize)>,
    /// The inbox is being kept up to date on that.
    doing_watched: bool,
    /// The open thread's lines, and the list that draws the ones in view.
    inbox_parts: Vec<inbox::Part>,
    /// What you and the open thread's agents said in their sessions, and the task it was read for.
    /// What was said in each task's sessions, by task, for each thread opened so far.
    inbox_said: HashMap<String, Vec<skbd_ops::thread::Entry>>,
    inbox_list: ListState,
    /// The questions agents wait on an answer to, oldest first.
    asks: Vec<asking::Asking>,
    /// The questions have been read from the store once, so a new one is news.
    asks_read: bool,
    /// The question and the text box in it that has the keyboard.
    answering: Option<(String, usize)>,
    /// The drafts agents have put up for a read, oldest first.
    drafts: Vec<prose::Reading>,
    /// The drafts have been read from the store once, so a new one is news.
    drafts_read: bool,
    /// The drafts that have opened by themselves beside their task. Each does so once.
    drafts_shown: std::collections::HashSet<String>,
    /// The draft that is open.
    reading: Option<String>,
    /// The draft was pressed last, so it has the keyboard over the task beside it.
    drafting: bool,
    /// Whether the draft had the keyboard in the last frame.
    draft_held: bool,
    /// Tasks whose agent finished at the last load, waiting to be refetched.
    handed_back: Vec<String>,
    /// Each task an agent is on, with its PRs' last commits from when it started.
    ran: HashMap<String, derive::Tips>,
    /// Tasks to be told to restack, each with the task under it that pushed.
    restacks: std::collections::BTreeMap<String, String>,
    /// When this build was written, and whether the file has been replaced since.
    built: Option<std::time::SystemTime>,
    newer_build: bool,
    /// What each card looked like at the last load, to spot the ones that changed.
    seen: HashMap<String, u64>,
    /// When the pointer last arrived in a column, to keep a sweep across
    /// all of them from playing every column's sound at once.
    last_enter: Option<std::time::Instant>,
    /// Cards that just changed, lit for a moment.
    flash: std::collections::HashSet<String>,
    flash_seq: u64,
    focus: FocusHandle,
    /// How much of the window's width the task keeps when its draft is beside it.
    pub(crate) split: f32,
    /// Holds the keyboard while an overlay is open in a kit dialog.
    pub(crate) sheet_focus: FocusHandle,
    /// A handle to this view, for handlers built where no context is to hand.
    this: gpui::WeakEntity<Self>,
    filters: Filters,
    /// Typing goes to the text filter while this is set.
    filtering: bool,
    /// The filter's text while it is being typed, with its cursor and selection.
    filter_draft: field::Field,
    /// The text control that has the keyboard.
    fielded: Option<gpui::EntityId>,
    /// The box that takes the keyboard in the next frame.
    pub(crate) fielding: Option<gpui::EntityId>,
    /// How many times a box heard that it gained focus, which is what starts its caret.
    #[cfg(test)]
    pub(crate) caret_starts: usize,
    /// The filter menu is open.
    filter_menu: bool,
    /// The row the keyboard is on in the filter menu.
    filter_at: usize,
    /// The long sections of the filter menu that are showing every value.
    filter_open: std::collections::HashSet<filtermenu::Section>,
    filter_scroll: gpui::ScrollHandle,
    /// Where the header's filter button was last drawn.
    filter_anchor: std::rc::Rc<std::cell::Cell<Bounds<gpui::Pixels>>>,
    /// The theme picker is open.
    picking: bool,
    /// The sound mixer is open.
    mixing: bool,
    /// The mixer's level bar being dragged.
    /// The kit's slider for each channel of the open mixer.
    sliders: HashMap<String, (gpui::Entity<gpui::component::slider::SliderState>, gpui::Subscription)>,
    help: bool,
    /// The list of finished tasks is open.
    drawer: bool,
    /// The open card menu: whose it is, and where the click was.
    menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// The row the keyboard is on in the open menu.
    /// The kit's menu for whichever of the card menu and the agent menu is open.
    popup: Option<popup::Popup>,
    /// Tasks whose agent is being started, and with which action.
    starting: HashMap<String, &'static str>,
    /// The reviews waiting for a place, in order, and the places held.
    review_queue: (Vec<String>, usize),
    /// Tasks whose "fix CI" could not start, left alone until a restart.
    ci_refused: std::collections::HashSet<String>,
    /// What is being done to a task right now, by task id. The value names
    /// the button that started it, such as `merge o/r#7`, which is the one
    /// that shows as busy.
    doing: HashMap<String, String>,
    /// The last thing that failed on a task, in full, until it is dismissed
    /// or the task is acted on again. The empty id holds a failure with no task.
    failed: HashMap<String, cli::Failure>,
    /// What just went right on a task, named as `doing` names it. Its button
    /// shows a tick for a moment.
    finished: HashMap<String, String>,
    /// A press that waits for a second one on the same button: the task and
    /// what would be done to it.
    confirming: Option<(String, menu::Action)>,
    confirm_seq: u64,
    /// The text selected with the pointer, in whichever block it is.
    offer: Option<overlay::Offer>,
    composing: Option<overlay::Composer>,
    /// The links typed so far into the review prompt, while it is open.
    reviewing: Option<field::Field>,
    /// The task an agent is being started for, and what it will be told.
    launching: Option<(String, field::Field)>,
    renaming: Option<(String, field::Field)>,
    /// The box a link is added to the open task in.
    linking: Option<linking::Linking>,
    /// The agent a launch adds beside the task's live one, while one is being added.
    adding: Option<launch::Adding>,
    creating: Option<newtask::NewTask>,
    /// The open dialog that asks which repos a task's work needs.
    working_in: Option<workin::WorkIn>,
    spotlight: Option<spotlight::Spotlight>,
    choosing: Option<checkout::Picker>,
    /// The launch box starts a new agent even though the task has one.
    fresh: bool,
    /// The issue being closed, with the comment that goes with it.
    closing: Option<close::Closing>,
    /// The settings window, while it is open.
    configuring: Option<config::Config>,
    /// The task whose full details are open.
    detail: Option<String>,
    /// The terminal whose tab of the details is showing. `None` is the details' own tab.
    detail_tab: Option<String>,
    /// The tab the details had before a relaunch, while its terminal is not known yet.
    tab_to_come: Option<String>,
    /// The multiplexer picked for resuming an agent whose tab is gone. The chosen one until picked.
    resume_mux: Option<String>,
    /// The menu of one agent's tab: the tab, and where it was opened.
    agent_menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// Set when the keyboard should move to whichever of the two is showing.
    refocus: bool,
    /// Whether the details' status row is showing the other statuses.
    marking: bool,
    offer_seq: u64,
    lane: &'static str,
    selected: Option<String>,
    /// The cards chosen to act on together, in the order they were chosen.
    chosen: Vec<String>,
    /// Held while an agent starts, so git makes one worktree at a time.
    starts: std::sync::Arc<futures::lock::Mutex<()>>,
    /// Each column's cards after filtering, as indexes into the board's lane.
    /// The lists render from this, so only the cards on screen are laid out.
    visible: HashMap<&'static str, Vec<usize>>,
    /// The ids of those cards in order, so a column's place can be found again.
    shown: HashMap<&'static str, Vec<String>>,
    lists: HashMap<&'static str, ListState>,
    /// Each column's cards as a view of their own, which gpui caches.
    lanes: HashMap<&'static str, gpui::Entity<Lane>>,
    /// What the motion clock notifies, so a frame of motion redraws the
    /// window without marking the lanes as changed.
    ticker: gpui::Entity<Ticker>,
    /// The built-in multiplexer's terminals, and the session attached to each.
    hub: gpui::Entity<term::Hub>,
    /// The terminal a tab of the details shows.
    surface: gpui::Entity<term::Surface>,
    /// The floating pane, for the terminals no task owns.
    terminals: gpui::Entity<term::Pane>,
    /// Set when a card's content may have changed, so its height is remeasured.
    remeasure: bool,
    toast: Option<SharedString>,
    toast_seq: u64,
    /// The toast the kit is showing, by its number.
    toast_up: Option<u64>,
    /// The kit dialog that holds the help sheet while it is open.
    help_up: Option<gpui::component::dialog::DialogId>,
    /// The kit dialogs that hold the mixer and the theme picker, by name.
    sheets: HashMap<&'static str, gpui::component::dialog::DialogId>,
    scanning: bool,
    /// When the last scan finished, and how it went.
    scan_at: Option<i64>,
    /// Why the last scan left Linear out, when it did.
    scan_linear: Option<SharedString>,
    /// Held for the scan and removed from the environment, so nothing else
    /// the app starts inherits it.
    linear_token: Option<String>,
    /// Whether herdr answered, which decides if "start work" opens a tab or queues.
    can_spawn: bool,
    error: Option<SharedString>,
    /// The menus drawn along the top of the window, on a system with no menu bar of its own.
    menu_strip: Option<gpui::Entity<gpui::component::menu::AppMenuBar>>,
    /// Where the board is in its window, below any menu strip and inside any frame.
    area: Bounds<gpui::Pixels>,
    /// The review board is showing in place of the main one.
    reads: bool,
    /// When comments were last sent on for each task, so that one that cannot go is not tried without rest.
    sent_on: HashMap<String, std::time::Instant>,
    /// The window the board is in.
    own_window: Option<gpui::AnyWindowHandle>,
    /// The review tabs, in the order they were opened.
    panes: Vec<pane::open::Open>,
    /// The task whose review is in front.
    pane_at: Option<String>,
    /// The view the first review was opened from.
    came_from: Tab,
    /// Keeps the tab in front in sight when there are more than fit.
    pane_scroll: gpui::ScrollHandle,
    /// The review pane in front has the keyboard.
    pane_held: bool,
}

/// The program's file. It is found once, at the start, because Linux stops
/// giving its path once a rebuild has replaced it.
static PROGRAM: std::sync::LazyLock<Option<std::path::PathBuf>> =
    std::sync::LazyLock::new(|| std::env::current_exe().ok());

/// When the running program's file was last written.
fn built_at() -> Option<std::time::SystemTime> {
    std::fs::metadata(PROGRAM.as_ref()?).ok()?.modified().ok()
}

impl BoardView {
    fn new(cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let hub = cx.new(term::Hub::new);
        let surface = cx.new(|cx| term::Surface::new(&hub, Palette::default(), cx));
        let terminals = cx.new(|cx| term::Pane::new(hub.clone(), focus.clone(), Palette::default(), cx));
        cx.observe(&hub, |view, _, cx| {
            view.take_tab(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&hub, |view, _, news, cx| {
            if let term::News::Focus(term) = news {
                view.show_terminal(term, cx);
            }
        })
        .detach();
        let linear_token = std::env::var("LINEAR_TOKEN").ok().filter(|t| !t.is_empty());
        // SAFETY: nothing else is running yet, so no thread is reading the environment.
        unsafe { std::env::remove_var("LINEAR_TOKEN") };

        let settings = Settings::load(cli::settings_file());
        let (packs, broken): (Vec<Pack>, Vec<Pack>) =
            cli::themes().unwrap_or_default().into_iter().partition(|p| p.problems.is_empty());
        let wanted = std::env::var("SKBD_THEME").ok();
        let pack = theme::pick(
            &packs,
            wanted.as_deref(),
            settings.get("pinnedTheme"),
            settings.get("lastTheme"),
            theme::roll(),
        )
        .cloned();
        let reads = settings.is("view", "review");
        let lane = model::COLUMNS.iter().copied().find(|l| settings.is("lane", l)).unwrap_or("mine");
        let lane = if reads { model::FOR_YOU } else { lane };
        let filters = Filters {
            text: String::new(),
            hidden: Self::saved_hidden(&settings),
            own_prs: settings.is("ownPrs", "1"),
            sort: [Sort::Updated, Sort::Commit, Sort::Priority]
                .into_iter()
                .find(|o| settings.is("sort", o.label()))
                .unwrap_or_default(),
        };
        let drawer = settings.is("done", "open");
        let inbox = settings.is("view", "inbox");
        let inbox_seen = settings.get("inboxSeen").map(inbox::seen_from);
        let panes = pane::open::kept(settings.get("panes"));
        let mut view = Self {
            board: Board::default(),
            palette: Palette::default(),
            packs,
            broken_packs: broken,
            folds: HashMap::new(),
            pack: None,
            drawn_icons: HashMap::new(),
            moving_icons: HashMap::new(),
            active: true,
            started: std::time::Instant::now(),
            audio: open_audio(settings.is("muted", "1"), mixer::Mix::load(&settings)),
            blocked: 0,
            yours: None,
            inbox,
            inbox_at: None,
            inbox_say: field::Field::default(),
            inbox_typing: false,
            inbox_seen,
            threads: HashMap::new(),
            inbox_events: Vec::new(),
            inbox_rows_scroll: gpui::ScrollHandle::new(),
            inbox_sent: Vec::new(),
            inbox_unsent: HashMap::new(),
            agents_doing: HashMap::new(),
            inbox_to: None,
            doing_watched: false,
            inbox_parts: Vec::new(),
            inbox_said: Default::default(),
            inbox_list: ListState::new(0, ListAlignment::Bottom, px(800.)),
            asks: Vec::new(),
            asks_read: false,
            answering: None,
            drafts: Vec::new(),
            drafts_read: false,
            drafts_shown: Default::default(),
            reading: None,
            drafting: false,
            draft_held: false,
            notices: !settings.is("notices", "off"),
            handed_back: Vec::new(),
            ran: HashMap::new(),
            restacks: std::collections::BTreeMap::new(),
            built: built_at(),
            newer_build: false,
            seen: HashMap::new(),
            last_enter: None,
            flash: Default::default(),
            flash_seq: 0,
            scene: None,
            backdrop_src: None,
            track_src: None,
            video: None,
            scene_dim: 0.55,
            backdrop_on: !settings.is("backdrop", "off"),
            blurred: None,
            wash: None,
            wash_image: None,
            scene_tiles: false,
            tiled: None,
            skin: Default::default(),
            fonts_loaded: Default::default(),
            settings,
            focus,
            sheet_focus: cx.focus_handle(),
            split: 0.5,
            hub,
            surface,
            terminals,
            this: cx.weak_entity(),
            filters,
            filtering: false,
            filter_draft: field::Field::line(""),
            filter_menu: false,
            filter_at: 0,
            filter_open: Default::default(),
            filter_scroll: gpui::ScrollHandle::new(),
            filter_anchor: Default::default(),
            picking: false,
            mixing: false,
            sliders: HashMap::new(),
            help: false,
            drawer,
            menu: None,
            popup: None,
            starting: HashMap::new(),
            review_queue: (Vec::new(), 0),
            ci_refused: Default::default(),
            doing: HashMap::new(),
            failed: HashMap::new(),
            finished: HashMap::new(),
            confirming: None,
            confirm_seq: 0,
            offer: None,
            composing: None,
            reviewing: None,
            launching: None,
            renaming: None,
            linking: None,
            adding: None,
            creating: None,
            working_in: None,
            spotlight: None,
            choosing: None,
            configuring: None,
            fresh: false,
            closing: None,
            detail: None,
            detail_tab: None,
            tab_to_come: None,
            resume_mux: None,
            agent_menu: None,
            refocus: false,
            fielded: None,
            fielding: None,
            #[cfg(test)]
            caret_starts: 0,
            marking: false,
            offer_seq: 0,
            lane,
            selected: None,
            chosen: Vec::new(),
            starts: Default::default(),
            visible: HashMap::new(),
            shown: HashMap::new(),
            lists: OPEN.iter().chain(&READING).map(|l| (*l, ListState::new(0, ListAlignment::Top, px(600.)))).collect(),
            lanes: OPEN
                .iter()
                .chain(&READING)
                .map(|l| {
                    let board = cx.weak_entity();
                    (*l, cx.new(|_| Lane { board, lane: l }))
                })
                .collect(),
            ticker: cx.new(|_| Ticker),
            remeasure: true,
            toast: None,
            toast_seq: 0,
            toast_up: None,
            help_up: None,
            sheets: HashMap::new(),
            scanning: false,
            scan_at: None,
            scan_linear: None,
            linear_token,
            can_spawn: false,
            menu_strip: None,
            area: Bounds::default(),
            reads,
            sent_on: HashMap::new(),
            own_window: None,
            panes,
            pane_at: None,
            came_from: Tab::Board,
            pane_scroll: gpui::ScrollHandle::new(),
            pane_held: false,
            error: None,
        };
        if let Some(pack) = pack {
            view.set_theme(pack, cx);
            view.audio.play("start");
        }
        view.take(cli::board(), cx);
        // gpui's test scheduler takes no wake from another thread, and the watcher lives on one.
        #[cfg(not(any(test, feature = "pictures")))]
        view.watch(cx);
        view.hear_notices(cx);
        cx.on_app_quit(|view, cx| {
            view.keep_place(cx);
            async {}
        })
        .detach();
        // Anything that changes the board may change a card.
        cx.observe_self(|view, cx| {
            for lane in view.lanes.values() {
                lane.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        // Under SKBD_PERF, redraw a few times so warm frames get timed too.
        if std::env::var_os("SKBD_PERF").is_some() {
            cx.spawn(async move |this, cx| {
                for _ in 0..6 {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                }
            })
            .detach();
        }
        view.keep_time(cx);
        view.watch_agents(cx);
        // One clock for everything that moves. A video wants thirty frames a
        // second; icons are fine at twenty; a still board is not redrawn at all.
        cx.spawn(async move |this, cx| {
            let mut pace = Duration::from_millis(50);
            loop {
                cx.background_executor().timer(pace).await;
                let alive = this.update(cx, |view, cx| {
                    if view.active {
                        view.tick_video(cx);
                        if view.has_motion() {
                            view.ticker.update(cx, |_, cx| cx.notify());
                        }
                    }
                    if view.video.is_some() && view.backdrop_on {
                        Duration::from_millis(33)
                    } else {
                        Duration::from_millis(50)
                    }
                });
                match alive {
                    Ok(next) => pace = next,
                    Err(_) => return,
                }
            }
        })
        .detach();
        // `SKBD_SHOW=help,menu` opens overlays at launch, for looking at them.
        let show = std::env::var("SKBD_SHOW").unwrap_or_default();
        view.picking = show.contains("picker");
        view.mixing = show.contains("mixer");
        view.help = show.contains("help");
        // `SKBD_SHOW=settings:prompts` opens the settings on that section.
        if show.contains("settings") {
            view.open_config(cx);
            if let Some(config) = view.configuring.as_mut() {
                let named = config.sections.iter().find(|name| show.contains(&format!("settings:{name}"))).cloned();
                config.section = named.unwrap_or_else(|| config.section.clone());
            }
        }
        view.drawer |= show.contains("drawer");
        if show.contains("slack") {
            view.sync_lists();
            let prs = slack::review_prs(&view.visible_tasks("review"));
            view.composing = Some(overlay::Composer::new(slack::picks(prs, &view.settings, derive::now())));
        }
        // `SKBD_DETAIL=<task id>` opens that task's details at launch.
        match std::env::var("SKBD_DETAIL") {
            Ok(id) => view.detail = Some(id),
            Err(_) => view.take_place(cx),
        }
        view.marking = show.contains("marking");
        view.filter_menu = show.contains("filters");
        // `SKBD_SHOW=pending` and `failed` put that task in those states, for looking at them.
        if let Some(id) = view.detail.clone() {
            if show.contains("pending") {
                view.doing.insert(id.clone(), "refetch".into());
            }
            if show.contains("failed") {
                view.failed.insert(
                    id,
                    "merging: GraphQL: Pull request is not mergeable (mergePullRequest)\nthe base branch moved".into(),
                );
            }
        }
        // `SKBD_SHOW=newer` shows the relaunch button without a rebuild.
        view.newer_build = show.contains("newer");
        if show.contains("launch") {
            view.launching = Some((
                "t-example".into(),
                field::Field::area(
                    "Check whether CI is still red and say why.\n- packages/eslint/src/generators/convert-to-inferred/convert-to-inferred.ts:221: inferred and user inputs are compared as strings",
                ),
            ));
        }
        if show.contains("review") {
            view.reviewing = Some(field::Field::area("https://github.com/nrwl/nx/pull/36678\nnrwl/nx#36677\n"));
        }
        if show.contains("select") {
            view.sync_lists();
            view.selected = view.visible_tasks(view.lane).first().map(|t| t.id.clone());
        }
        if show.contains("menu") {
            let first = view.board.lane(view.lane).first().map(|t| t.id.clone());
            view.selected = first.clone();
            view.menu = first.map(|id| (id, gpui::point(px(700.), px(240.))));
        }
        view
    }

    fn set_theme(&mut self, pack: Pack, cx: &mut Context<Self>) {
        self.load_fonts(&pack, cx);
        self.skin = std::rc::Rc::new(skin::Skin::load(&pack));
        self.palette = Palette::of(&pack);
        let palette = self.palette;
        kit::wear(&palette, cx);
        self.terminals.update(cx, |pane, cx| pane.set_palette(palette, cx));
        self.surface.update(cx, |surface, cx| surface.set_palette(palette, cx));
        self.dress_panes(cx);
        self.draw_icons(&pack);
        self.wash = pack.manifest.tokens.get("--bg-wash").and_then(|css| backdrop::Wash::parse(css));
        self.wash_image = None;
        self.tiled = None;
        self.blurred = None;
        let chosen = self.pick_slot(&pack, "backdrop", &pack.manifest.backdrops);
        self.scene_tiles = chosen.as_ref().is_some_and(|b| b.tile);
        self.backdrop_src = chosen.as_ref().map(|b| b.src.clone());
        self.scene_dim = chosen.as_ref().and_then(|b| b.dim).or(pack.manifest.backdrop_dim).unwrap_or(0.55);
        // A video that plays once needs a still to land on. One that names
        // none borrows the pack's first picture.
        self.video =
            chosen.as_ref().filter(|b| b.is_video()).and_then(|b| video::Video::open(&pack.asset(&b.src), b.looping));
        let still = chosen.and_then(|b| {
            if !b.is_video() {
                return Some(b.src);
            }
            b.then.or_else(|| pack.manifest.backdrops.iter().find(|o| !o.is_video()).map(|o| o.src.clone()))
        });
        self.scene = still.map(|rel| pack.asset(&rel));
        if let Some(path) = self.scene.clone() {
            cx.spawn(async move |this, cx| {
                let wanted = path.clone();
                let blurred = cx.background_executor().spawn(async move { backdrop::blur_still(&path) }).await;
                this.update(cx, |view, cx| {
                    // A theme change while this ran makes the result stale.
                    if view.scene.as_ref() == Some(&wanted) {
                        view.blurred = blurred;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        self.settings.set("lastTheme", Some(&pack.id));
        let track = self.pick_slot(&pack, "music", &pack.manifest.music);
        self.track_src = track.as_ref().map(|t| t.src.clone());
        self.audio.load(&pack, track.as_ref());
        self.pack = Some(pack);
        self.remeasure = true;
    }

    /// Hand the pack's font files to the text system, each one once.
    fn load_fonts(&mut self, pack: &Pack, cx: &mut Context<Self>) {
        let fresh: Vec<_> = pack.manifest.fonts.files.iter().map(|rel| pack.asset(rel)).collect();
        let fonts: Vec<_> = fresh
            .into_iter()
            .filter(|path| self.fonts_loaded.insert(path.clone()))
            .filter_map(|path| std::fs::read(path).ok())
            .map(std::borrow::Cow::Owned)
            .collect();
        // A file that is not a font leaves the pack on the fonts the computer has.
        if !fonts.is_empty() {
            cx.text_system().add_fonts(fonts).ok();
        }
    }

    /// This launch's variation for a slot of a pack, remembered so the next
    /// launch picks a different one.
    fn pick_slot(&mut self, pack: &Pack, slot: &str, all: &[theme::Variation]) -> Option<theme::Variation> {
        let pinned = self.settings.get(&format!("pin:{slot}:{}", pack.id)).map(str::to_string);
        let last_key = format!("last:{slot}:{}", pack.id);
        let last = self.settings.get(&last_key).map(str::to_string);
        let chosen = theme::pick_variation(all, pinned.as_deref(), last.as_deref(), theme::roll()).cloned();
        if let Some(v) = &chosen {
            self.settings.set(&last_key, Some(&v.src));
        }
        chosen
    }

    fn toggle_backdrop(&mut self) {
        self.backdrop_on = !self.backdrop_on;
        self.settings.set("backdrop", Some(if self.backdrop_on { "on" } else { "off" }));
        self.remeasure = true;
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let muted = !self.audio.muted();
        self.audio.set_muted(muted);
        self.settings.set("muted", Some(if muted { "1" } else { "0" }));
        self.say(if muted { "sound off" } else { "sound on" }, cx);
    }

    fn toggle_notices(&mut self, cx: &mut Context<Self>) {
        self.notices = !self.notices;
        self.settings.set("notices", Some(if self.notices { "on" } else { "off" }));
        self.say(if self.notices { "notifications on" } else { "notifications off" }, cx);
    }

    /// Another theme, by chance. Choosing one this way lets go of a pinned one.
    fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.settings.set("pinnedTheme", None);
        let current = self.pack.as_ref().map(|p| p.id.clone());
        if let Some(pack) = theme::pick(&self.packs, None, None, current.as_deref(), theme::roll()).cloned() {
            self.set_theme(pack, cx);
        }
    }

    /// The clocks: ages go stale without any reload, and a rescan may be due.
    ///
    /// `SKBD_RESCAN_SECS` sets how often to sweep, and `SKBD_SCAN_ON_START`
    /// asks for one straight away. `skbd ui` sets both from its flags.
    fn keep_time(&mut self, cx: &mut Context<Self>) {
        let every = std::env::var("SKBD_RESCAN_SECS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|s| *s > 0);
        if std::env::var_os("SKBD_SCAN_ON_START").is_some() {
            self.scan(cx);
        }
        cx.spawn(async move |this, cx| {
            let mut since_scan = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                since_scan += 30;
                let due = every.is_some_and(|secs| since_scan >= secs.max(60));
                if due {
                    since_scan = 0;
                }
                let alive = this.update(cx, |view, cx| {
                    if due && !view.scanning {
                        view.scan(cx);
                    }
                    // A rebuild removes the file for a moment, and that is not a newer build.
                    view.newer_build |= built_at().is_some_and(|now| view.built.is_some_and(|then| now > then));
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The layer behind everything: the pack's picture under a dim, or the
    /// theme's colour wash.
    fn behind(&mut self) -> Option<gpui::AnyElement> {
        let p = self.palette;
        let layer = || div().absolute().top_0().left_0().size_full();
        if let Some(frame) = self.playing().filter(|_| self.backdrop_on) {
            return Some(
                layer()
                    .child(video::cover(&frame.sharp))
                    .child(layer().bg(mix(p.bg, CLEAR, self.scene_dim)))
                    .into_any_element(),
            );
        }
        if self.showing() && self.scene_tiles {
            let path = self.scene.clone()?;
            let (w, h) = (f32::from(self.area.size.width), f32::from(self.area.size.height));
            let key = (w as u32, h as u32);
            if self.tiled.as_ref().is_none_or(|(size, _)| *size != key) {
                self.tiled = Some((key, backdrop::tile(&path, w, h)?));
            }
            let picture = self.tiled.as_ref()?.1.clone();
            return Some(
                layer()
                    .child(img(picture).size_full().object_fit(gpui::ObjectFit::Fill))
                    .child(layer().bg(mix(p.bg, CLEAR, self.scene_dim)))
                    .into_any_element(),
            );
        }
        if self.showing() {
            let path = self.scene.clone()?;
            return Some(
                layer()
                    .child(img(path).size_full().object_fit(gpui::ObjectFit::Cover))
                    .child(layer().bg(mix(p.bg, CLEAR, self.scene_dim)))
                    .into_any_element(),
            );
        }
        let wash = self.wash?;
        let (w, h) = (f32::from(self.area.size.width), f32::from(self.area.size.height));
        let key = (w as u32, h as u32);
        if self.wash_image.as_ref().is_none_or(|(size, _)| *size != key) {
            self.wash_image = Some((key, wash.render(w, h)));
        }
        let picture = self.wash_image.as_ref()?.1.clone();
        Some(layer().child(img(picture).size_full().object_fit(gpui::ObjectFit::Fill)).into_any_element())
    }

    /// Records that will not parse are named, so they can be fixed by hand.
    fn broken_banner(&self) -> Option<gpui::AnyElement> {
        let broken = self.board.lane("broken");
        if broken.is_empty() {
            return None;
        }
        let files: Vec<&str> = broken.iter().map(|t| t.file.as_str()).collect();
        Some(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(6.))
                .bg(mix(self.palette.bad, CLEAR, 0.18))
                .font_family(MONO)
                .text_size(px(11.))
                .text_color(self.palette.bad)
                .child(format!("{} unreadable record(s), fix by hand: {}", broken.len(), files.join("  ")))
                .into_any_element(),
        )
    }

    /// Whether a picture is behind the board right now.
    fn showing(&self) -> bool {
        self.backdrop_on && (self.scene.is_some() || self.playing().is_some())
    }

    /// Whether the chrome lets the backdrop show through.
    fn glassy(&self) -> bool {
        self.showing() && !self.palette.chrome.solid()
    }

    /// The video frame to draw, while a video is playing.
    fn playing(&self) -> Option<&video::Frame> {
        self.video.as_ref().filter(|v| !v.ended).and_then(|v| v.frame())
    }

    /// Whether anything on the board moves by the clock.
    fn has_motion(&self) -> bool {
        !self.moving_icons.is_empty()
            || self.pack.as_ref().is_some_and(|p| p.manifest.motion.values().any(|m| m == "bob" || m == "pulse"))
    }

    /// Advance the video backdrop. Called about thirty times a second.
    fn tick_video(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.video.as_mut() else { return };
        if !self.backdrop_on {
            return;
        }
        let shown = video.frame().map(video::Frame::textures).unwrap_or_default();
        let changed = video.tick();
        if video.ended {
            self.video = None;
            cx.notify();
        } else if changed {
            // Each frame is a new picture, so the one it replaces gives its texture back.
            for picture in shown {
                cx.drop_image(picture, None);
            }
            self.ticker.update(cx, |_, cx| cx.notify());
        }
    }

    /// The layers behind a piece of chrome that sits over the picture: its own
    /// slice of the blurred copy, the dim, then the tint. `strong` is the
    /// header's blur, and a playing video has it only without rounded corners.
    fn glass(&self, tint: gpui::Rgba, strong: bool, radius: f32) -> Vec<gpui::AnyElement> {
        let p = &self.palette;
        let layer = || div().absolute().top_0().left_0().size_full();
        let area = self.area;
        let slice = |picture: &std::sync::Arc<gpui::RenderImage>| {
            let picture = picture.clone();
            let paint = move |bounds, _, window: &mut Window, _: &mut gpui::App| {
                // The whole picture covers the board, and only the part in `bounds` shows.
                let whole = gpui::ObjectFit::Cover.get_bounds(area, picture.size(0));
                let _ = window.paint_image(bounds, whole, gpui::Corners::all(px(radius)), picture, 0, false);
            };
            layer().child(gpui::canvas(|_, _, _| (), paint).size_full()).into_any_element()
        };
        let mut layers = Vec::new();
        if let Some(frame) = self.playing() {
            layers.push(if strong {
                let held = div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(area.size.width)
                    .h(area.size.height)
                    .child(video::cover(&frame.strong));
                layer().overflow_hidden().child(held).into_any_element()
            } else {
                slice(&frame.soft)
            });
        } else if let Some(blurred) = &self.blurred {
            layers.push(slice(if strong { &blurred.strong } else { &blurred.soft }));
        }
        if !layers.is_empty() {
            layers.push(layer().rounded(px(radius)).bg(mix(p.bg, CLEAR, self.scene_dim)).into_any_element());
        }
        layers.push(layer().rounded(px(radius)).bg(tint).into_any_element());
        layers
    }

    fn icon(&self, slot: &str, size: f32) -> Option<gpui::Img> {
        let key = (slot.to_string(), size as u32);
        let source = if let Some(moving) = self.moving_icons.get(&key) {
            img(moving.at(self.started.elapsed()))
        } else if let Some(drawn) = self.drawn_icons.get(&key) {
            img(drawn.clone())
        } else {
            img(self.pack.as_ref()?.icon(slot)?)
        };
        Some(source.size(px(size)).flex_none())
    }

    /// Draw the icons gpui cannot draw as the pack asked.
    fn draw_icons(&mut self, pack: &Pack) {
        self.drawn_icons.clear();
        self.moving_icons.clear();
        let hard = pack.manifest.layout.pixel_art;
        let sizes: [(&str, &[u32]); 9] = [
            ("todo", &[30, 15]),
            ("community", &[30, 15]),
            ("active", &[30, 15]),
            ("mine", &[30, 15]),
            ("review", &[30, 15]),
            ("ready", &[30, 15]),
            ("done", &[15]),
            ("logo", &[28, 18, 14]),
            ("scan", &[14]),
        ];
        for (slot, wanted) in sizes {
            let Some(path) = pack.icon(slot) else { continue };
            let spins = pack.manifest.motion.get(slot).is_some_and(|m| m == "spin");
            for size in wanted {
                let key = (slot.to_string(), *size);
                // Only the column's own icon spins; the small copies stand still.
                let moving = if spins && *size == 30 {
                    icons::spinning(&path, *size, hard)
                } else {
                    icons::gif(&path, *size, hard)
                };
                if let Some(moving) = moving {
                    self.moving_icons.insert(key, moving);
                } else if let Some(drawn) = hard.then(|| icons::pixelated(&path, *size)).flatten() {
                    self.drawn_icons.insert(key, drawn);
                }
            }
        }
    }

    fn take(&mut self, loaded: anyhow::Result<Board>, cx: &mut Context<Self>) {
        match loaded {
            Ok(board) => {
                let blocked = OPEN
                    .iter()
                    .flat_map(|l| board.lane(l))
                    .filter(|t| t.herdr().is_some_and(|h| h.status.as_deref() == Some("blocked")))
                    .count();
                if blocked > self.blocked {
                    self.audio.play("alert");
                }
                self.blocked = blocked;
                self.note_arrivals(&board);
                self.sync_drafts(cx);
                self.sync_asks(cx);
                let handed_back = derive::handed_back(
                    OPEN.iter().flat_map(|l| self.board.lane(l)),
                    OPEN.iter().flat_map(|l| board.lane(l)),
                );
                self.handed_back.extend(handed_back);
                self.note_changes(&board);
                self.can_spawn = board.herdr.available;
                self.board = board;
                self.note_runs();
                self.sync_threads(cx);
                self.remeasure = true;
                self.error = None;
                // The pane lists the terminals no agent of any task runs in.
                let tasked = self.board.groups.values().flatten().flat_map(|t| &t.agents);
                let tasked = tasked.filter_map(|a| a.builtin_term().map(str::to_string)).collect();
                self.terminals.update(cx, |pane, cx| pane.set_tasked(tasked, cx));
                self.tell_panes(cx);
            }
            Err(err) => self.error = Some(format!("{err:#}").into()),
        }
    }

    /// Notify about the tasks that started waiting on you since the last load.
    /// The first load notifies about nothing, because everything is new then.
    fn note_arrivals(&mut self, board: &Board) {
        // A task between two rounds of its review loop passes through your column, and is not yours.
        let yours = board.lane("mine").iter().chain(
            // Your own PRs on the review board are on the main one too, which has its own say.
            board.lane(model::FOR_YOU).iter().filter(|t| t.lane == "reading"),
        );
        let mine: Vec<Task> = yours.filter(|t| !self.agent_turn_pending(t)).cloned().collect();
        if let (Some(before), true) = (&self.yours, self.notices)
            && let Some(notice) = notice::of(before, &mine)
        {
            notice::post(&notice, self.audio.muted());
        }
        self.yours = Some(mine.iter().map(|t| t.id.clone()).collect());
    }

    /// Mark the cards whose state moved since the last load. The first load
    /// marks nothing, because everything is new then.
    fn note_changes(&mut self, board: &Board) {
        use std::hash::{Hash, Hasher};
        let mut next = HashMap::new();
        let mut changed = std::collections::HashSet::new();
        for t in OPEN.iter().flat_map(|l| board.lane(l)) {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", (&t.status, &t.reasons, &t.request, &t.agents, &t.prs, &t.issues)).hash(&mut hasher);
            let signature = hasher.finish();
            if self.seen.get(&t.id).is_some_and(|before| *before != signature) {
                changed.insert(t.id.clone());
            }
            next.insert(t.id.clone(), signature);
        }
        self.seen = next;
        if !changed.is_empty() {
            self.flash = changed;
            self.flash_seq += 1;
        }
    }

    /// Let a flash fade. Called after every load that may have set one.
    fn fade_flash(&mut self, cx: &mut Context<Self>) {
        if self.flash.is_empty() {
            return;
        }
        let seq = self.flash_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1100)).await;
            this.update(cx, |view, cx| {
                if view.flash_seq == seq {
                    view.flash.clear();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(None, cx);
    }

    /// Reload after a start has ended, and only then count the task as idle.
    ///
    /// Until the reload the card still shows the record from before the start,
    /// so a button freed sooner would offer the same start again.
    fn settle(&mut self, id: &str, cx: &mut Context<Self>) {
        self.load(Some(id.to_string()), cx);
    }

    fn load(&mut self, started: Option<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_executor().spawn(async { cli::board() }).await;
            this.update(cx, |view, cx| {
                if let Some(id) = started {
                    view.starting.remove(&id);
                    view.remeasure = true;
                }
                view.take(loaded, cx);
                view.refetch_handed_back(cx);
                view.drain_reviews(cx);
                view.drain_comments(cx);
                view.fade_flash(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Refetch each task an agent has just let go of. The record still shows
    /// its PRs as they were before the agent pushed, and would hold the card in
    /// the wrong column until the next sweep. GitHub takes a moment to judge a
    /// pushed branch, so the read waits a little.
    fn refetch_handed_back(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.handed_back) {
            if self.doing.contains_key(&id) {
                continue;
            }
            self.doing.insert(id.clone(), "refetch".into());
            let token = self.linear_token.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(8)).await;
                let task = id.clone();
                let worktree =
                    this.read_with(cx, |view, _| view.task(&id).and_then(|t| t.worktree.clone())).ok().flatten();
                let (outcome, loaded) = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(dir) = &worktree {
                            skbd_worktrees::worktrees::forget(&cli::store_dir(), dir);
                        }
                        (cli::scan(Some(&task), token.as_deref()), cli::board())
                    })
                    .await;
                this.update(cx, |view, cx| {
                    view.doing.remove(&id);
                    view.remeasure = true;
                    view.take(loaded, cx);
                    match outcome {
                        Ok(_) => {
                            cli::log("action", &format!("refetched {id} after its agent finished"));
                            view.note_push(&id);
                        }
                        Err(err) => view.fail(&id, err, cx),
                    }
                    view.refetch_handed_back(cx);
                    view.drain_reviews(cx);
                    view.drain_comments(cx);
                    view.fade_flash(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Reload whenever a task record changes on disk.
    ///
    /// The watcher runs on its own thread and only says that something moved.
    /// Events that pile up while a reload is running are folded into one more.
    #[cfg(not(any(test, feature = "pictures")))]
    fn watch(&mut self, cx: &mut Context<Self>) {
        use futures::{StreamExt, channel::mpsc};
        use notify::{RecursiveMode, Watcher};

        let (tx, mut rx) = mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            let (events, changed) = std::sync::mpsc::channel();
            let Ok(mut watcher) = notify::recommended_watcher(events) else { return };
            if watcher.watch(&cli::tasks_dir(), RecursiveMode::Recursive).is_err() {
                return;
            }
            // A draft put up for a read is a file here, and so are a question an agent asks and a task's comments.
            let store = cli::store_dir();
            let dirs = [skbd_ops::preview::dir(&store), skbd_ops::asks::dir(&store), skbd_ops::comments::dir(&store)];
            for dir in dirs {
                if std::fs::create_dir_all(&dir).is_ok() {
                    let _ = watcher.watch(&dir, RecursiveMode::NonRecursive);
                }
            }
            while changed.recv().is_ok() {
                if tx.unbounded_send(()).is_err() {
                    return;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let loaded = cx.background_executor().spawn(async { cli::board() }).await;
                let alive = this.update(cx, |view, cx| {
                    view.take(loaded, cx);
                    view.refetch_handed_back(cx);
                    view.drain_reviews(cx);
                    view.drain_comments(cx);
                    view.fade_flash(cx);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Bring each column's list in step with the filters and the board.
    fn sync_lists(&mut self) {
        let mut chosen = std::mem::take(&mut self.chosen);
        chosen.retain(|id| self.shown_task(id).is_some());
        self.chosen = chosen;
        for lane in OPEN.into_iter().chain(READING) {
            let all = self.board.lane(lane);
            let kept: Vec<usize> = self
                .filters
                .lane(&self.board, lane)
                .iter()
                .filter_map(|t| all.iter().position(|other| std::ptr::eq(*t, other)))
                .collect();
            let state = &self.lists[lane];
            let changed = self.visible.get(lane) != Some(&kept);
            if changed || self.remeasure {
                // Replacing every item sends the list back to its top, so the
                // card at the top of the view is found again and put back there.
                let ids: Vec<String> = kept.iter().filter_map(|i| all.get(*i)).map(|t| t.id.clone()).collect();
                let top = state.logical_scroll_top();
                let anchor = self.shown.get(lane).and_then(|before| derive::scroll_anchor(before, top.item_ix, &ids));
                state.splice(0..state.item_count(), kept.len());
                if let Some((item_ix, same)) = anchor {
                    let offset_in_item = if same { top.offset_in_item } else { px(0.) };
                    state.scroll_to(gpui::ListOffset { item_ix, offset_in_item });
                }
                self.shown.insert(lane, ids);
                self.visible.insert(lane, kept);
            }
        }
        self.remeasure = false;
    }

    fn visible_tasks(&self, lane: &str) -> Vec<&Task> {
        let all = self.board.lane(lane);
        self.visible.get(lane).into_iter().flatten().filter_map(|i| all.get(*i)).collect()
    }

    /// A column's count: how many cards it shows, over how many it holds
    /// when a filter is hiding some. `3/5`, or just `5`.
    fn count_label(&self, lane: &str) -> String {
        let (shown, held) = (self.visible.get(lane).map_or(0, Vec::len), self.board.lane(lane).len());
        if shown == held { held.to_string() } else { format!("{shown}/{held}") }
    }

    fn task(&self, id: &str) -> Option<&Task> {
        OPEN.iter().flat_map(|l| self.board.lane(l)).find(|t| t.id == id)
    }

    /// A task in a column or in the done drawer, which the details can show.
    fn shown_task(&self, id: &str) -> Option<&Task> {
        self.task(id).or_else(|| self.board.lane("done").iter().find(|t| t.id == id))
    }

    // --- feedback -----------------------------------------------------------

    fn say(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(text.into().into());
        self.toast_seq += 1;
        let seq = self.toast_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1800)).await;
            this.update(cx, |view, cx| {
                // A newer toast keeps its own full time.
                if view.toast_seq == seq {
                    view.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Run one action off the main thread, then say how it went.
    fn act<T: Send + 'static, E: Into<cli::Failure> + Send + 'static>(
        &mut self,
        ok: impl Into<String>,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Result<T, E> + Send + 'static,
    ) {
        let ok = ok.into();
        cx.spawn(async move |this, cx| {
            let outcome =
                cx.background_executor().spawn(async move { cli::guarded(|| job().map_err(Into::into)) }).await;
            this.update(cx, |view, cx| {
                match outcome {
                    Ok(_) => {
                        cli::log("action", &ok);
                        view.audio.play("act");
                    }
                    Err(failure) => view.fail("", failure, cx),
                }
                view.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    /// What failed and the passing word, stacked at the foot of the window
    /// above everything else. A failure stays until pressed.
    fn status_stack(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let plate = || {
            div()
                .px(px(15.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.bg)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.card, 1.)))
                .shadow_lg()
                .font_family(card::MONO)
                .text_size(px(12.))
                .text_color(p.accent_lt)
        };
        // The open details already show their own task's progress and failure.
        let shown = self.detail.as_ref().filter(|id| self.shown_task(id).is_some());
        let elsewhere = |entry: &(&String, &cli::Failure)| Some(entry.0) != shown;
        let mut failed: Vec<(&String, &cli::Failure)> = self.failed.iter().filter(elsewhere).collect();
        failed.sort_by_key(|(id, _)| *id);
        // An offer sits where the toast does, so the stack moves up for it.
        div()
            .absolute()
            .bottom(px(if self.offer.is_some() { 110. } else { 52. }))
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .children(failed.into_iter().map(|(id, failure)| {
                let text = &failure.text;
                let (key, open, whole) = (id.clone(), id.clone(), text.clone());
                let line = match self.board.groups.values().flatten().find(|task| task.id == *id) {
                    Some(task) => format!("{}: {}", task.title, first_line(text)),
                    None if id.is_empty() => first_line(text),
                    None => format!("{id}: {}", first_line(text)),
                };
                let press = |name: &'static str, icon: IconName, about: &'static str| {
                    div()
                        .id(name)
                        .debug_selector(move || name.to_string())
                        .flex_none()
                        .cursor_pointer()
                        .text_color(p.ink_dim)
                        .hover(|press| press.text_color(p.ink))
                        .tooltip(overlay::tip(about))
                        .child(kit::sign(icon, 14.))
                };
                plate()
                    .id(SharedString::from(format!("failed-{id}")))
                    .debug_selector(|| "failure".to_string())
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .max_w(px(900.))
                    .border_color(p.bad)
                    .text_color(p.bad)
                    .child(kit::sign(IconName::CircleX, 14.).flex_none())
                    .child(self.selectable(format!("failure-{id}"), line, cx))
                    .when(self.shown_task(id).is_some(), |plate| {
                        plate.child(press("failure-open", IconName::Info, "details").on_click(cx.listener(
                            move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.open_detail(&open, cx);
                            },
                        )))
                    })
                    .children(self.checkout_button(id, failure, p.accent_lt, cx))
                    .child(press("failure-copy", IconName::Copy, "copy the error").on_click(cx.listener(
                        move |view, _, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(ClipboardItem::new_string(whole.clone()));
                            view.say("copied the error", cx);
                        },
                    )))
                    .child(press("failure-dismiss", IconName::X, "dismiss").on_click(cx.listener(
                        move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.failed.remove(&key);
                            view.remeasure = true;
                            cx.notify();
                        },
                    )))
            }))
    }

    /// A button on a failure for want of a repo's checkout. It opens the
    /// checkout picker, so the action can be run again once one is named.
    pub(crate) fn checkout_button(
        &self,
        key: &str,
        failure: &cli::Failure,
        color: impl Into<gpui::Hsla>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let cli::Kind::NoCheckout { slug } = &failure.kind else { return None };
        let (key, slug) = (key.to_string(), slug.clone());
        Some(
            div()
                .id(SharedString::from(format!("choose-checkout-{key}")))
                .debug_selector(|| "choose-checkout".to_string())
                .flex_none()
                .cursor_pointer()
                .text_color(color)
                .child("choose checkout\u{2026}")
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.open_checkout_picker(Some(&key), &slug, cx);
                })),
        )
    }

    /// Keep a failure where it can be read: on its card and at the foot of the window.
    fn fail(&mut self, id: &str, failure: impl Into<cli::Failure>, cx: &mut Context<Self>) {
        let failure = failure.into();
        cli::log("action", &format!("FAILED: {}", failure.text));
        self.audio.play("error");
        self.failed.insert(id.to_string(), failure);
        self.remeasure = true;
        cx.notify();
    }

    /// Run one action on a task. `doing` names the button that started
    /// it, which shows as busy until it ends. A second press meanwhile does
    /// nothing, and a failure stays on the task instead of passing in a toast.
    fn act_on<T: Send + 'static, E: Into<cli::Failure> + Send + 'static>(
        &mut self,
        id: &str,
        doing: impl Into<String>,
        ok: impl Into<String>,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Result<T, E> + Send + 'static,
    ) {
        if self.doing.contains_key(id) {
            return;
        }
        let (id, ok, doing) = (id.to_string(), ok.into(), doing.into());
        self.failed.remove(&id);
        self.finished.remove(&id);
        self.doing.insert(id.clone(), doing.clone());
        self.remeasure = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome =
                cx.background_executor().spawn(async move { cli::guarded(|| job().map_err(Into::into)) }).await;
            this.update(cx, |view, cx| {
                view.doing.remove(&id);
                view.remeasure = true;
                match outcome {
                    Ok(_) => {
                        cli::log("action", &ok);
                        view.audio.play("act");
                        view.finished.insert(id.clone(), doing.clone());
                    }
                    Err(failure) => view.fail(&id, failure, cx),
                }
                view.reload(cx);
            })
            .ok();
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |view, cx| {
                if view.finished.get(&id) == Some(&doing) {
                    view.finished.remove(&id);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Squash-merge a PR the board calls ready. It is approved, green and
    /// clean, and the merge asks GitHub again, so there is nothing to confirm.
    pub fn merge(&mut self, id: &str, pr: &str, cx: &mut Context<Self>) {
        let (task, pr) = (id.to_string(), pr.to_string());
        self.act_on(id, format!("merge {pr}"), format!("merged {pr}"), cx, move || {
            cli::run(|ops| github::merge(ops, &github::Merge { id: task, pr: Some(pr), dry_run: false }))
        });
    }

    // --- actions ------------------------------------------------------------

    fn scan(&mut self, cx: &mut Context<Self>) {
        self.run_scan(true, cx);
    }

    fn run_scan(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        cx.notify();
        let token = self.linear_token.clone();
        // The log says what asked for each sweep.
        let by = if quiet { "timer " } else { "button" };
        cx.spawn(async move |this, cx| {
            let outcome = cx.background_executor().spawn(async move { cli::scan(None, token.as_deref()) }).await;
            this.update(cx, |view, cx| {
                view.scanning = false;
                view.scan_at = Some(derive::now());
                match outcome {
                    Ok(out) => {
                        cli::log("scan", &format!("{by}  {}", scan_summary(&out)));
                        if view.failed.remove("scan").is_some() {
                            view.remeasure = true;
                        }
                        view.scan_linear = linear_note(&out).map(Into::into);
                        // A sweep can save new comments without touching a record the watcher sees.
                        view.reload(cx);
                        view.audio.play("scan");
                        // A sweep on the timer that changed nothing is not worth a toast.
                        if !quiet {
                            view.say(scan_summary(&out), cx);
                        }
                    }
                    Err(err) => {
                        // The failure stays at the foot of the window until a sweep
                        // goes right or it is dismissed. The log gets every line.
                        let text = format!("{err:#}");
                        cli::log("scan", &format!("{by}  FAILED: {text}"));
                        view.audio.play("error");
                        view.failed.insert("scan".to_string(), text.into());
                        view.remeasure = true;
                    }
                }
                view.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    fn spawn_agent(&mut self, id: &str, action: &'static str, cx: &mut Context<Self>) {
        // Work about to start for the first time asks which repos it needs.
        if action == "work" && self.asks_repos(id) {
            return self.open_work_in(id, cx);
        }
        self.spawn_agent_told(id, action, None, false, cx);
    }

    /// `say` is what an `ask` agent is told, typed on the board. `fresh` starts
    /// a new agent and leaves the task's old one in its tab.
    fn spawn_agent_told(
        &mut self,
        id: &str,
        action: &'static str,
        say: Option<String>,
        fresh: bool,
        cx: &mut Context<Self>,
    ) {
        self.spawn_agent_in(id, action, say, fresh, None, None, None, Vec::new(), cx);
    }

    /// Reopen one agent of a task, by name, in the multiplexer picked for it.
    pub fn resume_agent_in(&mut self, id: &str, who: Option<String>, mux: String, cx: &mut Context<Self>) {
        self.spawn_agent_in(id, "resume", None, false, Some((who, mux)), None, None, Vec::new(), cx);
    }

    /// Start the first work on a task in the repos picked for it, with other tasks merged into it.
    fn start_work_with(
        &mut self,
        id: &str,
        say: Option<String>,
        repos: Vec<String>,
        related: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.spawn_agent_in(id, "work", say, false, None, Some(repos), None, related, cx);
    }

    fn spawn_agent_in(
        &mut self,
        id: &str,
        action: &'static str,
        say: Option<String>,
        fresh: bool,
        back: Option<(Option<String>, String)>,
        repos: Option<Vec<String>>,
        // The adapter and the role of an agent added beside the live one.
        beside: Option<(String, Option<String>)>,
        // The tasks merged into this one, by id.
        related: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.shown_task(id) else { return };
        let id = t.id.clone();
        let live = !fresh && t.herdr().is_some_and(|h| h.status.is_some());
        if !self.can_spawn {
            let ok = format!("queued {id}");
            return self.act(ok, cx, move || cli::run(|ops| edit::request(ops, &id, action, "cli")));
        }
        // Opening a tab takes several seconds. The button says so, and a
        // second press does nothing.
        if self.starting.contains_key(&id) {
            return;
        }
        let resumed = !fresh && menu::resumable(t) && action != "review" && !(action == "work" && t.job == "review");
        let ok = match (live, action) {
            _ if beside.is_some() => format!("added an agent to {id}"),
            (true, _) => format!("sent to {id}'s tab"),
            (false, "resume") => format!("resumed {id}'s agent"),
            (false, _) if resumed => format!("resumed {id}'s agent and sent it the job"),
            (false, "rebase") => format!("rebasing {id}"),
            (false, "restack") => format!("restacking {id}"),
            (false, "review") => format!("reviewing {id}"),
            (false, "address") => format!("addressing the feedback on {id}"),
            (false, "ask") => format!("launched an agent for {id}"),
            _ if !related.is_empty() => format!("merged {} into {id} and opened a tab for it", related.join(", ")),
            _ => format!("opened a tab for {id}"),
        };
        self.failed.remove(&id);
        self.starting.insert(id.clone(), action);
        self.remeasure = true;
        cx.notify();
        let token = self.linear_token.clone();
        let starts = self.starts.clone();
        cx.spawn(async move |this, cx| {
            let target = id.clone();
            let turn = starts.lock().await;
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    // The feedback brief quotes the Linear comments a refetch saves.
                    // Without them the agent is told to read the tickets itself.
                    if action == "address"
                        && let Err(err) = cli::scan(Some(&target), token.as_deref())
                    {
                        cli::log("action", &format!("refetch before address failed: {err:#}"));
                    }
                    let job = match action {
                        // Asked for by name, so the terminal comes to the front.
                        "resume" => Spawn { resume: true, focus: true, ..Spawn::default() },
                        _ => Spawn { action: Some(action.to_string()), ..Spawn::default() },
                    };
                    let (who, mux) = back.map_or((None, None), |(who, mux)| (who, Some(mux)));
                    let (agent, role) = beside.map_or((None, None), |(kind, role)| (Some(kind), role));
                    let job = Spawn { id: target, say, force: fresh, who, mux, repos, agent, role, related, ..job };
                    cli::run(|ops| agents::spawn(ops, &job))
                })
                .await;
            drop(turn);
            this.update(cx, |view, cx| {
                match outcome {
                    Ok(_) => {
                        cli::log("action", &ok);
                        view.audio.play("act");
                    }
                    Err(failure) => view.fail(&id, failure, cx),
                }
                view.settle(&id, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Jump to a task's agent. A dead tab is the usual reason this fails, so
    /// the failure offers to start a new one.
    fn focus_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        // An agent in a built-in terminal is a tab of its task's details.
        if let Some(term) = self.shown_task(id).and_then(|t| self.needing(t, cx)) {
            self.audio.play("act");
            return self.open_terminal(id, &term, cx);
        }
        self.focus_elsewhere(id, None, cx);
    }

    /// Bring up an agent's tab in the multiplexer it runs in: the one named,
    /// or the one that most needs a look.
    pub fn focus_elsewhere(&mut self, id: &str, agent: Option<String>, cx: &mut Context<Self>) {
        let id = id.to_string();
        let can_spawn = self.can_spawn;
        cx.spawn(async move |this, cx| {
            let target = id.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move { cli::run(|ops| agents::focus(ops, &target, agent.as_deref())) })
                .await;
            this.update(cx, |view, cx| match outcome {
                Ok(_) => {
                    view.audio.play("act");
                }
                Err(err) => {
                    view.audio.play("error");
                    if can_spawn {
                        let offer = overlay::Offer {
                            text: "the agent's tab is gone".into(),
                            label: "resume agent",
                            run: overlay::OfferRun::Resume { id },
                        };
                        view.offer(offer, cx);
                    } else {
                        view.say(format!("{err:#}"), cx);
                    }
                    view.reload(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// A chip for the terminals no task owns, shown while there are any. It
    /// opens the pane on them.
    fn shells_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = &self.palette;
        let loose = self.terminals.read(cx).loose(cx).len();
        (loose > 0).then(|| {
            div()
                .id("shells-chip")
                .debug_selector(|| "shells-chip".to_string())
                .tooltip(overlay::tip("terminals with no task"))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|name| name.text_color(p.accent))
                .child(kit::marked(
                    IconName::SquareChevronRight,
                    if loose == 1 { "1 shell".to_string() } else { format!("{loose} shells") },
                ))
                .on_click(cx.listener(|view, _, window, cx| {
                    cx.stop_propagation();
                    view.audio.play("press");
                    view.terminals.update(cx, |pane, cx| pane.toggle(window, cx));
                }))
        })
    }

    /// Open what a clicked notification was about.
    fn hear_notices(&mut self, cx: &mut Context<Self>) {
        use futures::StreamExt;
        let Some(mut clicks) = notice::clicks() else { return };
        cx.spawn(async move |view, cx| {
            while let Some(opens) = clicks.next().await {
                if view.update(cx, |view, cx| view.open_noticed(&opens, cx)).is_err() {
                    return;
                }
                // macOS brings the app forward for a click. Elsewhere the board does it.
                if !MAC {
                    cx.update(|cx| {
                        for window in cx.windows() {
                            window.update(cx, |_, window, _| window.activate_window()).ok();
                        }
                    });
                }
            }
        })
        .detach();
    }

    pub(crate) fn open_noticed(&mut self, opens: &notice::Opens, cx: &mut Context<Self>) {
        match opens {
            notice::Opens::Board => {}
            notice::Opens::Draft(id) => {
                self.close_overlays();
                self.open_draft(id, cx);
            }
            notice::Opens::Task(id) => {
                self.close_overlays();
                // A task that is filtered out or done still has details to show.
                self.reveal(id);
                self.open_detail(id, cx);
            }
        }
    }

    /// Go to a task wherever it is on the board.
    fn jump_to(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.reveal(id) {
            return self.say("that task is filtered out or done", cx);
        }
        cx.notify();
    }

    /// Select a task's card and scroll to it, on the board that is showing when it is on both.
    fn reveal(&mut self, id: &str) -> bool {
        let here = self.columns();
        let found = here
            .into_iter()
            .chain(COLUMNS)
            .chain(READING)
            .find_map(|lane| self.visible_tasks(lane).iter().position(|t| t.id == id).map(|at| (lane, at)));
        let Some((lane, at)) = found else { return false };
        self.reads = READING.contains(&lane);
        self.pane_at = None;
        self.lane = lane;
        self.selected = Some(id.to_string());
        self.lists[lane].scroll_to_reveal_item(at);
        true
    }

    /// The columns of the board that is showing.
    pub(crate) fn columns(&self) -> Vec<&'static str> {
        if self.reads { READING.to_vec() } else { state::columns(&self.board) }
    }

    /// Go between the main board and the review board.
    pub(crate) fn toggle_reads(&mut self, cx: &mut Context<Self>) {
        self.turn_to(if self.tab() == Tab::Reviews { Tab::Board } else { Tab::Reviews }, cx);
    }

    fn show_reads(&mut self, on: bool) {
        self.reads = on;
        self.settings.set("view", Some(if on { "review" } else { "board" }));
        let lane = if on {
            model::FOR_YOU
        } else {
            COLUMNS.iter().copied().find(|lane| self.settings.is("lane", lane)).unwrap_or("mine")
        };
        self.go_lane(lane);
    }

    pub(crate) fn tab(&self) -> Tab {
        match (&self.pane_at, self.inbox, self.reads) {
            (Some(id), ..) => Tab::Pane(id.clone()),
            (_, true, _) => Tab::Inbox,
            (_, _, true) => Tab::Reviews,
            _ => Tab::Board,
        }
    }

    pub(crate) fn turn_to(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let here = self.tab();
        if tab == here {
            return;
        }
        self.close_overlays();
        self.inbox_typing = false;
        self.inbox = false;
        self.pane_at = None;
        match tab {
            Tab::Board => self.show_reads(false),
            Tab::Reviews => self.show_reads(true),
            Tab::Inbox => self.show_inbox(cx),
            Tab::Pane(id) => {
                if !matches!(here, Tab::Pane(_)) {
                    self.came_from = here;
                }
                self.freshen_pane(&id, cx);
                if let Some(at) = self.pane_tabs().iter().position(|tab| *tab == id) {
                    self.pane_scroll.scroll_to_item(at);
                }
                self.pane_at = Some(id);
            }
        }
        self.watch_doing(cx);
        self.audio.play("lane");
        cx.notify();
    }

    /// Go to a tab by its place, or to one beside this.
    fn step_tab(&mut self, to: detail::TabKey, cx: &mut Context<Self>) {
        let panes = self.pane_tabs().into_iter().map(Tab::Pane);
        let mut tabs: Vec<Tab> = [Tab::Board, Tab::Inbox, Tab::Reviews].into_iter().chain(panes).collect();
        let at = tabs.iter().position(|tab| *tab == self.tab()).unwrap_or_default();
        let to = match to {
            detail::TabKey::At(at) => at,
            detail::TabKey::Step(by) => (at as i32 + by).rem_euclid(tabs.len() as i32) as usize,
        };
        if to < tabs.len() {
            self.turn_to(tabs.swap_remove(to), cx);
        }
    }

    /// Whether something is open over the view in front, and has the keyboard.
    fn covered(&self) -> bool {
        self.detail.is_some()
            || self.popup.is_some()
            || self.filter_menu
            || self.picking
            || self.mixing
            || self.help
            || !self.sheets.is_empty()
            || self.reading_now().is_some()
    }

    /// The line under the tab in front.
    pub(crate) fn tab_mark(&self, on: bool) -> Option<gpui::Div> {
        on.then(|| {
            let mark = div().debug_selector(|| "tab-on".to_string()).absolute().bottom_0();
            mark.left(px(8.)).right(px(8.)).h(px(2.)).bg(self.palette.accent)
        })
    }

    /// The board, the inbox and the review board, each with how much waits in it
    /// for you, and then the reviews that are open.
    fn tabs(&self, cx: &mut Context<Self>) -> [gpui::AnyElement; 2] {
        let p = self.palette;
        let (strong, quiet) = p.strip_inks();
        let reviews = self.visible.get(model::FOR_YOU).map_or(0, Vec::len);
        let tabs = [
            (Tab::Board, "board", 0, p.mine, "main board"),
            (Tab::Inbox, "inbox", self.inbox_count(), p.mine, "inbox (i)"),
            (Tab::Reviews, "reviews", reviews, p.review, "review board (p)"),
        ];
        let panes: Vec<_> = self.pane_tabs().iter().map(|id| self.pane_tab(id, &p, cx)).collect();
        let tabs = tabs.map(|(tab, name, count, color, about)| {
            let on = self.tab() == tab;
            kit::button(name)
                .debug_selector(move || format!("tab-{name}"))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h_full()
                .px(px(12.))
                .font_family(p.label_font())
                .text_size(px(12.))
                .text_color(if on { strong } else { quiet })
                .cursor_pointer()
                .hover(move |tab| tab.text_color(strong))
                .tooltip(overlay::tip(about))
                .child(name)
                .children((count > 0).then(|| div().text_color(color).child(SharedString::from(count.to_string()))))
                .children(self.tab_mark(on))
                .on_click(cx.listener(move |view, _, _, cx| view.turn_to(tab.clone(), cx)))
        });
        let fixed = div().flex().flex_none().h_full().children(tabs);
        let opened = div()
            .id("review-tabs")
            .debug_selector(|| "review-tabs".to_string())
            .flex()
            .flex_shrink(YIELDS)
            // Two tabs stay in sight, and the rest are scrolled to.
            .min_w(px(self.pane_tabs().len().min(2) as f32 * 125.))
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.pane_scroll)
            .children(panes);
        [fixed.into_any_element(), opened.into_any_element()]
    }

    fn refetch(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        let token = self.linear_token.clone();
        let task = id.clone();
        let worktree = self.shown_task(&id).and_then(|t| t.worktree.clone());
        self.act_on(&task, "refetch", format!("refetched {id}"), cx, move || {
            // A refetch reads the task's worktree again too, and not what was remembered of it.
            if let Some(dir) = &worktree {
                skbd_worktrees::worktrees::forget(&cli::store_dir(), dir);
            }
            cli::scan(Some(&id), token.as_deref())
        });
    }

    // --- selection ----------------------------------------------------------

    fn selected_task(&self) -> Option<&Task> {
        let id = self.selected.as_deref()?;
        self.task(id)
    }

    fn move_selection(&mut self, delta: i32) {
        let cards = self.visible_tasks(self.lane);
        if let Some(id) = state::step(&cards, self.selected.as_deref(), delta).map(str::to_string) {
            if let Some(at) = cards.iter().position(|t| t.id == id) {
                self.lists[self.lane].scroll_to_reveal_item(at);
            }
            if self.selected.as_deref() != Some(id.as_str()) {
                self.audio.play("move");
            }
            self.selected = Some(id);
        }
    }

    fn move_lane(&mut self, delta: i32) {
        let columns = self.columns();
        let at = columns.iter().position(|l| *l == self.lane).unwrap_or(0) as i32;
        let next = (at + delta).rem_euclid(columns.len() as i32);
        self.go_lane(columns[next as usize]);
        self.audio.play("lane");
        self.audio.play(&format!("col:{}", model::like(self.lane)));
    }

    fn toggle_drawer(&mut self) {
        self.drawer = !self.drawer;
        self.settings.set("done", Some(if self.drawer { "open" } else { "shut" }));
    }

    fn next_sort(&mut self) {
        self.filters.sort = self.filters.sort.next();
        self.settings.set("sort", Some(self.filters.sort.label()));
    }

    fn go_lane(&mut self, lane: &'static str) {
        if !self.reads {
            self.settings.set("lane", Some(lane));
        }
        self.lane = lane;
        self.selected = self.visible_tasks(lane).first().map(|t| t.id.clone());
    }

    // --- keys ---------------------------------------------------------------

    /// The board's keys on an element: its own key handler, and tab and paste where a form wants them.
    pub(crate) fn keyed(&self, at: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        at.on_key_down(cx.listener(Self::on_key))
            // The kit's root moves focus on tab. The board has one focus and its own use for the key.
            .key_context(BOARD)
            .on_action(cx.listener(|view, _: &TabKey, window, cx| {
                let tab = KeyDownEvent {
                    keystroke: gpui::Keystroke::parse("tab").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                };
                view.on_key(&tab, window, cx);
            }))
            // A focused box binds tab and paste, and two forms lay those out their own way.
            .capture_action(cx.listener(|view, _: &gpui::base::input::IndentInline, window, cx| {
                if view.form_takes_tab() {
                    cx.stop_propagation();
                    let tab = KeyDownEvent {
                        keystroke: gpui::Keystroke::parse("tab").unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    };
                    view.on_key(&tab, window, cx);
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui::base::input::Paste, window, cx| {
                if view.form_pastes(window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.spotlight.is_some() {
            return self.spotlight_key(event, cx);
        }
        // The rename box opens over anything, a terminal tab included.
        if self.renaming.is_some() {
            self.rename_key(event, cx);
            self.refocus |= self.renaming.is_none();
            return;
        }
        if self.linking_now() {
            return self.linking_key(event, cx);
        }
        // A terminal tab has the keyboard, and passes on only the cmd-keys it
        // does not use. The ones that leave the tab are the only ones heard.
        // A text box in an agent's question has the keyboard, on any tab of the details.
        if self.answering.is_some() && self.detail.is_some() && detail::TabKey::of(&event.keystroke).is_none() {
            return self.ask_key(event, cx);
        }
        // The form that starts an agent opens over a terminal tab too, and has the keyboard then.
        if self.launching.is_some() && self.detail_tab.is_some() {
            self.launch_key(event, cx);
            // The keyboard goes back to the terminal once the form is gone.
            self.refocus |= self.launching.is_none();
            return;
        }
        if self.detail_tab.is_some() && !self.draft_has_keys() {
            if crate::keys::held(&event.keystroke.modifiers) && event.keystroke.key == "k" {
                self.open_spotlight(cx);
            } else if crate::keys::held(&event.keystroke.modifiers) && event.keystroke.key == "j" {
                self.close_detail();
                cx.notify();
            } else if let Some(to) = detail::TabKey::of(&event.keystroke) {
                self.go_tab(to, cx);
            } else if event.keystroke.key == "escape" {
                // A terminal passes plain escape up, and shift-escape is its program's.
                self.close_detail();
                cx.notify();
            }
            return;
        }
        if crate::keys::held(&event.keystroke.modifiers) && event.keystroke.key == "j" {
            return self.toggle_terminals(window, cx);
        }
        // The composer is an editor, so it gets every key, cmd-keys included.
        if self.composing.is_some() {
            return self.compose_key(event, window, cx);
        }
        if self.draft_has_keys() {
            return self.prose_key(event, window, cx);
        }
        if self.reviewing.is_some() {
            return self.review_key(event, cx);
        }
        if self.closing.is_some() {
            return self.close_key(event, cx);
        }
        if self.launching.is_some() {
            return self.launch_key(event, cx);
        }
        if self.choosing.is_some() {
            return self.checkout_key(event, cx);
        }
        if self.creating.is_some() {
            return self.new_task_key(event, cx);
        }
        if self.working_in.is_some() {
            return self.work_in_key(event, cx);
        }
        if self.configuring.is_some() {
            return self.config_key(event, cx);
        }
        if self.filter_menu {
            return self.filter_menu_key(event, cx);
        }
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if crate::keys::held(&mods) && stroke.key == "k" {
            return self.open_spotlight(cx);
        }
        if crate::keys::held(&mods) && stroke.key == "c" && self.copy_selection(window, cx) {
            return;
        }
        if let Some(to) = detail::TabKey::of(stroke) {
            return if self.detail.is_some() { self.go_tab(to, cx) } else { self.step_tab(to, cx) };
        }
        // Any other key closes the details. All but escape then act on the
        // task, so a click followed by `w` still works it.
        if self.detail.is_some() {
            self.close_detail();
            cx.notify();
            if stroke.key == "escape" {
                return;
            }
        }
        if self.inbox && self.inbox_typing {
            return self.inbox_typing_key(event, cx);
        }
        if self.filtering {
            // The filter is one line, so enter ends typing.
            match stroke.key.as_str() {
                "enter" => self.filtering = false,
                "escape" => {
                    self.filter_draft.set("");
                    self.filters.text.clear();
                    self.filtering = false;
                }
                _ => {}
            }
            return cx.notify();
        }
        if mods.platform || mods.control || mods.alt {
            return;
        }
        if self.menu.is_some() {
            return self.menu_key(stroke.key.as_str(), window, cx);
        }
        if self.picking || self.help || self.mixing {
            if stroke.key == "escape" || (self.help && stroke.key_char.as_deref() == Some("?")) {
                self.picking = false;
                self.help = false;
                self.mixing = false;
                cx.notify();
            }
            return;
        }
        // The rest act on the cards, and a review pane has had its own keys by now.
        if self.pane_at.is_some() {
            return;
        }
        if self.inbox && self.inbox_key(stroke.key.as_str(), cx) {
            return;
        }
        // `key_char` carries what was typed, so `?` and `/` work on any layout.
        let command = match stroke.key_char.as_deref().unwrap_or(stroke.key.as_str()) {
            "escape" if !self.chosen.is_empty() => {
                self.chosen.clear();
                return cx.notify();
            }
            "x" => {
                if let Some(id) = self.selected_task().map(|t| t.id.clone()) {
                    self.toggle_chosen(&id, cx);
                }
                return;
            }
            "escape" => {
                self.filters.text.clear();
                self.offer = None;
                self.confirming = None;
                return cx.notify();
            }
            "j" | "down" => return self.step(|view| view.move_selection(1), cx),
            "k" | "up" => return self.step(|view| view.move_selection(-1), cx),
            "h" | "left" => return self.step(|view| view.move_lane(-1), cx),
            "l" | "right" => return self.step(|view| view.move_lane(1), cx),
            digit @ ("1" | "2" | "3" | "4" | "5" | "6") => {
                let at: usize = digit.parse().unwrap_or(1);
                if let Some(lane) = self.columns().get(at - 1) {
                    self.go_lane(lane);
                }
                return cx.notify();
            }
            "/" => Command::Find,
            "?" => Command::Help,
            "s" => Command::Slack,
            "R" => Command::Review,
            "n" => Command::NewTask,
            "d" => Command::Drawer,
            "enter" => Command::Open,
            "w" => Command::Work,
            "b" => Command::Rebase,
            "f" => Command::Focus,
            "c" => Command::CopyId,
            "g" => Command::Scan,
            "r" => Command::Reload,
            "o" => Command::NextOrder,
            "F" => Command::Filters,
            "a" => Command::OwnPrs,
            "t" => Command::AnotherTheme,
            "v" => Command::Backdrop,
            "m" => Command::Mute,
            "i" => Command::Inbox,
            "p" => Command::Reviews,
            _ => return,
        };
        // A key with no card under it does nothing, and says nothing.
        let on_task =
            matches!(command, Command::Open | Command::Work | Command::Rebase | Command::Focus | Command::CopyId);
        if on_task && self.selected_task().is_none() && self.chosen.is_empty() {
            return;
        }
        self.run(command, cx);
    }

    fn step(&mut self, moved: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        moved(self);
        cx.notify();
    }

    // --- pieces -------------------------------------------------------------

    /// The board's button: a small key that lifts under the pointer
    /// and sinks when pressed. `lit` is the text colour it takes on hover.
    fn key(&self, id: impl Into<SharedString>, label: impl Into<kit::Label>, lit: gpui::Rgba) -> gpui::base::Button {
        // An element takes one hover style, so every button's is set here.
        self.plate(id, label).hover(|b| b.text_color(lit).top(px(-1.)))
    }

    /// A button that shows an icon.
    fn icon_button(&self, id: &'static str, icon: IconName) -> gpui::base::Button {
        self.button(id, kit::ROOM).child(kit::over(icon))
    }

    /// Whether the search has text or is being typed in.
    fn searching(&self) -> bool {
        self.filtering || !self.filters.text.is_empty()
    }

    /// The search box, or its icon while there is nothing in it.
    fn search_box(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = &self.palette;
        if !self.searching() {
            return self
                .icon_button("search", IconName::Search)
                .tooltip(overlay::tip("search (/)"))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.filtering = true;
                    cx.notify();
                }))
                .into_any_element();
        }
        div()
            .id("filter")
            .debug_selector(|| "filter".to_string())
            .w(px(200.))
            .min_w(px(100.))
            .flex_shrink(YIELDS)
            .px(px(10.))
            .py(px(6.))
            .rounded(px(7.))
            .border_1()
            .border_color(if self.filtering { p.accent } else { p.line })
            .bg(alpha(BLACK, 0.35))
            .text_size(px(12.))
            .text_color(p.ink)
            .overflow_hidden()
            // While typed in, it is a text box with a cursor. Otherwise it is its text.
            .map(|field| match self.filtering {
                true => field.child(div().flex().children(self.filter_draft.lines("filter"))),
                false => field.line_clamp(1).text_ellipsis().child(SharedString::from(self.filters.text.clone())),
            })
            // The window ends typing on every press, and one on the box goes on with it.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.filtering = true;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// A key that does not answer to the pointer.
    fn plate(&self, id: impl Into<SharedString>, label: impl Into<kit::Label>) -> gpui::base::Button {
        self.plate_as("button", id, label)
    }

    /// A plate dressed in one part of the pack's skin. A skin without that part dresses it as a button.
    fn plate_as(
        &self,
        part: &'static str,
        id: impl Into<SharedString>,
        label: impl Into<kit::Label>,
    ) -> gpui::base::Button {
        let p = &self.palette;
        let part = if self.skin.has(part) { part } else { "button" };
        let id = id.into();
        let name = format!("btn-{id}");
        kit::button(id)
            .debug_selector(move || name)
            .block()
            .relative()
            .flex_none()
            .px(px(9.))
            .py(px(6.))
            .rounded(px(p.radius.min(7.)))
            .border_1()
            .border_color(if p.chrome.solid() { p.line } else { p.bg })
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.card, 1.)))
            .shadow(card::raised(p, 0.09, 0.4))
            .font_family(p.label_font())
            .text_size(px(11.))
            .text_color(p.ink_dim)
            .cursor_pointer()
            .active(|b| b.top(px(1.)))
            .on_hover(self.hover_sound())
            .on_mouse_down(gpui::MouseButton::Left, {
                let view = self.this.clone();
                move |_, _, cx| {
                    view.update(cx, |view, _| view.audio.play("press")).ok();
                }
            })
            .when(self.skin.has("button"), |b| b.bg(CLEAR).border_color(CLEAR).shadow(vec![]))
            .children(self.skin.layer(part))
            .child(label.into().draw().relative())
    }

    fn button(&self, id: impl Into<SharedString>, label: impl Into<kit::Label>) -> gpui::base::Button {
        self.button_as(Face::Words, id, label)
    }

    /// A button that shows its words, a spinner or a tick.
    fn button_as(&self, face: Face, id: impl Into<SharedString>, label: impl Into<kit::Label>) -> gpui::base::Button {
        let ink = self.palette.ink;
        let button = if face == Face::Words { self.key(id, label, ink) } else { self.plate(id, label) };
        face.on(button, ink)
    }

    /// The pointer has arrived in a column, which plays that column's own
    /// sound. Arrivals closer together than this are dropped.
    fn enter_column(&mut self, lane: &str) {
        let now = std::time::Instant::now();
        if self.last_enter.is_some_and(|last| now.duration_since(last) < Duration::from_millis(220)) {
            return;
        }
        self.last_enter = Some(now);
        self.audio.play(&format!("col:{}", model::like(lane)));
    }

    fn column_sound(&self, lane: &'static str) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let view = self.this.clone();
        move |hovered, _, cx| {
            if *hovered {
                view.update(cx, |view, _| view.enter_column(lane)).ok();
            }
        }
    }

    /// Buttons make the pack's hover sound as the pointer arrives.
    fn hover_sound(&self) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let view = self.this.clone();
        move |hovered, _, cx| {
            if *hovered {
                view.update(cx, |view, _| view.audio.play("hover")).ok();
            }
        }
    }

    /// The accent-coloured button, for the one thing a place is there to do.
    fn gold(&self, id: impl Into<SharedString>, label: impl Into<kit::Label>) -> gpui::base::Button {
        self.gold_as(Face::Words, id, label)
    }

    /// The accent-coloured button, showing its words, a spinner or a tick.
    fn gold_as(&self, face: Face, id: impl Into<SharedString>, label: impl Into<kit::Label>) -> gpui::base::Button {
        let p = &self.palette;
        // A skin's own accent button is lettered as a title bar is.
        let lit = if self.skin.has("primary") { p.title_ink } else { p.accent_lt };
        let plate = self.plate_as("primary", id, label);
        let button = if face == Face::Words { plate.hover(move |b| b.text_color(lit).top(px(-1.))) } else { plate };
        let button = button.text_color(lit).border_color(mix(p.accent, BLACK, 0.3)).bg(linear_gradient(
            180.,
            linear_color_stop(mix(p.accent, p.card, 0.26), 0.),
            linear_color_stop(mix(p.accent, p.bg, 0.12), 1.),
        ));
        self.unpainted(face.on(button, lit))
    }

    ///
    /// The tabs keep their place in a narrow window. The buttons that a key and a menu also
    /// reach are left out first, and then the marks are cut short.
    fn header(&self, wide: gpui::Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let showing = self.glassy();
        let stripped = self.skin.has("strip");
        // They find and order cards, and a review has none.
        let finds = self.pane_at.is_none();
        // Each mark with about the room it takes.
        let marks = [
            (self.blocked_button(cx).map(IntoElement::into_any_element), 115.),
            (self.asks_button(cx).map(IntoElement::into_any_element), 115.),
            (self.drafts_button(cx).map(IntoElement::into_any_element), 145.),
            (self.notices_button(cx).map(IntoElement::into_any_element), 190.),
            (self.relaunch_button(cx).map(IntoElement::into_any_element), 105.),
        ];
        // The logo, the fixed tabs, the scan and what follows it, and the search and filter.
        let mut room = f32::from(wide) - 575.;
        room -= if !finds {
            0.
        } else if self.searching() {
            150.
        } else {
            85.
        };
        room -= self.pane_tabs().len().min(2) as f32 * 130.;
        room -= marks.iter().filter(|(mark, _)| mark.is_some()).map(|(_, wide)| wide).sum::<f32>();
        let mut fits = |wide: f32| {
            let fits = room >= wide;
            room -= if fits { wide } else { 0. };
            fits
        };
        let (new_task, sort) = (fits(110.), finds && fits(120.));
        let (review_pr, ask) = (fits(115.), fits(155.));
        let marks = div()
            .debug_selector(|| "marks".to_string())
            .flex()
            .min_w(px(0.))
            .items_center()
            .gap(px(9.))
            .h_full()
            .overflow_hidden()
            .children(marks.into_iter().filter_map(|(mark, _)| mark));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.))
            .px(px(14.))
            .h(px(50.))
            .relative()
            .overflow_hidden()
            .when_some(p.strip.filter(|_| !stripped), |h, strip| {
                h.bg(linear_gradient(
                    180.,
                    linear_color_stop(mix(strip, WHITE, 0.78), 0.),
                    linear_color_stop(strip, 1.),
                ))
            })
            .when(p.strip.is_none() && !showing && !stripped, |h| {
                h.bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            })
            .when(p.strip.is_none() && showing && !stripped, |h| {
                h.children(self.glass(mix(p.panel, CLEAR, 0.72), true, 0.))
            })
            .children(self.skin.layer("strip"))
            .border_b_1()
            .border_color(BLACK)
            .child(
                grip().flex().flex_none().items_center().gap(px(9.)).h_full().children(self.icon("logo", 18.)).child(
                    if p.strip.is_some() {
                        card::strip_lettering("skeinboard", 15., p)
                    } else {
                        card::lettering("skeinboard", 15., p)
                    },
                ),
            )
            .children(self.tabs(cx))
            .child(grip().flex_1().h_full())
            .child(marks)
            .children(ask.then(|| self.review_button(cx)).flatten())
            .children(new_task.then(|| {
                self.button("new-task", (IconName::Plus, "new task"))
                    .tooltip(overlay::tip("new task (n)"))
                    .on_click(cx.listener(|view, _, _, cx| view.open_new_task(cx)))
            }))
            .children(review_pr.then(|| {
                self.button("review-pr", (IconName::GitPullRequest, "review PRs"))
                    .tooltip(overlay::tip("review PRs (R)"))
                    .on_click(cx.listener(|view, _, _, cx| view.open_review(cx)))
            }))
            .children(self.error.clone().map(|e| div().text_size(px(11.)).font_family(MONO).text_color(p.bad).child(e)))
            .children(finds.then(|| self.search_box(cx)))
            .children(finds.then(|| self.filter_button(cx)))
            .children(sort.then(|| {
                self.button("sort", (IconName::ArrowDownWideNarrow, self.filters.sort.label()))
                    .tooltip(overlay::tip("sort order (o)"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.next_sort();
                        cx.notify();
                    }))
            }))
            .children(self.scan_trouble())
            .child(
                self.gold_as(Face::busy_if(self.scanning), "scan", "scan")
                    .debug_selector(|| "scan".to_string())
                    .tooltip(overlay::tip(format!("{} (g)", self.last_scan())))
                    .flex()
                    // The icon is added after the word and stands before it.
                    .flex_row_reverse()
                    .items_center()
                    .gap(px(5.))
                    // The icon keeps its room while the dots are up, so the button holds its size.
                    .children(self.icon("scan", 14.).map(|icon| icon.opacity(if self.scanning { 0. } else { 1. })))
                    .on_click(cx.listener(|view, _, _, cx| view.run_scan(false, cx))),
            )
            // Elsewhere the window has the system's own close button.
            .when(MAC, |header| {
                header.child(
                    self.key("close", kit::ROOM, p.bad)
                        .child(kit::over(IconName::X))
                        .tooltip(overlay::tip("close"))
                        .on_click(|_, window, _| window.remove_window()),
                )
            })
    }

    /// The menus and the window's buttons, for a system that puts them in the window.
    fn title_strip(&self) -> Option<gpui::component::TitleBar> {
        let p = &self.palette;
        let menus = self.menu_strip.clone()?;
        let bar = gpui::component::TitleBar::new().bg(p.panel).border_color(BLACK).text_color(p.ink_dim);
        Some(bar.child(div().h_full().flex_1().child(menus)))
    }

    /// Pin a theme, or let chance choose again when `id` is `None`.
    fn choose_theme(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.settings.set("pinnedTheme", id);
        if let Some(pack) = id.and_then(|id| self.packs.iter().find(|p| p.id == id)).cloned() {
            self.set_theme(pack, cx);
        }
        cx.notify();
    }

    /// Pin a backdrop or a track of the current theme, or unpin it.
    fn pin_slot(&mut self, slot: &'static str, src: Option<&str>, cx: &mut Context<Self>) {
        let Some(pack) = self.pack.clone() else { return };
        self.settings.set(&format!("pin:{slot}:{}", pack.id), src);
        self.set_theme(pack, cx);
        cx.notify();
    }

    /// Shown when notifications are on in the board and the system refuses to show them.
    fn notices_button(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let p = self.palette;
        (self.notices && notice::refused()).then(|| {
            self.button("notices-off", (IconName::BellOff, "notifications are off"))
                .debug_selector(|| "notices-off".to_string())
                .text_color(p.mine)
                .tooltip(overlay::tip(notice::blocked_tip()))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.audio.play("press");
                    if let Some(page) = notice::SETTINGS {
                        cx.open_url(page);
                    }
                    notice::forget_refusal();
                    cx.notify();
                }))
                .into_any_element()
        })
    }

    /// Shown once the app's own file has been rebuilt under it.
    fn relaunch_button(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let p = self.palette;
        self.newer_build.then(|| {
            self.button("relaunch", (IconName::RotateCw, "relaunch"))
                .debug_selector(|| "relaunch".to_string())
                .tooltip(overlay::tip("a newer build is ready".to_string()))
                .text_color(mix(p.review, WHITE, 0.4))
                .border_color(mix(p.review, CLEAR, 0.4))
                .on_click(cx.listener(|view, _, _, cx| view.relaunch(cx)))
                .into_any_element()
        })
    }

    /// Run the build now on disk in place of this one.
    fn relaunch(&mut self, cx: &mut Context<Self>) {
        let failed = match PROGRAM.as_ref() {
            Some(exe) => {
                cli::log("action", "relaunching into the newer build");
                self.keep_place(cx);
                let mut command = std::process::Command::new(exe);
                command.args(std::env::args_os().skip(1));

                // Startup took the token out of the environment, so it is handed back here.
                if let Some(token) = &self.linear_token {
                    command.env("LINEAR_TOKEN", token);
                }
                match replace(&mut command) {
                    Ok(()) => return cx.quit(),
                    Err(err) => err.to_string(),
                }
            }
            None => "the program's file is not known".to_string(),
        };
        cli::log("action", &format!("FAILED: relaunch: {failed}"));
        self.say(format!("could not relaunch: {failed}"), cx);
    }

    /// The loudest thing in the header: an agent has stopped and is waiting.
    fn blocked_button(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let p = self.palette;
        let blocked: Vec<&Task> = OPEN
            .iter()
            .flat_map(|l| self.visible_tasks(l))
            .filter(|t| t.herdr().is_some_and(|h| h.status.as_deref() == Some("blocked")))
            .collect();
        let first = blocked.first()?.id.clone();
        Some(
            self.button("blocked", (IconName::OctagonAlert, format!("{} blocked", blocked.len())))
                .tooltip(overlay::tip(format!("focus \u{201c}{}\u{201d}", blocked[0].title)))
                .text_color(mix(p.bad, WHITE, 0.55))
                .border_color(mix(p.bad, BLACK, 0.4))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(mix(p.bad, p.card, 0.32), 0.),
                    linear_color_stop(mix(p.bad, p.bg, 0.14), 1.),
                ))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.jump_to(&first, cx);
                    view.focus_agent(&first, cx);
                }))
                .into_any_element(),
        )
    }

    /// A column's name: the pack's own, where it gives one.
    fn heading(&self, lane: &str) -> String {
        if READING.contains(&lane) {
            return model::heading(lane).to_string();
        }
        self.pack
            .as_ref()
            .and_then(|p| p.manifest.headings.get(lane).cloned())
            .unwrap_or_else(|| model::heading(lane).to_string())
    }

    /// When the last sweep ended, for the scan button's tooltip.
    fn last_scan(&self) -> String {
        let Some(at) = self.scan_at else { return "not scanned yet".into() };
        let ago = match derive::rel_secs(derive::now() - at) {
            now if now == "now" => now,
            ago => format!("{ago} ago"),
        };
        match self.linear_trouble() {
            Some(note) => format!("scanned {ago}, {note}"),
            None => format!("scanned {ago}"),
        }
    }

    /// Why the last sweep left Linear out. Having no token is only a fault on
    /// a board that already holds tickets, since most people have no Linear.
    fn linear_trouble(&self) -> Option<SharedString> {
        let note = self.scan_linear.clone()?;
        let tickets = || self.board.groups.values().flatten().any(|t| t.issues.iter().any(|r| r.provider == "linear"));
        (!note.contains("LINEAR_TOKEN not set") || tickets()).then_some(note)
    }

    /// What the last sweep could not read, beside the scan button.
    fn scan_trouble(&self) -> Option<gpui::AnyElement> {
        let p = &self.palette;
        if self.scanning {
            return None;
        }
        let line = div().id("scanstate").flex_none().font_family(MONO).text_size(px(11.));
        let note = self.linear_trouble()?;
        Some(
            line.tooltip(overlay::tip(note))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent_lt)
                .flex()
                .items_center()
                .gap(px(5.))
                .child(kit::sign(IconName::TriangleAlert, 12.))
                .child("no Linear")
                .into_any_element(),
        )
    }

    /// A skinned button's own paint taken off, so only its picture shows.
    fn unpainted(&self, button: gpui::base::Button) -> gpui::base::Button {
        if self.skin.has("button") { button.bg(CLEAR).border_color(CLEAR).shadow(vec![]) } else { button }
    }

    /// The taskbar's start button, which opens the command palette.
    fn start_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.palette;
        self.unpainted(self.plate_as("start", "start", ""))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .text_size(px(13.))
            // A start button with its own picture fills the bar's end, as tall as the bar.
            .when(self.skin.has("start"), |start| {
                start.text_color(p.title_ink).h(px(TASKBAR)).py(px(0.)).pr(px(24.)).text_size(px(15.)).italic()
            })
            .font_weight(FontWeight::BOLD)
            .when_some(p.heading_font, |start, family| start.font_family(family))
            .children(self.icon("logo", 16.))
            .child("start")
            .on_click(cx.listener(|view, _, _, cx| {
                cx.stop_propagation();
                view.audio.play("press");
                view.open_spotlight(cx);
            }))
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let pinned = p.taskbar && self.skin.has("start");
        let bar = div()
            .id("dbar")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(if p.taskbar { 5. } else { 8. }))
            .when(pinned, |bar| bar.pl(px(0.)).py(px(0.)).h(px(TASKBAR)))
            .font_family(p.label_font())
            .text_size(px(11.))
            .text_color(if p.strip.is_some() { p.strip_inks().1 } else { p.ink_faint })
            .cursor_pointer()
            .on_click(cx.listener(|view, _, _, cx| {
                view.toggle_drawer();
                view.audio.play("press");
                cx.notify();
            }))
            .children(p.taskbar.then(|| self.start_button(cx)))
            // The rest of the bar lights up one chip at a time.
            .child(
                div()
                    .id("done-toggle")
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(8.))
                    .hover(|done| done.text_color(p.accent))
                    .children(self.icon("done", 15.))
                    .child(format!("done {}", {
                        let (shown, held) =
                            (self.filters.lane(&self.board, "done").len(), self.board.lane("done").len());
                        if shown == held { held.to_string() } else { format!("{shown}/{held}") }
                    }))
                    .child(kit::sign(if self.drawer { IconName::ChevronDown } else { IconName::ChevronRight }, 12.)),
            )
            .children(self.board.rate.as_ref().map(|rate| {
                div()
                    .id("rate")
                    .debug_selector(|| "rate".to_string())
                    .tooltip(overlay::tip(rate.about.clone()))
                    .px(px(8.))
                    .py(px(3.))
                    .cursor_default()
                    .when(rate.level == "low", |chip| chip.text_color(p.accent_lt))
                    .when(rate.level == "out", |chip| chip.text_color(p.bad))
                    .child(SharedString::from(rate.label.clone()))
                    .on_click(|_, _, cx| cx.stop_propagation())
            }))
            .children(self.board.usage.iter().map(|plan| {
                let id = SharedString::from(format!("usage-{}", plan.id));
                let selector = id.to_string();
                div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .tooltip(overlay::tip(plan.about.clone()))
                    .px(px(8.))
                    .py(px(3.))
                    .cursor_default()
                    .when(plan.level == "low", |chip| chip.text_color(p.accent_lt))
                    .when(plan.level == "out", |chip| chip.text_color(p.bad))
                    .child(SharedString::from(plan.label.clone()))
                    .on_click(|_, _, cx| cx.stop_propagation())
            }))
            .child(
                div()
                    .id("agents-in")
                    .debug_selector(|| "agents-in".to_string())
                    .tooltip(overlay::tip(match (self.can_spawn, self.board.herdr.saved.is_some()) {
                        (false, _) => "not reachable; change where new agents run",
                        (true, true) => "change where new agents run",
                        (true, false) => "change where new agents run (chosen automatically)",
                    }))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|name| name.text_color(p.accent))
                    .when(!self.can_spawn, |name| name.text_color(p.bad))
                    .child(kit::sign(if self.can_spawn { IconName::Bot } else { IconName::BotOff }, 13.))
                    .child(SharedString::from(self.board.herdr.driver.clone()))
                    .on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        view.audio.play("press");
                        view.next_agents(cx);
                    })),
            )
            .child({
                let (live, asking) = {
                    let hub = self.hub.read(cx);
                    (hub.live(), hub.asking())
                };
                div()
                    .id("terminals-chip")
                    .debug_selector(|| "terminals-chip".to_string())
                    .tooltip(overlay::tip(crate::keys::shown("go to the agent that most needs you (\u{2318}J)")))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|name| name.text_color(p.accent))
                    .when(asking > 0, |name| name.text_color(p.bad))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(kit::sign(IconName::SquareTerminal, 13.))
                    .child(SharedString::from(match (live, asking) {
                        (0, _) => "terminals".to_string(),
                        (1, 0) => "1 terminal".to_string(),
                        (n, 0) => format!("{n} terminals"),
                        (1, _) => "1 terminal, asking".to_string(),
                        (n, a) => format!("{n} terminals, {a} asking"),
                    }))
                    .on_click(cx.listener(|view, _, window, cx| {
                        cx.stop_propagation();
                        view.audio.play("press");
                        view.toggle_terminals(window, cx);
                    }))
            })
            .children(self.shells_chip(cx))
            .child(
                div()
                    .id("themename")
                    .tooltip(overlay::tip(if self.settings.get("pinnedTheme").is_some() {
                        "choose a theme"
                    } else {
                        "choose a theme (now picked at random)"
                    }))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|name| name.text_color(p.accent))
                    .children(self.icon("logo", 14.))
                    .child(SharedString::from(self.pack.as_ref().map(|p| p.manifest.name.clone()).unwrap_or_default()))
                    .when(self.settings.get("pinnedTheme").is_none(), |name| {
                        name.child(kit::sign(IconName::Shuffle, 12.))
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        view.picking = true;
                        cx.notify();
                    })),
            )
            .children(p.taskbar.then(|| {
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(4.))
                    .border_1()
                    .border_color(alpha(BLACK, 0.25))
                    .rounded(px(p.corner(4.)))
                    .text_color(p.strip_inks().0)
                    .child(SharedString::from(chrono::Local::now().format("%-I:%M %p").to_string()))
            }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .border_t_1()
            .border_color(BLACK)
            .relative()
            .children(self.skin.layer("strip"))
            .bg(if self.skin.has("strip") {
                gpui::Background::from(CLEAR)
            } else if let Some(strip) = p.strip {
                linear_gradient(180., linear_color_stop(mix(strip, WHITE, 0.82), 0.), linear_color_stop(strip, 1.))
            } else if p.chrome.solid() {
                gpui::Background::from(p.panel)
            } else if self.showing() {
                gpui::Background::from(mix(p.panel, CLEAR, 0.7))
            } else {
                linear_gradient(180., linear_color_stop(p.panel, 0.), linear_color_stop(p.bg, 1.))
            })
            .child(bar.relative())
            .children(self.done_list(cx))
    }

    /// What a card's job button does. Without herdr it queues the job, and
    /// pressing it again takes the request back.
    fn job_click(
        &self,
        t: &Task,
        action: &'static str,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let id = t.id.clone();
        let cancel = !self.can_spawn && t.request.as_ref().is_some_and(|r| r.action == action);
        cx.listener(move |view, _, _, cx| {
            cx.stop_propagation();
            if cancel {
                let id = id.clone();
                view.act("cancelled the request", cx, move || cli::run(|ops| edit::clear_request(ops, &id)));
            } else if action == "review" {
                view.queue_review(&id, cx);
            } else {
                view.spawn_agent(&id, action, cx);
            }
        })
    }

    /// A card's buttons, and whether one of them shows the job that is starting.
    fn card_buttons(&self, t: &Task, lane: &str, cx: &mut Context<Self>) -> (Vec<gpui::AnyElement>, bool) {
        let p = &self.palette;
        let starting = self.starting.get(&t.id).copied();
        // The button whose action is under way, by the first word of what is being done.
        let doing = self.doing.get(&t.id).and_then(|doing| doing.split(' ').next());
        let finished = self.finished.get(&t.id).and_then(|done| done.split(' ').next());
        let shows_start = std::cell::Cell::new(false);
        // The button that opens or focuses an agent is the gold one.
        let small = |id: &'static str, label: &'static str| {
            // A button that waits for a second press stands out from the rest.
            let asked = self.asked(&t.id, id).is_some();
            let gold = asked || matches!(id, "focus" | "resume" | "merge" | "close");
            let label = match id {
                _ if asked => kit::Label::from("confirm?"),
                "failed" => (IconName::CircleX, label).into(),
                _ => label.into(),
            };
            let busy = starting.is_some_and(|under_way| menu::same_job(t, under_way, id));
            shows_start.set(shows_start.get() || busy);
            let face = if busy || doing == Some(id) {
                Face::Busy
            } else if finished == Some(id) {
                Face::Done
            } else {
                Face::Words
            };
            let button = if gold { self.gold_as(face, id, label) } else { self.button_as(face, id, label) };
            let waits = face == Face::Words && (starting.is_some() || doing.is_some());
            button.px(px(7.)).py(px(3.)).when(waits, |b| b.opacity(0.6))
        };
        let live = t.herdr().is_some_and(|h| h.status.is_some());
        let queued = t.request.as_ref().map(|r| r.action.as_str());
        let mut out = Vec::new();
        if READING.contains(&lane) && menu::readable(t) {
            let id = t.id.clone();
            let open = if lane == model::FOR_YOU {
                self.gold("open-review", (IconName::FileDiff, "open review"))
            } else {
                self.button("open-review", (IconName::FileDiff, "open review"))
            };
            out.push(
                open.px(px(7.))
                    .py(px(3.))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.open_pane(&id, None, cx);
                    }))
                    .into_any_element(),
            );
        }
        if self.failed.contains_key(&t.id) {
            let id = t.id.clone();
            out.push(
                small("failed", "failed")
                    .text_color(p.bad)
                    .border_color(mix(p.bad, CLEAR, 0.5))
                    .tooltip(overlay::tip("open to see why"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.open_detail(&id, cx);
                    }))
                    .into_any_element(),
            );
        }
        if live {
            let id = t.id.clone();
            out.push(
                small("focus", "focus")
                    .tooltip(overlay::tip("focus agent (f)"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.focus_agent(&id, cx);
                    }))
                    .into_any_element(),
            );
        }
        if let Some(open) = t.issues.iter().find(|r| r.closable) {
            let (id, issue) = (t.id.clone(), open.label.clone());
            out.push(
                small("close", "close issue")
                    .tooltip(overlay::tip(open.label.clone()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.ask_close(&id, &issue, cx);
                    }))
                    .into_any_element(),
            );
        }
        if let Some(ready) = t.prs.iter().find(|r| r.merge_ready) {
            let (id, pr) = (t.id.clone(), ready.label.clone());
            out.push(
                small("merge", "merge")
                    .tooltip(overlay::tip(format!("squash and merge {}", ready.label)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.merge(&id, &pr, cx);
                    }))
                    .into_any_element(),
            );
        }
        if let Some(draft) = t.prs.iter().find(|r| r.state.as_deref() == Some("draft") && !r.theirs) {
            let id = t.id.clone();
            // A question the menu asked about another PR is answered here too.
            let action = self.asked(&id, "ready").unwrap_or(menu::Action::AskReady(draft.label.clone()));
            out.push(
                small("ready", "mark ready")
                    .tooltip(overlay::tip(format!("mark {} ready and notify its reviewers", draft.label)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.ask(&id, action.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        if queued == Some("review") {
            let id = t.id.clone();
            out.push(
                small("unqueue", "cancel review")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        let id = id.clone();
                        view.act("cancelled the review", cx, move || cli::run(|ops| edit::clear_request(ops, &id)));
                    }))
                    .into_any_element(),
            );
        }
        if let Some(held) = t.prs.iter().find(|r| menu::awaits_approval(r)) {
            let id = t.id.clone();
            let action = self.asked(&id, "approve").unwrap_or(menu::Action::AskApprove(held.label.clone()));
            out.push(
                small("approve", "approve CI")
                    .tooltip(overlay::tip(format!("let the author's code on {} run in CI", held.label)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.ask(&id, action.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        if menu::resumable(t) && self.can_spawn {
            out.push(
                small("resume", "resume agent")
                    .tooltip(overlay::tip("the tab is gone; reopen the session"))
                    .on_click(self.job_click(t, "resume", cx))
                    .into_any_element(),
            );
        }
        if t.prs.iter().any(derive::is_stale) && t.status.as_deref() != Some("running") {
            let label = if !self.can_spawn && queued == Some("rebase") { "cancel" } else { "rebase" };
            let about = match (self.can_spawn, live) {
                (false, _) => "queue for an agent",
                (true, true) => "send to the agent",
                (true, false) if menu::resumable(t) => "resume the agent",
                (true, false) => "start an agent",
            };
            out.push(
                small("rebase", label)
                    .tooltip(overlay::tip(about))
                    .on_click(self.job_click(t, "rebase", cx))
                    .into_any_element(),
            );
        }
        // In your column with changes requested, the job button already does this.
        if !t.feedback.is_empty() && !(lane == "mine" && t.job == "review") {
            let label = if !self.can_spawn && queued == Some("address") { "cancel" } else { "address feedback" };
            out.push(
                small("address", label)
                    .tooltip(overlay::tip(if menu::resumable(t) { "resume the agent" } else { "start an agent" }))
                    .on_click(self.job_click(t, "address", cx))
                    .into_any_element(),
            );
        }
        if menu::reviewable(t) && queued != Some("review") {
            let about = match (self.can_spawn, t.review.is_some()) {
                (false, _) => "queue for an agent",
                (true, false) => "start an agent",
                (true, true) => "replace this verdict",
            };
            out.push(
                small("review", if t.review.is_some() { "review again" } else { "review PR" })
                    .tooltip(overlay::tip(about))
                    .on_click(self.job_click(t, "review", cx))
                    .into_any_element(),
            );
        }
        if (lane == "todo" || lane == "mine") && menu::offers_job(t) {
            let label = if !self.can_spawn && queued == Some("work") { "cancel" } else { menu::job_label(&t.job) };
            let about = match (self.can_spawn, live) {
                (false, _) => "queue for an agent",
                (true, true) => "send to the agent",
                (true, false) if menu::resumable(t) && t.job != "review" => "resume the agent",
                (true, false) => "start an agent",
            };
            out.push(
                small("work", label)
                    .tooltip(overlay::tip(about))
                    .on_click(self.job_click(t, "work", cx))
                    .into_any_element(),
            );
        }
        (out, shows_start.get())
    }

    fn column(&self, lane: &'static str) -> impl IntoElement {
        let showing = self.glassy();
        let p = &self.palette;
        let solid = p.chrome.solid();
        let barred = p.chrome == theme::Chrome::Window;
        let (skinned, bar_skin) = (self.skin.layer("column"), self.skin.layer("bar"));
        let (plain, plain_bar) = (skinned.is_none(), bar_skin.is_none());
        // The pack's picture of a window's buttons, at the end of the bar it belongs to.
        let controls = |left: bool| {
            let controls = self.skin.controls.clone().filter(|c| c.left == left)?;
            Some(img(controls.path).w(px(controls.width)).h(px(controls.height)).flex_none())
        };
        let count = self.visible.get(lane).map_or(0, Vec::len);
        let look = model::like(lane);
        let color = p.lane(look);
        let motion = self.pack.as_ref().and_then(|p| p.manifest.motion.get(look).cloned());
        // Six columns in the smallest window leave a heading little room.
        let tight = f32::from(self.area.size.width) / (self.columns().len() as f32) < 210.;
        let (drawn, lettered, gap) = if tight { (22., 12., 6.) } else { (30., 13., 8.) };
        let icon = self.icon(look, drawn).map(|icon| moving(icon, motion.as_deref(), self.started.elapsed()));
        let cards = gpui::AnyView::from(self.lanes[lane].clone()).cached(gpui::StyleRefinement::default().size_full());
        div()
            .id(SharedString::from(format!("column-{lane}")))
            .on_hover(self.column_sound(lane))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .relative()
            .children(skinned)
            .when(solid && plain, |col| col.bg(p.panel))
            .when(!showing && !solid && plain, |col| {
                col.bg(linear_gradient(
                    180.,
                    linear_color_stop(mix(p.panel, CLEAR, 0.85), 0.),
                    linear_color_stop(mix(p.bg, CLEAR, 0.85), 1.),
                ))
            })
            .shadow(vec![gpui::BoxShadow {
                inset: false,
                color: alpha(BLACK, 0.4),
                offset: gpui::point(px(0.), px(3.)),
                blur_radius: px(10.),
                spread_radius: px(0.),
            }])
            .when(showing && plain, |col| col.children(self.glass(mix(p.panel, CLEAR, 0.46), false, p.radius + 1.)))
            .border_1()
            .border_color(if !plain {
                CLEAR
            } else if lane == "ready" {
                p.good
            } else if lane == self.lane {
                p.accent_dk
            } else {
                p.line
            })
            .rounded(px(if solid { p.radius } else { p.radius + 2. }))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(gap))
                    .px(px(gap + 4.))
                    .h(px(52.))
                    .relative()
                    .children(bar_skin)
                    .border_b_1()
                    .border_color(if !plain_bar {
                        CLEAR
                    } else if solid {
                        p.line
                    } else {
                        p.bg
                    })
                    .rounded_tl(px(p.radius + 1.))
                    .rounded_tr(px(p.radius + 1.))
                    .bg(if !plain_bar {
                        gpui::Background::from(CLEAR)
                    } else if barred {
                        linear_gradient(180., linear_color_stop(p.title_lt, 0.), linear_color_stop(p.title, 1.))
                    } else {
                        linear_gradient(
                            180.,
                            linear_color_stop(alpha(WHITE, 0.055), 0.),
                            linear_color_stop(alpha(WHITE, 0.), 1.),
                        )
                    })
                    .children(controls(true))
                    .children(icon)
                    .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(if barred {
                        card::bar_lettering(self.heading(lane), lettered, p)
                    } else {
                        card::lettering(self.heading(lane), lettered, p)
                    }))
                    .child(
                        gpui::component::tag::Tag::new()
                            .block()
                            .line_height(gpui::phi())
                            .border_0()
                            .flex_none()
                            .min_w(px(30.))
                            .px(px(9.))
                            .py(px(4.))
                            .rounded(px(p.radius.min(6.)))
                            // An empty column has nothing to point at, so its count is plain.
                            // On a title bar the count is cut out of the bar's own lettering colour.
                            .bg(match (barred, count) {
                                (true, 0) => alpha(p.title_ink, 0.2),
                                (true, _) => p.title_ink.into(),
                                (false, 0) => alpha(color, 0.14),
                                (false, _) => color.into(),
                            })
                            .font_family(MONO)
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_center()
                            .text_color(match (barred, count) {
                                (true, 0) => p.title_ink,
                                (true, _) => color,
                                (false, 0) => p.ink_dim,
                                (false, _) => p.bg,
                            })
                            .child(self.count_label(lane)),
                    )
                    .children(controls(false)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("column-cards-{lane}")))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .relative()
                    .child(if count == 0 {
                        div()
                            .py(px(35.))
                            .text_size(px(12.))
                            .text_center()
                            .text_color(p.ink_faint)
                            .child(model::empty_text(lane))
                    } else {
                        div().size_full().pt(px(5.)).child(gpui::base::ScrollBounce::new(
                            SharedString::from(format!("column-bounce-{lane}")),
                            &self.lists[lane],
                            cards,
                        ))
                    })
                    .when_some(self.lists.get(lane), |cards, list| cards.vertical_scrollbar(list)),
            )
    }

    /// One card of a column, built only when the list is about to show it.
    fn card_at(&mut self, lane: &'static str, at: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(t) = self.visible.get(lane).and_then(|kept| kept.get(at)).and_then(|i| self.board.lane(lane).get(*i))
        else {
            return div().into_any_element();
        };
        let p = &self.palette;
        let layout = self.pack.as_ref().map(|p| &p.manifest.layout);
        let style = layout.and_then(|l| l.selection.as_deref()).unwrap_or("reticle");
        let compact = layout.and_then(|l| l.density.as_deref()) == Some("compact");
        let selected = self.selected.as_deref() == Some(t.id.as_str());
        let chosen = self.chosen.contains(&t.id);
        let (buttons, shows_start) = self.card_buttons(t, lane, cx);
        let title = self.selectable(format!("card-title-{}", t.id), t.title.clone(), cx).into_any_element();
        let id = t.id.clone();
        let menu_id = t.id.clone();
        let choose_id = t.id.clone();
        let entity = cx.entity().downgrade();
        let jump: card::Jump = std::rc::Rc::new(move |id: &str, cx: &mut App| {
            entity.update(cx, |view, cx| view.jump_to(id, cx)).ok();
        });
        let glow = selected && style == "glow";
        let accent = p.accent;
        let flashing = self.flash.contains(&t.id);
        // A stack is only indented in the order that keeps it together.
        let depth = if self.filters.sort == Sort::Smart { t.stack.as_ref().map_or(0, |s| s.depth.min(4)) } else { 0 };
        // The gap between cards and the column's side margins are padding
        // here. A list has no gap, and it clips at its own edge, so the
        // selection brackets need this room inside it to be drawn whole.
        div()
            .pt(px(4.))
            .pb(px(if compact { 1. } else { 4. }))
            .pr(px(9.))
            .pl(px(9. + depth as f32 * 14.))
            .child(
                div()
                    .id(SharedString::from(format!("card-{}", t.id)))
                    .debug_selector(|| format!("card-{}", t.id))
                    .relative()
                    .rounded(px(p.radius))
                    .when(glow, |edge| {
                        edge.shadow(vec![gpui::BoxShadow {
                            inset: false,
                            color: mix(accent, CLEAR, 0.55).into(),
                            offset: gpui::point(px(0.), px(0.)),
                            blur_radius: px(18.),
                            spread_radius: px(1.),
                        }])
                    })
                    .when(selected && style == "outline", |edge| edge.border_2().border_color(accent))
                    .cursor_pointer()
                    // Taken before the card's own links and buttons see the press.
                    .capture_any_mouse_down(cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                        if event.button == gpui::MouseButton::Left && keys::held(&event.modifiers) {
                            cx.stop_propagation();
                            view.lane = lane;
                            view.selected = Some(choose_id.clone());
                            view.toggle_chosen(&choose_id, cx);
                        }
                    }))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.lane = lane;
                        view.selected = Some(id.clone());
                        view.open_detail(&id, cx);
                        view.audio.play("press");
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                            view.lane = lane;
                            view.open_menu(&menu_id, event.position, cx);
                        }),
                    )
                    .on_hover(cx.listener(|view, hovered: &bool, _, _| {
                        if *hovered {
                            view.audio.play("hover");
                        }
                    }))
                    .child(div().relative().child(card::card(
                        t,
                        lane,
                        p,
                        derive::now(),
                        glow || flashing,
                        compact,
                        self.glassy(),
                        self.skin.layer("card"),
                        &jump,
                        title,
                        self.wait_on(t, shows_start),
                        buttons,
                    )))
                    .when(chosen, |edge| edge.children(self.chosen_mark()))
                    .when(selected && style == "reticle", |edge| edge.children(reticle(accent))),
            )
            .into_any_element()
    }
}

/// A stretch of the header the window can be dragged by, and double-clicked
/// to zoom, as a title bar would be.
fn grip() -> gpui::Div {
    div().debug_selector(|| "grip".to_string()).on_mouse_down(
        gpui::MouseButton::Left,
        |event: &gpui::MouseDownEvent, window, _| {
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        },
    )
}

/// Z-target brackets at the four corners of the selected card.
fn reticle(color: gpui::Rgba) -> Vec<gpui::Div> {
    let corner = || div().absolute().size(px(11.)).border_color(color);
    vec![
        corner().top(px(-4.)).left(px(-4.)).border_t_2().border_l_2().rounded_tl(px(3.)),
        corner().top(px(-4.)).right(px(-4.)).border_t_2().border_r_2().rounded_tr(px(3.)),
        corner().bottom(px(-4.)).left(px(-4.)).border_b_2().border_l_2().rounded_bl(px(3.)),
        corner().bottom(px(-4.)).right(px(-4.)).border_b_2().border_r_2().rounded_br(px(3.)),
    ]
}

/// A column's icon, moved the way its pack asked. Spinning is in the icon's
/// own frames; bobbing and pulsing are worked out from the clock here.
fn moving(icon: gpui::Img, motion: Option<&str>, elapsed: Duration) -> gpui::AnyElement {
    let icon = match motion {
        Some("bob") => icon.relative().top(px(icons::bob(elapsed))),
        Some("pulse") => icon.size(px(30. + icons::pulse(elapsed))),
        _ => return icon.into_any_element(),
    };
    div().flex_none().size(px(34.)).flex().items_center().justify_center().child(icon).into_any_element()
}

/// Become another program. The process keeps its id, environment and Linear
/// token, so a `skbd ui` following it stays attached.
#[cfg(unix)]
fn replace(command: &mut std::process::Command) -> std::io::Result<()> {
    Err(std::os::unix::process::CommandExt::exec(command))
}

/// Start another program for this one to give way to, because a Windows
/// process cannot become it. A `skbd ui` that is following starts it itself.
#[cfg(windows)]
fn replace(command: &mut std::process::Command) -> std::io::Result<()> {
    if std::env::var_os("SKBD_FOLLOWED").is_some() {
        std::process::exit(skbd_config::config::RELAUNCH);
    }
    command.spawn().map(drop)
}

/// Start over with the allocator told to give freed memory back.
///
/// The Mac's allocator keeps the pages of large blocks after they are freed,
/// so the board would stay as large as the largest review it has shown. The
/// setting is only read as a process starts.
#[cfg(target_os = "macos")]
fn give_memory_back() {
    const SETTING: &str = "MallocLargeCache";
    if std::env::var_os(SETTING).is_some() {
        // SAFETY: nothing else is running yet, so no thread is reading the environment.
        // The agents and terminals started from here keep the usual setting.
        return unsafe { std::env::remove_var(SETTING) };
    }
    let Some(exe) = PROGRAM.as_ref() else { return };
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1)).env(SETTING, "0");
    if let Err(err) = replace(&mut command) {
        cli::log("error", &format!("the allocator kept its usual setting: {err}"));
    }
}

/// Why a scan left Linear out, as its notes say it.
fn linear_note(out: &str) -> Option<String> {
    out.lines()
        .filter_map(|l| l.trim_start().strip_prefix("! "))
        .find(|note| note.starts_with("linear skipped") || note.starts_with("LINEAR_TOKEN"))
        .map(str::to_string)
}

/// The sound device, or none under test, where nothing should be heard.
/// `SKBD_MUTE` silences one launch without touching the saved switch.
fn open_audio(muted: bool, mix: mixer::Mix) -> audio::Audio {
    let mut audio = if cfg!(test) {
        audio::Audio::on(None, muted)
    } else {
        audio::Audio::new(muted || std::env::var_os("SKBD_MUTE").is_some())
    };
    audio.remix(|levels| *levels = mix);
    audio
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

/// The one line of a scan's output worth a toast.
fn scan_summary(out: &str) -> String {
    out.lines()
        .find(|l| l.trim_start().starts_with("new "))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|| "scanned".into())
}

/// One column's cards. gpui keeps a view's last layout and paint until the
/// view is notified, so a frame that only moves the lane icons reuses them.
struct Lane {
    board: gpui::WeakEntity<BoardView>,
    lane: &'static str,
}

impl Render for Lane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lane = self.lane;
        self.board
            .update(cx, |view, cx| {
                list(
                    view.lists[lane].clone(),
                    cx.processor(move |view: &mut BoardView, at: usize, _window, cx| view.card_at(lane, at, cx)),
                )
                .size_full()
                .into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// Draws nothing. Notifying it asks the window for a frame.
struct Ticker;

impl Render for Ticker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = std::time::Instant::now();
        self.sync_lists();
        // A tab whose terminal or task is gone gives way to the details.
        if let Some(term) = &self.detail_tab
            && !self.detail_tabs(cx).iter().any(|tab| tab.key == *term)
        {
            self.detail_tab = None;
            self.refocus = true;
        }
        self.tend_draft();
        self.tend_menus(window, cx);
        self.tend_toast(window, cx);
        self.tend_help(window, cx);
        self.tend_sheets(window.viewport_size(), window, cx);
        self.tend_sliders(cx);
        self.tend_fields(window, cx);
        let pane = self.front_pane(window, cx);
        let held = pane.is_some() && !self.covered();
        self.refocus |= std::mem::replace(&mut self.pane_held, held) != held;
        if std::mem::take(&mut self.refocus) {
            let on_terminal = self.tab_terminal(cx).is_some()
                && self.answering.is_none()
                && self.launching.is_none()
                && !self.draft_has_keys();
            let to = if !self.sheets.is_empty() {
                self.sheet_focus.clone()
            } else if on_terminal {
                self.surface.read(cx).focus.clone()
            } else if let Some(pane) = pane.as_ref().filter(|_| held) {
                pane.read(cx).focus.clone()
            } else {
                self.focus.clone()
            };
            window.focus(&to, cx);
        }
        let p = self.palette;
        let strip = self.title_strip();
        self.area = board_area(window, strip.is_some());
        let lanes = self.columns();
        let columns: Vec<_> = lanes.into_iter().map(|lane| self.column(lane).into_any_element()).collect();
        let reviewing = pane.is_some();
        let main = if let Some(pane) = pane {
            div().flex_1().min_h(px(0.)).child(pane).into_any_element()
        } else if self.inbox {
            self.inbox_view(cx)
        } else {
            div().flex().flex_1().min_h(px(0.)).gap(px(10.)).p(px(10.)).children(columns).into_any_element()
        };
        let behind = self.behind();
        let header = self.header(window.viewport_size().width, cx).into_any_element();
        let perf = std::env::var_os("SKBD_PERF").is_some();
        let built = started.elapsed();
        let board = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .children(behind)
            .child(header)
            .children(self.broken_banner())
            .child(main)
            .children(if reviewing { None } else { self.chosen_bar(cx) })
            .when(!reviewing, |board| board.child(self.footer(cx)))
            .children(self.detail_layer(None, cx))
            .children(self.prose_layer(None, cx))
            .children(self.popup_layer())
            .children(self.filter_menu_layer(cx))
            .children(self.offer_layer(cx))
            .child(self.ticker.clone())
            .child(self.terminals.clone())
            // Painted last, so its paint marks the end of the frame's layout and paint.
            .when(perf, |root| {
                root.child(gpui::canvas(
                    |_, _, _| {},
                    move |_, _, _, _| {
                        eprintln!("frame: built {built:?}, laid out and painted by {:?}", started.elapsed());
                    },
                ))
            })
            .child(self.status_stack(cx));
        self.keyed(div(), cx)
            .track_focus(&self.focus)
            // A press anywhere ends typing in the search. One on the box starts it again.
            .capture_any_mouse_down(cx.listener(|view, _, _, cx| {
                if view.filtering {
                    view.filtering = false;
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(p.bg)
            .text_color(p.ink)
            .text_size(px(13.))
            .when_some(p.body_font, |root, family| root.font_family(family))
            .children(strip)
            .child(board)
            .into_any_element()
    }
}

/// How readily the search box and the review tabs give up spare width, against the header's marks.
const YIELDS: f32 = 50.;

/// How tall a taskbar is when its start button fills its end.
const TASKBAR: f32 = 30.;

/// How far the kit's frame reaches past the board's edges, for its shadow, where the desktop draws no frame.
const FRAME: gpui::Pixels = px(20.);

/// The part of the window the board has to itself.
fn board_area(window: &Window, strip: bool) -> Bounds<gpui::Pixels> {
    let frame = match window.window_decorations() {
        gpui::Decorations::Server => gpui::Edges::default(),
        // A side against the edge of the screen has no frame. The rest have the frame and a line of one pixel.
        gpui::Decorations::Client { tiling } => {
            let side = |tiled: bool| if tiled { px(0.) } else { FRAME + px(1.) };
            gpui::Edges {
                top: side(tiling.top),
                right: side(tiling.right),
                bottom: side(tiling.bottom),
                left: side(tiling.left),
            }
        }
    };
    let strip = if strip { gpui::component::TITLE_BAR_HEIGHT } else { px(0.) };
    let whole = window.viewport_size();
    Bounds {
        origin: gpui::point(frame.left, frame.top + strip),
        size: size(whole.width - frame.left - frame.right, whole.height - frame.top - frame.bottom - strip),
    }
}

const BOARD: &str = "Board";

gpui::actions!(board, [TabKey]);

/// Tab reaches the board as a key of its own, ahead of the kit's root.
pub fn bind_tab(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("tab", TabKey, Some(BOARD))]);
}

/// The icon an X11 desktop shows for the window. Every other system finds the icon by the app.
#[cfg(target_os = "linux")]
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let drawn = image::load_from_memory(include_bytes!("../icon/icon.png")).ok()?;
    Some(std::sync::Arc::new(drawn.thumbnail(128, 128).into_rgba8()))
}

/// Runs the board. This is the whole of the `skeinboard` program.
pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--probe-video") {
        return video::probe(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "--probe-audio") {
        return audio::probe(&args[1..]);
    }
    #[cfg(target_os = "macos")]
    give_memory_back();
    gpui::application().with_assets(gpui::assets::AllAssets).run(|cx: &mut App| {
        gpui::init(cx);
        fonts::load(cx);
        kit::init(cx);
        bind_tab(cx);
        // `SKBD_FLOAT` keeps the window above the others without taking
        // focus. gpui stops drawing a covered window, so this is how a
        // background launch gets looked at.
        let float = std::env::var_os("SKBD_FLOAT").is_some();
        let bounds =
            Bounds::centered(None, if float { size(px(1100.), px(680.)) } else { size(px(1500.), px(900.)) }, cx);
        // The board fills the screen. Its bounds are what it goes back to when it is made smaller.
        let window_bounds = if float { WindowBounds::Windowed(bounds) } else { WindowBounds::Maximized(bounds) };
        let opened = gpui::open_window(
            WindowOptions {
                window_bounds: Some(window_bounds),
                app_id: Some("dev.skeinboard.app".into()),
                #[cfg(target_os = "linux")]
                icon: window_icon(),
                // Linux draws the frame. Without a title bar of the system's, resizing and snapping are the board's to do.
                window_decorations: Some(gpui::WindowDecorations::Server),
                // No system title bar: on a Mac the header is the title bar. The traffic
                // lights are parked out of sight, and the header has its own
                // close button and is what the window is dragged by.
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Skeinboard".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(-200.), px(-200.))),
                }),
                kind: if float { gpui::WindowKind::PopUp } else { gpui::WindowKind::Normal },
                // Narrower than this and the header's buttons run off its end.
                window_min_size: Some(size(px(1190.), px(560.))),
                ..Default::default()
            },
            cx,
            |window: &mut Window, cx: &mut App| {
                let view = cx.new(BoardView::new);
                view.update(cx, |_, cx| {
                    cx.observe_window_activation(window, |view, window, cx| {
                        // Under SKBD_PERF the board keeps moving, so its frames get timed.
                        view.active = window.is_window_active() || std::env::var_os("SKBD_PERF").is_some();
                        cx.notify();
                    })
                    .detach();
                });
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                view
            },
        );
        // The window opens a moment later, and the menu bar needs its view.
        // A background launch leaves whatever has focus alone.
        let front = std::env::var_os("SKBD_BACKGROUND").is_none();
        cx.spawn(async move |cx| {
            let (window, view) = opened.await.expect("the board's window opens");
            cx.update(|cx| {
                menubar::install(cx, &view, window);
                view.update(cx, |view, _| view.own_window = Some(window));
                // The review windows are the board's, so closing it ends the app with them open too.
                cx.on_window_closed(move |cx, closed| {
                    if closed == window.window_id() {
                        cx.quit();
                    }
                })
                .detach();
                // A relaunch replaces the process, and macOS does not hand the new one the
                // front by itself. So the window is brought forward once it exists.
                if front {
                    cx.activate(true);
                    window.update(cx, |_, window, _| window.activate_window()).ok();
                    notice::bring_forward();
                }
            });
        })
        .detach();
        notice::ask();
        if front {
            cx.activate(true);
        }
    });
}

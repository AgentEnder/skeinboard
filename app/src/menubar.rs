//! The menus: every command the board has. macOS shows them in its own menu
//! bar, and elsewhere the window draws them along its top edge.
//!
//! Each item carries a [`Command`], and the board's keys run the same ones.

use gpui::assets::IconName;
use gpui::base::GlobalState;
use gpui::component::menu::AppMenuBar;
use gpui::{
    Action, AnyWindowHandle, App, ClipboardItem, Context, Entity, KeyBinding, Menu, MenuItem, NoAction, SystemMenuType,
};

use crate::keys::MAC;
use crate::state::Sort;
use crate::{BoardView, Tab};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Scan,
    Reload,
    Find,
    /// Search every file of the review in front.
    FindInFiles,
    /// Open the command palette.
    Palette,
    /// Open the filter menu, or close it.
    Filters,
    ClearFilters,
    Order(Sort),
    NextOrder,
    OwnPrs,
    Slack,
    Review,
    /// Start a task with no issue or ticket behind it.
    NewTask,
    /// Open new agents in this multiplexer, or `None` to go by where the board was started.
    Agents(Option<String>),
    Open,
    Work,
    Rebase,
    Focus,
    CopyId,
    /// A pack by id, or `None` to let chance choose at each launch.
    Theme(Option<String>),
    AnotherTheme,
    Themes,
    /// Open the settings in `config.json`.
    Settings,
    Mixer,
    Backdrop,
    Mute,
    Notices,
    Inbox,
    Reviews,
    Drawer,
    Help,
    Minimize,
    Zoom,
    Close,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

impl Command {
    /// The key that runs it on the board.
    pub fn key(&self) -> Option<&'static str> {
        Some(match self {
            Self::Find => "/",
            Self::Help => "?",
            Self::Slack => "s",
            Self::Review => "R",
            Self::NewTask => "n",
            Self::Drawer => "d",
            Self::Scan => "g",
            Self::Reload => "r",
            Self::Filters => "F",
            Self::OwnPrs => "a",
            Self::AnotherTheme => "t",
            Self::Backdrop => "v",
            Self::Mute => "m",
            Self::Inbox => "i",
            Self::Reviews => "p",
            _ => return None,
        })
    }

    /// The icon beside the command in the palette, which is the one its button has when it has one.
    pub fn icon(&self) -> IconName {
        match self {
            Self::Scan => IconName::RefreshCw,
            Self::Reload => IconName::RotateCw,
            Self::Find | Self::FindInFiles | Self::Palette => IconName::Search,
            Self::Filters => IconName::Funnel,
            Self::ClearFilters => IconName::FunnelX,
            Self::Order(_) | Self::NextOrder => IconName::ArrowDownWideNarrow,
            Self::OwnPrs | Self::Review | Self::Reviews => IconName::GitPullRequest,
            Self::Slack => IconName::Megaphone,
            Self::NewTask => IconName::Plus,
            Self::Agents(_) => IconName::Bot,
            Self::Open => IconName::ExternalLink,
            Self::Work => IconName::Play,
            Self::Rebase => IconName::GitBranch,
            Self::Focus => IconName::SquareTerminal,
            Self::CopyId => IconName::Copy,
            Self::Theme(_) | Self::Themes => IconName::Palette,
            Self::AnotherTheme => IconName::Shuffle,
            Self::Settings => IconName::Settings,
            Self::Mixer => IconName::SlidersHorizontal,
            Self::Backdrop => IconName::Image,
            Self::Mute => IconName::VolumeX,
            Self::Notices => IconName::Bell,
            Self::Inbox => IconName::Inbox,
            Self::Drawer => IconName::CircleCheck,
            Self::Help => IconName::Keyboard,
            Self::Minimize => IconName::Minus,
            Self::Zoom => IconName::Maximize2,
            Self::Close | Self::Quit => IconName::X,
            Self::Hide | Self::HideOthers => IconName::EyeOff,
            Self::ShowAll => IconName::Eye,
        }
    }
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = board, no_json)]
pub struct Run(pub Command);

/// What the menus say that depends on the board.
#[derive(Clone, PartialEq)]
pub struct Shown {
    filter: String,
    sort: Sort,
    own_prs: bool,
    muted: bool,
    notices: bool,
    inbox: bool,
    reads: bool,
    pane: bool,
    backdrop: bool,
    drawer: bool,
    theme: String,
    pinned: bool,
    packs: Vec<(String, String)>,
    driver: String,
    drivers: Vec<String>,
    driver_saved: bool,
}

impl Shown {
    pub fn of(view: &BoardView) -> Self {
        Self {
            filter: view.filter_label(),
            sort: view.filters.sort,
            own_prs: view.filters.own_prs,
            muted: view.audio.muted(),
            notices: view.notices,
            inbox: view.tab() == Tab::Inbox,
            reads: view.tab() == Tab::Reviews,
            pane: matches!(view.tab(), Tab::Pane(_)),
            backdrop: view.backdrop_on,
            drawer: view.drawer,
            theme: view.pack.as_ref().map(|p| p.manifest.name.clone()).unwrap_or_default(),
            pinned: view.settings.get("pinnedTheme").is_some(),
            packs: view.packs.iter().map(|p| (p.id.clone(), p.manifest.name.clone())).collect(),
            driver: view.board.herdr.driver.clone(),
            drivers: view.board.herdr.drivers.clone(),
            driver_saved: view.board.herdr.saved.is_some(),
        }
    }
}

fn item(name: impl Into<gpui::SharedString>, command: Command) -> MenuItem {
    MenuItem::action(name, Run(command))
}

/// What macOS expects of every app's first menu.
fn system_items() -> [MenuItem; 6] {
    [
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        item("Hide Skeinboard", Command::Hide),
        item("Hide Others", Command::HideOthers),
        item("Show All", Command::ShowAll),
        MenuItem::separator(),
    ]
}

pub fn menus(shown: &Shown) -> Vec<Menu> {
    let either = |on: bool, when_on: &'static str, when_off: &'static str| if on { when_on } else { when_off };
    let mut themes = vec![item("Choose at Random Each Launch", Command::Theme(None)), MenuItem::separator()];
    themes.extend(shown.packs.iter().map(|(id, name)| item(name.clone(), Command::Theme(Some(id.clone())))));
    themes.extend([
        MenuItem::separator(),
        item("Another at Random", Command::AnotherTheme),
        item("Backdrops and Music\u{2026}", Command::Themes),
    ]);
    vec![
        Menu {
            disabled: false,
            name: "Skeinboard".into(),
            items: vec![
                item("Settings\u{2026}", Command::Settings),
                item("Themes\u{2026}", Command::Themes),
                MenuItem::separator(),
            ]
            .into_iter()
            .chain(MAC.then(system_items).into_iter().flatten())
            .chain([item("Quit Skeinboard", Command::Quit)])
            .collect(),
        },
        Menu {
            disabled: false,
            name: "Board".into(),
            items: [
                item("Scan Every Provider", Command::Scan),
                item("Reload", Command::Reload),
                MenuItem::separator(),
                item("Find\u{2026}", Command::Find),
            ]
            .into_iter()
            .chain(shown.pane.then(|| item("Find in Every File\u{2026}", Command::FindInFiles)))
            .chain([
                item("Command Palette\u{2026}", Command::Palette),
                item(
                    match shown.filter.split_once(" \u{b7} ") {
                        Some((_, narrowed)) => format!("Filters\u{2026} ({narrowed})"),
                        None => "Filters\u{2026}".to_string(),
                    },
                    Command::Filters,
                ),
                MenuItem::submenu(Menu {
                    disabled: false,
                    name: format!("Order: {}", shown.sort.label()).into(),
                    items: Sort::ALL.iter().map(|s| item(s.label(), Command::Order(*s))).collect(),
                }),
                item(either(shown.own_prs, "Show Everyone's Tasks", "Show Only My PRs"), Command::OwnPrs),
                item("Clear Filters", Command::ClearFilters),
                MenuItem::separator(),
                item("Ask for Review on Slack\u{2026}", Command::Slack),
                item("New Task\u{2026}", Command::NewTask),
                item("Review PRs\u{2026}", Command::Review),
                MenuItem::separator(),
                MenuItem::submenu(Menu {
                    disabled: false,
                    name: format!("Agents Run In: {}{}", shown.driver, either(shown.driver_saved, "", " (automatic)"))
                        .into(),
                    items: std::iter::once(item("Automatic", Command::Agents(None)))
                        .chain([MenuItem::separator()])
                        .chain(shown.drivers.iter().map(|d| item(d.clone(), Command::Agents(Some(d.clone())))))
                        .collect(),
                }),
            ])
            .collect(),
        },
        Menu {
            disabled: false,
            name: "Task".into(),
            items: vec![
                item("Open in Browser", Command::Open),
                item("Copy ID", Command::CopyId),
                MenuItem::separator(),
                item("Start Work", Command::Work),
                item("Rebase", Command::Rebase),
                item("Focus Agent", Command::Focus),
            ],
        },
        Menu {
            disabled: false,
            name: "View".into(),
            items: vec![
                MenuItem::submenu(Menu {
                    disabled: false,
                    name: format!("Theme: {}{}", shown.theme, either(shown.pinned, "", " (random)")).into(),
                    items: themes,
                }),
                item(either(shown.backdrop, "Hide Backdrop", "Show Backdrop"), Command::Backdrop),
                item(either(shown.muted, "Unmute Sound", "Mute Sound"), Command::Mute),
                item("Sound Mixer\u{2026}", Command::Mixer),
                item(either(shown.notices, "Turn Notifications Off", "Turn Notifications On"), Command::Notices),
                MenuItem::separator(),
                item(either(shown.inbox, "Show Board", "Show Inbox"), Command::Inbox),
                item(either(shown.reads, "Show Main Board", "Show Review Board"), Command::Reviews),
                item(either(shown.drawer, "Hide Done", "Show Done"), Command::Drawer),
            ],
        },
        Menu {
            disabled: false,
            name: "Window".into(),
            items: vec![
                item("Minimize", Command::Minimize),
                item("Zoom", Command::Zoom),
                MenuItem::separator(),
                item("Close", Command::Close),
            ],
        },
        Menu { disabled: false, name: "Help".into(), items: vec![item("Keyboard Shortcuts", Command::Help)] },
    ]
}

/// Every command the menus hold that the board itself runs, with its wording.
/// A submenu's items take the part of its name before the colon. The window's
/// and the app's own commands are left out, and so are the Task menu's, which
/// the palette offers from the card menu instead.
pub fn commands(menus: &[Menu]) -> Vec<(String, Command)> {
    fn walk(items: &[MenuItem], under: Option<&str>, out: &mut Vec<(String, Command)>) {
        for item in items {
            match item {
                MenuItem::Submenu(menu) => walk(&menu.items, menu.name.split(':').next(), out),
                MenuItem::Action { name, action, .. } => {
                    let Some(Run(command)) = action.as_any().downcast_ref::<Run>() else { continue };
                    let skipped = matches!(
                        command,
                        Command::Quit
                            | Command::Hide
                            | Command::HideOthers
                            | Command::ShowAll
                            | Command::Minimize
                            | Command::Zoom
                            | Command::Close
                            | Command::Palette
                    );
                    if !skipped {
                        let label = under.map_or(name.to_string(), |under| format!("{under}: {name}"));
                        out.push((label, command.clone()));
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for menu in menus.iter().filter(|menu| menu.name != "Task") {
        walk(&menu.items, None, &mut out);
    }
    out
}

/// The key context of a terminal, where ctrl belongs to the program running in it.
pub const TERMINAL: &str = "Terminal";

/// The menus' keys.
fn bindings() -> Vec<KeyBinding> {
    let key = |keys: &'static str, command: Command| KeyBinding::new(keys, Run(command), None);
    if MAC {
        return vec![
            key("cmd-q", Command::Quit),
            key("cmd-h", Command::Hide),
            key("alt-cmd-h", Command::HideOthers),
            key("cmd-w", Command::Close),
            key("cmd-m", Command::Minimize),
            key("cmd-,", Command::Settings),
            key("cmd-n", Command::NewTask),
            key("cmd-f", Command::Find),
            key("cmd-shift-f", Command::FindInFiles),
            key("cmd-r", Command::Reload),
            key("shift-cmd-r", Command::Scan),
        ];
    }
    let mut keys = vec![key("ctrl-shift-r", Command::Scan), key("ctrl-shift-f", Command::FindInFiles)];
    for (plain, shifted, command) in [
        ("ctrl-q", "ctrl-shift-q", Command::Quit),
        ("ctrl-w", "ctrl-shift-w", Command::Close),
        ("ctrl-,", "ctrl-shift-,", Command::Settings),
        ("ctrl-n", "ctrl-shift-n", Command::NewTask),
        ("ctrl-f", "ctrl-shift-f", Command::Find),
        ("ctrl-r", "ctrl-shift-r", Command::Reload),
    ] {
        keys.push(key(plain, command.clone()));
        // Later bindings and deeper contexts win, so a terminal keeps ctrl and takes these with shift.
        keys.push(KeyBinding::new(plain, NoAction {}, Some(TERMINAL)));
        keys.push(KeyBinding::new(shifted, Run(command), Some(TERMINAL)));
    }
    keys
}

/// Bind the menus' keys with no menus up.
#[cfg(test)]
pub fn bind(cx: &mut App) {
    cx.bind_keys(bindings());
}

/// Hand the menus to whatever shows them.
fn show(shown: &Shown, view: &Entity<BoardView>, cx: &mut App) {
    if MAC {
        return cx.set_menus(menus(shown));
    }
    show_strip(shown, view, cx);
}

/// Draw the menus along the top of the window, for a system with no menu bar of its own.
pub fn show_strip(shown: &Shown, view: &Entity<BoardView>, cx: &mut App) {
    let owned = menus(shown).into_iter().map(Menu::owned).collect();
    GlobalState::global_mut(cx).set_app_menus(owned);
    let bar = view.update(cx, |view, cx| {
        // The board draws the strip, so it is drawn again once there is one.
        cx.notify();
        view.menu_strip.get_or_insert_with(|| AppMenuBar::new(cx)).clone()
    });
    bar.update(cx, |bar, cx| bar.reload(cx));
}

/// Put the menus up, bind their keys and keep their wording in step with the board.
pub fn install(cx: &mut App, view: &Entity<BoardView>, window: AnyWindowHandle) {
    cx.bind_keys(bindings());

    let board = view.downgrade();
    cx.on_action(move |Run(command): &Run, cx| match command {
        Command::Quit => cx.quit(),
        Command::Hide => cx.hide(),
        Command::HideOthers => cx.hide_other_apps(),
        Command::ShowAll => cx.unhide_other_apps(),
        Command::Minimize => drop(window.update(cx, |_, window, _| window.minimize_window())),
        Command::Zoom => drop(window.update(cx, |_, window, _| window.zoom_window())),
        // An open review closes before the window does.
        Command::Close => {
            if !board.update(cx, |view, cx| view.close_front(cx)).unwrap_or_default() {
                drop(window.update(cx, |_, window, _| window.remove_window()));
            }
        }
        command => drop(board.update(cx, |view, cx| view.run(command.clone(), cx))),
    });

    let mut shown = Shown::of(view.read(cx));
    show(&shown, view, cx);
    cx.observe(view, move |view, cx| {
        let now = Shown::of(view.read(cx));
        if now != shown {
            show(&now, &view, cx);
            shown = now;
        }
    })
    .detach();
}

impl BoardView {
    /// Run a command against the board. The window's and the app's own
    /// commands are handled where the menus are installed.
    pub fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        // An open composer or review prompt keeps the board behind it as it is.
        let free = self.composing.is_none()
            && self.reviewing.is_none()
            && self.renaming.is_none()
            && self.launching.is_none()
            && self.creating.is_none()
            && self.closing.is_none()
            && self.configuring.is_none();
        let task =
            self.selected_task().map(|t| (t.id.clone(), t.prs.iter().chain(&t.issues).find_map(|r| r.url.clone())));
        let on_task =
            matches!(command, Command::Open | Command::Work | Command::Rebase | Command::Focus | Command::CopyId);
        match command {
            Command::Work if !self.chosen.is_empty() => return self.work_chosen(cx),
            Command::Rebase if !self.chosen.is_empty() => return self.rebase_chosen(cx),
            _ => {}
        }
        if on_task && task.is_none() {
            return self.say("no task is selected", cx);
        }
        let (id, url) = task.unwrap_or_default();
        match command {
            Command::Scan => self.run_scan(false, cx),
            Command::Reload => {
                self.reload(cx);
                self.say("reloaded", cx);
            }
            Command::Palette if free => self.open_spotlight(cx),
            Command::Find if free && self.find_in_front(false, cx) => {}
            Command::FindInFiles if free => drop(self.find_in_front(true, cx)),
            Command::Find if free => {
                self.leave_pane(cx);
                self.close_overlays();
                self.filtering = true;
            }
            Command::Filters if free => {
                self.leave_pane(cx);
                let open = !self.filter_menu;
                self.close_overlays();
                self.filter_menu = open;
                self.filter_at = 0;
            }
            Command::ClearFilters => self.clear_filters(),
            Command::Order(sort) => {
                self.filters.sort = sort;
                self.settings.set("sort", Some(sort.label()));
            }
            Command::NextOrder => self.next_sort(),
            Command::OwnPrs => self.toggle_own_prs(),
            Command::Slack if free => {
                self.close_overlays();
                self.open_composer(cx);
            }
            Command::Agents(driver) => return self.choose_agents(driver, cx),
            Command::Review if free => {
                self.close_overlays();
                self.open_review(cx);
            }
            Command::NewTask if free => {
                self.close_overlays();
                self.open_new_task(cx);
            }
            Command::Open => match url {
                Some(url) => cx.open_url(&url),
                None => self.say(format!("{id} has no link"), cx),
            },
            Command::Work => self.spawn_agent(&id, "work", cx),
            Command::Rebase => self.spawn_agent(&id, "rebase", cx),
            Command::Focus => self.focus_agent(&id, cx),
            Command::CopyId => {
                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                self.say(format!("copied {id}"), cx);
            }
            Command::Theme(id) => self.choose_theme(id.as_deref(), cx),
            Command::AnotherTheme => self.cycle_theme(cx),
            Command::Themes if free => {
                self.close_overlays();
                self.picking = true;
            }
            Command::Settings if free => {
                self.close_overlays();
                self.open_config(cx);
            }
            Command::Mixer if free => {
                self.close_overlays();
                self.mixing = true;
            }
            Command::Backdrop => self.toggle_backdrop(),
            Command::Mute => self.toggle_mute(cx),
            Command::Notices => self.toggle_notices(cx),
            Command::Inbox => self.toggle_inbox(cx),
            Command::Reviews => self.toggle_reads(cx),
            Command::Drawer => self.toggle_drawer(),
            Command::Help if free => {
                let open = !self.help;
                self.close_overlays();
                self.help = open;
            }
            _ => {}
        }
        cx.notify();
    }

    /// Choose the multiplexer new agents open in. Agents already running stay where they are.
    pub fn choose_agents(&mut self, driver: Option<String>, cx: &mut Context<Self>) {
        let name = driver.unwrap_or_else(|| "auto".to_string());
        let ok = if name == "auto" {
            "new agents open wherever the board was started".to_string()
        } else {
            format!("new agents open in {name}")
        };
        self.act(ok, cx, move || {
            crate::cli::run(|ops| skbd_ops::agents::choose_mux(ops, Some(name.as_str()).filter(|name| *name != "auto")))
        });
    }

    /// The next multiplexer on offer after the current one.
    pub fn next_agents(&mut self, cx: &mut Context<Self>) {
        let state = &self.board.herdr;
        let at = state.drivers.iter().position(|d| *d == state.driver).unwrap_or(0);
        if let Some(next) = state.drivers.get((at + 1) % state.drivers.len().max(1)).cloned() {
            self.choose_agents(Some(next), cx);
        }
    }

    /// Go from a review to the cards.
    fn leave_pane(&mut self, cx: &mut Context<Self>) {
        if matches!(self.tab(), Tab::Pane(_)) {
            self.turn_to(Tab::Board, cx);
        }
    }

    pub(crate) fn close_overlays(&mut self) {
        self.menu = None;
        self.spotlight = None;
        self.picking = false;
        self.mixing = false;
        self.help = false;
        self.filtering = false;
        self.close_detail();
        self.filter_menu = false;
    }
}

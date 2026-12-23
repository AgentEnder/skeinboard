//! The menus that open at the pointer: a card's, and an agent tab's.
//!
//! The kit draws and steers them. The board says which is wanted, and
//! [`BoardView::tend_menus`] makes the kit's menu to match, since making one
//! needs a window.

use std::rc::Rc;

use gpui::assets::IconName;
use gpui::component::menu::{PopupMenu, PopupMenuItem};
use gpui::{
    AnyElement, Context, DismissEvent, Entity, Focusable, Pixels, Point, SharedString, Subscription, WeakEntity,
    Window, div, prelude::*, px,
};

use crate::card::MONO;
use crate::{BoardView, menu};

type Run = Rc<dyn Fn(&mut BoardView, &mut Context<BoardView>)>;

/// One thing a menu offers. `name` is its test selector.
#[derive(Clone)]
struct Row {
    name: String,
    icon: IconName,
    label: String,
    hint: Option<&'static str>,
    run: Run,
}

/// A row of an open menu, or a menu that opens from one.
enum Line {
    Row(Row),
    Sub(menu::Sub, Vec<Row>),
}

/// Put a row at the end of a menu.
fn with_row(menu: PopupMenu, row: Row, board: &WeakEntity<BoardView>) -> PopupMenu {
    let Row { name, icon, label, hint, run } = row;
    let board = board.clone();
    let drawn = move |_: &mut Window, _: &mut gpui::App| {
        let name = name.clone();
        div()
            .debug_selector(move || name)
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(9.))
            .child(div().flex_1().min_w(px(0.)).truncate().child(SharedString::from(label.clone())))
            .children(hint.map(|hint| div().flex_none().font_family(MONO).text_size(px(10.)).child(hint)))
    };
    menu.item(PopupMenuItem::element(drawn).icon(icon).on_click(move |_, _, cx| {
        board.update(cx, |view, cx| run(view, cx)).ok();
    }))
}

pub struct Popup {
    /// What the menu was made for, so a change of card or tab makes a new one.
    key: String,
    at: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _gone: Subscription,
}

impl BoardView {
    /// The menu that is wanted now: its key, where it opens, its heading and its rows in groups.
    fn wanted_menu(&self, cx: &Context<Self>) -> Option<(String, Point<Pixels>, String, Vec<Vec<Line>>)> {
        if let Some((id, at)) = &self.menu {
            let task = self.task(id)?;
            let row = |item: menu::Item, within: Option<menu::Sub>| {
                let icon = item.action.icon();
                let name = format!("menu-{}", item.label);
                let label = within.map_or(item.label.clone(), |sub| sub.within(&item.label));
                let (id, action) = (id.clone(), item.action);
                let run: Run = Rc::new(move |view, cx| view.run_menu(&id, action.clone(), cx));
                Row { name, icon, label, hint: item.hint, run }
            };
            let line = |entry| match entry {
                menu::Entry::Item(item) => Line::Row(row(item, None)),
                menu::Entry::Sub(sub, items) => {
                    Line::Sub(sub, items.into_iter().map(|item| row(item, Some(sub))).collect())
                }
            };
            let groups = menu::grouped(task, self.can_spawn).into_iter();
            let groups = groups.map(|group| group.into_iter().map(line).collect());
            return Some((format!("card {id}"), *at, task.title.clone(), groups.collect()));
        }
        let (key, at) = self.agent_menu.as_ref()?;
        let tab = self.detail_tabs(cx).into_iter().find(|tab| tab.key == *key)?;
        let rows = self.agent_menu_rows(&tab).into_iter().map(|(what, label)| {
            let run: Run = Rc::new(move |view, cx| view.run_agent_menu(what, cx));
            let icon = match what {
                "end" => IconName::X,
                "resume" => IconName::Play,
                "open" => IconName::SquareTerminal,
                "add" => IconName::Plus,
                _ => IconName::Unplug,
            };
            Line::Row(Row { name: format!("agent-menu-{what}"), icon, label, hint: None, run })
        });
        Some((format!("agent {key}"), *at, tab.label.to_string(), vec![rows.collect()]))
    }

    /// Make the menu that is wanted, and take down one that no longer is.
    pub fn tend_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.wanted_menu(cx);
        let open = self.popup.as_ref().map(|popup| popup.key.as_str());
        if wanted.as_ref().map(|(key, ..)| key.as_str()) == open {
            return;
        }
        let Some((key, at, title, groups)) = wanted else {
            // The keyboard goes back to the board, and from there to whatever had it.
            self.popup = None;
            window.focus(&self.focus.clone(), cx);
            self.refocus = true;
            return;
        };
        let board = cx.entity().downgrade();
        // The kit stops a menu at half the window. This one scrolls only when the window is too short for it.
        let tallest = window.viewport_size().height - px(24.);
        let menu = PopupMenu::build(window, cx, move |mut menu, window, cx| {
            menu = menu.min_w(px(240.)).max_w(px(320.)).max_h(tallest).scrollable(true).label(title);
            for (at, group) in groups.into_iter().enumerate() {
                if at > 0 {
                    menu = menu.separator();
                }
                for line in group {
                    menu = match line {
                        Line::Row(row) => with_row(menu, row, &board),
                        Line::Sub(sub, rows) => {
                            let board = board.clone();
                            let icon = Some(sub.icon().into());
                            menu.submenu_with_icon(icon, sub.label(), window, cx, move |menu, _, _| {
                                let menu = menu.min_w(px(170.)).max_w(px(320.));
                                rows.iter().cloned().fold(menu, |menu, row| with_row(menu, row, &board))
                            })
                        }
                    };
                }
            }
            menu
        });
        menu.focus_handle(cx).focus(window, cx);
        let gone = cx.subscribe_in(&menu, window, |view, _, _: &DismissEvent, _, cx| {
            view.menu = None;
            view.agent_menu = None;
            cx.notify();
        });
        self.popup = Some(Popup { key, at, menu, _gone: gone });
    }

    /// The open menu, kept inside the window whatever point it opened at.
    pub fn popup_layer(&self) -> Option<AnyElement> {
        let popup = self.popup.as_ref()?;
        let placed = gpui::anchored().position(popup.at).snap_to_window_with_margin(px(4.)).child(popup.menu.clone());
        Some(gpui::deferred(placed).with_priority(2).into_any_element())
    }
}

/// Names the board's toast among the kit's notifications, so a new one replaces the last.
struct Toasted;

impl BoardView {
    /// Show the toast as a kit notification, and take it down when its time is up.
    pub fn tend_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::component::WindowExt as _;
        use gpui::component::notification::Notification;

        let wanted = self.toast.as_ref().map(|_| self.toast_seq);
        if wanted == self.toast_up {
            return;
        }
        self.toast_up = wanted;
        let Some(text) = self.toast.clone() else {
            return window.remove_notification::<Toasted>(cx);
        };
        let board = cx.entity().downgrade();
        let line = move |_: &mut Notification, _: &mut Window, _: &mut Context<Notification>| {
            div().debug_selector(|| "toast".to_string()).child(text.clone()).into_any_element()
        };
        let note = Notification::new()
            .id::<Toasted>()
            .autohide(false)
            .placement(gpui::Anchor::BottomRight)
            .content(line)
            .on_click(move |_, _, cx| {
                board
                    .update(cx, |view, cx| {
                        view.toast = None;
                        cx.notify();
                    })
                    .ok();
            });
        window.push_notification(note, cx);
    }
}

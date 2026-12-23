//! The review panes that are open: a tab of the board's window for each.

use gpui::{AppContext as _, Context, Entity, SharedString, Window, div, prelude::*, px};

use super::ReviewPane;
use crate::card::MONO;
use crate::theme::Palette;
use crate::{BoardView, Tab, kit, overlay};

/// The setting that remembers which tasks have a tab.
const OPEN: &str = "panes";

/// Where a pane starts, when that is not where it was left.
#[derive(Default)]
pub struct Start {
    /// The pull request, or the repository of a worktree without one.
    pub subject: Option<String>,
    pub thread: Option<String>,
}

/// One review tab.
pub struct Open {
    task: String,
    start: Start,
    /// Made when the tab first comes to the front.
    pane: Option<Entity<ReviewPane>>,
}

/// The tabs that were open when the board last closed.
pub fn kept(setting: Option<&str>) -> Vec<Open> {
    let tasks = setting.unwrap_or_default().split(',').filter(|task| !task.is_empty());
    tasks.map(|task| Open { task: task.to_string(), start: Start::default(), pane: None }).collect()
}

impl ReviewPane {
    /// Go to the task's card, with its details open.
    pub(super) fn show_task(&self, cx: &mut Context<Self>) {
        let (board, task) = (self.board.clone(), self.task.clone());
        cx.defer(move |cx| {
            board
                .update(cx, |view, cx| {
                    view.turn_to(Tab::Board, cx);
                    view.reveal(&task);
                    view.open_detail(&task, cx);
                })
                .ok();
        });
    }
}

impl BoardView {
    /// Open the review pane of a task, at a comment's thread when one is named.
    /// A pane that is open already comes to the front.
    pub fn open_pane(&mut self, id: &str, thread: Option<String>, cx: &mut Context<Self>) {
        if self.shown_task(id).is_none() {
            return;
        }
        match self.panes.iter_mut().find(|open| open.task == id) {
            Some(Open { pane: Some(pane), .. }) => {
                if let Some(thread) = thread {
                    pane.update(cx, |pane, cx| pane.open_thread(&thread, cx));
                }
            }
            Some(open) => open.start.thread = thread,
            None => {
                self.panes.push(Open { task: id.to_string(), start: Start { thread, subject: None }, pane: None });
                self.keep_panes();
            }
        }
        self.turn_to(Tab::Pane(id.to_string()), cx);
    }

    /// Open the review pane of a task at one of its pull requests.
    pub(crate) fn open_pane_on(&mut self, id: &str, subject: &str, cx: &mut Context<Self>) {
        self.open_pane(id, None, cx);
        match self.panes.iter_mut().find(|open| open.task == id) {
            Some(Open { pane: Some(pane), .. }) => pane.update(cx, |pane, cx| pane.turn_to_subject(subject, cx)),
            Some(open) => open.start.subject = Some(subject.to_string()),
            None => {}
        }
    }

    /// Give a task's tab to another task, which may have one already.
    pub(crate) fn replace_pane(&mut self, id: &str, by: &str) {
        if self.shown_task(by).is_none() || self.panes.iter().any(|open| open.task == by) {
            return;
        }
        if let Some(open) = self.panes.iter_mut().find(|open| open.task == id) {
            *open = Open { task: by.to_string(), start: Start::default(), pane: None };
            self.keep_panes();
        }
    }

    /// Close a review tab. The one beside it comes to the front, and after the
    /// last one the view it was opened from.
    pub fn close_pane(&mut self, id: &str, cx: &mut Context<Self>) {
        let tabs = self.pane_tabs();
        if self.tab() == Tab::Pane(id.to_string()) {
            let at = tabs.iter().position(|tab| tab == id).unwrap_or_default();
            let beside = tabs.get(at + 1).or_else(|| tabs.get(at.checked_sub(1)?)).cloned();
            self.turn_to(beside.map_or(self.came_from.clone(), Tab::Pane), cx);
        }
        self.panes.retain(|open| open.task != id);
        self.keep_panes();
        cx.notify();
    }

    /// Close the review in front. `false` when there is none.
    pub fn close_front(&mut self, cx: &mut Context<Self>) -> bool {
        let Tab::Pane(id) = self.tab() else { return false };
        self.close_pane(&id, cx);
        true
    }

    /// Open a search box in the review in front. `false` when there is none.
    pub(crate) fn find_in_front(&self, everywhere: bool, cx: &mut Context<Self>) -> bool {
        let Tab::Pane(id) = self.tab() else { return false };
        let Some((_, pane)) = self.open_panes().find(|(task, _)| *task == id) else { return false };
        pane.update(cx, |pane, cx| pane.ask_find(everywhere, cx));
        true
    }

    fn keep_panes(&mut self) {
        let tasks: Vec<&str> = self.panes.iter().map(|open| open.task.as_str()).collect();
        self.settings.set(OPEN, Some(&tasks.join(",")).filter(|tasks| !tasks.is_empty()).map(String::as_str));
    }

    /// The tasks with a tab. One that has left the board since keeps its tab only while its pane is open.
    pub(crate) fn pane_tabs(&self) -> Vec<String> {
        let there = self.panes.iter().filter(|open| open.pane.is_some() || self.shown_task(&open.task).is_some());
        there.map(|open| open.task.clone()).collect()
    }

    /// The pane in front, made if this is the first time it is.
    pub(crate) fn front_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<ReviewPane>> {
        let Tab::Pane(id) = self.tab() else { return None };
        let at = self.panes.iter().position(|open| open.task == id)?;
        if self.panes[at].pane.is_none() {
            let card = self.shown_task(&id)?.clone();
            let (board, palette) = (cx.weak_entity(), self.palette);
            let start = std::mem::take(&mut self.panes[at].start);
            self.panes[at].pane = Some(cx.new(|cx| ReviewPane::new(board, card, palette, start, window, cx)));
        }
        self.panes[at].pane.clone()
    }

    fn open_panes(&self) -> impl Iterator<Item = (&str, &Entity<ReviewPane>)> {
        self.panes.iter().filter_map(|open| Some((open.task.as_str(), open.pane.as_ref()?)))
    }

    pub(crate) fn save_panes(&self, cx: &gpui::App) {
        for (_, pane) in self.open_panes() {
            pane.read(cx).save(cx);
        }
    }

    /// Tell every open review pane that the store was read again.
    pub fn tell_panes(&self, cx: &mut Context<Self>) {
        for (id, pane) in self.open_panes() {
            let card = self.shown_task(id).cloned();
            pane.update(cx, |pane, cx| pane.heard(card, cx));
        }
    }

    pub fn dress_panes(&self, cx: &mut Context<Self>) {
        for (_, pane) in self.open_panes() {
            pane.update(cx, |pane, cx| pane.wear(self.palette, cx));
        }
    }

    /// Read a pane's changes again as it comes to the front.
    pub(crate) fn freshen_pane(&self, id: &str, cx: &mut Context<Self>) {
        if let Some((_, pane)) = self.open_panes().find(|(task, _)| *task == id) {
            pane.update(cx, |pane, cx| pane.load(cx));
        }
    }

    /// The tab of one open review. It narrows as others join it.
    pub(crate) fn pane_tab(&self, id: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let on = self.tab() == Tab::Pane(id.to_string());
        let card = self.shown_task(id);
        let title = card.map(|card| card.title.clone()).unwrap_or_else(|| id.to_string());
        let pr = card.and_then(|card| card.prs.first());
        let pr = pr.map(|pr| pr.label.rsplit('/').next().unwrap_or(&pr.label).to_string());
        let (go, close, middle) = (id.to_string(), id.to_string(), id.to_string());
        let (tab, shut) = (format!("tab-{id}"), format!("shut-{id}"));
        let about = pr.as_ref().map_or(title.clone(), |pr| format!("{pr}  {title}"));
        let mark = self.tab_mark(on);
        let (strong, quiet) = p.strip_inks();
        div()
            .relative()
            .flex()
            .items_center()
            .h_full()
            .min_w(px(84.))
            .max_w(px(230.))
            .border_l_1()
            .border_color(p.line)
            .on_mouse_down(gpui::MouseButton::Middle, cx.listener(move |view, _, _, cx| view.close_pane(&middle, cx)))
            .child(
                kit::button(SharedString::from(tab.clone()))
                    .debug_selector(move || tab)
                    .flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(12.))
                    .text_size(px(12.))
                    .text_color(if on { strong } else { quiet })
                    .cursor_pointer()
                    .hover(move |tab| tab.text_color(strong))
                    .tooltip(overlay::tip(about))
                    .children(pr.map(|pr| div().flex_none().font_family(MONO).child(SharedString::from(pr))))
                    .child(div().min_w(px(0.)).truncate().child(SharedString::from(title)))
                    .on_click(cx.listener(move |view, _, _, cx| view.turn_to(Tab::Pane(go.clone()), cx))),
            )
            .child(
                kit::button(SharedString::from(shut.clone()))
                    .debug_selector(move || shut)
                    .flex_none()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(10.))
                    .text_color(if p.strip.is_some() { quiet } else { p.ink_faint })
                    .cursor_pointer()
                    .hover(move |close| close.text_color(strong))
                    .child(kit::sign(gpui::assets::IconName::X, 12.))
                    .on_click(cx.listener(move |view, _, _, cx| view.close_pane(&close, cx))),
            )
            .children(mark)
    }
}

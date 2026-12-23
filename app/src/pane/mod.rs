//! The review pane: one task's changes in a tab of the board, with a file tree, the
//! source and the talk about it side by side.

mod complete;
mod find;
mod gutter;
mod load;
mod mention;
pub(crate) mod open;
mod pick;
#[cfg(all(feature = "pictures", unix))]
pub mod pictures;
mod post;
mod read;
mod renamed;
mod source;
mod stack;
mod talk;
#[cfg(all(test, unix))]
mod tests;
mod tree;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::assets::IconName;
use gpui::component::input::{InputEvent, TextareaState};
use gpui::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui::component::resizable::{h_resizable, resizable_panel};
use gpui::component::scroll::ScrollableElement as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyDownEvent, ListAlignment, ListState,
    SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px,
};
use serde::{Deserialize, Serialize};
use skbd_ops::changes::{self, Subject, Version};
use skbd_ops::comments::{self, Comment, Place, Side, Spot};
use skbd_ops::thread::Entry;
use skbd_worktrees::changes::Kind;

use crate::BoardView;
use crate::card::MONO;
use crate::cli::{self, Done};
use crate::kit::{self, Label};
use crate::menubar::{Command, Run};
use crate::model::Task;
use crate::overlay::tip;
use crate::theme::{CLEAR, Palette, mix};
use crate::throb::Face;

use load::{Reading, Want};
use source::{Shown, Writing};
use tree::{Row, What};

/// Where the pane is, or was: a file, a line of it, and the thread that is open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stop {
    pub path: Option<String>,
    pub side: Side,
    pub line: Option<usize>,
    pub thread: Option<String>,
}

/// What a closed pane comes back to.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Saved {
    subject: Option<String>,
    /// The pushed changes were showing.
    pushed: Option<bool>,
    here: Stop,
    split: bool,
    wrap: bool,
    /// The folders opened or shut by hand.
    folders: HashMap<String, bool>,
    /// What was typed and not sent.
    writing: Vec<source::Kept>,
    say: String,
}

/// The files kept ready beside the one on screen.
const MOST_PAGES: usize = 12;

pub struct ReviewPane {
    board: WeakEntity<BoardView>,
    task: String,
    /// The task as the board last read it.
    card: Option<Task>,
    palette: Palette,
    pub(crate) focus: FocusHandle,
    subject: Option<String>,
    version: Option<Version>,
    reading: Option<Reading>,
    loading: bool,
    /// Something changed while a reading was under way, so another follows.
    again: bool,
    /// GitHub is being read.
    fetching: bool,
    fetched: Option<std::time::SystemTime>,
    here: Stop,
    back: Vec<Stop>,
    forward: Vec<Stop>,
    pages: Vec<Shown>,
    split: bool,
    /// Long lines go on below instead of off the side.
    wrap: bool,
    /// The folders opened or shut by hand.
    folders: HashMap<String, bool>,
    /// The files with nothing left to read.
    read: HashSet<String>,
    /// How often something was marked as read.
    marked: usize,
    /// The tree holds only the files with open comments.
    commented: bool,
    rows: Vec<Row>,
    tree_scroll: UniformListScrollHandle,
    source: source::Pointer,
    find: find::Find,
    writing: Vec<Writing>,
    given: usize,
    /// A box that had the keyboard may be gone, so the pane takes it back.
    left_box: bool,
    /// The box a message to the agent is typed in.
    say: Entity<TextareaState>,
    said: Vec<Entry>,
    /// The lines of the chat, oldest first, and the list that draws them.
    talk: Vec<talk::Line>,
    talk_list: ListState,
    said_at: Option<std::time::Instant>,
    /// Long messages that are shown whole.
    whole: HashSet<String>,
    /// The threads folded or unfolded by hand.
    folds: HashMap<String, bool>,
    /// The threads that show the code they were written on.
    originals: HashSet<String>,
    /// The buttons whose work is under way, by name.
    doing: HashSet<String>,
    failure: Option<String>,
    sheet: Option<post::Sheet>,
    /// The list that is open under the header.
    dropped: Option<stack::Drop>,
    /// The files that fit the path being typed.
    offer: Option<complete::Offer>,
    _heard: Vec<Subscription>,
}

impl ReviewPane {
    pub fn new(
        board: WeakEntity<BoardView>,
        card: Task,
        palette: Palette,
        from: open::Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let task = card.id.clone();
        let saved = comments::read(&cli::store_dir(), &task).map(|book| book.pane).unwrap_or_default();
        let mut saved: Saved = serde_json::from_value(saved).unwrap_or_default();
        if from.subject.is_some() && from.subject != saved.subject {
            // The place that was kept is in another pull request.
            (saved.subject, saved.pushed, saved.here) = (from.subject, None, Stop::default());
        }
        let say = cx.new(|cx| {
            let state = TextareaState::new(window, cx).auto_grow(1, 8).placeholder("message the agent");
            state.default_value(saved.say.clone())
        });
        let heard = cx.subscribe_in(&say, window, |pane, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { secondary: true, .. } => pane.say(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let completes = Self::completes(&say, window, cx);
        let gone = cx.on_release(|pane, cx| pane.save(cx));
        let quits = cx.on_app_quit(|pane, cx| {
            pane.save(cx);
            async {}
        });
        let mut pane = Self {
            board,
            said: load::general(&task, false),
            talk: Vec::new(),
            talk_list: ListState::new(0, ListAlignment::Bottom, px(800.)),
            task,
            card: Some(card),
            palette,
            focus: cx.focus_handle(),
            subject: saved.subject,
            version: saved.pushed.map(|pushed| if pushed { Version::Pushed } else { Version::Local }),
            reading: None,
            loading: false,
            again: false,
            fetching: false,
            fetched: None,
            here: saved.here,
            back: Vec::new(),
            forward: Vec::new(),
            pages: Vec::new(),
            split: saved.split,
            wrap: saved.wrap,
            folders: saved.folders,
            read: HashSet::new(),
            marked: 0,
            commented: false,
            rows: Vec::new(),
            tree_scroll: UniformListScrollHandle::new(),
            source: source::Pointer::default(),
            find: find::Find::new(window, cx),
            writing: Vec::new(),
            given: 0,
            left_box: false,
            say,
            said_at: None,
            whole: HashSet::new(),
            folds: HashMap::new(),
            originals: HashSet::new(),
            doing: HashSet::new(),
            failure: None,
            sheet: None,
            dropped: None,
            offer: None,
            _heard: vec![heard, completes, gone, quits],
        };
        for kept in saved.writing {
            pane.write(kept, false, window, cx);
        }
        if from.thread.is_some() {
            pane.here.thread = from.thread;
        }
        pane.load(cx);
        pane.hear_said(cx);
        #[cfg(not(any(test, feature = "pictures")))]
        pane.watch(window, cx);
        pane
    }

    // --- reading ------------------------------------------------------------

    /// Look at the worktree again every so often: closely while an agent is at work in it.
    #[cfg(not(any(test, feature = "pictures")))]
    fn watch(&mut self, window: &Window, cx: &mut Context<Self>) {
        let own = window.window_handle();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(busy) = this.read_with(cx, |pane, _| pane.busy()) else { return };
                let active = own.update(cx, |_, window, _| window.is_window_active()).unwrap_or(false);
                let front = this.read_with(cx, |pane, cx| pane.in_front(cx)).unwrap_or(false);
                let pace = match (front, busy, active) {
                    (true, true, _) => 1500,
                    (true, false, true) => 5000,
                    _ => 20_000,
                };
                cx.background_executor().timer(Duration::from_millis(pace)).await;
                if this.update(cx, |pane, cx| pane.load(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    #[cfg(not(any(test, feature = "pictures")))]
    fn in_front(&self, cx: &App) -> bool {
        self.board.read_with(cx, |view, _| view.tab() == crate::Tab::Pane(self.task.clone())).unwrap_or(false)
    }

    /// Whether an agent of the task is in the middle of a turn.
    pub(crate) fn busy(&self) -> bool {
        self.card.iter().flat_map(|card| &card.agents).any(|agent| agent.status.as_deref() == Some("working"))
    }

    /// Read git and the store again, off the UI thread.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.again = true;
            return;
        }
        self.loading = true;
        let want = Want {
            task: self.task.clone(),
            subject: self.subject.clone(),
            version: self.version,
            marked: self.marked,
            had: self.reading.as_ref().and_then(|reading| Some(reading.look.as_ref()?.changes.clone())),
        };
        cx.spawn(async move |this, cx| {
            let asked = want.clone();
            let got = cx.background_executor().spawn(async move { load::read(&asked) }).await;
            this.update(cx, |pane, cx| {
                pane.loading = false;
                // A reading of something else than what is wanted now is dropped.
                let stale = (&pane.subject, pane.version, pane.marked) != (&want.subject, want.version, want.marked);
                if !stale {
                    pane.take(got, cx);
                }
                if std::mem::take(&mut pane.again) || stale {
                    pane.load(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn take(&mut self, got: Done<Reading>, cx: &mut Context<Self>) {
        let reading = match got {
            Ok(reading) => reading,
            Err(failure) => {
                self.failure = Some(failure.text);
                return cx.notify();
            }
        };
        let first = self.reading.is_none();
        let other = self.subject.as_ref() != Some(&reading.subject().key());
        self.subject = Some(reading.subject().key());
        self.version = Some(reading.version);
        let swept = reading.swept;
        self.reading = Some(reading);
        self.lay_tree();
        let stands = |pane: &Self, path: &str| pane.known(path).is_some();
        if self.here.path.as_deref().is_none_or(|path| first && !stands(self, path)) {
            self.here.path = self.reading.as_ref().and_then(|reading| {
                let order = tree::in_order(reading.files());
                order.iter().find(|path| !self.read.contains(*path)).or(order.first()).cloned()
            });
            self.here.line = None;
        }
        if first {
            // A pane left somewhere else in the thread's file goes back there.
            if let Some(thread) = self.here.thread.clone().filter(|_| self.here.line.is_none()) {
                let line = self.stop_at(&thread);
                self.here = Stop { path: line.path.or(self.here.path.take()), ..line };
            }
            self.arrive(cx);
        } else {
            self.freshen(cx);
        }
        // Another sweep has read GitHub since, or nothing has been fetched yet.
        if first || other || (swept != self.fetched && !self.fetching) {
            self.fetched = swept;
            self.refresh(cx);
        }
        cx.notify();
    }

    /// The files the tree knows, with how each changed.
    fn known(&self, path: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.path == path && matches!(row.what, What::File(_)))
    }

    fn lay_tree(&mut self) {
        let Some(reading) = &self.reading else { return };
        self.read = reading.read_files();
        if self.commented {
            let on = self.with_comments();
            let files: Vec<_> = reading.files().iter().filter(|file| on.contains(&file.path)).cloned().collect();
            self.rows = tree::rows(&files, &on.into_iter().collect::<Vec<_>>(), &self.folders, &self.read);
            return;
        }
        let mut others: Vec<String> = reading
            .look
            .iter()
            .flat_map(|look| reading.comments().filter_map(|c| look.spots.get(&c.id).map(|(path, _)| path.clone())))
            .collect();
        others.extend(self.here.path.clone());
        self.rows = tree::rows(reading.files(), &others, &self.folders, &self.read);
        // A folder that is as it would be by itself goes on to open and shut by itself.
        let rows = &self.rows;
        self.folders.retain(|path, open| rows.iter().find(|row| row.path == *path).is_none_or(|row| *open == row.read));
    }

    /// The files with a comment that is still open.
    fn with_comments(&self) -> HashSet<String> {
        let Some(reading) = &self.reading else { return HashSet::new() };
        let open = reading.comments().filter(|c| !c.resolved() && !c.place.folder && !c.place.path.is_empty());
        open.map(|comment| {
            let spotted = reading.look.as_ref().and_then(|look| look.spots.get(&comment.id));
            spotted.map_or(&comment.place.path, |(path, _)| path).clone()
        })
        .collect()
    }

    fn show_commented(&mut self, on: bool, cx: &mut Context<Self>) {
        self.commented = on;
        self.lay_tree();
        self.tree_scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    /// Fetch the pull request and its threads, then read what came of it.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.on().filter(|subject| subject.pr.is_some()).cloned() else { return };
        self.fetching = true;
        cx.spawn(async move |this, cx| {
            let job = move || cli::run(|ops| load::refresh(ops, &subject));
            let done = cx.background_executor().spawn(async move { job() }).await;
            this.update(cx, |pane, cx| {
                pane.fetching = false;
                if let Err(failure) = done {
                    pane.failure = Some(failure.text);
                }
                pane.load(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Read what was said in the agents' sessions, which can take a while.
    fn hear_said(&mut self, cx: &mut Context<Self>) {
        let soon = self.said_at.is_some_and(|at| at.elapsed() < Duration::from_secs(4));
        if cfg!(feature = "pictures") || soon || (cfg!(test) && std::env::var_os("SKBD_CLAUDE_PROJECTS").is_none()) {
            return;
        }
        self.said_at = Some(std::time::Instant::now());
        let task = self.task.clone();
        cx.spawn(async move |this, cx| {
            let said = cx.background_executor().spawn(async move { load::general(&task, true) }).await;
            this.update(cx, |pane, cx| {
                if pane.said != said {
                    pane.said = said;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The board has read the store again.
    pub fn heard(&mut self, card: Option<Task>, cx: &mut Context<Self>) {
        if card.is_some() {
            self.card = card;
        }
        self.load(cx);
        self.hear_said(cx);
        cx.notify();
    }

    pub fn wear(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    /// Keep where the pane is, and what is typed in it.
    pub(crate) fn save(&self, cx: &App) {
        let mut here = self.here.clone();
        if let Some((side, line)) = self.top(cx) {
            (here.side, here.line) = (side, Some(line));
        }
        let saved = Saved {
            subject: self.subject.clone(),
            pushed: self.version.map(|version| version == Version::Pushed),
            here,
            split: self.split,
            wrap: self.wrap,
            folders: self.folders.clone(),
            writing: self.writing.iter().filter(|w| !w.blank(cx)).map(|w| w.keep(cx)).collect(),
            say: self.say.read(cx).value().to_string(),
        };
        let Ok(saved) = serde_json::to_value(saved) else { return };
        let kept = comments::change(&cli::store_dir(), &self.task, |book| {
            book.pane = saved;
            Ok(())
        });
        if let Err(err) = kept {
            cli::log("error", &format!("the review pane of {} was not kept: {err:#}", self.task));
        }
    }

    // --- what is open -------------------------------------------------------

    /// What is being read.
    pub(crate) fn on(&self) -> Option<&Subject> {
        self.reading.as_ref().map(Reading::subject)
    }

    fn comment(&self, id: &str) -> Option<&Comment> {
        self.reading.as_ref()?.book.find(id)
    }

    /// Where a comment's thread is.
    fn stop_at(&self, id: &str) -> Stop {
        let thread = Some(id.to_string());
        let spotted = self.reading.as_ref().and_then(|reading| reading.look.as_ref()?.spots.get(id));
        let side = self.comment(id).map(|comment| comment.place.side).unwrap_or_default();
        match spotted {
            Some((path, Spot::Same { lines } | Spot::Changed { lines })) => {
                Stop { path: Some(path.clone()), side, line: Some(lines.0), thread }
            }
            Some((path, _)) => Stop { path: Some(path.clone()), side, line: None, thread },
            None => Stop { thread, ..Stop::default() },
        }
    }

    /// Go somewhere, so that back returns here.
    pub fn go(&mut self, to: Stop, cx: &mut Context<Self>) {
        // A folder's thread has no file, so the source stays where it is.
        let to = Stop { path: to.path.or_else(|| self.here.path.clone()), ..to };
        let left = self.standing(cx);
        if to != left && to != self.here {
            self.back.push(left);
            self.forward.clear();
            self.here = to;
        }
        self.arrive(cx);
    }

    /// Where the pane is now, with the line at the top of the source.
    fn standing(&self, cx: &App) -> Stop {
        let mut here = self.here.clone();
        if let Some((side, line)) = self.top(cx) {
            (here.side, here.line) = (side, Some(line));
        }
        here
    }

    pub fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let left = self.standing(cx);
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        let Some(stop) = from.pop() else { return };
        to.push(left);
        self.here = stop;
        self.arrive(cx);
    }

    /// Show the place the pane is at.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.here.thread.clone() {
            self.folds.insert(thread.clone(), false);
            self.read_thread(&thread, cx);
        }
        self.lay_tree();
        if let Some(path) = self.here.path.clone() {
            let line = self.here.line.map(|line| (self.here.side, line));
            self.show_page(&path, line, cx);
            if let Some(at) = self.rows.iter().position(|row| row.path == path) {
                self.tree_scroll.scroll_to_item(at, gpui::ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    pub fn open_file(&mut self, path: &str, line: Option<usize>, cx: &mut Context<Self>) {
        let thread = None;
        self.go(Stop { path: Some(path.to_string()), side: Side::New, line, thread }, cx);
    }

    pub fn open_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        self.go(self.stop_at(id), cx);
    }

    /// The next or the last file in the tree's order.
    fn turn(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let mut order = tree::in_order(reading.files());
        if self.commented {
            let on = self.with_comments();
            order.retain(|path| on.contains(path));
        }
        let at = order.iter().position(|path| Some(path) == self.here.path.as_ref());
        let next = at.map_or(0, |at| (at as i32 + by).max(0) as usize);
        if let Some(path) = order.get(next).filter(|_| at != Some(next)).cloned() {
            self.open_file(&path, None, cx);
        }
    }

    fn turn_to(&mut self, version: Version, cx: &mut Context<Self>) {
        if self.version == Some(version) {
            return;
        }
        self.version = Some(version);
        self.pages.clear();
        self.source = source::Pointer::default();
        self.load(cx);
        cx.notify();
    }

    pub(super) fn turn_to_subject(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.subject.as_deref() == Some(key) {
            return;
        }
        (self.subject, self.version, self.reading) = (Some(key.to_string()), None, None);
        (self.here, self.back, self.forward) = Default::default();
        self.pages.clear();
        self.sheet = None;
        self.load(cx);
        cx.notify();
    }

    // --- acting -------------------------------------------------------------

    /// Do something off the UI thread, with the button that asked for it shown at work.
    fn act<T: Send + 'static>(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Done<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if !self.doing.insert(name.to_string()) {
            return;
        }
        self.failure = None;
        cx.notify();
        let name = name.to_string();
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async move { cli::guarded(job) }).await;
            this.update(cx, |pane, cx| {
                pane.doing.remove(&name);
                match done {
                    Ok(made) => then(pane, made, cx),
                    Err(failure) => pane.failure = Some(failure.text),
                }
                pane.load(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Send the agents what waits for them.
    fn send(&mut self, cx: &mut Context<Self>) {
        let task = self.task.clone();
        self.act("send", cx, move || cli::run(|ops| comments::send(ops, &task)), |_, _, _| {});
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        let job = move || cli::run(|ops| changes::push(ops, &subject));
        self.act("push", cx, job, |pane, _, cx| pane.refresh(cx));
    }

    fn mark_ready(&mut self, cx: &mut Context<Self>) {
        let Some(pr) = self.on().and_then(|subject| subject.pr.clone()) else { return };
        let task = self.task.clone();
        let job = move || cli::run(|ops| skbd_ops::github::ready(ops, &task, Some(&pr.r#ref)));
        self.act("ready", cx, job, |_, _, _| {});
    }

    fn turn_agent(&mut self, on: bool, cx: &mut Context<Self>) {
        let task = self.task.clone();
        let job = move || {
            cli::run(|ops| {
                comments::set_agent(ops, &task, on)?;
                if on { comments::send(ops, &task).map(drop) } else { Ok(()) }
            })
        };
        self.act("agent", cx, job, |_, _, _| {});
    }

    // --- keys ---------------------------------------------------------------

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let held = crate::keys::held(&stroke.modifiers);
        // With shift the brackets change the tab.
        let steps = held && !stroke.modifiers.shift;
        match stroke.key.as_str() {
            "[" | "left" if steps => return self.step(true, cx),
            "]" | "right" if steps => return self.step(false, cx),
            _ => {}
        }
        if stroke.key == "escape" && self.leave_reply(window, cx) {
            return cx.stop_propagation();
        }
        if stroke.key == "escape" && self.leave_find(window, cx) {
            return cx.stop_propagation();
        }
        if held && stroke.key == "g" && self.find.open {
            self.find_next(!stroke.modifiers.shift, cx);
            return cx.stop_propagation();
        }
        if self.typing(window, cx) || held {
            return;
        }
        match stroke.key.as_str() {
            "up" if stroke.modifiers.alt => return self.climb(true, false, cx),
            "down" if stroke.modifiers.alt => return self.climb(false, false, cx),
            _ => {}
        }
        match stroke.key_char.as_deref().unwrap_or(&stroke.key) {
            "escape" if self.dropped.take().is_some() => cx.notify(),
            "escape" => self.escape(cx),
            "j" => self.turn(1, cx),
            "k" => self.turn(-1, cx),
            "n" => self.next_change(true, cx),
            "p" => self.next_change(false, cx),
            "/" => self.ask_find(false, cx),
            "r" => self.turn_read(cx),
            "w" => self.turn_wrap(cx),
            "c" => self.comment_on_picked(false, window, cx),
            "e" => self.comment_on_picked(true, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Give the pane its keys back from a reply's box. What is typed there stays.
    fn leave_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let on = self.writing.iter().any(|w| matches!(w.kind, source::Kind::Reply(_)) && w.typing(window, cx));
        if on {
            window.focus(&self.focus.clone(), cx);
            cx.notify();
        }
        on
    }

    /// Whether a text box has the keyboard.
    fn typing(&self, window: &Window, cx: &App) -> bool {
        let sheet = self.sheet.as_ref().map(|sheet| sheet.boxes()).unwrap_or_default();
        let boxes = self.writing.iter().flat_map(Writing::boxes).chain([self.say.clone()]).chain(sheet);
        self.find.typing(window, cx)
            || boxes.into_iter().any(|state| state.read(cx).focus_handle(cx).is_focused(window))
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        let left = self.leave_sheet(cx) || self.unpick(cx) || self.close_search(cx) || self.close_find(cx);
        if !left && self.here.thread.is_some() {
            self.here.thread = None;
        }
        cx.notify();
    }

    /// A menu command run while the pane has the keyboard.
    fn command(&mut self, run: &Run, _: &mut Window, cx: &mut Context<Self>) {
        match run.0 {
            Command::Reload | Command::Scan => {
                self.refresh(cx);
                self.load(cx);
            }
            Command::Find => self.ask_find(false, cx),
            Command::FindInFiles => self.ask_find(true, cx),
            // This is about the cards.
            Command::Filters => {}
            _ => cx.propagate(),
        }
    }

    // --- pieces -------------------------------------------------------------

    /// A button like the board's own.
    fn button(&self, name: &str, label: impl Into<Label>) -> gpui::base::Button {
        let p = self.palette;
        let id = format!("pane-{name}");
        let selector = id.clone();
        let face = Face::busy_if(self.doing.contains(name));
        let button = kit::button(SharedString::from(id))
            .debug_selector(move || selector)
            .relative()
            .flex_none()
            .px(px(9.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.line)
            .bg(p.card)
            .font_family(MONO)
            .text_size(px(11.))
            .text_color(p.ink_dim)
            .cursor_pointer();
        let button = if face == Face::Words { button.hover(|b| b.text_color(p.ink).bg(p.card_hi)) } else { button };
        face.on(button.child(label.into().draw().relative()), p.ink)
    }

    /// The button that does the likeliest thing.
    fn gold(&self, name: &str, label: impl Into<Label>) -> gpui::base::Button {
        let p = self.palette;
        self.button(name, label).border_color(p.accent).bg(mix(p.accent, p.card, 0.16)).text_color(p.accent_lt)
    }

    /// A small word that can be pressed.
    fn word(&self, name: &str, label: impl Into<Label>) -> gpui::base::Button {
        let p = self.palette;
        let id = format!("pane-{name}");
        let selector = id.clone();
        let face = Face::busy_if(self.doing.contains(name));
        let button = kit::button(SharedString::from(id))
            .debug_selector(move || selector)
            .flex_none()
            .text_size(px(11.))
            .text_color(p.ink_dim)
            .cursor_pointer();
        let button = if face == Face::Words { button.hover(|b| b.text_color(p.accent_lt)) } else { button };
        face.on(button.child(label.into().draw()), p.ink_dim)
    }

    /// A small icon that can be pressed.
    fn sign(&self, name: &str, icon: IconName) -> gpui::base::Button {
        self.word(name, (icon, "")).flex().items_center()
    }

    fn chip(&self, text: impl Into<Label>, color: gpui::Rgba) -> gpui::Div {
        div()
            .flex_none()
            .px(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(mix(color, CLEAR, 0.45))
            .text_size(px(10.))
            .text_color(color)
            .child(text.into().draw())
    }

    /// The bar over a column. All three have one height, so their lines meet.
    fn column_bar(&self, name: &str) -> gpui::Div {
        let p = self.palette;
        let selector = format!("bar-{name}");
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(36.))
            .px(px(12.))
            .border_b_1()
            .border_color(p.line)
            .text_size(px(12.))
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .h(px(42.))
            .border_b_1()
            .border_color(p.line)
            .bg(p.panel);
        let Some(reading) = &self.reading else {
            return bar.child(crate::throb::spinner(p.ink_dim)).children(self.stack_view(cx)).into_any_element();
        };
        let subject = reading.subject();
        let stack = self.stack_view(cx);
        let names = reading.subjects.iter().map(|one| {
            let key = one.key();
            if key == subject.key() {
                return self.subject_view(one, cx);
            }
            self.word(&format!("on-{key}"), one.name())
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(p.ink_faint)
                .on_click(cx.listener(move |pane, _, _, cx| pane.turn_to_subject(&key, cx)))
                .into_any_element()
        });
        let title = subject.pr.as_ref().and_then(|pr| pr.title.clone());
        let title = title.or_else(|| self.card.as_ref().map(|card| card.title.clone())).unwrap_or_default();
        let title = div().truncate().text_size(px(12.)).text_color(p.ink_dim).child(SharedString::from(title));
        let bar = bar.children(stack).children(names).child(title.flex_1().min_w(px(0.)));
        bar.children(self.fetching.then(|| crate::throb::spinner(p.ink_faint)))
            .child(self.versions(reading, cx))
            .children(self.how_it_stands(reading, cx))
            .children(self.main_action(subject, cx))
            .into_any_element()
    }

    /// Back and forward through the files, lines and threads visited.
    fn steps(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let step = |name: &str, icon: IconName, keys: &str, there: bool| {
            self.sign(name, icon)
                .px(px(4.))
                .py(px(3.))
                .text_color(if there { p.ink } else { mix(p.ink_faint, CLEAR, 0.5) })
                .tooltip(tip(crate::keys::shown(keys)))
        };
        div()
            .flex()
            .flex_none()
            .child(
                step("back", IconName::ChevronLeft, "back (\u{2318}[)", !self.back.is_empty())
                    .on_click(cx.listener(|pane, _, _, cx| pane.step(true, cx))),
            )
            .child(
                step("forward", IconName::ChevronRight, "forward (\u{2318}])", !self.forward.is_empty())
                    .on_click(cx.listener(|pane, _, _, cx| pane.step(false, cx))),
            )
    }

    /// The switch between the pushed changes and the local ones.
    fn versions(&self, reading: &Reading, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let subject = reading.subject();
        let one = |version: Version, name: &'static str, label: &'static str, there: bool| {
            let on = reading.version == version;
            self.word(name, label)
                .px(px(8.))
                .py(px(3.))
                .rounded(px(5.))
                .text_color(match (on, there) {
                    (true, _) => p.ink,
                    (_, true) => p.ink_dim,
                    _ => mix(p.ink_faint, CLEAR, 0.5),
                })
                .when(on, |word| word.bg(p.card_hi))
                .when(there, |word| word.on_click(cx.listener(move |pane, _, _, cx| pane.turn_to(version, cx))))
        };
        div()
            .flex()
            .flex_none()
            .p(px(2.))
            .rounded(px(7.))
            .border_1()
            .border_color(p.line)
            .child(one(Version::Pushed, "pushed", "pushed changes", subject.pr.is_some()))
            .child(one(Version::Local, "local", "local changes", subject.place.worktree.is_some()))
            .into_any_element()
    }

    /// How far the worktree is ahead of what is pushed or behind it, and the button that pushes.
    fn how_it_stands(&self, reading: &Reading, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let (subject, standing) = (reading.subject(), &reading.standing);
        subject.place.worktree.as_ref()?;
        let ahead = standing.unpushed.len();
        let mut counts: Vec<(IconName, usize)> = Vec::new();
        if ahead > 0 {
            counts.push((IconName::ArrowUp, ahead));
        }
        if standing.behind > 0 {
            counts.push((IconName::ArrowDown, standing.behind));
        }
        if standing.dirty > 0 {
            counts.push((IconName::Pencil, standing.dirty));
        }
        let count = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let mut about = vec![
            format!("{} not pushed", count(ahead, "commit", "commits")),
            format!("{} behind the pull request", count(standing.behind, "commit", "commits")),
            format!("{} with uncommitted edits", count(standing.dirty, "file", "files")),
        ];
        about.extend(
            standing
                .unpushed
                .iter()
                .take(12)
                .map(|commit| format!("{}  {}", commit.sha.get(..8).unwrap_or(&commit.sha), commit.subject)),
        );
        if counts.is_empty() {
            return None;
        }
        let pushes = subject.pr.is_some() && ahead > 0 && subject.takes_a_push();
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("pane-standing")
                        .debug_selector(|| "pane-standing".to_string())
                        .flex()
                        .gap(px(7.))
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(p.mine)
                        .children(counts.into_iter().map(|(icon, count)| kit::marked(icon, count.to_string())))
                        .tooltip(tip(about.join("\n"))),
                )
                .children(pushes.then(|| {
                    self.button("push", (IconName::ArrowUpFromLine, "push"))
                        .on_click(cx.listener(|pane, _, _, cx| pane.push(cx)))
                }))
                .into_any_element(),
        )
    }

    fn main_action(&self, subject: &Subject, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(pr) = &subject.pr else {
            let create = cx.listener(|pane, _, window, cx| pane.open_new_pr(window, cx));
            return vec![
                self.gold("create-pr", (IconName::GitPullRequestCreate, "create PR"))
                    .on_click(create)
                    .into_any_element(),
            ];
        };
        let mut out = Vec::new();
        if pr.state.as_deref() == Some("draft") && !pr.theirs {
            let ready = cx.listener(|pane, _, _, cx| pane.mark_ready(cx));
            out.push(self.button("ready", "mark ready").on_click(ready).into_any_element());
        }
        let count = self.reading.as_ref().map_or(0, |reading| reading.comments().filter(|c| c.pending()).count());
        let label = if count == 0 { "post review".to_string() } else { format!("post review ({count})") };
        let post = cx.listener(|pane, _, window, cx| pane.open_last_look(window, cx));
        let button = if count > 0 || pr.theirs { self.gold("post", label) } else { self.button("post", label) };
        out.push(button.on_click(post).into_any_element());
        out
    }

    fn tree_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let files = self.reading.as_ref().map_or(0, |reading| reading.files().len());
        let heading = if files == 1 { "1 file".to_string() } else { format!("{files} files") };
        let commented = self.with_comments().len();
        let choices = [("all-files", heading, false), ("commented", format!("{commented} with comments"), true)];
        let choices = choices.into_iter().map(|(name, label, on)| {
            self.word(name, label)
                .when(!on && !self.read.is_empty(), |word| word.tooltip(tip(format!("{} read", self.read.len()))))
                .text_color(if self.commented == on { p.accent_lt } else { p.ink_faint })
                .on_click(cx.listener(move |pane, _, _, cx| pane.show_commented(on, cx)))
        });
        let everywhere = self
            .sign("find-files", IconName::Search)
            .tooltip(tip(crate::keys::shown("find in every file (\u{21e7}\u{2318}F)")))
            .on_click(cx.listener(|pane, _, _, cx| pane.ask_find(true, cx)));
        let bar = self.column_bar("files").children(choices).child(div().flex_1()).child(everywhere);
        let list = gpui::uniform_list(
            "pane-tree",
            self.rows.len(),
            cx.processor(|pane: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let marks = pane.marks();
                range.filter_map(|at| Some(pane.tree_row(pane.rows.get(at)?, &marks, cx))).collect::<Vec<_>>()
            }),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(if p.listed() { p.bg } else { p.panel })
            .child(bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .child(list.track_scroll(&self.tree_scroll).size_full())
                    .vertical_scrollbar(&self.tree_scroll),
            )
            .into_any_element()
    }

    /// For each path, folders included, how many comments are open there, how
    /// many of those are addressed, and whether something is unread.
    fn marks(&self) -> HashMap<String, (usize, usize, bool)> {
        let mut marks: HashMap<String, (usize, usize, bool)> = HashMap::new();
        let Some(reading) = &self.reading else { return marks };
        for comment in reading.comments().filter(|comment| !comment.resolved()) {
            let spotted = reading.look.as_ref().and_then(|look| look.spots.get(&comment.id));
            let path = spotted.map_or(comment.place.path.trim_end_matches('/'), |(path, _)| path);
            let mark = marks.entry(path.to_string()).or_default();
            mark.0 += 1;
            mark.1 += usize::from(comment.addressed.is_some());
            mark.2 |= comment.unread();
        }
        marks
    }

    fn tree_row(&self, row: &Row, marks: &HashMap<String, (usize, usize, bool)>, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let here = self.here.path.as_deref() == Some(&row.path) && matches!(row.what, What::File(_));
        let icon = match row.what {
            What::Folder { open } => Some(if open { IconName::FolderOpen } else { IconName::Folder }),
            What::File(_) => None,
        };
        let (glyph, color) = match row.what {
            What::Folder { .. } => ("", p.ink_faint),
            What::File(Some(Kind::Added)) => ("A", p.good),
            What::File(Some(Kind::Modified)) => ("M", p.mine),
            What::File(Some(Kind::Deleted)) => ("D", p.bad),
            What::File(Some(Kind::Renamed)) => ("R", p.review),
            What::File(None) => ("\u{b7}", p.ink_faint),
        };
        // A folder that is shut stands for everything in it.
        let mark = match row.what {
            What::Folder { open: false } => {
                let under = format!("{}/", row.path);
                marks
                    .iter()
                    .filter(|(path, _)| **path == row.path || path.starts_with(&under))
                    .fold((0, 0, false), |sum, (_, mark)| (sum.0 + mark.0, sum.1 + mark.1, sum.2 || mark.2))
            }
            _ => marks.get(&row.path).copied().unwrap_or_default(),
        };
        let folder = icon.is_some();
        let (read, marks) = (row.read, row.what != What::File(None));
        let hovered = SharedString::from(format!("row-{}", row.path));
        let marked = row.path.clone();
        let tick = marks.then(|| {
            let what = if folder { "folder" } else { "file" };
            let tick = self.read_box(&format!("read-{}", row.path), what, "", read).text_color(p.ink_faint);
            let tick = tick.on_click(cx.listener(move |pane, _, _, cx| {
                cx.stop_propagation();
                pane.mark_read(&marked, !read, cx);
            }));
            // An unread row shows its box under the pointer.
            let hovered = hovered.clone();
            div().flex_none().when(!read, |at| at.invisible().group_hover(hovered, |at| at.visible())).child(tick)
        });
        let (path, name) = (row.path.clone(), format!("tree-{}", row.path));
        let selector = name.clone();
        let line = div()
            .id(SharedString::from(name))
            .debug_selector(move || selector)
            .group(hovered)
            .w_full()
            .h(px(24.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10. + 12. * row.depth as f32))
            .pr(px(10.))
            .text_size(px(12.))
            .text_color(if here && p.listed() {
                p.bg
            } else if here {
                p.ink
            } else if read {
                mix(p.ink_faint, CLEAR, 0.6)
            } else {
                p.ink_dim
            })
            .cursor_pointer()
            .when(here, |line| line.bg(if p.listed() { p.accent } else { mix(p.accent, CLEAR, 0.14) }))
            .when(!(here && p.listed()), |line| line.hover(|line| line.bg(p.card_hi)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(14.))
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(if read { mix(color, CLEAR, 0.5) } else { color })
                    .map(|mark| match icon {
                        Some(icon) => mark.child(kit::sign(icon, 14.)),
                        None => mark.child(glyph),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .when(row.what == What::File(Some(Kind::Deleted)), |name| name.line_through())
                    .child(SharedString::from(row.name.clone())),
            )
            .children((mark.0 > 0).then(|| {
                let done = mark.0 == mark.1;
                let label = Label::from(mark.0.to_string());
                let label = if done { (IconName::Check, mark.0.to_string()).into() } else { label };
                self.chip(
                    label,
                    if done {
                        p.good
                    } else if mark.2 {
                        p.accent_lt
                    } else {
                        p.review
                    },
                )
            }))
            .children(tick)
            .on_click(cx.listener({
                let path = path.clone();
                move |pane, _, _, cx| if folder { pane.fold(&path, cx) } else { pane.open_file(&path, None, cx) }
            }));
        let pane = cx.weak_entity();
        line.context_menu(move |menu, _, _| {
            let (on, copied, asked) = (pane.clone(), path.clone(), path.clone());
            let label = if folder { "comment on this folder" } else { "comment on this file" };
            let comment = PopupMenuItem::new(label).icon(IconName::MessageSquarePlus).on_click(move |_, window, cx| {
                on.update(cx, |pane, cx| pane.comment_on(&asked, folder, window, cx)).ok();
            });
            let copy = PopupMenuItem::new("copy path")
                .icon(IconName::Copy)
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())));
            let (on, asked) = (pane.clone(), path.clone());
            let label = if read { "mark as unread" } else { "mark as read" };
            let icon = if read { IconName::Square } else { IconName::SquareCheck };
            let mark = PopupMenuItem::new(label).icon(icon).on_click(move |_, _, cx| {
                on.update(cx, |pane, cx| pane.mark_read(&asked, !read, cx)).ok();
            });
            menu.when(marks, |menu| menu.item(mark)).item(comment).item(copy)
        })
        .into_any_element()
    }

    fn fold(&mut self, path: &str, cx: &mut Context<Self>) {
        let open = self.rows.iter().any(|row| row.path == path && row.what == What::Folder { open: true });
        self.folders.insert(path.to_string(), !open);
        self.lay_tree();
        cx.notify();
    }

    /// Start a comment on a whole file or a folder.
    fn comment_on(&mut self, path: &str, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !folder {
            self.open_file(path, None, cx);
        }
        let place = Place { path: path.to_string(), folder, ..Place::default() };
        self.write_on(place, None, window, cx);
    }

    /// What went wrong last, until it is dismissed.
    fn failure_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let text = self.failure.clone()?;
        let copied = text.clone();
        Some(
            div()
                .debug_selector(|| "pane-failure".to_string())
                .flex()
                .flex_none()
                .gap(px(12.))
                .px(px(12.))
                .py(px(7.))
                .border_t_1()
                .border_color(p.bad)
                .bg(p.panel)
                .text_size(px(12.))
                .text_color(p.bad)
                .child(div().flex_1().min_w(px(0.)).child(SharedString::from(text)))
                .child(self.word("failure-copy", "copy").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                }))
                .child(self.word("failure-dismiss", "dismiss").on_click(cx.listener(|pane, _, _, cx| {
                    pane.failure = None;
                    cx.notify();
                })))
                .into_any_element(),
        )
    }
}

/// A press anywhere in a box, its empty parts included, is a press on its text.
fn typed_in(words: &Entity<TextareaState>) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static {
    let words = words.clone();
    move |_, window, cx| {
        window.focus(&words.read(cx).focus_handle(cx), cx);
        // The source behind it would take the keyboard for itself.
        window.prevent_default();
        cx.stop_propagation();
    }
}

impl Focusable for ReviewPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ReviewPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tend_sheet(window, cx);
        self.tend_find(window, cx);
        self.lay_talk(window, cx);
        self.keep_replies(window, cx);
        if std::mem::take(&mut self.left_box) && !self.typing(window, cx) {
            window.focus(&self.focus.clone(), cx);
        }
        let p = self.palette;
        let panes = h_resizable("pane-panes")
            .child(resizable_panel().size(px(260.)).size_range(px(150.)..px(520.)).child(self.tree_view(cx)))
            .child(resizable_panel().child(self.source_view(window, cx)))
            .child(resizable_panel().size(px(380.)).size_range(px(260.)..px(680.)).child(self.talk_view(cx)));
        Self::offer_keys(div(), cx)
            .debug_selector(|| "review-pane".to_string())
            .key_context("ReviewPane")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::command))
            .on_key_down(cx.listener(Self::key_down))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.ink)
            .child(self.top_bar(cx))
            .child(div().flex_1().min_h(px(0.)).child(panes))
            .children(self.failure_bar(cx))
            .children(self.sheet_view(cx))
    }
}

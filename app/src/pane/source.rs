//! The source pane: one file's changes, the comments on them, and the boxes
//! new ones are typed in.

use std::collections::HashSet;
use std::ops::Range;

use gpui::assets::IconName;
use gpui::component::diff::{
    Diff, DiffAnnotation, DiffDecoration, DiffEvent, DiffHoverHighlight, DiffLinePosition, DiffLineRange, DiffMode,
    DiffSide, DiffSpanHighlight, DiffState, DiffTextPosition,
};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::scroll::ScrollableElement as _;
use gpui::{
    AnyElement, App, Context, Entity, Focusable as _, Modifiers, SharedString, Subscription, Window, div, prelude::*,
    px,
};
use serde::{Deserialize, Serialize};
use skbd_ops::changes::Hit;
use skbd_ops::comments::{self, Asked, Comment, Place, Side, Spot};

use super::load::{self, Page};
use super::pick::{self, Picked};
use super::{MOST_PAGES, ReviewPane};
use crate::card::MONO;
use crate::cli;
use crate::theme::{CLEAR, mix};

/// The unchanged lines shown around a change.
const AROUND: usize = 5;

/// One file kept ready to show.
pub(super) struct Shown {
    pub page: Page,
    state: Option<Entity<DiffState>>,
    /// The person has moved in it, so a reload has a place to keep.
    moved: bool,
    _heard: Option<Subscription>,
}

/// What the pointer has picked or is over.
#[derive(Default)]
pub(super) struct Pointer {
    over: Option<DiffTextPosition>,
    /// The shortcut key is held, so names are links.
    linking: bool,
    picked: Option<(String, Side, Picked)>,
    pub search: Option<Search>,
    /// The line to show once the file is read.
    goal: Option<(Side, usize)>,
    /// The file being read.
    reading: Option<String>,
}

#[cfg(test)]
impl Pointer {
    pub fn over(&self) -> Option<&DiffTextPosition> {
        self.over.as_ref()
    }
}

#[cfg(test)]
impl Shown {
    pub fn state(&self) -> Option<&Entity<DiffState>> {
        self.state.as_ref()
    }
}

/// A name looked for in the whole repository.
pub(super) struct Search {
    pub name: String,
    pub hits: Option<Vec<Hit>>,
}

/// What a box's text is for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Kind {
    /// A new comment.
    On(Place),
    /// A reply in a thread.
    Reply(String),
    /// What the pull request is told in place of a comment's own words.
    Review(String),
}

impl Kind {
    /// The comment whose words for the pull request are being edited.
    fn review(&self) -> Option<&String> {
        match self {
            Kind::Review(id) => Some(id),
            _ => None,
        }
    }
}

/// A box somebody is typing in.
pub(super) struct Writing {
    pub id: usize,
    pub kind: Kind,
    pub words: Entity<TextareaState>,
    /// What the lines would be instead.
    code: Option<Entity<TextareaState>>,
    /// The agent it goes to, when one was picked.
    who: Option<usize>,
    _heard: Vec<Subscription>,
}

/// A box as it is kept while the pane is closed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Kept {
    kind: Kind,
    words: String,
    code: Option<String>,
    who: Option<usize>,
}

impl Writing {
    pub fn keep(&self, cx: &App) -> Kept {
        Kept {
            kind: self.kind.clone(),
            words: self.words.read(cx).value().to_string(),
            code: self.code.as_ref().map(|code| code.read(cx).value().to_string()),
            who: self.who,
        }
    }

    /// Whether nothing has been typed in it.
    pub fn blank(&self, cx: &App) -> bool {
        self.code.is_none() && self.words.read(cx).value().trim().is_empty()
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.boxes().any(|state| state.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn boxes(&self) -> impl Iterator<Item = Entity<TextareaState>> + use<> {
        [Some(self.words.clone()), self.code.clone()].into_iter().flatten()
    }
}

/// Where the text in a box goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// To the agent, now or once it is turned on.
    Ask,
    /// Into the pending review.
    Hold,
    /// Into the worktree, as a commit of its own.
    Apply,
}

fn side_of(side: DiffSide) -> Side {
    match side {
        DiffSide::Original => Side::Old,
        DiffSide::Modified => Side::New,
    }
}

fn diff_side(side: Side) -> DiffSide {
    match side {
        Side::Old => DiffSide::Original,
        Side::New => DiffSide::Modified,
    }
}

/// The bytes of each line that a place with less than whole lines covers.
fn stretches(text: &str, (first, last): (usize, usize), (from, to): (usize, usize)) -> Vec<(usize, Range<usize>)> {
    let lines = text.lines().enumerate().skip(first - 1).take(last + 1 - first);
    let part = |(at, line): (usize, &str)| {
        let start = if at + 1 == first { from } else { 0 };
        let end = if at + 1 == last { to } else { line.len() };
        let sound = start < end && end <= line.len() && line.is_char_boundary(start) && line.is_char_boundary(end);
        sound.then_some((at + 1, start..end))
    };
    lines.filter_map(part).collect()
}

impl ReviewPane {
    fn shown(&self) -> Option<&Shown> {
        let path = self.here.path.as_deref()?;
        self.pages.iter().find(|shown| shown.page.path == path)
    }

    fn state(&self) -> Option<Entity<DiffState>> {
        self.shown().and_then(|shown| shown.state.clone())
    }

    /// The line at the top of the source, once the person has moved in it.
    pub(super) fn top(&self, cx: &App) -> Option<(Side, usize)> {
        let shown = self.shown().filter(|shown| shown.moved)?;
        let state = shown.state.as_ref()?.read(cx);
        let at = [DiffSide::Modified, DiffSide::Original].into_iter().find_map(|side| state.top_visible_line(side))?;
        Some((side_of(at.side()), at.line()))
    }

    /// Show a file, at a line when one is given. A file kept ready shows at once.
    pub(super) fn show_page(&mut self, path: &str, line: Option<(Side, usize)>, cx: &mut Context<Self>) {
        self.source.picked = None;
        self.source.goal = line;
        match self.pages.iter().position(|shown| shown.page.path == path) {
            Some(at) => {
                let shown = self.pages.remove(at);
                self.pages.push(shown);
                self.reach_goal(cx);
                self.freshen(cx);
            }
            None => self.read_page(path, cx),
        }
    }

    /// Read again the file on screen when it changed, and let go of the others that did.
    pub(super) fn freshen(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let here = self.here.path.clone();
        let stamp = |path: &str| reading.file(path).map_or("", |file| file.stamp.as_str());
        self.pages
            .retain(|shown| Some(&shown.page.path) == here.as_ref() || shown.page.stamp == stamp(&shown.page.path));
        let Some(path) = here else { return };
        let fresh = self.shown().is_some_and(|shown| shown.page.stamp == stamp(&path));
        if !fresh {
            self.read_page(&path, cx);
        }
    }

    fn read_page(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.source.reading.as_deref() == Some(path) {
            return;
        }
        let Some(reading) = &self.reading else { return };
        let Some(look) = &reading.look else { return };
        self.source.reading = Some(path.to_string());
        let (span, changed, path) = (look.span.clone(), reading.file(path).cloned(), path.to_string());
        let asked = (self.subject.clone(), self.version);
        cx.spawn(async move |this, cx| {
            let wanted = path.clone();
            let job = async move { load::page(&span, changed.as_ref(), &wanted) };
            let page = cx.background_executor().spawn(job).await;
            this.update(cx, |pane, cx| {
                if pane.source.reading.as_deref() == Some(&path) {
                    pane.source.reading = None;
                }
                if asked != (pane.subject.clone(), pane.version) {
                    return;
                }
                match page {
                    Ok(page) => pane.install(page, cx),
                    Err(failure) => pane.failure = Some(failure.text),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Put a file that was just read on screen. One that was there already keeps its place.
    fn install(&mut self, page: Page, cx: &mut Context<Self>) {
        let held = self.pages.iter().position(|shown| shown.page.path == page.path).map(|at| self.pages.remove(at));
        self.follow(&page);
        let shown = match (held, &page.file) {
            (Some(Shown { page: then, state: Some(state), moved, _heard }), Ok(file)) => {
                state.update(cx, |state, cx| {
                    let top = state.top_visible_line(DiffSide::Modified).filter(|_| moved);
                    state.set_files([file.clone()], cx);
                    if let Some(top) = top {
                        let line = load::moved(&then.new, &page.new, top.line());
                        state.scroll_to_line(DiffLinePosition::new(file.path().clone(), DiffSide::Modified, line), cx);
                    }
                });
                Shown { page, state: Some(state), moved, _heard }
            }
            (_, Ok(file)) => {
                let mode = if self.split { DiffMode::Split } else { DiffMode::Unified };
                let state =
                    cx.new(|cx| DiffState::new([file.clone()], cx).with_mode(mode).with_context_lines(Some(AROUND)));
                let path = page.path.clone();
                let heard = cx.subscribe(&state, move |pane, _, event: &DiffEvent, cx| match event {
                    DiffEvent::Scrolled => {
                        if let Some(shown) = pane.pages.iter_mut().find(|shown| shown.page.path == path) {
                            shown.moved = true;
                        }
                    }
                    DiffEvent::SelectionEnded(range) => pane.pick_lines(range, cx),
                    _ => {}
                });
                Shown { page, state: Some(state), moved: false, _heard: Some(heard) }
            }
            (_, Err(_)) => Shown { page, state: None, moved: false, _heard: None },
        };
        self.pages.push(shown);
        if self.pages.len() > MOST_PAGES {
            let here = self.here.path.clone();
            if let Some(at) = self.pages.iter().position(|shown| Some(&shown.page.path) != here.as_ref()) {
                self.pages.remove(at);
            }
        }
        self.reach_goal(cx);
    }

    /// Keep the boxes on a file at the lines they were opened on.
    fn follow(&mut self, page: &Page) {
        let then = self.pages.iter().find(|shown| shown.page.path == page.path).map(|shown| &shown.page);
        for writing in &mut self.writing {
            let Kind::On(place) = &mut writing.kind else { continue };
            if place.path != page.path || place.lines.is_none() {
                continue;
            }
            match comments::locate(place, then.map(|then| then.text(place.side)), page.text(place.side)) {
                Spot::Same { lines } => place.lines = Some(lines),
                Spot::Changed { lines } => (place.lines, place.span) = (Some(lines), None),
                Spot::Gone | Spot::File => {}
            }
        }
    }

    fn reach_goal(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.pages.iter().position(|shown| Some(&shown.page.path) == self.here.path.as_ref()) else {
            return;
        };
        let Some((side, line)) = self.source.goal.take() else { return };
        let shown = &mut self.pages[at];
        let (Some(state), Ok(file)) = (&shown.state, &shown.page.file) else { return };
        shown.moved = true;
        // The line above stays in sight, so it is plain where the line sits.
        let near = [load::lead(&shown.page, side, line), line]
            .map(|line| DiffLinePosition::new(file.path().clone(), diff_side(side), line));
        state.update(cx, |state, cx| {
            // The line itself comes out of its fold before the view settles above it.
            state.scroll_to_line(near[1].clone(), cx);
            if state.has_line(&near[0]) {
                state.scroll_to_line(near[0].clone(), cx);
            }
        });
    }

    pub(super) fn next_change(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(state) = self.state() else { return };
        state.update(cx, |state, cx| if next { state.next_change(cx) } else { state.previous_change(cx) });
        let here = self.here.path.clone();
        if let Some(shown) = self.pages.iter_mut().find(|shown| Some(&shown.page.path) == here.as_ref()) {
            shown.moved = true;
        }
    }

    pub(super) fn turn_wrap(&mut self, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        cx.notify();
    }

    pub(super) fn turn_split(&mut self, cx: &mut Context<Self>) {
        self.split = !self.split;
        let mode = if self.split { DiffMode::Split } else { DiffMode::Unified };
        for state in self.pages.iter().filter_map(|shown| shown.state.clone()) {
            state.update(cx, |state, cx| state.set_mode(mode, cx));
        }
        cx.notify();
    }

    // --- picking ------------------------------------------------------------

    /// The lines a range covers on the side it ends on.
    fn lines_in(&self, range: &DiffLineRange) -> Option<(Side, (usize, usize))> {
        if range.side() == range.end_side() {
            let (a, b) = (range.start(), range.end());
            return Some((side_of(range.side()), (a.min(b), a.max(b))));
        }
        let Ok(file) = &self.shown()?.page.file else { return None };
        let order: Vec<(DiffSide, usize)> = file.source_lines().map(|(at, _)| (at.side(), at.line())).collect();
        let at = |end: (DiffSide, usize)| order.iter().position(|line| *line == end);
        let (a, b) = (at((range.side(), range.start()))?, at((range.end_side(), range.end()))?);
        // New lines are what the pull request keeps, so a mixed range is about those.
        let on =
            |side: DiffSide| order[a.min(b)..=a.max(b)].iter().filter(move |line| line.0 == side).map(|line| line.1);
        let side = if on(DiffSide::Modified).next().is_some() { DiffSide::Modified } else { DiffSide::Original };
        Some((side_of(side), (on(side).min()?, on(side).max()?)))
    }

    fn pick_lines(&mut self, range: &DiffLineRange, cx: &mut Context<Self>) {
        let picked = self.lines_in(range).map(|(side, lines)| (side, Picked { lines, span: None }));
        self.source.picked = self.here.path.clone().zip(picked).map(|(path, (side, picked))| (path, side, picked));
        cx.notify();
    }

    /// Work out which characters a drag has selected. The kit says what the
    /// words are, and the pointer says about where.
    fn pick_text(&mut self, cx: &mut Context<Self>) {
        let (Some(shown), Some(state)) = (self.shown(), self.state()) else { return };
        let words = state.read(cx).selected_text(cx);
        // Lines picked by their numbers read as selected text too.
        if words.is_empty() || state.read(cx).selected_lines().is_some() {
            return;
        }
        let over = self.source.over.as_ref().map(DiffTextPosition::position);
        let (side, near) = over.map_or((Side::New, 1), |at| (side_of(at.side()), at.line()));
        let other = if side == Side::New { Side::Old } else { Side::New };
        let found =
            [side, other].into_iter().find_map(|side| Some((side, pick::find(shown.page.text(side), &words, near)?)));
        self.source.picked = found.map(|(side, picked)| (shown.page.path.clone(), side, picked));
        cx.notify();
    }

    pub(super) fn unpick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.source.search.take().is_some() {
            return true;
        }
        if let Some(state) = self.state() {
            state.update(cx, |state, cx| state.set_selected_lines(None, cx));
        }
        self.source.picked.take().is_some()
    }

    /// The place that is picked, ready to be commented on.
    fn picked_place(&self) -> Option<Place> {
        let (path, side, picked) = self.source.picked.clone()?;
        Some(self.place(&path, side, picked))
    }

    /// A place in the file on screen, with its code as it is now.
    fn place(&self, path: &str, side: Side, picked: Picked) -> Place {
        let text = self.shown().map_or("", |shown| shown.page.text(side));
        let quote = comments::lines_of(text, picked.lines);
        Place { path: path.into(), side, lines: Some(picked.lines), span: picked.span, quote, ..Place::default() }
    }

    pub(super) fn comment_on_picked(&mut self, suggest: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.picked_place() else { return };
        self.begin(place, suggest, window, cx);
    }

    fn begin(&mut self, place: Place, suggest: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.unpick(cx);
        // An edit replaces whole lines of the file as it is now.
        let code = (suggest && place.side == Side::New).then(|| place.quote.trim_end_matches('\n').to_string());
        self.write_on(place, code, window, cx);
    }

    // --- writing ------------------------------------------------------------

    pub(super) fn write_on(&mut self, place: Place, code: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.write(Kept { kind: Kind::On(place), words: String::new(), code, who: None }, true, window, cx);
    }

    /// Keep a box for a reply under each open thread of the file on screen.
    /// One with words in it, or the keyboard, stays wherever the pane goes.
    pub(super) fn keep_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edited: HashSet<&String> = self.writing.iter().filter_map(|w| w.kind.review()).collect();
        let notes = self.here.path.as_deref().map(|path| self.notes_on(path)).unwrap_or_default();
        let threads = notes.iter().filter_map(|(id, _)| self.comment(id));
        let takes = |comment: &&Comment| !comment.resolved() && !self.folded(comment) && !edited.contains(&comment.id);
        let mut wanted: Vec<String> = threads.filter(takes).map(|comment| comment.id.clone()).collect();
        self.writing.retain(|writing| {
            let Kind::Reply(id) = &writing.kind else { return true };
            wanted.contains(id) || !writing.blank(cx) || writing.typing(window, cx)
        });
        wanted.retain(|id| !self.writing.iter().any(|w| matches!(&w.kind, Kind::Reply(on) if on == id)));
        for id in wanted {
            let kept = Kept { kind: Kind::Reply(id), words: String::new(), code: None, who: None };
            self.make_box(kept, window, cx);
        }
    }

    /// Open a comment's words to be edited before the pull request is told them.
    pub(super) fn write_review(&mut self, comment: &Comment, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, words) =
            (Kind::Review(comment.id.clone()), comment.review_text.clone().unwrap_or(comment.text.clone()));
        self.write(Kept { kind, words, code: None, who: None }, true, window, cx);
    }

    /// Open a reply to somebody on GitHub that starts from what the agent drafted.
    pub(super) fn write_drafted(&mut self, id: &str, words: String, window: &mut Window, cx: &mut Context<Self>) {
        let kind = Kind::Reply(id.to_string());
        self.write(Kept { kind, words, code: None, who: None }, true, window, cx);
    }

    /// Open a box, or go back to the one that is open for the same thing.
    pub(super) fn write(&mut self, kept: Kept, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let same = |writing: &&Writing| writing.kind == kept.kind && writing.code.is_some() == kept.code.is_some();
        if let Some(open) = self.writing.iter().find(same) {
            let words = open.words.clone();
            if open.blank(cx) {
                words.update(cx, |state, cx| state.set_value(kept.words, window, cx));
            }
            let handle = words.read(cx).focus_handle(cx);
            return window.focus(&handle, cx);
        }
        let first = self.make_box(kept, window, cx).read(cx).focus_handle(cx);
        if focus {
            window.focus(&first, cx);
        }
        cx.notify();
    }

    /// Make a box, and give back the part of it that is typed in first.
    fn make_box(&mut self, kept: Kept, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        self.given += 1;
        let id = self.given;
        let hint = match (&kept.kind, &kept.code) {
            (Kind::Reply(_), _) => "reply",
            (Kind::Review(_), _) => "text to post",
            (Kind::On(_), Some(_)) => "reason (optional)",
            (Kind::On(_), None) => "comment",
        };
        let least = if matches!(kept.kind, Kind::Reply(_)) { 1 } else { 2 };
        let mut heard = Vec::new();
        let mut area = |text: String, hint: &'static str, cx: &mut Context<Self>| {
            let state =
                cx.new(|cx| TextareaState::new(window, cx).auto_grow(least, 14).placeholder(hint).default_value(text));
            heard.push(cx.subscribe_in(&state, window, move |pane, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { secondary: true, .. } => pane.submit(id, None, cx),
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }));
            state
        };
        let code = kept.code.map(|code| area(code, "replacement code", cx));
        let words = area(kept.words, hint, cx);
        let first = code.as_ref().unwrap_or(&words).clone();
        self.writing.push(Writing { id, kind: kept.kind, words, code, who: kept.who, _heard: heard });
        first
    }

    fn cancel(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.writing.retain(|writing| writing.id != id);
        window.focus(&self.focus.clone(), cx);
        cx.notify();
    }

    /// Where `cmd-enter` sends a new comment.
    fn likely(&self) -> Way {
        if self.on().is_some_and(|subject| subject.theirs()) { Way::Hold } else { Way::Ask }
    }

    /// The ways a box's text can go, the likeliest first.
    fn ways(&self, writing: &Writing) -> Vec<Way> {
        let mut ways = match &writing.kind {
            Kind::Review(_) => return vec![Way::Hold],
            // Only somebody on GitHub can be answered there.
            Kind::Reply(id) if self.comment(id).is_none_or(|comment| comment.thread.is_none()) => {
                return vec![Way::Ask];
            }
            _ if self.likely() == Way::Hold => vec![Way::Hold, Way::Ask],
            _ => vec![Way::Ask, Way::Hold],
        };
        if writing.code.is_some() && self.on().is_some_and(|subject| subject.takes_a_push()) {
            ways.push(Way::Apply);
        }
        ways
    }

    pub(super) fn agent_off(&self) -> bool {
        self.reading.as_ref().is_some_and(|reading| reading.book.agent_off)
    }

    fn way_label(&self, way: Way) -> &'static str {
        match way {
            Way::Ask if self.agent_off() => "save for agent",
            Way::Ask => "ask agent",
            Way::Hold => "add to review",
            Way::Apply => "apply",
        }
    }

    /// Keep what a box holds, and send it where it goes. The box stays until it is kept.
    pub(super) fn submit(&mut self, id: usize, way: Option<Way>, cx: &mut Context<Self>) {
        let Some(writing) = self.writing.iter().find(|writing| writing.id == id) else { return };
        let Some(reading) = &self.reading else { return };
        let way = way.unwrap_or_else(|| self.ways(writing)[0]);
        let kept = writing.keep(cx);
        if kept.words.trim().is_empty() && kept.code.is_none() {
            return;
        }
        let (task, subject) = (self.task.clone(), reading.subject().clone());
        let asked = (way == Way::Ask).then(|| Asked { who: kept.who, ..Asked::default() });
        let held = way == Way::Hold;
        let span = reading.look.as_ref().map(|look| look.span.clone());
        let job = move || {
            cli::run(|ops| {
                match kept.kind {
                    Kind::On(place) => {
                        let span = span.ok_or_else(|| anyhow::anyhow!("there are no changes to comment on"))?;
                        let comment = Comment {
                            repo: Some(subject.repo.clone()),
                            pr: subject.pr.as_ref().map(|pr| pr.r#ref.clone()),
                            place,
                            text: kept.words,
                            suggestion: kept.code,
                            asked,
                            in_review: held,
                            ..Comment::default()
                        };
                        let id = comments::add(ops, &task, &span, comment)?;
                        if way == Way::Apply {
                            comments::apply(ops, &subject, &id)?;
                        }
                    }
                    Kind::Reply(id) => comments::reply(ops, &task, &id, &kept.words, asked, held)?,
                    Kind::Review(id) => comments::edit(ops, &task, &id, |comment| {
                        comment.review_text =
                            Some(kept.words.trim().to_string()).filter(|words| *words != comment.text);
                        comment.in_review = true;
                    })?,
                }
                Ok(())
            })
        };
        self.act(&format!("writing-{id}"), cx, job, move |pane, (), cx| {
            pane.writing.retain(|writing| writing.id != id);
            pane.left_box = true;
            if way == Way::Ask {
                pane.send(cx);
            }
        });
    }

    /// The agents a message can go to: each one's place in the task's list and what it is called.
    pub(super) fn live_agents(&self) -> Vec<(usize, String)> {
        let agents = self.card.iter().flat_map(|card| card.agents.iter().enumerate());
        agents.filter(|(_, agent)| agent.status.is_some()).map(|(at, agent)| (at, agent.label())).collect()
    }

    pub(super) fn writing_view(&self, writing: &Writing, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let id = writing.id;
        let busy = self.doing.contains(&format!("writing-{id}"));
        let selector = match (&writing.kind, &writing.code) {
            (Kind::On(_), None) => "pane-new".to_string(),
            (Kind::On(_), Some(_)) => "pane-suggest".to_string(),
            (Kind::Reply(on), _) => format!("pane-reply-{on}"),
            (Kind::Review(on), _) => format!("pane-review-{on}"),
        };
        let where_to = match &writing.kind {
            Kind::On(place) => Some(comments::place_text(place)),
            _ => None,
        };
        let area = |state: &Entity<TextareaState>| {
            div()
                .rounded(px(6.))
                .border_1()
                .border_color(p.line)
                .bg(p.bg)
                .child(Textarea::new(state).appearance(false).text_size(px(13.)))
        };
        let agents = self.live_agents();
        let asks = self.ways(writing).contains(&Way::Ask);
        let to = (asks && agents.len() > 1).then(|| {
            let at = agents.iter().position(|(at, _)| Some(*at) == writing.who).unwrap_or(0);
            let next = agents[(at + 1) % agents.len()].0;
            self.word(&format!("to-{id}"), format!("to {}", agents[at].1)).on_click(cx.listener(
                move |pane, _, _, cx| {
                    if let Some(writing) = pane.writing.iter_mut().find(|writing| writing.id == id) {
                        writing.who = Some(next);
                    }
                    cx.notify();
                },
            ))
        });
        let buttons = self.ways(writing).into_iter().enumerate().map(|(at, way)| {
            let label = self.way_label(way);
            let name = format!("{}-{id}", label.replace(' ', "-"));
            let button = if at == 0 {
                self.gold(&name, crate::keys::shown(&format!("{label}  \u{2318}\u{21b5}")))
            } else {
                self.button(&name, label)
            };
            button.when(!busy, |b| b.on_click(cx.listener(move |pane, _, _, cx| pane.submit(id, Some(way), cx))))
        });
        let blank = writing.blank(cx);
        let foot = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(buttons)
            .children(busy.then(|| crate::throb::spinner(p.ink_dim)))
            .children(to)
            .child(div().flex_1());
        // A reply's box is always there, so it is one line until it is used.
        if matches!(writing.kind, Kind::Reply(_)) {
            let used = !blank || writing.typing(window, cx);
            let clear = (!blank).then(|| {
                self.word(&format!("cancel-{id}"), "clear")
                    .on_click(cx.listener(move |pane, _, window, cx| pane.cancel(id, window, cx)))
            });
            return area(&writing.words)
                .debug_selector(move || selector)
                .on_mouse_down(gpui::MouseButton::Left, super::typed_in(&writing.words))
                .children(used.then(|| foot.children(clear).p(px(5.))))
                .into_any_element();
        }
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(mix(p.accent, CLEAR, 0.5))
            .bg(p.card)
            .children(where_to.map(|place| {
                div().font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(SharedString::from(place))
            }))
            .children(writing.code.as_ref().map(|code| area(code).font_family(MONO)))
            .child(area(&writing.words))
            .child(
                foot.child(
                    self.word(&format!("cancel-{id}"), "cancel")
                        .on_click(cx.listener(move |pane, _, window, cx| pane.cancel(id, window, cx))),
                ),
            )
            .into_any_element()
    }

    // --- names --------------------------------------------------------------

    fn hover(&mut self, over: Option<&DiffTextPosition>, held: Modifiers, cx: &mut Context<Self>) {
        let linking = crate::keys::held(&held);
        let was = (self.source.linking, self.source.over.clone());
        // The last place in the text is what a selection ended near.
        if let Some(over) = over {
            self.source.over = Some(over.clone());
        }
        self.source.linking = linking && over.is_some();
        if self.source.linking != was.0 || (linking && self.source.over != was.1) {
            cx.notify();
        }
    }

    fn click_name(&mut self, at: &DiffTextPosition, held: Modifiers, cx: &mut Context<Self>) -> bool {
        if !crate::keys::held(&held) {
            return false;
        }
        let Some(range) = pick::name_at(at.text(), at.offset()) else { return false };
        self.look_for(at.text()[range].to_string(), cx);
        true
    }

    /// Look for a name in the whole repository at the version on screen.
    pub(super) fn look_for(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(span) = self.reading.as_ref().and_then(|reading| Some(reading.look.as_ref()?.span.clone())) else {
            return;
        };
        self.source.search = Some(Search { name: name.clone(), hits: None });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let wanted = name.clone();
            let found = cx.background_executor().spawn(async move { span.search(&wanted) }).await;
            this.update(cx, |pane, cx| {
                let Some(search) = pane.source.search.as_mut().filter(|search| search.name == name) else { return };
                match found {
                    Ok(hits) => search.hits = Some(hits),
                    Err(err) => {
                        pane.failure = Some(err.to_string());
                        pane.source.search = None;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn search_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let search = self.source.search.as_ref()?;
        let row = |(at, hit): (usize, &Hit), cx: &mut Context<Self>| {
            let (path, line) = (hit.path.clone(), hit.line);
            div()
                .id(("pane-hit", at))
                .debug_selector(move || format!("pane-hit-{at}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(3.))
                .cursor_pointer()
                .hover(|row| row.bg(p.card_hi))
                .font_family(MONO)
                .text_size(px(11.))
                .child(div().flex_none().w(px(76.)).text_color(p.good).child(if hit.defines {
                    "definition"
                } else {
                    ""
                }))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(300.))
                        .truncate()
                        .text_color(p.ink_dim)
                        .child(SharedString::from(format!("{}:{}", hit.path, hit.line))),
                )
                .child(div().flex_1().min_w(px(0.)).truncate().child(SharedString::from(hit.text.trim().to_string())))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.source.search = None;
                    pane.open_file(&path, Some(line), cx);
                }))
        };
        let body = match &search.hits {
            None => div().p(px(10.)).child(crate::throb::spinner(p.ink_dim)).into_any_element(),
            Some(hits) if hits.is_empty() => {
                div().p(px(10.)).text_size(px(12.)).text_color(p.ink_faint).child("nothing found").into_any_element()
            }
            Some(hits) => {
                let rows: Vec<_> = hits.iter().enumerate().map(|hit| row(hit, cx)).collect();
                div()
                    .id("pane-hits")
                    .max_h(px(260.))
                    .overflow_y_scrollbar()
                    .py(px(4.))
                    .children(rows)
                    .into_any_element()
            }
        };
        Some(
            div()
                .debug_selector(|| "pane-search".to_string())
                .flex_none()
                .border_t_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .pt(px(7.))
                        .text_size(px(12.))
                        .child(div().font_family(MONO).child(SharedString::from(search.name.clone())))
                        .child(div().flex_1())
                        .child(self.sign("search-close", IconName::X).on_click(cx.listener(|pane, _, _, cx| {
                            pane.source.search = None;
                            cx.notify();
                        }))),
                )
                .child(body)
                .into_any_element(),
        )
    }

    // --- drawing ------------------------------------------------------------

    pub(super) fn source_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let whole = || div().size_full().flex().flex_col().bg(p.bg);
        let centred = |child: AnyElement| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(p.ink_faint)
                .child(child)
        };
        let said = |text: String| centred(div().max_w(px(520.)).child(SharedString::from(text)).into_any_element());
        let waiting = || centred(crate::throb::spinner(p.ink_dim).into_any_element());
        let Some(reading) = &self.reading else {
            return whole().children(self.failure.is_none().then(waiting)).into_any_element();
        };
        if reading.look.is_none() {
            let fetching = self.fetching || self.fetched.is_none() && self.failure.is_none();
            let problem = reading.problem.clone().unwrap_or_default();
            return whole().child(if fetching { waiting() } else { said(problem) }).into_any_element();
        }
        let Some(path) = self.here.path.clone() else {
            return whole().child(said("nothing changed".to_string())).into_any_element();
        };
        let body = match self.shown() {
            None => waiting().into_any_element(),
            Some(Shown { page: Page { file: Err(why), .. }, .. }) => whole()
                .child(div().p(px(10.)).flex().flex_col().gap(px(8.)).children(self.file_notes(&path, window, cx)))
                .child(said(why.to_string()))
                .into_any_element(),
            Some(shown) => self.diff_view(shown, cx),
        };
        whole()
            .child(self.file_bar(&path, cx))
            .child(
                div()
                    .id("pane-source")
                    .debug_selector(|| "pane-source".to_string())
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .capture_any_mouse_up(cx.listener(|_, _, window, cx| {
                        // The selection is complete once the kit has heard the same press end.
                        cx.defer_in(window, |pane, _, cx| pane.pick_text(cx));
                    }))
                    .child(body),
            )
            .children(self.pick_bar(cx))
            .children(self.search_view(cx))
            .into_any_element()
    }

    fn file_bar(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let changed = self.reading.as_ref().and_then(|reading| reading.file(path));
        let on = path.to_string();
        let renamed = changed.and_then(|file| file.old_path.clone()).map(|old| format!("{old} \u{2192} "));
        self.column_bar("source")
            .font_family(MONO)
            .child(self.steps(cx))
            .child(
                div()
                    .debug_selector(|| "pane-path".to_string())
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .child(SharedString::from(format!("{}{path}", renamed.unwrap_or_default()))),
            )
            .children(changed.map(|file| {
                div()
                    .flex()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .child(div().text_color(p.good).child(format!("+{}", file.added)))
                    .child(div().text_color(p.bad).child(format!("\u{2212}{}", file.removed)))
            }))
            .children(changed.is_none().then(|| div().text_size(px(11.)).text_color(p.ink_faint).child("not changed")))
            .child(
                self.sign("comment-file", IconName::MessageSquarePlus)
                    .tooltip(super::tip("comment on this file"))
                    .on_click(cx.listener(move |pane, _, window, cx| pane.comment_on(&on, false, window, cx))),
            )
            .child(
                self.sign("wrap", IconName::TextWrap)
                    .when(self.wrap, |sign| sign.text_color(p.accent_lt))
                    .tooltip(super::tip("wrap long lines (w)"))
                    .on_click(cx.listener(|pane, _, _, cx| pane.turn_wrap(cx))),
            )
            .child(
                self.sign("split", IconName::Columns2)
                    .when(self.split, |sign| sign.text_color(p.accent_lt))
                    .tooltip(super::tip("show side by side"))
                    .on_click(cx.listener(|pane, _, _, cx| pane.turn_split(cx))),
            )
            .into_any_element()
    }

    /// What can be done with the lines or the words that are picked.
    fn pick_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let place = self.picked_place()?;
        let edits = place.side == Side::New;
        Some(
            div()
                .debug_selector(|| "pane-picked".to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(p.ink_faint)
                        .child(SharedString::from(comments::place_text(&place))),
                )
                .child(
                    self.gold("comment-picked", (IconName::MessageSquarePlus, "comment  c"))
                        .on_click(cx.listener(|pane, _, window, cx| pane.comment_on_picked(false, window, cx))),
                )
                .children(edits.then(|| {
                    self.button("suggest-picked", (IconName::Pencil, "suggest an edit  e"))
                        .on_click(cx.listener(|pane, _, window, cx| pane.comment_on_picked(true, window, cx)))
                }))
                .into_any_element(),
        )
    }

    /// The comments and boxes on one file, with the line each belongs under.
    /// One with no line here goes to the top of the file.
    fn notes_on(&self, path: &str) -> Vec<(String, Option<(Side, usize)>)> {
        let Some(reading) = &self.reading else { return Vec::new() };
        let spots = reading.look.as_ref().map(|look| &look.spots);
        let made = reading.comments().filter_map(|comment| {
            let (on, spot) = spots?.get(&comment.id)?;
            let line = match spot {
                Spot::Same { lines } | Spot::Changed { lines } => Some((comment.place.side, lines.1)),
                Spot::Gone | Spot::File => None,
            };
            (on == path).then(|| (comment.id.clone(), line))
        });
        let new = self.writing.iter().filter_map(|writing| match &writing.kind {
            Kind::On(place) if !place.folder && place.path == path => {
                Some((format!("new-{}", writing.id), place.lines.map(|lines| (place.side, lines.1))))
            }
            _ => None,
        });
        made.chain(new).collect()
    }

    /// Everything said about a file that cannot be shown.
    fn file_notes(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.notes_on(path).into_iter().map(|(name, _)| self.note_view(&name, window, cx)).collect()
    }

    /// A comment's thread, or the box a new one is typed in.
    fn note_view(&self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let new = name.strip_prefix("new-").and_then(|id| id.parse::<usize>().ok());
        let drawn = match new {
            Some(id) => self.writing.iter().find(|w| w.id == id).map(|writing| self.writing_view(writing, window, cx)),
            None => self.comment(name).map(|comment| self.thread_card(comment, true, window, cx)),
        };
        div().w_full().max_w(px(820.)).px(px(12.)).py(px(5.)).children(drawn).into_any_element()
    }

    fn diff_view(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (Some(state), Ok(file)) = (&shown.state, &shown.page.file) else { return div().into_any_element() };
        let path = file.path().clone();
        let at = |side: Side, line: usize| DiffLinePosition::new(path.clone(), diff_side(side), line);
        let mut notes = Vec::new();
        for (name, line) in self.notes_on(&shown.page.path) {
            // A line git left out of a large file's patch has nothing to hang on.
            let line = line.map(|(side, line)| at(side, line)).filter(|at| state.read(cx).has_line(at));
            let id = SharedString::from(name);
            notes.push(match line {
                Some(line) => DiffAnnotation::line(id, line),
                None => DiffAnnotation::file(id, path.clone()),
            });
        }
        let (mut marked, mut spans) = (Vec::new(), Vec::new());
        let comments = self.reading.iter().flat_map(|reading| reading.comments());
        let spots = self.reading.as_ref().and_then(|reading| reading.look.as_ref()).map(|look| &look.spots);
        for comment in comments.filter(|comment| !comment.resolved()) {
            let Some((on, Spot::Same { lines } | Spot::Changed { lines })) = spots.and_then(|s| s.get(&comment.id))
            else {
                continue;
            };
            if on != &shown.page.path {
                continue;
            }
            let side = comment.place.side;
            match comment.place.span.filter(|_| matches!(spots.unwrap()[&comment.id].1, Spot::Same { .. })) {
                Some(span) => {
                    for (line, bytes) in stretches(shown.page.text(side), *lines, span) {
                        spans.push(
                            DiffSpanHighlight::new(at(side, line), bytes).with_background(mix(p.accent, CLEAR, 0.28)),
                        );
                    }
                }
                None => {
                    let range = DiffLineRange::new(path.clone(), diff_side(side), lines.0, lines.1);
                    marked.push(DiffDecoration::new(range).with_background(mix(p.accent, CLEAR, 0.08)));
                }
            }
        }
        // The kit lets go of its own marks when the pointer moves on, and what is picked stays picked.
        if let Some((on, side, Picked { lines, span: Some(span) })) = &self.source.picked
            && on == &shown.page.path
        {
            for (line, bytes) in stretches(shown.page.text(*side), *lines, *span) {
                spans.push(DiffSpanHighlight::new(at(*side, line), bytes).with_background(mix(p.accent, CLEAR, 0.35)));
            }
        }
        let link = self.source.over.as_ref().filter(|_| self.source.linking);
        let link = link.and_then(|over| Some((over.position().clone(), pick::name_at(over.text(), over.offset())?)));
        let linked = link.is_some();
        spans
            .extend(link.map(|(at, name)| DiffSpanHighlight::new(at, name).with_underline().with_foreground(p.review)));
        let pane = cx.weak_entity();
        let (hovers, clicks, adds) = (pane.clone(), pane.clone(), pane.clone());
        Diff::new(state)
            .header_visible(false)
            .soft_wrap(self.wrap)
            .hover_highlight(DiffHoverHighlight::LineNumber)
            .annotations(notes)
            .render_annotation(move |note, window, cx| {
                let name = note.id().to_string();
                pane.update(cx, |pane, cx| pane.note_view(&name, window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .decorations(marked)
            .span_highlights(spans)
            .on_add_annotation(move |range, window, cx| {
                adds.update(cx, |pane, cx| {
                    pane.pick_lines(range, cx);
                    pane.comment_on_picked(false, window, cx);
                })
                .ok();
            })
            .on_text_hover(move |over, held, _, cx| {
                hovers.update(cx, |pane, cx| pane.hover(over, held, cx)).ok();
            })
            .on_text_click(move |at, event, _, cx| {
                clicks.update(cx, |pane, cx| pane.click_name(at, event.modifiers(), cx)).unwrap_or(false)
            })
            .when(linked, |diff| diff.text_cursor(gpui::CursorStyle::PointingHand))
            .size_full()
            .into_any_element()
    }
}

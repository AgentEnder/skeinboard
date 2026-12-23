//! Reading a draft an agent put up with `skbd preview`: the text as rendered
//! markdown, notes under the block they point at, edits made in place and kept
//! as suggestions, and a verdict the agent is waiting for.

use std::ops::Range;

use gpui::assets::IconName;
use gpui::base::TextSelection;
use gpui::component::scroll::ScrollableElement as _;
use gpui::component::text::SelectionFormat;
use gpui::{
    AnyElement, Context, MouseButton, ScrollHandle, SharedString, Window, div, linear_color_stop, linear_gradient,
    prelude::*, px,
};
use similar::{Algorithm, DiffOp, capture_diff_slices};
use skbd_ops::preview::{self, Answer, Edit, Note, Preview};

use crate::blocks::{Block, blocks};
use crate::card::MONO;
use crate::field::{self, Field, Typed};
use crate::theme::{BLACK, CLEAR, Palette, mix};
use crate::{BoardView, cli, notice};

/// The width of the line numbers and the two marks beside a block.
const GUTTER: f32 = 72.;

/// The longest stretch of selected words a note carries with it.
const QUOTED: usize = 400;

/// A draft that waits for a verdict, with what has been noted on it so far.
pub struct Reading {
    pub preview: Preview,
    /// The draft as the agent wrote it.
    original: String,
    /// The draft with the person's edits. Where it differs is a suggestion.
    pub text: String,
    /// `text`, cut into what is drawn and noted on.
    pub blocks: Vec<Block>,
    /// The block the keys act on.
    pub at: usize,
    /// The block a drag began in and the one it is over.
    drag: Option<(usize, usize)>,
    /// The blocks and the words last selected, which the next note is on.
    pub picked: Option<(usize, usize, String)>,
    pub notes: Vec<Note>,
    /// The note being written.
    pub writing: Option<Writing>,
    /// The block being edited.
    pub editing: Option<Editing>,
    scroll: ScrollHandle,
}

pub struct Writing {
    pub lines: Option<(usize, usize)>,
    pub quote: Option<String>,
    pub draft: Field,
    /// The note as it was, when one already kept is being changed.
    was: Option<Note>,
}

/// A block's source, open in a box where the block was.
pub struct Editing {
    at: usize,
    pub draft: Field,
}

/// A stretch the person changed: the lines of the agent's draft, and the lines
/// that stand there now. Both count from 0 and stop before their end.
#[derive(Debug, Clone, PartialEq)]
struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
}

/// Where `text` differs from `original`, line by line. A line that was added
/// belongs to the line above it, and one that was deleted joins the line below.
fn hunks(original: &str, text: &str) -> Vec<Hunk> {
    let (old, new): (Vec<&str>, Vec<&str>) = (original.split('\n').collect(), text.split('\n').collect());
    let mut found: Vec<Hunk> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (mut was, mut now) = (op.old_range(), op.new_range());
        let above = was.start > 0 && now.start > 0;
        let below = was.end < old.len() && now.end < new.len();
        if (was.is_empty() && above) || (now.is_empty() && !below && above) {
            was.start -= 1;
            now.start -= 1;
        } else if (was.is_empty() || now.is_empty()) && below {
            was.end += 1;
            now.end += 1;
        }
        match found.last_mut() {
            Some(last) if last.old.end > was.start || last.new.end > now.start => {
                last.old.end = last.old.end.max(was.end);
                last.new.end = last.new.end.max(now.end);
            }
            _ => found.push(Hunk { old: was, new: now }),
        }
    }
    found
}

impl Reading {
    fn of(preview: Preview) -> Self {
        let original = preview.text.trim_end_matches('\n').to_string();
        Reading {
            text: original.clone(),
            blocks: blocks(&original),
            original,
            preview,
            at: 0,
            drag: None,
            picked: None,
            notes: Vec::new(),
            writing: None,
            editing: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_text(&mut self, text: String) {
        self.blocks = blocks(&text);
        self.text = text;
        self.at = self.at.min(self.blocks.len() - 1);
        self.picked = None;
    }

    /// The line of the agent's draft that row `row` of the edited one belongs to, counted from 1.
    fn line_of(&self, row: usize) -> usize {
        let mut moved = 0isize;
        for hunk in hunks(&self.original, &self.text) {
            if row < hunk.new.start {
                break;
            }
            if row < hunk.new.end {
                let last = hunk.old.end.saturating_sub(1).max(hunk.old.start);
                return (hunk.old.start + (row - hunk.new.start)).min(last) + 1;
            }
            moved = hunk.old.end as isize - hunk.new.end as isize;
        }
        (row as isize + moved).max(0) as usize + 1
    }

    pub fn edits(&self) -> Vec<Edit> {
        let (old, new): (Vec<&str>, Vec<&str>) = (self.original.split('\n').collect(), self.text.split('\n').collect());
        let edit = |hunk: Hunk| Edit {
            lines: (hunk.old.start + 1, hunk.old.end.max(hunk.old.start + 1)),
            old: old[hunk.old].join("\n"),
            new: new[hunk.new].join("\n"),
        };
        hunks(&self.original, &self.text).into_iter().map(edit).collect()
    }

    /// Put one edit back to what the agent wrote.
    fn revert(&mut self, at: usize) {
        let Some(hunk) = hunks(&self.original, &self.text).into_iter().nth(at) else { return };
        let old: Vec<&str> = self.original.split('\n').collect();
        let mut new: Vec<&str> = self.text.split('\n').collect();
        new.splice(hunk.new, old[hunk.old].iter().copied());
        let text = new.join("\n");
        self.set_text(text);
    }

    /// The draft with every edit made.
    fn suggested(&self) -> String {
        format!("{}\n", self.text)
    }

    /// The block that holds row `row`, or the one above it.
    fn block_at(&self, row: usize) -> usize {
        self.blocks.iter().rposition(|block| block.rows.start <= row).unwrap_or(0)
    }

    /// The lines of the agent's draft that a block stands for.
    fn lines_of(&self, rows: &Range<usize>) -> (usize, usize) {
        (self.line_of(rows.start), self.line_of(rows.end.max(rows.start + 1) - 1))
    }

    /// The block a note on `lines` is drawn under, which is the last one it reaches.
    fn block_under(&self, lines: (usize, usize)) -> usize {
        self.blocks.iter().rposition(|block| self.line_of(block.rows.start) <= lines.1).unwrap_or(0)
    }

    /// Where a note points when `selected` was dragged over from block `from` to block `to`:
    /// the lines that hold those words, or the whole blocks when they are not found as
    /// written. Anything short of whole lines is carried as a quote.
    pub fn anchor(&self, from: usize, to: usize, selected: &str) -> ((usize, usize), Option<String>) {
        let last = self.blocks.len() - 1;
        let (first, end) = (from.min(to).min(last), from.max(to).min(last));
        let span = self.blocks[first].rows.start..self.blocks[end].rows.end;
        let rows: Vec<&str> = self.text.split('\n').collect();
        let mut words = selected.lines().map(str::trim).filter(|line| !line.is_empty());
        let Some(head) = words.next() else { return (self.lines_of(&span), None) };
        let tail = words.next_back().unwrap_or(head);
        let find = |words: &str, from: usize| (from..span.end).find(|row| rows[*row].contains(words));
        let found = find(head, span.start).and_then(|top| Some(top..find(tail, top)? + 1)).unwrap_or(span);
        let squashed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let whole = squashed(&rows[found.clone()].join("\n")) == squashed(selected);
        let quote = (!whole).then(|| selected.trim().chars().take(QUOTED).collect());
        (self.lines_of(&found), quote)
    }

    /// Open a box for a note on the words selected, when they reach block `at`, or on all of it.
    fn start_note(&mut self, at: usize) {
        self.settle();
        let at = at.min(self.blocks.len() - 1);
        let picked = self.picked.take().filter(|(from, to, _)| (*from.min(to)..=*from.max(to)).contains(&at));
        let (lines, quote) = match picked {
            Some((from, to, words)) => self.anchor(from, to, &words),
            None => (self.lines_of(&self.blocks[at].rows), None),
        };
        self.at = at;
        self.writing = Some(Writing { lines: Some(lines), quote, draft: Field::default().hint("note"), was: None });
        self.show(self.block_under(lines));
    }

    /// Open a kept note again to change it.
    fn rewrite(&mut self, at: usize) {
        let note = self.notes[at].clone();
        self.settle();
        self.notes.retain(|kept| *kept != note);
        let draft = Field::area(&note.text);
        self.writing = Some(Writing { lines: note.lines, quote: note.quote.clone(), draft, was: Some(note) });
    }

    pub fn start_edit(&mut self, at: usize) {
        self.settle();
        let at = at.min(self.blocks.len() - 1);
        let rows: Vec<&str> = self.text.split('\n').collect();
        let source = rows[self.blocks[at].rows.clone()].join("\n");
        self.at = at;
        self.editing = Some(Editing { at, draft: Field::area(&source) });
        self.show(at);
    }

    /// Keep the note or the edit in hand. A note left empty is dropped.
    pub fn settle(&mut self) {
        if let Some(writing) = self.writing.take() {
            let text = writing.draft.text().trim().to_string();
            if !text.is_empty() {
                self.keep(Note { lines: writing.lines, quote: writing.quote, text });
            }
        }
        if let Some(editing) = self.editing.take() {
            let mut rows: Vec<&str> = self.text.split('\n').collect();
            let mut span = self.blocks[editing.at].rows.clone();
            let text = editing.draft.text().trim_end().to_string();
            if text.trim().is_empty() {
                // A block taken out takes the blank line under it too.
                span.end += usize::from(rows.get(span.end).is_some_and(|row| row.trim().is_empty()));
                rows.drain(span);
            } else {
                rows.splice(span, text.split('\n'));
            }
            let text = rows.join("\n");
            if text != self.text {
                self.set_text(text);
            }
        }
    }

    /// Put away the note or the edit in hand, as though it was never opened.
    fn let_go(&mut self) {
        self.editing = None;
        if let Some(was) = self.writing.take().and_then(|writing| writing.was) {
            self.keep(was);
        }
    }

    /// Notes read in the order of the draft, with the general ones first.
    fn keep(&mut self, note: Note) {
        self.notes.push(note);
        self.notes.sort_by_key(|note| note.lines.map_or((0, 0), |(first, last)| (last, first)));
    }

    fn step(&mut self, by: isize) {
        self.at = self.at.saturating_add_signed(by).min(self.blocks.len() - 1);
        self.picked = None;
        self.show(self.at);
    }

    /// Scroll a block into view, with what is under it.
    fn show(&self, at: usize) {
        // The notes on the whole draft are the first row, above the blocks.
        self.scroll.scroll_to_item(at + 1);
    }
}

/// How a note's place reads beside it.
fn place(lines: Option<(usize, usize)>) -> String {
    match lines {
        None => "the whole draft".to_string(),
        Some((first, last)) if first == last => format!("line {first}"),
        Some((first, last)) => format!("lines {first}-{last}"),
    }
}

impl BoardView {
    pub(crate) fn reading_now(&self) -> Option<&Reading> {
        let id = self.reading.as_ref()?;
        self.drafts.iter().find(|draft| &draft.preview.id == id)
    }

    pub(crate) fn reading_mut(&mut self) -> Option<&mut Reading> {
        let id = self.reading.as_ref()?;
        self.drafts.iter_mut().find(|draft| &draft.preview.id == id)
    }

    /// The task whose details or thread is open, when one is.
    fn task_open(&self) -> Option<&str> {
        self.detail.as_deref().or(self.inbox_at.as_deref().filter(|_| self.inbox))
    }

    /// Whether the draft being read shows beside its task's details or thread,
    /// so what the agent said can be read with it.
    pub fn draft_beside(&self) -> bool {
        let task = self.reading_now().and_then(|reading| reading.preview.task.as_deref());
        task.is_some_and(|task| self.task_open() == Some(task) && self.shown_task(task).is_some())
    }

    /// Whether keys go to the draft. Beside its task, a terminal or a reply being typed
    /// there keeps them until the draft is pressed.
    pub fn draft_has_keys(&self) -> bool {
        let replying = self.detail.is_none() && self.inbox && self.inbox_typing;
        let elsewhere = self.detail_tab.is_some() || replying;
        self.reading_now().is_some() && (self.drafting || !elsewhere || !self.draft_beside())
    }

    /// A press landed in the draft, or in the task beside it, and takes the keyboard there.
    pub fn press_draft(&mut self, on: bool, cx: &mut Context<Self>) {
        if on {
            self.answering = None;
        }
        self.drafting = on;
        cx.notify();
    }

    /// Put away a draft whose task is no longer the one that is open. It never floats
    /// over another task, and only a draft with no task on the board stands alone.
    fn drop_stray_draft(&mut self) {
        let task = self.reading_now().and_then(|reading| reading.preview.task.as_deref());
        if task.is_some_and(|task| self.task_open() != Some(task) && self.shown_task(task).is_some()) {
            self.reading = None;
        }
    }

    /// Before each frame: drop a stray draft, and move the keyboard when it changed sides.
    pub fn tend_draft(&mut self) {
        self.drop_stray_draft();
        self.drafting &= self.reading.is_some();
        let has = self.draft_has_keys();
        self.refocus |= std::mem::replace(&mut self.draft_held, has) != has;
    }

    /// Open the draft that waits on the open task, beside it. Opening the task
    /// always does. A draft that arrives while its task is open does so `once`,
    /// so one put away with escape stays away.
    pub fn show_draft_beside(&mut self, once: bool) {
        self.drop_stray_draft();
        if self.reading.is_some() {
            return;
        }
        let Some(task) = self.task_open().map(str::to_string) else { return };
        let waits = |draft: &&Reading| draft.preview.task.as_deref() == Some(task.as_str());
        let Some(id) = self.drafts.iter().find(waits).map(|draft| draft.preview.id.clone()) else { return };
        if self.drafts_shown.insert(id.clone()) || !once {
            self.reading = Some(id);
        }
    }

    /// Bring the drafts in step with the store. What was noted on a draft that
    /// still waits is kept, and a draft that is new is announced.
    pub fn sync_drafts(&mut self, cx: &mut Context<Self>) {
        let waiting = preview::waiting(&cli::store_dir());
        let known = |id: &str| self.drafts.iter().any(|draft| draft.preview.id == id);
        let fresh: Vec<&Preview> = waiting.iter().filter(|preview| !known(&preview.id)).collect();
        let news = |preview: &&&Preview| preview.task.as_deref().is_some_and(|task| self.shown_task(task).is_some());
        let opens = fresh.iter().find(news).filter(|_| self.drafts_read && self.at_rest(cx)).map(|p| p.id.clone());
        if let (Some(first), true) = (fresh.first(), self.drafts_read) {
            self.audio.play("alert");
            if self.notices {
                let body = match &first.task {
                    Some(task) => format!("{task} wants a read before it goes on."),
                    None => "An agent wants a read before it goes on.".to_string(),
                };
                let notice = notice::Notice {
                    id: first.id.clone(),
                    title: "Draft to read".into(),
                    subtitle: first.title.clone(),
                    body,
                    opens: notice::Opens::Draft(first.id.clone()),
                };
                notice::post(&notice, self.audio.muted());
            }
            self.say(format!("a draft to read: {}", first.title), cx);
        }
        self.drafts_read = true;
        let mut kept: Vec<Reading> = std::mem::take(&mut self.drafts);
        kept.retain(|draft| waiting.iter().any(|preview| preview.id == draft.preview.id));
        for preview in waiting {
            if !kept.iter().any(|draft| draft.preview.id == preview.id) {
                kept.push(Reading::of(preview));
            }
        }
        self.drafts = kept;
        if self.reading.is_some() && self.reading_now().is_none() {
            self.reading = None;
        }
        self.drafts_shown.retain(|id| self.drafts.iter().any(|draft| &draft.preview.id == id));
        self.show_draft_beside(true);
        if let Some(id) = opens {
            self.place_draft(&id, cx);
        }
    }

    /// Whether the board is showing with nothing open over it and nothing being typed,
    /// so a draft that arrives takes nobody away from anything.
    fn at_rest(&self, cx: &gpui::App) -> bool {
        let busy = self.task_open().is_some()
            || self.reading.is_some()
            || self.composing.is_some()
            || self.reviewing.is_some()
            || self.renaming.is_some()
            || self.launching.is_some()
            || self.adding.is_some()
            || self.creating.is_some()
            || self.working_in.is_some()
            || self.choosing.is_some()
            || self.closing.is_some()
            || self.configuring.is_some()
            || self.answering.is_some()
            || self.menu.is_some()
            || self.agent_menu.is_some()
            || self.filter_menu
            || self.filtering
            || self.picking
            || self.mixing
            || self.help
            || self.terminals.read(cx).open;
        !busy
    }

    pub fn open_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        self.place_draft(id, cx);
        self.audio.play("press");
    }

    /// Open a draft beside its task: the task's thread when the inbox is open, and the
    /// terminal of the agent that wrote it otherwise, or the details when none runs.
    /// A draft with no task on the board floats alone.
    fn place_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts.iter().find(|draft| draft.preview.id == id) else { return };
        let term = draft.preview.term.clone();
        let task = draft.preview.task.clone().filter(|task| self.shown_task(task).is_some());
        if task.is_none() || task.as_deref() != self.task_open() {
            self.close_overlays();
            match &task {
                Some(task) if self.inbox => self.open_thread(task, cx),
                Some(task) => {
                    self.open_detail(task, cx);
                    self.show_agent_tab(term.as_deref(), cx);
                }
                None => {}
            }
        }
        self.reading = Some(id.to_string());
        self.drafts_shown.insert(id.to_string());
        self.drafting = true;
        cx.notify();
    }

    /// Shown in the header while a draft waits.
    pub fn drafts_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = self.drafts.first()?.preview.id.clone();
        let p = self.palette;
        let label = match self.drafts.len() {
            1 => "1 draft to read".to_string(),
            n => format!("{n} drafts to read"),
        };
        Some(
            self.button("drafts", (IconName::FilePen, label))
                .debug_selector(|| "drafts".to_string())
                .text_color(p.accent_lt)
                .border_color(mix(p.accent, CLEAR, 0.4))
                .on_click(cx.listener(move |view, _, _, cx| view.open_draft(&first, cx)))
                .into_any_element(),
        )
    }

    /// Start a note on the words selected, or on the block the keys are at.
    pub fn note_draft(&mut self, whole: bool, cx: &mut Context<Self>) {
        let Some(reading) = self.reading_mut() else { return };
        if whole {
            reading.settle();
            reading.writing =
                Some(Writing { lines: None, quote: None, draft: Field::default().hint("note"), was: None });
            reading.scroll.scroll_to_item(0);
        } else {
            reading.start_note(reading.at);
        }
        cx.notify();
    }

    /// A drag over the text ended, and what it selected is what the next note is on.
    fn draft_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = self.reading_mut() else { return };
        let Some((from, to)) = reading.drag.take() else { return };
        let words = TextSelection::selected_text(window, cx);
        if !words.trim().is_empty() {
            reading.at = to;
            reading.picked = Some((from, to, words));
        }
        cx.notify();
    }

    fn revert_edit(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(reading) = self.reading_mut() {
            reading.let_go();
            reading.revert(at);
        }
        cx.notify();
    }

    fn drop_note(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(reading) = self.reading_mut().filter(|reading| at < reading.notes.len()) {
            reading.notes.remove(at);
        }
        cx.notify();
    }

    /// Give the verdict the agent waits for, with the notes and the edits.
    pub fn answer_draft(&mut self, verdict: &'static str, cx: &mut Context<Self>) {
        let Some(at) = self.reading.as_ref().and_then(|id| self.drafts.iter().position(|d| &d.preview.id == id)) else {
            return;
        };
        let mut reading = self.drafts.remove(at);
        reading.settle();
        self.reading = None;
        let said = Answer { edits: reading.edits(), suggested: Some(reading.suggested()), notes: reading.notes };
        let (id, title) = (reading.preview.id, reading.preview.title);
        match preview::answer(&cli::store_dir(), &id, verdict, said) {
            Ok(told) => {
                let with = format!("{} note(s) and {} edit(s)", told.notes.len(), told.edits.len());
                // The verdict stays on the task once the agent has read it.
                if let Some(task) = told.task.clone() {
                    let kept = format!("{}\n\n{title}\n{verdict}, with {with}", skbd_ops::thread::SHOWED);
                    let _ = cli::run(|ops| skbd_ops::edit::note(ops, &task, &kept));
                }
                cli::log("action", &format!("{verdict}: the draft \"{title}\", with {with}"));
                self.audio.play("act");
                // The draft closing says it was answered.
                cx.notify();
                let (dir, id) = (cli::store_dir(), told.id.clone());
                let unread = move || preview::read(&dir, &id).is_some();
                let (dir, task, term, by) = (cli::store_dir(), told.task.clone(), told.term.clone(), told.by.clone());
                // The command that showed the draft timed out or was stopped, so its agent is told here.
                let text = move || {
                    preview::discard(&dir, &told.id);
                    let applied = told.from.as_deref().and_then(|draft| preview::leave_suggested(&told, draft));
                    let report = preview::report(&preview::Outcome::Answered(Box::new(told)), applied.as_deref());
                    format!("Your `skbd preview` command stopped waiting before I decided. My decision:\n\n{report}")
                };
                self.send_unread(task, term, by, unread, text, cx);
            }
            Err(err) => {
                cli::log("action", &format!("FAILED: answering the draft \"{title}\": {err}"));
                self.audio.play("error");
                self.say(format!("{err}"), cx);
            }
        }
    }

    /// Take the draft down with no verdict. The agent is told it was cancelled.
    fn discard_draft(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.reading.take() else { return };
        preview::discard(&cli::store_dir(), &id);
        self.drafts.retain(|draft| draft.preview.id != id);
        cx.notify();
    }

    /// The verdict `cmd-enter` gives. Notes and edits ask for changes, and a draft with neither is approved.
    fn verdict_now(&self) -> &'static str {
        let marked = |reading: &Reading| !reading.notes.is_empty() || !reading.edits().is_empty();
        if self.reading_now().is_some_and(marked) { "changes" } else { "approved" }
    }

    /// A box that is open edits itself. The keys that come up here end it, and
    /// with none open they move between the blocks and act on one.
    pub fn prose_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        let Some(reading) = self.reading_mut() else { return };
        let typed = field::key(event);
        if reading.writing.is_some() || reading.editing.is_some() {
            match typed {
                Typed::Cancel => reading.let_go(),
                Typed::Submit => reading.settle(),
                Typed::Edited => {}
            }
            return cx.notify();
        }
        if crate::keys::held(&mods) && stroke.key == "c" {
            self.copy_selection(window, cx);
            return;
        }
        if crate::keys::held(&mods) && stroke.key == "k" {
            return self.note_draft(mods.shift, cx);
        }
        match typed {
            Typed::Cancel => self.reading = None,
            Typed::Submit => {
                let verdict = self.verdict_now();
                return self.answer_draft(verdict, cx);
            }
            Typed::Edited if mods.platform || mods.control || mods.alt => {}
            Typed::Edited => match stroke.key.as_str() {
                "up" | "k" => reading.step(-1),
                "down" | "j" => reading.step(1),
                "c" => reading.start_note(reading.at),
                "e" | "enter" => reading.start_edit(reading.at),
                _ => {}
            },
        }
        cx.notify();
    }

    /// The draft being read. Beside its task it is a pane on the right half, drawn when `float`
    /// is none. Alone it floats in a kit dialog, and is drawn when `float` holds the window's size.
    pub fn prose_layer(&self, float: Option<gpui::Size<gpui::Pixels>>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let reading = self.reading_now()?;
        let p = self.palette;
        let beside = self.draft_beside();
        if self.reading_now().is_some() && float.is_some() == beside {
            return None;
        }
        let text = self.draft_text(reading, cx);
        let verdict = self.verdict_now();
        let keys = self.draft_has_keys() && reading.writing.is_none() && reading.editing.is_none();
        let from = reading.preview.task.clone();
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.reading = None;
            cx.notify();
        };
        let answer = |verdict: &'static str| {
            cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                view.answer_draft(verdict, cx);
            })
        };
        // The verdict the keys would send carries their label.
        let keyed = |label: &str, answers: &str| {
            if keys && verdict == answers {
                crate::keys::shown(&format!("{label}  \u{2318}\u{21b5}"))
            } else {
                label.to_string()
            }
        };
        let over_details = self.detail.is_some();
        let draft = div()
            .id("draft-box")
            .debug_selector(|| "draft-box".to_string())
            .flex()
            .flex_col()
            .gap(px(10.))
            .map(|b| match float {
                Some(window) => b.w_full().max_h(px(f32::from(window.height) * 0.9)),
                None => b.size_full(),
            })
            .px(px(22.))
            .py(px(18.))
            .rounded(px(13.))
            .border_1()
            .border_color(p.accent_dk)
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(p.ink)
                            .child(SharedString::from(reading.preview.title.clone())),
                    )
                    .children(
                        from.map(|task| {
                            div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(task))
                        }),
                    ),
            )
            .children(reading.preview.on_accept.as_ref().map(|what| {
                div()
                    .debug_selector(|| "draft-on-accept".to_string())
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(mix(p.mine, CLEAR, 0.5))
                    .text_size(px(12.))
                    .text_color(p.ink)
                    .child(SharedString::from(format!("Approving lets the agent {what}.")))
            }))
            .child(text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // The row wraps in a narrow pane, so the verdicts stay in reach.
                    .flex_wrap()
                    .justify_end()
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .mr_auto()
                            .child(self.button("draft-discard", "discard").on_click(cx.listener(|view, _, _, cx| {
                                cx.stop_propagation();
                                view.discard_draft(cx);
                            })))
                            .child(
                                self.button(
                                    "draft-add-note",
                                    (IconName::MessageSquarePlus, crate::keys::shown("note on all  \u{21e7}\u{2318}K")),
                                )
                                .on_click(cx.listener(|view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.note_draft(true, cx);
                                })),
                            ),
                    )
                    .child(
                        self.button("draft-later", "later  esc")
                            .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                    )
                    .child(self.button("draft-reject", "reject").on_click(answer("rejected")))
                    .child(
                        self.button("draft-changes", keyed("ask for changes", "changes")).on_click(answer("changes")),
                    )
                    .child(self.gold("draft-approve", keyed("approve", "approved")).on_click(answer("approved"))),
            );
        if float.is_some() {
            return Some(draft.into_any_element());
        }
        Some(
            div()
                .id("draft-shade")
                .debug_selector(|| "draft-shade".to_string())
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .w(gpui::relative(1. - self.split))
                .flex()
                .items_center()
                .justify_center()
                .pt(px(54.))
                .pb(px(36.))
                .px(px(10.))
                // Over a task's details the backdrop is darkened on that half, so it is on this one too.
                .when(over_details, |shade| shade.bg(gpui::rgba(0x04060cbd)))
                .occlude()
                .capture_any_mouse_down(cx.listener(|view, _, _, cx| view.press_draft(true, cx)))
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                // The kit's handle on the seam drags the split between the task and its draft.
                .on_drag_move(cx.listener(|view, moved: &gpui::DragMoveEvent<Seam>, _, cx| {
                    // The task keeps room for its fields, and the draft for its row of buttons.
                    let wide = view.area.size.width;
                    let at =
                        (moved.event.position.x - view.area.left()).clamp(px(420.), (wide - px(640.)).max(px(420.)));
                    view.split = at / wide;
                    cx.notify();
                }))
                // It runs between the header and the footer, as the panes do.
                .child(
                    div().absolute().left_0().top(px(54.)).bottom(px(36.)).w(px(0.)).child(
                        gpui::component::resizable::resize_handle::<Seam, Seam>("draft-seam", gpui::Axis::Horizontal)
                            .inside(gpui::component::resizable::HandleEdge::Leading)
                            .on_drag(Seam, |seam, _, _, cx| cx.new(|_| seam.clone()))
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    ),
                )
                .child(draft)
                .into_any_element(),
        )
    }
}

impl BoardView {
    /// The draft's blocks, each with its edits, its notes and any open box under it.
    fn draft_text(&self, reading: &Reading, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let found = hunks(&reading.original, &reading.text);
        // An edit is drawn under the last block it reaches, as a note is.
        let edit_under: Vec<usize> =
            found.iter().map(|hunk| reading.block_at(hunk.new.end.max(hunk.new.start + 1) - 1)).collect();
        let notes_under = |at: Option<usize>| -> Vec<AnyElement> {
            let here = reading.notes.iter().enumerate();
            let here = here.filter(|(_, note)| note.lines.map(|lines| reading.block_under(lines)) == at);
            here.map(|(n, note)| self.note_card(n, note, cx)).collect()
        };
        let writing_under = |at: Option<usize>| {
            let open = reading.writing.as_ref();
            let here = open.filter(|writing| writing.lines.map(|lines| reading.block_under(lines)) == at);
            here.map(|writing| self.note_box(writing, cx))
        };
        let general = div()
            .flex()
            .flex_col()
            .pl(px(GUTTER))
            .pr(px(12.))
            .children(notes_under(None))
            .children(writing_under(None));
        let rows = reading.blocks.iter().enumerate().map(|(at, block)| {
            let lines = reading.lines_of(&block.rows);
            let noted = |(first, last): (usize, usize)| first <= lines.1 && last >= lines.0;
            let edited = found.iter().any(|h| h.new.start < block.rows.end && h.new.end > block.rows.start);
            let mark = if edited {
                p.good
            } else if reading.notes.iter().filter_map(|note| note.lines).any(noted) {
                p.mine
            } else {
                CLEAR
            };
            let editing = reading.editing.as_ref().filter(|editing| editing.at == at);
            let body = match editing {
                Some(editing) => self.edit_box(editing, cx),
                None => self.block_text(at, block, reading, cx),
            };
            let here = at == reading.at;
            let group = SharedString::from(format!("draft-block-{at}"));
            let tool = |name: &str, icon: IconName, tip: &'static str| {
                let id = format!("draft-{name}-{at}");
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .w(px(18.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(p.ink_dim)
                    .cursor_pointer()
                    .when(!here, |tool| tool.opacity(0.).group_hover(group.clone(), |tool| tool.opacity(1.)))
                    .hover(move |tool| tool.bg(p.accent).text_color(p.bg))
                    .tooltip(crate::overlay::tip(tip))
                    .child(crate::kit::sign(icon, 12.))
            };
            let gutter = div()
                .flex()
                .flex_none()
                .w(px(GUTTER - 8.))
                .pt(px(1.))
                .gap(px(1.))
                .child(
                    div()
                        .w(px(24.))
                        .pr(px(4.))
                        .pt(px(2.))
                        .text_right()
                        .font_family(MONO)
                        .text_size(px(10.))
                        .text_color(p.ink_faint)
                        .child(SharedString::from(lines.0.to_string())),
                )
                .when(editing.is_none(), |gutter| {
                    gutter
                        .child(
                            tool("note", IconName::MessageSquarePlus, "note on this or the selected words (C)")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(reading) = view.reading_mut() {
                                        reading.start_note(at);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(tool("edit", IconName::Pencil, "edit (E)").on_click(cx.listener(
                            move |view, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(reading) = view.reading_mut() {
                                    reading.start_edit(at);
                                }
                                cx.notify();
                            },
                        )))
                });
            let changed = edit_under.iter().enumerate().filter(|(_, under)| **under == at);
            let changed: Vec<AnyElement> = changed.map(|(n, _)| self.edit_card(n, cx)).collect();
            div()
                .flex()
                .flex_col()
                .pr(px(12.))
                .child(
                    div()
                        .debug_selector(move || format!("draft-block-{at}"))
                        .group(group.clone())
                        .flex()
                        .py(px(4.))
                        .rounded(px(5.))
                        .when(here, |row| row.bg(mix(p.accent, CLEAR, 0.07)))
                        .hover(move |row| row.bg(mix(p.accent, CLEAR, 0.1)))
                        .child(gutter)
                        .child(div().flex_1().min_w(px(0.)).pl(px(8.)).border_l_2().border_color(mark).child(body)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pl(px(GUTTER))
                        .children(changed)
                        .children(notes_under(Some(at)))
                        .children(writing_under(Some(at))),
                )
        });
        let rows: Vec<AnyElement> = rows.map(IntoElement::into_any_element).collect();
        div()
            .debug_selector(|| "draft-text".to_string())
            .flex_1()
            .min_h(px(160.))
            .flex()
            .flex_col()
            .rounded(px(7.))
            .border_1()
            .border_color(p.line)
            .bg(gpui::Rgba { a: 0.35, ..BLACK })
            .overflow_hidden()
            // The selection is read as the press ends, before whatever is under it hears of it.
            .capture_any_mouse_up(cx.listener(|view, _, window, cx| view.draft_picked(window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|view, _, window, cx| view.draft_picked(window, cx)))
            .child(
                div()
                    .id("draft-rows")
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .py(px(8.))
                    .overflow_y_scroll()
                    .track_scroll(&reading.scroll)
                    .child(general)
                    .children(rows),
            )
            .vertical_scrollbar(&reading.scroll)
            .into_any_element()
    }

    /// A block as it reads, or as it is written when markdown would hide it.
    fn block_text(&self, at: usize, block: &Block, reading: &Reading, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let key = format!("draft-{}-{at}", reading.preview.id);
        let shown = if block.raw {
            let text = self.selectable(key, block.source.clone(), cx);
            text.font_family(MONO).text_size(px(11.)).text_color(p.ink_faint).into_any_element()
        } else {
            let text = self.markdown(key, block.source.clone(), px(14.), cx);
            text.selection_format(SelectionFormat::Source).into_any_element()
        };
        div()
            .debug_selector(move || format!("draft-body-{at}"))
            .text_size(px(13.))
            .text_color(p.ink)
            .capture_any_mouse_down(cx.listener(move |view, _, _, cx| {
                if let Some(reading) = view.reading_mut() {
                    reading.at = at;
                    reading.picked = None;
                    reading.drag = Some((at, at));
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |view, _, _, _| {
                if let Some((_, over)) = view.reading_mut().and_then(|reading| reading.drag.as_mut()) {
                    *over = at;
                }
            }))
            .child(shown)
            .into_any_element()
    }

    /// The frame of a box open inside the draft, with what ends it.
    fn draft_box(&self, inside: gpui::Div, keep: String, cx: &Context<Self>) -> gpui::Div {
        let p = self.palette;
        inside.child(
            div()
                .flex()
                .justify_end()
                .gap(px(6.))
                .child(self.button("draft-drop", "cancel  esc").on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(reading) = view.reading_mut() {
                        reading.let_go();
                    }
                    cx.notify();
                })))
                .child(self.key("draft-keep", keep, p.accent_lt).debug_selector(|| "draft-keep".to_string()).on_click(
                    cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(reading) = view.reading_mut() {
                            reading.settle();
                        }
                        cx.notify();
                    }),
                )),
        )
    }

    fn edit_box(&self, editing: &Editing, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let text = div()
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.good)
            .bg(gpui::Rgba { a: 0.35, ..BLACK })
            .font_family(MONO)
            .text_color(p.ink)
            .children(editing.draft.lines("draft-edit-input"));
        self.draft_box(
            div().flex().flex_col().gap(px(6.)).child(text),
            crate::keys::shown("save edit  \u{2318}\u{21b5}"),
            cx,
        )
        .into_any_element()
    }

    fn note_box(&self, writing: &Writing, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let text = div()
            .debug_selector(|| "draft-note-input".to_string())
            .min_h(px(38.))
            .text_color(p.ink)
            .children(writing.draft.lines("draft-note"));
        let inside = note_frame(&p)
            .border_color(p.mine)
            .child(note_head(&p, writing.lines))
            .children(writing.quote.as_deref().map(|words| quoted(&p, words)))
            .child(text);
        self.draft_box(inside, crate::keys::shown("save note  \u{2318}\u{21b5}"), cx).into_any_element()
    }

    fn note_card(&self, at: usize, note: &Note, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let drop = div()
            .id(SharedString::from(format!("draft-note-drop-{at}")))
            .debug_selector(move || format!("draft-note-drop-{at}"))
            .px(px(4.))
            .text_size(px(12.))
            .text_color(p.ink_faint)
            .cursor_pointer()
            .hover(move |x| x.text_color(p.ink))
            .tooltip(crate::overlay::tip("delete note"))
            .child(crate::kit::sign(IconName::X, 12.))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.drop_note(at, cx);
            }));
        note_frame(&p)
            .id(SharedString::from(format!("draft-card-{at}")))
            .debug_selector(move || format!("draft-card-{at}"))
            .border_color(mix(p.mine, CLEAR, 0.5))
            .cursor_pointer()
            .hover(move |card| card.border_color(p.mine))
            .tooltip(crate::overlay::tip("edit note"))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                if let Some(reading) = view.reading_mut().filter(|reading| at < reading.notes.len()) {
                    reading.rewrite(at);
                }
                cx.notify();
            }))
            .child(div().flex().child(note_head(&p, note.lines).flex_1()).child(drop))
            .children(note.quote.as_deref().map(|words| quoted(&p, words)))
            .child(div().text_size(px(13.)).text_color(p.ink).child(SharedString::from(note.text.clone())))
            .into_any_element()
    }

    fn edit_card(&self, at: usize, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        div()
            .debug_selector(move || format!("draft-changed-{at}"))
            .flex()
            .gap(px(8.))
            .py(px(2.))
            .text_size(px(11.))
            .text_color(p.good)
            .child("your edit")
            .child(
                div()
                    .id(SharedString::from(format!("draft-edit-revert-{at}")))
                    .debug_selector(move || format!("draft-edit-revert-{at}"))
                    .cursor_pointer()
                    .text_color(p.ink_dim)
                    .hover(move |x| x.text_color(p.ink))
                    .child(crate::kit::marked(IconName::Undo2, "undo"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.revert_edit(at, cx);
                    })),
            )
            .into_any_element()
    }
}

/// The card a note is written in and then kept in.
fn note_frame(p: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .my(px(4.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(7.))
        .border_1()
        .bg(mix(p.mine, CLEAR, 0.1))
}

fn note_head(p: &Palette, lines: Option<(usize, usize)>) -> gpui::Div {
    div().text_size(px(10.)).text_color(p.ink_faint).child(SharedString::from(format!("note on {}", place(lines))))
}

/// The words a note is about.
fn quoted(p: &Palette, words: &str) -> gpui::Div {
    div()
        .pl(px(8.))
        .border_l_2()
        .border_color(mix(p.mine, CLEAR, 0.6))
        .text_size(px(12.))
        .text_color(p.ink_dim)
        .child(SharedString::from(words.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str) -> Reading {
        Reading::of(Preview { text: text.into(), ..Preview::default() })
    }

    #[test]
    fn a_note_points_at_the_lines_that_hold_the_words_selected() {
        let reading = reading("# Title\n\nfirst line\nsecond **line**\n\nthird\n");
        // Words inside a line are quoted, and the line is found inside its block.
        assert_eq!(reading.anchor(1, 1, "second"), ((4, 4), Some("second".to_string())));
        // A whole line needs no quote, and neither does a whole block.
        assert_eq!(reading.anchor(1, 1, "second **line**"), ((4, 4), None));
        assert_eq!(reading.anchor(1, 1, "first line\nsecond **line**"), ((3, 4), None));
        // A drag up the page across blocks names every line it touches.
        assert_eq!(reading.anchor(2, 1, "line\n\nthi"), ((3, 6), Some("line\n\nthi".to_string())));
        // Words that are not there as written stand for the blocks they were dragged over.
        assert_eq!(reading.anchor(1, 2, "second line"), ((3, 6), Some("second line".to_string())));
        assert_eq!(place(Some((1, 2))), "lines 1-2");
    }

    #[test]
    fn a_note_stays_under_its_block_and_an_edit_replaces_one() {
        let mut reading = reading("one\n\ntwo\n\nthree");
        reading.start_note(2);
        reading.writing.as_mut().unwrap().draft.set("why?");
        // Opening something else keeps the note in hand.
        reading.start_edit(0);
        assert_eq!(reading.notes[0].lines, Some((5, 5)));
        reading.editing.as_mut().unwrap().draft.set("one\n\nand a half");
        reading.settle();
        assert_eq!((reading.text.as_str(), reading.blocks.len()), ("one\n\nand a half\n\ntwo\n\nthree", 4));
        assert_eq!(reading.block_under((5, 5)), 3, "the note moved down with its block");
        // Changing a note and letting go leaves it as it was.
        reading.rewrite(0);
        assert!(reading.notes.is_empty());
        reading.let_go();
        assert_eq!(reading.notes[0].text, "why?");
        // Emptying a block takes it out.
        reading.start_edit(2);
        reading.editing.as_mut().unwrap().draft.set("");
        reading.settle();
        assert_eq!(reading.text, "one\n\nand a half\n\nthree");
    }

    #[test]
    fn edits_are_kept_as_suggestions_against_the_lines_they_change() {
        let mut reading = reading("first line\nsecond line\nthird");
        // A line added under the last one belongs to the last one.
        reading.text = "first line\n2nd line\nthird\nfourth".into();
        let edits = reading.edits();
        assert_eq!(edits[0], Edit { lines: (2, 2), old: "second line".into(), new: "2nd line".into() });
        assert_eq!(edits[1], Edit { lines: (3, 3), old: "third".into(), new: "third\nfourth".into() });
        assert_eq!(reading.suggested(), "first line\n2nd line\nthird\nfourth\n");
        // A note keeps pointing at the agent's own lines, whatever was added above it.
        assert_eq!((0..4).map(|row| reading.line_of(row)).collect::<Vec<_>>(), [1, 2, 3, 3]);
        // Putting both back leaves the draft as it came.
        reading.revert(1);
        reading.revert(0);
        assert!(reading.edits().is_empty());
        assert_eq!(reading.text, "first line\nsecond line\nthird");
        // Deleting a whole line is one edit across it and the line it joins.
        reading.text = "second line\nthird".into();
        let joined = Edit { lines: (1, 2), old: "first line\nsecond line".into(), new: "second line".into() };
        assert_eq!(reading.edits(), [joined]);
        assert_eq!(reading.line_of(1), 3);
    }
}

/// What a drag of the seam between a task and its draft carries. It draws nothing.
#[derive(Clone)]
struct Seam;

impl gpui::Render for Seam {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

//! Reading a draft an agent put up with `skbd preview`: the text, notes on a
//! line or on the words selected, edits made in place and kept as
//! suggestions, and a verdict the agent is waiting for.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::component::input::{
    Editor, EditorState, InputEvent, LineDecoration, LineDecorationCollection, LineDecorationProvider,
};
use gpui::component::scroll::ScrollableElement as _;
use gpui::{
    AnyElement, App, Context, Entity, EntityId, FocusHandle, Focusable, Hsla, SharedString, Subscription, Window, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};
use similar::{Algorithm, DiffOp, capture_diff_slices};
use skbd_ops::preview::{self, Answer, Edit, Note, Preview};

use crate::card::MONO;
use crate::field::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli, notice};

/// The longest stretch of selected words a note carries with it.
const QUOTED: usize = 400;

/// A draft that waits for a verdict, with what has been noted on it so far.
pub struct Reading {
    pub preview: Preview,
    /// The draft as the agent wrote it.
    original: String,
    /// The draft as it stands in the editor. Where it differs is a suggestion.
    pub text: String,
    /// `text` was changed from outside the editor, which has yet to be told.
    stale: bool,
    editor: Option<Editing>,
    pub notes: Vec<Note>,
    /// The note being written.
    pub writing: Option<Writing>,
}

/// The kit's editor over a draft, and the lines it tints.
struct Editing {
    state: Entity<EditorState>,
    marks: Rc<Marks>,
    _heard: Subscription,
    _tints: LineDecorationCollection,
}

/// The rows of the editor that carry an edit or a note, and their tints.
#[derive(Default)]
struct Marks {
    rows: RefCell<Vec<(usize, Hsla)>>,
}

impl LineDecorationProvider for Marks {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<LineDecoration> {
        let marked = self.rows.borrow();
        let shown = marked.iter().filter(|(row, _)| rows.contains(row));
        shown.map(|(row, tint)| LineDecoration::new(*row).with_background(*tint)).collect()
    }
}

pub struct Writing {
    pub lines: Option<(usize, usize)>,
    pub quote: Option<String>,
    pub draft: crate::field::Field,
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
            original,
            preview,
            stale: false,
            editor: None,
            notes: Vec::new(),
            writing: None,
        }
    }

    /// The line of the agent's draft that row `row` of the editor belongs to, counted from 1.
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
        self.text = new.join("\n");
        self.stale = true;
    }

    /// Stand in for typing: the draft as the editor would hold it after an edit.
    #[cfg(feature = "pictures")]
    pub fn suggest(&mut self, text: &str) {
        self.text = text.to_string();
        self.stale = true;
    }

    /// The draft with every edit made.
    fn suggested(&self) -> String {
        format!("{}\n", self.text)
    }

    /// The rows of the editor to tint: the ones an edit changed, and the ones a note points at.
    fn tints(&self, edited: Hsla, noted: Hsla) -> Vec<(usize, Hsla)> {
        let mut rows: Vec<(usize, Hsla)> = Vec::new();
        for hunk in hunks(&self.original, &self.text) {
            rows.extend(hunk.new.map(|row| (row, edited)));
        }
        let pointed = |line: usize| self.notes.iter().any(|n| n.lines.is_some_and(|(a, b)| line >= a && line <= b));
        for row in 0..self.text.split('\n').count() {
            if pointed(self.line_of(row)) && !rows.iter().any(|(marked, _)| *marked == row) {
                rows.push((row, noted));
            }
        }
        rows
    }

    /// Where a new note points when `selected` is what the editor has selected:
    /// the lines the selection touches, or the cursor's line. Words selected
    /// inside those lines are carried as a quote.
    pub fn anchor(&self, selected: Range<usize>) -> ((usize, usize), Option<String>) {
        let text = self.text.as_str();
        let (from, to) = (selected.start.min(text.len()), selected.end.min(text.len()));
        let line = |at: usize| self.line_of(text[..at].matches('\n').count());
        if from >= to {
            return ((line(from), line(from)), None);
        }
        let bytes = text.as_bytes();
        // A selection that ends at the start of a line does not reach into it.
        let end = if bytes[to - 1] == b'\n' { to - 1 } else { to };
        let lines = (line(from), line(end.max(from)));
        let whole = (from == 0 || bytes[from - 1] == b'\n')
            && (to == text.len() || bytes[to - 1] == b'\n' || bytes[to] == b'\n');
        let quote: String = text[from..to].chars().take(QUOTED).collect();
        (lines, (!whole && !quote.trim().is_empty()).then(|| quote.trim().to_string()))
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
        task.is_some() && task == self.task_open()
    }

    /// Open the draft that waits on the open task, beside it. Opening the task
    /// always does. A draft that arrives while its task is open does so `once`,
    /// so one put away with escape stays away.
    pub fn show_draft_beside(&mut self, once: bool) {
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
    }

    pub fn open_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.drafts.iter().find(|draft| draft.preview.id == id) {
            // A draft of the task that is open stays beside it.
            if draft.preview.task.as_deref().is_none_or(|task| Some(task) != self.task_open()) {
                self.close_overlays();
            }
            self.reading = Some(id.to_string());
            self.audio.play("press");
        }
        cx.notify();
    }

    /// Shown in the header while a draft waits.
    pub fn drafts_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = self.drafts.first()?.preview.id.clone();
        let p = self.palette;
        let label = match self.drafts.len() {
            1 => "\u{270e} 1 draft to read".to_string(),
            n => format!("\u{270e} {n} drafts to read"),
        };
        Some(
            self.button("drafts", label)
                .debug_selector(|| "drafts".to_string())
                .text_color(p.accent_lt)
                .border_color(mix(p.accent, CLEAR, 0.4))
                .on_click(cx.listener(move |view, _, _, cx| view.open_draft(&first, cx)))
                .into_any_element(),
        )
    }

    /// Start a note where the selection is, or on the whole draft.
    fn note_draft(&mut self, whole: bool, cx: &mut Context<Self>) {
        let Some(reading) = self.reading_mut() else { return };
        let selected = reading.editor.as_ref().map(|editing| editing.state.read(cx).selected_range());
        let (lines, quote) = match (whole, selected) {
            (false, Some(selected)) => {
                Some(reading.anchor(selected.start..selected.end)).map(|(l, q)| (Some(l), q)).unwrap()
            }
            _ => (None, None),
        };
        reading.writing = Some(Writing { lines, quote, draft: crate::field::Field::default() });
        cx.notify();
    }

    fn keep_note(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = self.reading_mut() else { return };
        if let Some(writing) = reading.writing.take() {
            let text = writing.draft.text().trim().to_string();
            if !text.is_empty() {
                reading.notes.push(Note { lines: writing.lines, quote: writing.quote, text });
                // Notes read in the order of the draft, with the general ones first.
                reading.notes.sort_by_key(|note| note.lines.map_or((0, 0), |(first, last)| (last, first)));
            }
        }
        cx.notify();
    }

    fn revert_edit(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(reading) = self.reading_mut() {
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
        let reading = self.drafts.remove(at);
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
                self.say(format!("{verdict}: {title}"), cx);
                let (dir, id) = (cli::store_dir(), told.id.clone());
                let unread = move || preview::read(&dir, &id).is_some();
                let (dir, task, term) = (cli::store_dir(), told.task.clone(), told.term.clone());
                // The command that showed the draft timed out or was stopped, so its agent is told here.
                let text = move || {
                    preview::discard(&dir, &told.id);
                    let applied = told.from.as_deref().and_then(|draft| preview::leave_suggested(&told, draft));
                    let report = preview::report(&preview::Outcome::Answered(Box::new(told)), applied.as_deref());
                    format!("Your `skbd preview` command stopped waiting before I decided. My decision:\n\n{report}")
                };
                self.send_unread(task, term, unread, text, cx);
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
        self.say("discarded the draft", cx);
    }

    /// The verdict `cmd-enter` gives. Notes and edits ask for changes, and a draft with neither is approved.
    fn verdict_now(&self) -> &'static str {
        let marked = |reading: &Reading| !reading.notes.is_empty() || !reading.edits().is_empty();
        if self.reading_now().is_some_and(marked) { "changes" } else { "approved" }
    }

    /// The editor and the note's box edit themselves. The keys that come up here end something.
    pub fn prose_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        let Some(reading) = self.reading_mut() else { return };
        if reading.writing.is_some() {
            match field::key(event) {
                Typed::Cancel => reading.writing = None,
                Typed::Submit => return self.keep_note(cx),
                Typed::Edited => {}
            }
            return cx.notify();
        }
        if mods.platform && stroke.key == "k" {
            return self.note_draft(mods.shift, cx);
        }
        match field::key(event) {
            Typed::Cancel => self.reading = None,
            Typed::Submit => {
                let verdict = self.verdict_now();
                return self.answer_draft(verdict, cx);
            }
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// The editor reported an edit to the draft it holds.
    fn draft_edited(&mut self, id: EntityId, text: String, cx: &mut Context<Self>) {
        let edited =
            |draft: &&mut Reading| draft.editor.as_ref().is_some_and(|editing| editing.state.entity_id() == id);
        if let Some(reading) = self.drafts.iter_mut().find(edited) {
            reading.text = text;
            reading.stale = false;
        }
        cx.notify();
    }

    /// Give the open draft its editor, and keep the editor's text and tints in step.
    /// What comes back is the editor's focus, for when the draft has the keyboard.
    pub fn tend_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(EntityId, FocusHandle)> {
        let p = self.palette;
        let reading = self.reading_mut()?;
        if reading.editor.is_none() {
            let text = reading.text.clone();
            let state = cx.new(|cx| {
                let mut state = EditorState::new(window, cx).soft_wrap(true).line_number(true).folding(false);
                state.set_value(text, window, cx);
                state
            });
            let heard = cx.subscribe_in(&state, window, |view, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    view.draft_edited(state.entity_id(), text, cx);
                }
            });
            let marks = Rc::new(Marks::default());
            let tints = state.update(cx, |state, cx| state.create_line_decorations_collection(marks.clone(), cx));
            reading.editor = Some(Editing { state, marks, _heard: heard, _tints: tints });
            reading.stale = false;
        }
        let stale = std::mem::take(&mut reading.stale);
        let rows = reading.tints(mix(p.good, CLEAR, 0.14).into(), mix(p.mine, CLEAR, 0.16).into());
        let (text, editing) = (reading.text.clone(), reading.editor.as_ref()?);
        if stale {
            editing.state.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        if *editing.marks.rows.borrow() != rows {
            *editing.marks.rows.borrow_mut() = rows;
            editing.state.update(cx, |_, cx| cx.notify());
        }
        Some((editing.state.entity_id(), editing.state.read(cx).focus_handle(cx)))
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
        let note_lines = reading
            .writing
            .as_ref()
            .map(|writing| (place(writing.lines), writing.quote.clone(), writing.draft.lines("draft-note")));
        let note_card = |at: usize, note: &Note| {
            let id = format!("draft-note-{at}");
            div()
                .debug_selector(move || id)
                .flex()
                .gap(px(8.))
                .ml(px(44.))
                .my(px(3.))
                .px(px(9.))
                .py(px(5.))
                .rounded(px(6.))
                .border_1()
                .border_color(mix(p.mine, CLEAR, 0.5))
                .bg(mix(p.mine, CLEAR, 0.12))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(p.ink_faint)
                                .child(SharedString::from(place(note.lines))),
                        )
                        .children(note.quote.as_ref().map(|quote| {
                            div()
                                .text_size(px(11.))
                                .text_color(p.ink_dim)
                                .child(SharedString::from(format!("\u{201c}{quote}\u{201d}")))
                        }))
                        .child(div().text_size(px(12.)).text_color(p.ink).child(SharedString::from(note.text.clone()))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("draft-note-drop-{at}")))
                        .debug_selector(move || format!("draft-note-drop-{at}"))
                        .text_size(px(12.))
                        .text_color(p.ink_faint)
                        .cursor_pointer()
                        .hover(move |x| x.text_color(p.ink))
                        .child("\u{00d7}")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.drop_note(at, cx);
                        })),
                )
        };
        let edits = reading.edits();
        let edit_card = |at: usize, edit: &Edit| {
            div()
                .debug_selector(move || format!("draft-edit-{at}"))
                .flex()
                .items_center()
                .gap(px(8.))
                .ml(px(44.))
                .my(px(2.))
                .text_size(px(10.))
                .text_color(p.ink_faint)
                .child(SharedString::from(format!("your edit to {}", place(Some(edit.lines)))))
                .child(
                    div()
                        .id(SharedString::from(format!("draft-edit-revert-{at}")))
                        .debug_selector(move || format!("draft-edit-revert-{at}"))
                        .cursor_pointer()
                        .text_color(p.ink_dim)
                        .hover(move |x| x.text_color(p.ink))
                        .child("\u{00d7} put back")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.revert_edit(at, cx);
                        })),
                )
        };
        // The notes and the edits read under the editor, in the order of the draft.
        let mut marks: Vec<AnyElement> = Vec::new();
        marks.extend(reading.notes.iter().enumerate().map(|(at, note)| note_card(at, note).into_any_element()));
        marks.extend(edits.iter().enumerate().map(|(at, edit)| edit_card(at, edit).into_any_element()));
        let editor = reading.editor.as_ref().map(|editing| {
            // The editor takes a set height, so it fills a box pinned to the frame's edges.
            let editor = Editor::new(&editing.state).appearance(false).h(gpui::relative(1.));
            div().absolute().inset_0().font_family(MONO).text_size(px(12.)).child(editor)
        });
        let verdict = self.verdict_now();
        let hint = if reading.writing.is_some() {
            "\u{2318}\u{21b5} keep the note  \u{00b7}  esc drops it".to_string()
        } else {
            format!(
                "type to suggest an edit  \u{00b7}  \u{2318}K note on the selection  \u{00b7}  \u{21e7}\u{2318}K note on the whole draft  \u{00b7}  \u{2318}\u{21b5} {}",
                if verdict == "approved" { "approve" } else { "ask for changes" }
            )
        };
        let from = match &reading.preview.task {
            Some(task) => format!("from the agent on {task}"),
            None => "from an agent".to_string(),
        };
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
            .child(crate::card::lettering("draft to read".to_string(), 13., &p))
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
                    .child(div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(from))),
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
            .child(
                div()
                    .id("draft-text")
                    .debug_selector(|| "draft-text".to_string())
                    .flex_1()
                    .min_h(px(160.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.line)
                    .bg(gpui::Rgba { a: 0.35, ..BLACK })
                    .text_color(p.ink)
                    .relative()
                    .overflow_hidden()
                    .children(editor),
            )
            .when(!marks.is_empty(), |draft| {
                draft.child(
                    div()
                        .id("draft-marks")
                        .flex()
                        .flex_col()
                        .flex_none()
                        .max_h(px(170.))
                        .overflow_y_scrollbar()
                        .children(marks),
                )
            })
            .children(note_lines.map(|(place, quote, lines)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_faint)
                            .child(SharedString::from(format!("note on {place}"))),
                    )
                    .children(quote.map(|quote| {
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_dim)
                            .child(SharedString::from(format!("\u{201c}{quote}\u{201d}")))
                    }))
                    .child(
                        div()
                            .id("draft-note-text")
                            .debug_selector(|| "draft-note-input".to_string())
                            .px(px(10.))
                            .py(px(8.))
                            .min_h(px(54.))
                            .max_h(px(160.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.accent)
                            .bg(gpui::Rgba { a: 0.35, ..BLACK })
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .overflow_y_scroll()
                            .children(lines),
                    )
            }))
            .child(div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(hint)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.button("draft-discard", "discard").on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        view.discard_draft(cx);
                    })))
                    .child(self.button("draft-add-note", "note  \u{2318}K").on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        view.note_draft(false, cx);
                    })))
                    .child(div().flex_1())
                    .child(
                        self.button("draft-later", "later  esc")
                            .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                    )
                    .child(self.button("draft-reject", "reject").on_click(answer("rejected")))
                    .child(self.button("draft-changes", "ask for changes").on_click(answer("changes")))
                    .child(self.gold("draft-approve", "approve").on_click(answer("approved"))),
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
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                // The kit's handle on the seam drags the split between the task and its draft.
                .on_drag_move(cx.listener(|view, moved: &gpui::DragMoveEvent<Seam>, window, cx| {
                    // The task keeps room for its fields, and the draft for its row of buttons.
                    let wide = window.viewport_size().width;
                    let at = moved.event.position.x.clamp(px(420.), (wide - px(640.)).max(px(420.)));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str) -> Reading {
        Reading::of(Preview { text: text.into(), ..Preview::default() })
    }

    #[test]
    fn a_note_points_at_the_lines_the_selection_touches() {
        let reading = reading("first line\nsecond line\nthird\n");
        // With nothing selected it is the cursor's line.
        assert_eq!(reading.anchor(0..0), ((1, 1), None));
        // Words inside a line are quoted.
        assert_eq!(reading.anchor(11..17), ((2, 2), Some("second".to_string())));
        // Whole lines are not, and a selection that stops at a line's start does not reach into it.
        assert_eq!(reading.anchor(0..23), ((1, 2), None));
        // A selection across lines names every line it touches.
        assert_eq!(reading.anchor(6..14), ((1, 2), Some("line\nsec".to_string())));
        assert_eq!(place(Some((1, 2))), "lines 1-2");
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

//! Reading a draft an agent put up with `skbd preview`: the text, notes on a
//! line or on the words selected, edits made in place and kept as
//! suggestions, and a verdict the agent is waiting for.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::preview::{self, Answer, Edit, Note, Preview};

use crate::card::MONO;
use crate::draft::{Ch, Draft, Mark};
use crate::textbox::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli, notice};

/// The longest stretch of selected words a note carries with it.
const QUOTED: usize = 400;

/// A draft that waits for a verdict, with what has been noted on it so far.
pub struct Reading {
    pub preview: Preview,
    /// The draft's text, with each edit made to it marked as a suggestion.
    pub text: Draft,
    pub notes: Vec<Note>,
    /// The note being written.
    pub writing: Option<Writing>,
}

pub struct Writing {
    pub lines: Option<(usize, usize)>,
    pub quote: Option<String>,
    pub draft: Draft,
}

impl Reading {
    fn of(preview: Preview) -> Self {
        let text = Draft::plain(preview.text.trim_end_matches('\n'));
        Reading { text: Draft { cursor: 0, tracked: true, ..text }, preview, notes: Vec::new(), writing: None }
    }

    /// The line of the agent's draft a place in the text is on, counted from 1.
    /// Lines the person added are not counted.
    fn line_of(&self, at: usize) -> usize {
        let before = &self.text.chars[..at.min(self.text.chars.len())];
        1 + before.iter().filter(|ch| ch.c == '\n' && ch.mark != Mark::Added).count()
    }

    /// The stretches of text between line ends the person left alone, each
    /// with the edit made in it. A stretch nobody touched is left out.
    fn edited_spans(&self) -> Vec<(std::ops::Range<usize>, Edit)> {
        let chars = &self.text.chars;
        let mut spans = Vec::new();
        let mut start = 0;
        for end in 0..=chars.len() {
            if end < chars.len() && !(chars[end].c == '\n' && chars[end].mark == Mark::Kept) {
                continue;
            }
            let span = &chars[start..end];
            if span.iter().any(|ch| ch.mark != Mark::Kept) {
                let text = |skip: Mark| span.iter().filter(|ch| ch.mark != skip).map(|ch| ch.c).collect::<String>();
                let lines = (self.line_of(start), self.line_of(end));
                spans.push((start..end, Edit { lines, old: text(Mark::Added), new: text(Mark::Removed) }));
            }
            start = end + 1;
        }
        spans
    }

    pub fn edits(&self) -> Vec<Edit> {
        self.edited_spans().into_iter().map(|(_, edit)| edit).collect()
    }

    /// Put one edit back to what the agent wrote.
    fn revert(&mut self, at: usize) {
        let Some((span, _)) = self.edited_spans().into_iter().nth(at) else { return };
        let was = self.text.chars[span.clone()].iter().filter(|ch| ch.mark != Mark::Added);
        let restored: Vec<Ch> = was.map(|ch| Ch { mark: Mark::Kept, ..ch.clone() }).collect();
        self.text.chars.splice(span, restored);
        self.text.anchor = None;
        self.text.cursor = self.text.cursor.min(self.text.chars.len());
    }

    /// The draft with every edit made.
    fn suggested(&self) -> String {
        let text: String = self.text.chars.iter().filter(|ch| ch.mark != Mark::Removed).map(|ch| ch.c).collect();
        format!("{text}\n")
    }

    /// For each line on screen, the line of the agent's draft it belongs to,
    /// and whether it is where that line starts.
    fn rows(&self) -> Vec<(usize, bool)> {
        let mut rows = vec![(1, true)];
        for (at, ch) in self.text.chars.iter().enumerate().filter(|(_, ch)| ch.c == '\n') {
            rows.push((self.line_of(at + 1), ch.mark != Mark::Added));
        }
        rows
    }

    /// Where a new note points: the lines the selection touches, or the
    /// cursor's line. Words selected inside those lines are carried as a quote.
    pub fn anchor(&self) -> ((usize, usize), Option<String>) {
        let Some((from, to)) = self.text.selection() else {
            let line = self.line_of(self.text.cursor);
            return ((line, line), None);
        };
        let chars = &self.text.chars;
        // A selection that ends at the start of a line does not reach into it.
        let end = if chars[to - 1].c == '\n' { to - 1 } else { to };
        let lines = (self.line_of(from), self.line_of(end.max(from)));
        let whole = (from == 0 || chars[from - 1].c == '\n')
            && (to == chars.len() || chars[to - 1].c == '\n' || chars[to].c == '\n');
        let quote: String = chars[from..to].iter().map(|ch| ch.c).take(QUOTED).collect();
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
    fn reading_now(&self) -> Option<&Reading> {
        let id = self.reading.as_ref()?;
        self.drafts.iter().find(|draft| &draft.preview.id == id)
    }

    fn reading_mut(&mut self) -> Option<&mut Reading> {
        let id = self.reading.as_ref()?;
        self.drafts.iter_mut().find(|draft| &draft.preview.id == id)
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
    }

    pub fn open_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.drafts.iter().any(|draft| draft.preview.id == id) {
            self.close_overlays();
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
        let (lines, quote) =
            if whole { (None, None) } else { Some(reading.anchor()).map(|(l, q)| (Some(l), q)).unwrap() };
        reading.writing = Some(Writing { lines, quote, draft: Draft::default() });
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

    pub fn prose_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        let Some(reading) = self.reading_mut() else { return };
        if let Some(writing) = reading.writing.as_mut() {
            match textbox::key(&mut writing.draft, event, cx) {
                Typed::Cancel => reading.writing = None,
                Typed::Submit => return self.keep_note(cx),
                Typed::Edited => {}
            }
            return cx.notify();
        }
        if mods.platform && stroke.key == "k" {
            return self.note_draft(mods.shift, cx);
        }
        // Every other key edits the text, and the edit is kept as a suggestion.
        match textbox::key(&mut reading.text, event, cx) {
            Typed::Cancel => self.reading = None,
            Typed::Submit => {
                let verdict = self.verdict_now();
                return self.answer_draft(verdict, cx);
            }
            Typed::Edited => {}
        }
        cx.notify();
    }

    pub fn prose_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let reading = self.reading_now()?;
        let p = self.palette;
        let text_lines = self.textbox("draft", &reading.text, |view| view.reading_mut().map(|r| &mut r.text), cx);
        let note_lines = reading.writing.as_ref().map(|writing| {
            let of: textbox::DraftOf = |view| view.reading_mut().and_then(|r| r.writing.as_mut()).map(|w| &mut w.draft);
            (place(writing.lines), writing.quote.clone(), self.textbox("draft-note", &writing.draft, of, cx))
        });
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
        let whole: Vec<AnyElement> = reading
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.lines.is_none())
            .map(|(at, note)| note_card(at, note).into_any_element())
            .collect();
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
        let rows = reading.rows();
        let mut body: Vec<AnyElement> = Vec::new();
        for (row, line) in text_lines.into_iter().enumerate() {
            let (number, starts) = rows.get(row).copied().unwrap_or((0, false));
            // What points at a line of the draft sits under the last line on screen that belongs to it.
            let closes = rows.get(row + 1).is_none_or(|(next, _)| *next != number);
            let noted = reading.notes.iter().any(|n| n.lines.is_some_and(|(a, b)| number >= a && number <= b));
            body.push(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(34.))
                            .text_size(px(11.))
                            .text_color(if noted { p.mine } else { p.ink_faint })
                            .flex()
                            .justify_end()
                            .child(SharedString::from(if starts { number.to_string() } else { String::new() })),
                    )
                    .child(div().flex_1().child(line))
                    .into_any_element(),
            );
            if !closes {
                continue;
            }
            let here =
                reading.notes.iter().enumerate().filter(|(_, n)| n.lines.is_some_and(|(_, last)| last == number));
            body.extend(here.map(|(at, note)| note_card(at, note).into_any_element()));
            let changed = edits.iter().enumerate().filter(|(_, edit)| edit.lines.1 == number);
            body.extend(changed.map(|(at, edit)| edit_card(at, edit).into_any_element()));
        }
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
        Some(
            div()
                .id("draft-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                .child(
                    div()
                        .id("draft-box")
                        .debug_selector(|| "draft-box".to_string())
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .w(px(860.))
                        .max_h(gpui::relative(0.9))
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
                                .child(
                                    div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(from)),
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
                        .child(
                            div()
                                .id("draft-text")
                                .debug_selector(|| "draft-text".to_string())
                                .flex_1()
                                .min_h(px(160.))
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.line)
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .font_family(MONO)
                                .text_size(px(12.))
                                .text_color(p.ink)
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .overflow_y_scroll()
                                .children(whole)
                                .children(body),
                        )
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
                                .child(self.button("draft-discard", "discard").on_click(cx.listener(
                                    |view, _, _, cx| {
                                        cx.stop_propagation();
                                        view.discard_draft(cx);
                                    },
                                )))
                                .child(self.button("draft-add-note", "note  \u{2318}K").on_click(cx.listener(
                                    |view, _, _, cx| {
                                        cx.stop_propagation();
                                        view.note_draft(false, cx);
                                    },
                                )))
                                .child(div().flex_1())
                                .child(
                                    self.button("draft-later", "later  esc")
                                        .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                                )
                                .child(self.button("draft-reject", "reject").on_click(answer("rejected")))
                                .child(self.button("draft-changes", "ask for changes").on_click(answer("changes")))
                                .child(self.gold("draft-approve", "approve").on_click(answer("approved"))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str, select: Option<(usize, usize)>) -> Reading {
        let mut reading = Reading::of(Preview { text: text.into(), ..Preview::default() });
        if let Some((from, to)) = select {
            reading.text.move_to(from, false);
            reading.text.move_to(to, true);
        }
        reading
    }

    #[test]
    fn a_note_points_at_the_lines_the_selection_touches() {
        let text = "first line\nsecond line\nthird\n";
        // With nothing selected it is the cursor's line.
        assert_eq!(reading(text, None).anchor(), ((1, 1), None));
        // Words inside a line are quoted.
        assert_eq!(reading(text, Some((11, 17))).anchor(), ((2, 2), Some("second".to_string())));
        // Whole lines are not, and a selection that stops at a line's start does not reach into it.
        assert_eq!(reading(text, Some((0, 23))).anchor(), ((1, 2), None));
        // A selection across lines names every line it touches.
        assert_eq!(reading(text, Some((6, 14))).anchor(), ((1, 2), Some("line\nsec".to_string())));
        assert_eq!(place(Some((1, 2))), "lines 1-2");
    }

    #[test]
    fn edits_are_kept_as_suggestions_against_the_lines_they_change() {
        let mut reading = reading("first line\nsecond line\nthird", None);
        // Typing over a selection strikes the old words and adds the new after them.
        reading.text.move_to(11, false);
        reading.text.move_to(17, true);
        reading.text.insert("2nd");
        assert_eq!(reading.text.text(), "first line\nsecond2nd line\nthird");
        // A line added under the last one belongs to the last one.
        reading.text.move_to(usize::MAX, false);
        reading.text.insert("\nfourth");
        let edits = reading.edits();
        assert_eq!(edits[0], Edit { lines: (2, 2), old: "second line".into(), new: "2nd line".into() });
        assert_eq!(edits[1], Edit { lines: (3, 3), old: "third".into(), new: "third\nfourth".into() });
        assert_eq!(reading.suggested(), "first line\n2nd line\nthird\nfourth\n");
        // The gutter keeps the agent's own line numbers.
        assert_eq!(reading.rows(), [(1, true), (2, true), (3, true), (3, false)]);

        // Putting both back leaves the draft as it came.
        reading.revert(1);
        reading.revert(0);
        assert!(reading.edits().is_empty());
        assert_eq!(reading.text.text(), "first line\nsecond line\nthird");

        // Deleting a whole line is one edit across it and the line it joins.
        reading.text.move_to(0, false);
        reading.text.move_to(11, true);
        reading.text.backspace();
        let joined = Edit { lines: (1, 2), old: "first line\nsecond line".into(), new: "second line".into() };
        assert_eq!(reading.edits(), [joined]);
    }
}

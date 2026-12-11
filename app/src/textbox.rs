//! A multi-line text box over a [`Draft`]: a moving cursor, selections by
//! key and by pointer, the clipboard, and links drawn as links.
//!
//! The box holds no state of its own. Whoever opens one keeps the draft,
//! sends keys to [`key`], and draws it with [`BoardView::textbox`].

use gpui::{AnyElement, App, ClipboardItem, Context, MouseButton, SharedString, div, prelude::*, px};

use crate::BoardView;
use crate::draft::{Draft, Mark};
use crate::theme::{CLEAR, mix};

/// What a key did to the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Typed {
    Edited,
    /// Cmd-enter.
    Submit,
    /// Escape.
    Cancel,
}

/// A run of characters longer than this is allowed to break mid-word.
const LONG_WORD: usize = 24;

/// Where a box's draft lives on the board, so a click can reach it.
pub type DraftOf = fn(&mut BoardView) -> Option<&mut Draft>;

pub fn key(draft: &mut Draft, event: &gpui::KeyDownEvent, cx: &mut App) -> Typed {
    let stroke = &event.keystroke;
    let mods = stroke.modifiers;
    let (cmd, alt, shift) = (mods.platform, mods.alt, mods.shift);
    let copy = |draft: &Draft, cx: &mut App| {
        let text = draft.selected_text();
        let any = !text.is_empty();
        if any {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        any
    };
    match stroke.key.as_str() {
        "escape" => return Typed::Cancel,
        "enter" if cmd => return Typed::Submit,
        "enter" => draft.insert("\n"),
        "backspace" if cmd => draft.delete_to_line_start(),
        "backspace" if alt => draft.delete_word(),
        "backspace" => draft.backspace(),
        "delete" => draft.delete(),
        "left" if cmd => draft.home(shift),
        "right" if cmd => draft.end(shift),
        "left" if alt => draft.word(false, shift),
        "right" if alt => draft.word(true, shift),
        "left" => draft.left(shift),
        "right" => draft.right(shift),
        "up" if cmd => draft.move_to(0, shift),
        "down" if cmd => draft.move_to(usize::MAX, shift),
        "up" => draft.vertical(false, shift),
        "down" => draft.vertical(true, shift),
        "home" => draft.home(shift),
        "end" => draft.end(shift),
        "a" if cmd => draft.select_all(),
        "c" if cmd => {
            copy(draft, cx);
        }
        "x" if cmd => {
            if copy(draft, cx) {
                draft.backspace();
            }
        }
        "v" if cmd => {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                draft.insert(&text);
            }
        }
        _ if !cmd && !mods.control => {
            if let Some(typed) = &stroke.key_char {
                draft.insert(typed);
            }
        }
        _ => {}
    }
    Typed::Edited
}

impl BoardView {
    /// The lines of a box. Each is a row of words that wraps between them,
    /// with the cursor drawn where it is. `name` prefixes the test selectors.
    ///
    /// A press puts the cursor before the character under it, a drag selects,
    /// two presses take the word, and cmd+press follows a link.
    pub fn textbox(&self, name: &'static str, draft: &Draft, of: DraftOf, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(p.accent);
        let dragging = |event: &gpui::MouseMoveEvent| event.pressed_button == Some(MouseButton::Left);
        draft
            .runs()
            .into_iter()
            .enumerate()
            .map(|(row, (start, runs))| {
                let line_end = runs.last().map_or(start, |r| r.end);
                let mut line = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_h(px(19.))
                    // Past the end of a line is its end.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                            if let Some(draft) = of(view) {
                                draft.move_to(line_end, event.modifiers.shift);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |view, event: &gpui::MouseMoveEvent, _, cx| {
                        if dragging(event) {
                            if let Some(draft) = of(view) {
                                draft.move_to(line_end, true);
                            }
                            cx.notify();
                        }
                    }));
                if draft.cursor == start {
                    line = line.child(caret());
                }
                for run in runs {
                    let count = run.text.chars().count();
                    let first = run.end - count;
                    let (selected, linked, mark) = (run.selected, run.url.is_some(), run.mark);
                    let chars: Vec<AnyElement> = run
                        .text
                        .chars()
                        .enumerate()
                        .map(|(offset, c)| {
                            let (at, url) = (first + offset, run.url.clone());
                            let shown = if c == ' ' { '\u{a0}' } else { c };
                            div()
                                .debug_selector(|| format!("{name}-ch-{at}"))
                                .flex_none()
                                .when(selected, |ch| ch.bg(mix(p.accent, CLEAR, 0.35)))
                                .when(linked, |ch| ch.text_color(p.review))
                                .when(mark == Mark::Added, |ch| ch.text_color(p.good).underline())
                                .when(mark == Mark::Removed, |ch| ch.text_color(p.bad).line_through())
                                .child(SharedString::from(shown.to_string()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        if let (true, Some(url)) = (event.modifiers.platform, &url) {
                                            return cx.open_url(url);
                                        }
                                        if let Some(draft) = of(view) {
                                            if event.click_count >= 2 {
                                                draft.select_word(at);
                                            } else {
                                                draft.move_to(at, event.modifiers.shift);
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_move(cx.listener(move |view, event: &gpui::MouseMoveEvent, _, cx| {
                                    if dragging(event) {
                                        cx.stop_propagation();
                                        if let Some(draft) = of(view) {
                                            draft.move_to(at, true);
                                        }
                                        cx.notify();
                                    }
                                }))
                                .into_any_element()
                        })
                        .collect();
                    // A word stays in one piece so the line breaks between words.
                    // One too long for any line, such as a path, breaks anywhere.
                    if count > LONG_WORD {
                        line = line.children(chars);
                    } else {
                        line = line.child(div().flex().flex_none().children(chars));
                    }
                    if draft.cursor == run.end {
                        line = line.child(caret());
                    }
                }
                line.id(SharedString::from(format!("{name}-line-{row}"))).into_any_element()
            })
            .collect()
    }
}

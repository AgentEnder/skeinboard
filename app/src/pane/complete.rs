//! The files offered while a path is typed after an `@`.

use std::ops::Range;

use gpui::base::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
use gpui::component::input::{InputEvent, TextareaState};
use gpui::{
    AnyElement, App, AvailableSpace, Context, Entity, MouseButton, SharedString, Subscription, Window, canvas, div,
    point, prelude::*, px, size,
};

use super::ReviewPane;
use crate::card::MONO;
use crate::theme::{CLEAR, mix};

/// The files offered at once.
const MOST: usize = 10;
const WIDE: f32 = 440.;

/// The files that fit what is typed after an `@`.
pub(super) struct Offer {
    state: Entity<TextareaState>,
    /// Where the `@` is.
    start: usize,
    word: String,
    paths: Vec<String>,
    picked: usize,
    /// Escape was pressed, which holds until another `@` is typed.
    shut: bool,
}

/// The `@` before the cursor, and what is typed after it.
fn asked(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let from =
        before.rfind(char::is_whitespace).map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
    let typed = &before[from..];
    let at = typed.find('@')?;
    // An address such as `me@example.com` asks for nothing.
    typed[..at].chars().all(|c| "([{<\"'`".contains(c)).then(|| (from + at, &typed[at + 1..]))
}

impl ReviewPane {
    /// Offer files in a box when an `@` is typed in it.
    pub(super) fn completes(
        state: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(state, window, |pane, state, event: &InputEvent, _, cx| match event {
            InputEvent::Change => pane.offer(state, cx),
            InputEvent::Blur => {
                pane.offer = None;
                cx.notify();
            }
            _ => {}
        })
    }

    pub(super) fn offer(&mut self, state: &Entity<TextareaState>, cx: &mut Context<Self>) {
        let had = self.offer.take();
        let look = self.reading.as_ref().and_then(|reading| reading.look.as_ref());
        let (text, cursor) = (state.read(cx).value(), state.read(cx).cursor());
        if let (Some(look), Some((start, word))) = (look, asked(&text, cursor)) {
            let shut = had.is_some_and(|had| had.shut && had.state == *state && had.start == start);
            let paths = look.names.offer(word, self.here.path.as_deref(), MOST);
            self.offer = Some(Offer { state: state.clone(), start, word: word.to_string(), paths, picked: 0, shut });
        }
        cx.notify();
    }

    /// What is offered now. The cursor may have left the word since.
    fn offered(&self, cx: &App) -> Option<&Offer> {
        let offer = self.offer.as_ref().filter(|offer| !offer.shut && !offer.paths.is_empty())?;
        let state = offer.state.read(cx);
        (asked(&state.value(), state.cursor()) == Some((offer.start, &offer.word))).then_some(offer)
    }

    /// Put a file's path where the `@` and the word after it are.
    fn take_offer(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offer) = self.offer.take() else { return };
        let look = self.reading.as_ref().and_then(|reading| reading.look.as_ref());
        let (Some(path), Some(look)) = (offer.paths.get(at), look) else { return };
        let written = look.names.written(path);
        let range: Range<usize> = offer.start..offer.start + 1 + offer.word.len();
        offer.state.update(cx, |state, cx| {
            let spaced = state.value()[range.end..].starts_with(char::is_whitespace);
            state.set_selected_range(range, cx);
            state.replace(if spaced { written } else { format!("{written} ") }, window, cx);
        });
        cx.notify();
    }

    fn move_offer(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.offered(cx).is_none() {
            return;
        }
        if let Some(offer) = &mut self.offer {
            let many = offer.paths.len();
            offer.picked = (offer.picked + if down { 1 } else { many - 1 }) % many;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn take_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picked) = self.offered(cx).map(|offer| offer.picked) {
            self.take_offer(picked, window, cx);
            cx.stop_propagation();
        }
    }

    /// The keys of the list, which come before the box's own while it is open.
    pub(super) fn offer_keys(at: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        at.capture_action(cx.listener(|pane, _: &MoveUp, _, cx| pane.move_offer(false, cx)))
            .capture_action(cx.listener(|pane, _: &MoveDown, _, cx| pane.move_offer(true, cx)))
            .capture_action(cx.listener(|pane, _: &IndentInline, window, cx| pane.take_picked(window, cx)))
            .capture_action(cx.listener(|pane, enter: &Enter, window, cx| {
                if !enter.secondary && !enter.shift {
                    pane.take_picked(window, cx);
                }
            }))
            .capture_action(cx.listener(|pane, _: &Escape, _, cx| {
                if pane.offered(cx).is_some() {
                    pane.offer.iter_mut().for_each(|offer| offer.shut = true);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }

    /// The list for a box, under its cursor. It is drawn as a part of the box, so it goes where the box goes.
    pub(super) fn offer_view(&self, state: &Entity<TextareaState>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let offer = self.offered(cx).filter(|offer| offer.state == *state)?;
        let rows: Vec<AnyElement> = offer
            .paths
            .iter()
            .enumerate()
            .map(|(at, path)| {
                let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                let selector = format!("pane-offer-{path}");
                let on = mix(p.accent, CLEAR, 0.16);
                div()
                    .id(at)
                    .debug_selector(move || selector)
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(4.))
                    .cursor_pointer()
                    .when(at == offer.picked, |row| row.bg(on))
                    .hover(|row| row.bg(on))
                    .child(div().flex_none().text_color(p.ink).child(SharedString::from(name.to_string())))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(p.ink_faint)
                            .child(SharedString::from(folder.to_string())),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |pane, _, window, cx| {
                            // The box keeps the keyboard.
                            window.prevent_default();
                            cx.stop_propagation();
                            pane.take_offer(at, window, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let mut list = self
            .floating()
            .id("pane-offer")
            .debug_selector(|| "pane-offer".to_string())
            .w(px(WIDE))
            .font_family(MONO)
            .text_size(px(12.))
            .children(rows)
            .into_any_element();
        let (state, start) = (offer.state.clone(), offer.start);
        let placed = canvas(
            move |_, window, cx| {
                let state = state.read(cx);
                let caret = state.prepaint_caret_geometry()?;
                let left = state.range_to_bounds(&(start..start)).map_or(caret.cursor_bounds().left(), |at| at.left());
                let top = caret.cursor_bounds().top() + caret.scroll_offset().y;
                let under = top + caret.line_height() + px(4.);
                let room = window.viewport_size();
                let taken =
                    list.layout_as_root(size(AvailableSpace::MinContent, AvailableSpace::MinContent), window, cx);
                let fits = under + taken.height <= room.height;
                let y = if fits { under } else { (top - px(4.) - taken.height).max(px(0.)) };
                let x = left.min(room.width - taken.width - px(8.)).max(px(0.));
                list.prepaint_at(point(x, y), window, cx);
                Some(list)
            },
            |_, list, window, cx| {
                if let Some(mut list) = list {
                    list.paint(window, cx);
                }
            },
        );
        Some(gpui::deferred(placed.absolute().size_0()).with_priority(3).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::asked;

    #[test]
    fn an_at_sign_asks_for_a_file_only_where_a_word_starts() {
        for (text, want) in [
            ("@", Some((0, ""))),
            ("see @src/a", Some((4, "src/a"))),
            ("see\n(@./b", Some((5, "./b"))),
            ("`@a", Some((1, "a"))),
            ("me@example.com", None),
            ("@a done", None),
            ("none", None),
        ] {
            assert_eq!(asked(text, text.len()), want, "{text}");
        }
        assert_eq!(asked("@src and", 3), Some((0, "sr")), "only what is before the cursor counts");
    }
}

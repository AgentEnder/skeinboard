//! Text that can be selected with the pointer and copied.
//!
//! gpui draws text and nothing more, so the selection is kept here. A block
//! of text is named by a key. A drag selects within one block, two presses
//! take a word, three take the block, and cmd-c copies.

use std::ops::Range;

use gpui::{
    ClipboardItem, Context, HighlightStyle, Hsla, MouseButton, SharedString, Stateful, StyledText, TextLayout, div,
    prelude::*,
};

use crate::BoardView;
use crate::theme::{CLEAR, mix};

/// The selected part of one block, as byte offsets into its text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub key: String,
    pub text: SharedString,
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn selected(&self) -> &str {
        self.text.get(self.range()).unwrap_or("")
    }
}

/// The word around a byte offset, or the one character there when it is not in a word.
pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let wordy = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '#' | ':');
    let at = (0..=at.min(text.len())).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    let Some(under) = text[at..].chars().next() else { return at..at };
    if !wordy(under) {
        return at..at + under.len_utf8();
    }
    let start = text[..at].char_indices().rev().take_while(|(_, c)| wordy(*c)).last().map_or(at, |(i, _)| i);
    let end = at + text[at..].char_indices().find(|(_, c)| !wordy(*c)).map_or(text.len() - at, |(i, _)| i);
    start..end
}

/// Colour runs and a selection as the non-overlapping highlights gpui wants.
fn highlights(
    len: usize,
    tints: &[(Range<usize>, HighlightStyle)],
    selected: Option<Range<usize>>,
    wash: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = tints.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
    cuts.extend(selected.iter().flat_map(|r| [r.start, r.end]));
    cuts.extend([0, len]);
    cuts.retain(|c| *c <= len);
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|pair| {
            let span = pair[0]..pair[1];
            let inside = |r: &Range<usize>| r.start <= span.start && span.end <= r.end;
            // Styles that overlap are laid over each other, and the selection over them all.
            let mut style: Option<HighlightStyle> = None;
            for (_, add) in tints.iter().filter(|(r, _)| inside(r)) {
                style = Some(style.map_or(*add, |had| had.highlight(*add)));
            }
            if selected.as_ref().is_some_and(inside) {
                style.get_or_insert_with(Default::default).background_color = Some(wash);
            }
            style.map(|style| (span, style))
        })
        .collect()
}

impl BoardView {
    /// A block of text that can be selected. It takes the font, size and
    /// colour of whatever holds it.
    pub fn selectable(
        &self,
        key: impl Into<String>,
        text: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        self.selectable_tinted(key, text, &[], cx)
    }

    /// The same, with some ranges drawn in their own colour.
    pub fn selectable_tinted(
        &self,
        key: impl Into<String>,
        text: impl Into<SharedString>,
        tints: &[(Range<usize>, Hsla)],
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let styles: Vec<(Range<usize>, HighlightStyle)> = tints
            .iter()
            .map(|(r, color)| (r.clone(), HighlightStyle { color: Some(*color), ..Default::default() }))
            .collect();
        self.selectable_styled(key, text, &styles, cx)
    }

    /// The same, with some ranges drawn in their own style.
    pub fn selectable_styled(
        &self,
        key: impl Into<String>,
        text: impl Into<SharedString>,
        tints: &[(Range<usize>, HighlightStyle)],
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let (key, text): (String, SharedString) = (key.into(), text.into());
        let selected = self
            .selection
            .as_ref()
            .filter(|s| s.key == key && s.text == text)
            .map(Selection::range)
            .filter(|r| !r.is_empty() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
        let wash: Hsla = mix(self.palette.accent, CLEAR, 0.35).into();
        let styled = StyledText::new(text.clone()).with_highlights(highlights(text.len(), tints, selected, wash));
        let layout = styled.layout().clone();
        let index = |layout: &TextLayout, at: gpui::Point<gpui::Pixels>, len: usize| match layout.index_for_position(at)
        {
            Ok(i) | Err(i) => i.min(len),
        };
        let (down_key, down_text, down_layout) = (key.clone(), text.clone(), layout.clone());
        let (move_key, move_layout, len) = (key.clone(), layout, text.len());
        let name = format!("select-{key}");
        div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name)
            .min_w(gpui::px(0.))
            .cursor_text()
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    let at = index(&down_layout, event.position, down_text.len());
                    let range = match event.click_count {
                        0 | 1 => at..at,
                        2 => word_at(&down_text, at),
                        _ => 0..down_text.len(),
                    };
                    view.selection = Some(Selection {
                        key: down_key.clone(),
                        text: down_text.clone(),
                        anchor: range.start,
                        head: range.end,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |view, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(selection) = view.selection.as_mut().filter(|s| s.key == move_key) {
                    selection.head = index(&move_layout, event.position, len);
                    cx.notify();
                }
            }))
            // A drag that ends here selected something. It is not a click on whatever holds the text.
            .on_click(cx.listener(|view, _: &gpui::ClickEvent, _, cx| {
                if view.selected_text().is_some() {
                    cx.stop_propagation();
                }
            }))
    }

    /// The text that is selected, when any is.
    pub fn selected_text(&self) -> Option<&str> {
        self.selection.as_ref().map(Selection::selected).filter(|text| !text.is_empty())
    }

    /// Copy the selection. False when nothing is selected.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_text().map(str::to_string) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say("copied the selection", cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_taken_whole_and_a_gap_is_one_character() {
        let text = "see nrwl/nx#36679 now";
        assert_eq!(&text[word_at(text, 6)], "nrwl/nx#36679");
        assert_eq!(&text[word_at(text, 3)], " ");
        assert_eq!(word_at(text, 99), text.len()..text.len());
    }

    #[test]
    fn a_selection_splits_a_tinted_run() {
        let ink = gpui::red();
        let wash = gpui::blue();
        let ink = HighlightStyle { color: Some(ink), ..Default::default() };
        let made = highlights(10, &[(0..6, ink)], Some(4..8), wash);
        let spans: Vec<_> =
            made.iter().map(|(r, h)| (r.clone(), h.color.is_some(), h.background_color.is_some())).collect();
        assert_eq!(spans, vec![(0..4, true, false), (4..6, true, true), (6..8, false, true)]);
    }

    #[test]
    fn the_selected_text_follows_a_backwards_drag() {
        let s = Selection { key: "k".into(), text: "hello there".into(), anchor: 9, head: 6 };
        assert_eq!(s.selected(), "the");
    }
}

//! What a renamed file was called, over its text: both paths one above the
//! other, with the part that differs marked in each.

use std::ops::Range;

use gpui::assets::IconName;
use gpui::{AnyElement, HighlightStyle, SharedString, StyledText, div, prelude::*, px};
use skbd_worktrees::changes::Changed;

use crate::card::MONO;
use crate::theme::{CLEAR, Palette, mix};

/// A path's words, its slashes, and what stands between the words.
fn pieces(path: &str) -> Vec<&str> {
    let class = |c: char| if c == '/' { 0 } else { 1 + u8::from(c.is_alphanumeric()) };
    let mut out = Vec::new();
    let mut from = 0;
    let mut last = None;
    for (at, c) in path.char_indices() {
        if last.is_some_and(|last| last != class(c) || c == '/') {
            out.push(&path[from..at]);
            from = at;
        }
        last = Some(class(c));
    }
    out.push(&path[from..]);
    out
}

/// The bytes of each path between what the two begin with and what they end with, in whole words.
pub(super) fn differing(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    let (a, b) = (pieces(old), pieces(new));
    let head = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let start: usize = a[..head].iter().map(|piece| piece.len()).sum();
    let end: usize = a[a.len() - tail..].iter().map(|piece| piece.len()).sum();
    (start..old.len() - end, start..new.len() - end)
}

/// The two paths of a renamed file. `None` for one that kept its name.
pub(super) fn banner(file: &Changed, p: &Palette) -> Option<AnyElement> {
    let old = file.old_path.as_deref()?;
    let (was, is) = differing(old, &file.path);
    let line = |icon, path: &str, part: Range<usize>, color| {
        let mark = HighlightStyle {
            color: Some(p.ink.into()),
            background_color: Some(mix(color, CLEAR, 0.28).into()),
            ..HighlightStyle::default()
        };
        let marks = (!part.is_empty()).then_some((part, mark));
        div()
            .flex()
            .gap(px(8.))
            .child(
                div().flex_none().h(px(18.)).flex().items_center().text_color(color).child(crate::kit::sign(icon, 12.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(StyledText::new(SharedString::from(path.to_string())).with_highlights(marks)),
            )
    };
    let same = file.added == 0 && file.removed == 0 && !file.binary;
    Some(
        div()
            .debug_selector(|| "pane-renamed".to_string())
            .flex()
            .flex_none()
            .items_start()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(p.line)
            .bg(p.panel)
            .font_family(MONO)
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.ink_dim)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(line(IconName::Minus, old, was, p.bad))
                    .child(line(IconName::Plus, &file.path, is, p.good)),
            )
            .child(div().flex_none().text_size(px(11.)).text_color(p.review).child(if same {
                "renamed, same contents"
            } else {
                "renamed"
            }))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::differing;

    fn parts<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
        let (was, is) = differing(old, new);
        (&old[was], &new[is])
    }

    #[test]
    fn the_part_that_differs_is_whole_words() {
        assert_eq!(parts("src/old_name.rs", "src/new_name.rs"), ("old", "new"));
        assert_eq!(parts("src/native.rs", "src/naive.rs"), ("native", "naive"));
        assert_eq!(parts("s/nx__native__tui.snap", "s/nx_core__tui.snap"), ("__native", "_core"));
    }

    #[test]
    fn a_file_that_moved_marks_only_the_folders() {
        assert_eq!(parts("src/a.rs", "src/deep/a.rs"), ("", "deep/"));
        assert_eq!(parts("a/a/x.rs", "a/x.rs"), ("a/", ""));
        assert_eq!(parts("one/x.rs", "two/x.rs"), ("one", "two"));
        assert_eq!(parts("données/x.rs", "donnée/x.rs"), ("données", "donnée"));
    }
}

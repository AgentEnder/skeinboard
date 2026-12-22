//! A draft's markdown, cut into the blocks a person reads and notes on.

use std::ops::Range;

use gpui::component::text::{TextView, TextViewStyle};
use gpui::component::theme::ActiveTheme;
use gpui::{App, Context, HighlightStyle, Pixels, SharedString, Styled, px};
use markdown::mdast::Node;
use markdown::{Constructs, ParseOptions, to_mdast};

use crate::BoardView;
use crate::card::MONO;
use crate::theme::{BLACK, CLEAR, Palette, mix};

/// One paragraph, heading, list item, table, quote or code block.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The rows of the draft it stands on, from 0.
    pub rows: Range<usize>,
    /// What to draw: its source, with the link definitions it may use.
    pub source: String,
    /// Markdown draws nothing for it, such as an HTML comment, so it is shown as written.
    pub raw: bool,
}

/// The blocks of `text` in order. There is always one, so an empty draft can be noted on.
pub fn blocks(text: &str) -> Vec<Block> {
    let rows: Vec<&str> = text.split('\n').collect();
    let options =
        ParseOptions { constructs: Constructs { frontmatter: true, ..Constructs::gfm() }, ..ParseOptions::gfm() };
    let Ok(Node::Root(root)) = to_mdast(text, &options) else {
        return vec![Block { rows: 0..rows.len(), source: text.to_string(), raw: true }];
    };
    let mut spans: Vec<(Range<usize>, bool)> = Vec::new();
    let mut definitions: Vec<String> = Vec::new();
    let mut add = |node: &Node, raw: bool| {
        let Some(at) = node.position() else { return };
        // Two nodes can share a row, and a row is drawn once.
        let start = spans.last().map_or(0, |(last, _)| last.end).max(at.start.line - 1);
        let mut end = at.end.line.min(rows.len());
        // A list item ends where the next begins, with the blank rows between them.
        while end > start && rows[end - 1].trim().is_empty() {
            end -= 1;
        }
        if start < end {
            spans.push((start..end, raw));
        }
        if matches!(node, Node::Definition(_)) {
            definitions.push(rows[at.start.line - 1..end].join("\n"));
        }
    };
    for node in &root.children {
        match node {
            Node::List(list) => list.children.iter().for_each(|item| add(item, false)),
            Node::Html(_) | Node::Definition(_) | Node::FootnoteDefinition(_) | Node::Yaml(_) => add(node, true),
            _ => add(node, false),
        }
    }
    let definitions = definitions.join("\n");
    let block = |(span, raw): (Range<usize>, bool)| {
        let mut source = rows[span.clone()].join("\n");
        if !raw && !definitions.is_empty() && source.contains('[') {
            source = format!("{source}\n\n{definitions}");
        }
        Block { rows: span, source, raw }
    };
    let found: Vec<Block> = spans.into_iter().map(block).collect();
    if found.is_empty() { vec![Block { rows: 0..rows.len(), source: text.to_string(), raw: true }] } else { found }
}

/// Text drawn as the markdown it is, which can be selected and copied.
pub fn markdown(p: &Palette, id: String, text: String, heading: Pixels, cx: &App) -> TextView {
    let code = gpui::StyleRefinement::default()
        .px(px(9.))
        .py(px(6.))
        .rounded(px(5.))
        .bg(gpui::Rgba { a: 0.3, ..BLACK })
        .font_family(MONO)
        .text_size(px(11.));
    let style = TextViewStyle {
        paragraph_gap: gpui::rems(0.35),
        heading_base_font_size: heading,
        highlight_theme: cx.theme().highlight_theme.clone(),
        code_block: code,
        table_head: gpui::StyleRefinement::default().bg(gpui::Rgba { a: 0.22, ..BLACK }).text_color(p.ink_dim),
        inline_code: HighlightStyle {
            color: Some(p.accent_lt.into()),
            background_color: Some(mix(p.accent, CLEAR, 0.12).into()),
            ..Default::default()
        },
        is_dark: true,
        ..TextViewStyle::default()
    };
    TextView::markdown(SharedString::from(id), text).style(style).selectable(true)
}

impl BoardView {
    /// Text drawn as the markdown it is, in the board's colours.
    pub fn markdown(&self, id: String, text: String, heading: Pixels, cx: &Context<Self>) -> TextView {
        markdown(&self.palette, id, text, heading, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_cut_where_a_reader_would_stop() {
        let text = "# Title\n\nOne [link][a]\nstill one\n\n- first\n  - under it\n- second\n\n```sh\na\n\nb\n```\n\n<!-- hidden -->\n\n| a |\n| - |\n| b |\n\n[a]: https://example.com";
        let found = blocks(text);
        let cut: Vec<_> = found.iter().map(|block| (block.rows.clone(), block.raw)).collect();
        assert_eq!(
            cut,
            [
                (0..1, false),
                (2..4, false),
                (5..7, false),
                (7..8, false),
                // A blank line inside code does not end it.
                (9..14, false),
                (15..16, true),
                (17..20, false),
                (21..22, true),
            ]
        );
        // A link defined at the end still works in the paragraph that uses it.
        assert!(found[1].source.ends_with("[a]: https://example.com"));
        assert_eq!(blocks("").len(), 1);
    }
}

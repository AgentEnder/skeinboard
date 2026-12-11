//! The markdown agents write, read into blocks the inbox can draw: headings,
//! paragraphs, list items, code and tables, with bold, code and links marked
//! inside a line. It reads what agents commonly write, not all of markdown.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Code,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Para,
    /// A list item, its depth and the bullet or number it carries.
    Item(usize, String),
    /// Lines to draw as typed, in the fixed-width font: fenced code or a table.
    Code,
    Quote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// The text without its markers.
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

/// A line's text without `**`, backticks and link targets, and where each was.
fn inline(line: &str) -> (String, Vec<(Range<usize>, Mark)>) {
    let (mut out, mut marks) = (String::new(), Vec::new());
    let mut rest = line;
    while !rest.is_empty() {
        let within = |open: &str, close: &str| {
            let inner = rest.strip_prefix(open)?;
            let end = inner.find(close).filter(|end| *end > 0)?;
            Some((&inner[..end], &inner[end + close.len()..]))
        };
        let found = if let Some((inner, after)) = within("**", "**") {
            Some((inner, after, Mark::Bold))
        } else if let Some((inner, after)) = within("`", "`") {
            Some((inner, after, Mark::Code))
        } else if let Some((label, after)) = within("[", "](") {
            after.find(')').map(|end| (label, &after[end + 1..], Mark::Link))
        } else {
            None
        };
        match found {
            Some((inner, after, mark)) => {
                // Code is kept as typed. Anything else may hold more marks.
                let (text, inner_marks) =
                    if mark == Mark::Code { (inner.to_string(), Vec::new()) } else { inline(inner) };
                let start = out.len();
                marks.extend(inner_marks.into_iter().map(|(r, m)| (r.start + start..r.end + start, m)));
                out.push_str(&text);
                marks.push((start..out.len(), mark));
                rest = after;
            }
            None => {
                let next = rest.chars().next().map_or(0, char::len_utf8);
                out.push_str(&rest[..next]);
                rest = &rest[next..];
            }
        }
    }
    (out, marks)
}

/// A list line's depth, its bullet or number, and the text after it.
fn item(line: &str) -> Option<(usize, String, &str)> {
    let body = line.trim_start();
    let depth = (line.len() - body.len()) / 2;
    if let Some(text) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
        return Some((depth, "\u{2022}".to_string(), text));
    }
    let digits = body.chars().take_while(char::is_ascii_digit).count();
    let text = body[digits..].strip_prefix(". ").filter(|_| (1..=3).contains(&digits))?;
    Some((depth, format!("{}.", &body[..digits]), text))
}

pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut fenced = false;
    // Whether the next line may join the block before it.
    let mut open = false;
    let plain = |kind: Kind, text: &str| Block { kind, text: text.to_string(), marks: Vec::new() };
    for line in text.lines() {
        let bare = line.trim();
        if bare.starts_with("```") {
            fenced = !fenced;
            open = false;
            if fenced {
                out.push(plain(Kind::Code, ""));
            }
            continue;
        }
        if fenced || bare.starts_with('|') {
            match out.last_mut().filter(|last| last.kind == Kind::Code && (fenced || open)) {
                Some(last) if last.text.is_empty() && fenced => last.text.push_str(line),
                Some(last) => last.text.push_str(&format!("\n{line}")),
                None => out.push(plain(Kind::Code, line)),
            }
            open = true;
            continue;
        }
        if bare.is_empty() {
            open = false;
            continue;
        }
        let (kind, body) = if let Some(text) =
            bare.strip_prefix('#').map(|t| t.trim_start_matches('#')).filter(|t| t.starts_with(' '))
        {
            (Kind::Heading, text.trim())
        } else if let Some((depth, mark, text)) = item(line) {
            (Kind::Item(depth, mark), text)
        } else if let Some(text) = bare.strip_prefix("> ") {
            (Kind::Quote, text)
        } else {
            (Kind::Para, bare)
        };
        let (text, marks) = inline(body);
        // A plain line under a paragraph, an item or a quote is more of the same.
        let joins = open && matches!(kind, Kind::Para | Kind::Quote);
        match out.last_mut().filter(|last| {
            joins
                && (last.kind == kind || (kind == Kind::Para && last.kind != Kind::Code && last.kind != Kind::Heading))
        }) {
            Some(last) => {
                let start = last.text.len() + 1;
                last.text.push('\n');
                last.text.push_str(&text);
                last.marks.extend(marks.into_iter().map(|(r, m)| (r.start + start..r.end + start, m)));
            }
            None => out.push(Block { kind: kind.clone(), text, marks }),
        }
        open = kind != Kind::Heading;
    }
    out.retain(|block| !block.text.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_reads_as_headings_paragraphs_items_and_code() {
        let read = blocks(
            "## Done\n\nFixed in **3c9** by `seed()`,\nsee [the PR](https://x/1).\n\n- one\n  - two\n1. three\n\n```rs\nlet a = 1;\n\nlet b = 2;\n```\n| a | b |\n|---|---|\n",
        );
        let kinds: Vec<&Kind> = read.iter().map(|b| &b.kind).collect();
        let item = |depth, mark: &str| Kind::Item(depth, mark.to_string());
        assert_eq!(
            kinds,
            [
                &Kind::Heading,
                &Kind::Para,
                &item(0, "\u{2022}"),
                &item(1, "\u{2022}"),
                &item(0, "1."),
                &Kind::Code,
                &Kind::Code
            ]
        );
        assert_eq!(read[1].text, "Fixed in 3c9 by seed(),\nsee the PR.");
        let marked: Vec<(&str, Mark)> = read[1].marks.iter().map(|(r, m)| (&read[1].text[r.clone()], *m)).collect();
        assert_eq!(marked, [("3c9", Mark::Bold), ("seed()", Mark::Code), ("the PR", Mark::Link)]);
        assert_eq!(read[5].text, "let a = 1;\n\nlet b = 2;");
        assert_eq!(read[6].text, "| a | b |\n|---|---|");
        // Markers with nothing to close them are text.
        assert_eq!(blocks("a ** b ` c [d]")[0].text, "a ** b ` c [d]");
    }
}

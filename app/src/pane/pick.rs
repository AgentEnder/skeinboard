//! What a selection in the source pane stands for: lines, or some characters of them.

use std::ops::Range;

/// The lines some picked text covers, counted from 1, and where it begins in
/// the first and ends in the last, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub lines: (usize, usize),
    /// `None` when whole lines were picked.
    pub span: Option<(usize, usize)>,
}

/// Find `words` in `text`, the time they appear nearest to `near`, a line counted from 1.
pub fn find(text: &str, words: &str, near: usize) -> Option<Picked> {
    let trimmed = words.trim_matches('\n');
    if trimmed.trim().is_empty() {
        return None;
    }
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    let line_of = |at: usize| starts.partition_point(|start| *start <= at);
    let far = |at: usize| {
        let (first, last) = (line_of(at), line_of(at + trimmed.len() - 1));
        if near < first { first - near } else { near.saturating_sub(last) }
    };
    let at = text.match_indices(trimmed).map(|(at, _)| at).min_by_key(|at| far(*at))?;
    let end = at + trimmed.len();
    let (first, last) = (line_of(at), line_of(end - 1));
    let (from, to) = (at - starts[first - 1], end - starts[last - 1]);
    let line = |n: usize| text[starts[n - 1]..].lines().next().unwrap_or_default();
    let whole = line(first)[..from.min(line(first).len())].trim().is_empty() && to >= line(last).trim_end().len();
    Some(Picked { lines: (first, last), span: (!whole).then_some((from, to)) })
}

/// The name around a byte of a line, when there is one.
pub fn name_at(line: &str, at: usize) -> Option<Range<usize>> {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    if !line.is_char_boundary(at.min(line.len())) {
        return None;
    }
    let at = at.min(line.len());
    let start = line[..at].char_indices().rev().take_while(|(_, c)| part(*c)).last().map_or(at, |(at, _)| at);
    let end = at + line[at..].chars().take_while(|c| part(*c)).map(char::len_utf8).sum::<usize>();
    let name = &line[start..end];
    let named = name.chars().next().is_some_and(|c| !c.is_ascii_digit());
    named.then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "fn one() {\n    let a = 1;\n}\nfn two() {\n    let a = 1;\n}\n";

    #[test]
    fn picked_words_are_found_where_they_were_picked() {
        let picked = |words, near| find(TEXT, words, near).unwrap();
        assert_eq!(picked("let a", 5), Picked { lines: (5, 5), span: Some((4, 9)) });
        assert_eq!(picked("let a", 1), Picked { lines: (2, 2), span: Some((4, 9)) });
        assert_eq!(picked("a = 1;\n}", 5), Picked { lines: (5, 6), span: Some((8, 1)) });
        assert_eq!(find(TEXT, "three", 1), None);
        assert_eq!(find(TEXT, " \n", 1), None);
    }

    #[test]
    fn whole_lines_are_lines_whether_or_not_the_indent_was_picked() {
        for words in ["let a = 1;", "    let a = 1;\n"] {
            assert_eq!(find(TEXT, words, 2), Some(Picked { lines: (2, 2), span: None }));
        }
    }

    #[test]
    fn the_name_under_the_pointer_is_a_whole_word() {
        let named = |line: &str, at| name_at(line, at).map(|range| line[range].to_string());
        assert_eq!(named("let some_name = 1", 6).as_deref(), Some("some_name"));
        assert_eq!(named("let some_name = 1", 13).as_deref(), Some("some_name"));
        assert_eq!(named("let some_name = 1", 16), None);
        assert_eq!(named("a + b", 2), None);
        assert_eq!(named("é", 1), None);
    }
}

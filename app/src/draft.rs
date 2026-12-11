//! The text of a Slack draft: plain characters, some of them linked.
//!
//! A flat run of characters is enough. Each one carries the link it belongs
//! to, if any, so typing, deleting and linking are all simple edits to one
//! list, and nothing has to be kept in step with it.

use std::rc::Rc;

use crate::slack::ReviewPr;

/// How a character stands against the text a tracked draft began as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Kept,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ch {
    pub c: char,
    pub url: Option<Rc<str>>,
    pub mark: Mark,
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub chars: Vec<Ch>,
    pub cursor: usize,
    /// Where a selection began. The selection runs from here to the cursor.
    pub anchor: Option<usize>,
    /// Edits are kept as suggestions: what is typed is marked as added, and
    /// what is deleted stays in place, marked as removed.
    pub tracked: bool,
}

/// A stretch of one line that is drawn as one piece.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub url: Option<Rc<str>>,
    pub selected: bool,
    pub mark: Mark,
    /// Where the run ends in the draft, which is where a click on it puts the cursor.
    pub end: usize,
}

impl Draft {
    /// The draft the board writes: the ask, then a line per PR with its number linked.
    pub fn for_prs(prs: &[ReviewPr]) -> Self {
        let mut draft = Self::default();
        draft.push(&crate::slack::default_ask(prs.len()), None);
        for pr in prs {
            draft.push_pr(pr);
        }
        draft.cursor = draft.chars.len();
        draft
    }

    /// A draft holding plain text, with the cursor at its end.
    pub fn plain(text: &str) -> Self {
        let mut draft = Self::default();
        draft.push(text, None);
        draft.cursor = draft.chars.len();
        draft
    }

    pub fn text(&self) -> String {
        self.chars.iter().map(|ch| ch.c).collect()
    }

    fn push_pr(&mut self, pr: &ReviewPr) {
        self.push("\n\u{2022} ", None);
        self.push(&pr.number(), Some(Rc::from(pr.url.as_str())));
        if let Some(title) = &pr.title {
            self.push(&format!(" {title}"), None);
        }
    }

    /// Put a PR's line in or take it out, leaving the rest of the text as it
    /// was typed. `before` and `after` are how many PRs the message names, so
    /// an ask nobody reworded keeps agreeing with the count.
    pub fn set_pr(&mut self, pr: &ReviewPr, on: bool, before: usize, after: usize) {
        if on {
            self.push_pr(pr);
        } else {
            let lines: Vec<(usize, usize)> = self
                .lines()
                .into_iter()
                .filter(|(_, line)| line.iter().any(|ch| ch.url.as_deref() == Some(pr.url.as_str())))
                .map(|(start, line)| (start, start + line.len()))
                .collect();
            // Last first, so the earlier ranges stay where they were found.
            for (start, end) in lines.into_iter().rev() {
                // A line takes the break before it, or the one after when it is first.
                let range = if start > 0 { start - 1..end } else { start..(end + 1).min(self.chars.len()) };
                self.chars.drain(range);
            }
        }
        let was: Vec<char> = crate::slack::default_ask(before).chars().collect();
        let first = self.line_end(0);
        if before != after && self.chars[..first].iter().map(|ch| ch.c).eq(was.iter().copied()) {
            let ask: Vec<Ch> =
                crate::slack::default_ask(after).chars().map(|c| Ch { c, url: None, mark: Mark::Kept }).collect();
            self.chars.splice(..first, ask);
        }
        self.anchor = None;
        self.cursor = self.chars.len();
    }

    fn push(&mut self, text: &str, url: Option<Rc<str>>) {
        self.chars.extend(text.chars().map(|c| Ch { c, url: url.clone(), mark: Mark::Kept }));
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn selected_text(&self) -> String {
        self.selection().map(|(a, b)| self.chars[a..b].iter().map(|ch| ch.c).collect()).unwrap_or_default()
    }

    /// Take out the characters from `a` to `b` and leave the cursor at `a`.
    /// A tracked draft keeps the ones it began with, marked as removed.
    fn cut(&mut self, a: usize, b: usize) {
        if self.tracked {
            let cut: Vec<Ch> = self.chars.drain(a..b).filter(|ch| ch.mark != Mark::Added).collect();
            let struck = cut.into_iter().map(|ch| Ch { mark: Mark::Removed, ..ch });
            self.chars.splice(a..a, struck);
        } else {
            self.chars.drain(a..b);
        }
        self.cursor = a;
        self.anchor = None;
    }

    fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else { return false };
        self.cut(a, b);
        true
    }

    /// Type or paste. Text typed in the middle of a link joins it; text typed
    /// at either end does not.
    pub fn insert(&mut self, text: &str) {
        self.delete_selection();
        // What is typed goes after what was struck out there.
        while self.tracked && self.chars.get(self.cursor).is_some_and(|ch| ch.mark == Mark::Removed) {
            self.cursor += 1;
        }
        let before = self.cursor.checked_sub(1).and_then(|i| self.chars[i].url.clone());
        let after = self.chars.get(self.cursor).and_then(|ch| ch.url.clone());
        let url = match (before, after) {
            (Some(a), Some(b)) if a == b => Some(a),
            _ => None,
        };
        let mark = if self.tracked { Mark::Added } else { Mark::Kept };
        let added: Vec<Ch> = text.chars().filter(|c| *c != '\r').map(|c| Ch { c, url: url.clone(), mark }).collect();
        let count = added.len();
        self.chars.splice(self.cursor..self.cursor, added);
        self.cursor += count;
    }

    pub fn backspace(&mut self) {
        if !self.delete_selection() && self.cursor > 0 {
            // Text already struck out is stepped over.
            if self.chars[self.cursor - 1].mark == Mark::Removed {
                self.cursor -= 1;
            } else {
                self.cut(self.cursor - 1, self.cursor);
            }
        }
    }

    pub fn delete(&mut self) {
        if !self.delete_selection() && self.cursor < self.chars.len() {
            let at = self.cursor;
            let stays = self.tracked && self.chars[at].mark != Mark::Added;
            self.cut(at, at + 1);
            // What is struck out stays, so the cursor moves past it.
            self.cursor = at + usize::from(stays);
        }
    }

    /// Move the cursor. `extend` grows the selection instead of dropping it.
    pub fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to.min(self.chars.len());
    }

    fn line_start(&self, at: usize) -> usize {
        self.chars[..at].iter().rposition(|ch| ch.c == '\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.chars[at..].iter().position(|ch| ch.c == '\n').map_or(self.chars.len(), |i| at + i)
    }

    pub fn left(&mut self, extend: bool) {
        // Without shift, an arrow collapses a selection to its near edge.
        match self.selection().filter(|_| !extend) {
            Some((a, _)) => self.move_to(a, false),
            None => self.move_to(self.cursor.saturating_sub(1), extend),
        }
    }

    pub fn right(&mut self, extend: bool) {
        match self.selection().filter(|_| !extend) {
            Some((_, b)) => self.move_to(b, false),
            None => self.move_to(self.cursor + 1, extend),
        }
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(self.line_start(self.cursor), extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.line_end(self.cursor), extend);
    }

    /// Up or down a line, keeping the column where the line is long enough.
    pub fn vertical(&mut self, down: bool, extend: bool) {
        let start = self.line_start(self.cursor);
        let column = self.cursor - start;
        let to = if down {
            let end = self.line_end(self.cursor);
            if end == self.chars.len() { end } else { (end + 1 + column).min(self.line_end(end + 1)) }
        } else if start == 0 {
            0
        } else {
            let above = self.line_start(start - 1);
            (above + column).min(start - 1)
        };
        self.move_to(to, extend);
    }

    /// Where the next word boundary is from `at`, going right or left: past
    /// any spaces, then to the far edge of the word.
    fn word_edge(&self, at: usize, right: bool) -> usize {
        let wordy = |i: usize| self.chars[i].c.is_alphanumeric() || self.chars[i].c == '_';
        let mut at = at;
        if right {
            while at < self.chars.len() && !wordy(at) {
                at += 1;
            }
            while at < self.chars.len() && wordy(at) {
                at += 1;
            }
        } else {
            while at > 0 && !wordy(at - 1) {
                at -= 1;
            }
            while at > 0 && wordy(at - 1) {
                at -= 1;
            }
        }
        at
    }

    /// Move a word at a time.
    pub fn word(&mut self, right: bool, extend: bool) {
        self.move_to(self.word_edge(self.cursor, right), extend);
    }

    /// Delete the selection, or back to the start of the word.
    pub fn delete_word(&mut self) {
        if !self.delete_selection() {
            let from = self.word_edge(self.cursor, false);
            self.cut(from, self.cursor);
        }
    }

    /// Delete the selection, or back to the start of the line.
    pub fn delete_to_line_start(&mut self) {
        if !self.delete_selection() {
            let from = self.line_start(self.cursor);
            self.cut(from, self.cursor);
        }
    }

    /// Select the word at `at`, or the one character there when it is not in a word.
    pub fn select_word(&mut self, at: usize) {
        let at = at.min(self.chars.len());
        let (from, to) = (self.word_edge(at.min(self.chars.len()), false), self.word_edge(at, true));
        let inside = at < self.chars.len() && (self.chars[at].c.is_alphanumeric() || self.chars[at].c == '_');
        self.anchor = Some(if inside { from } else { at });
        self.cursor = if inside { to } else { (at + 1).min(self.chars.len()) };
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.chars.len();
    }

    /// Link the selection, or unlink it when `url` is empty.
    pub fn link(&mut self, url: &str) {
        let Some((a, b)) = self.selection() else { return };
        let url: Option<Rc<str>> = (!url.trim().is_empty()).then(|| Rc::from(url.trim()));
        for ch in &mut self.chars[a..b] {
            ch.url = url.clone();
        }
    }

    fn lines(&self) -> Vec<(usize, &[Ch])> {
        let mut out = Vec::new();
        let mut start = 0;
        for (i, ch) in self.chars.iter().enumerate() {
            if ch.c == '\n' {
                out.push((start, &self.chars[start..i]));
                start = i + 1;
            }
        }
        out.push((start, &self.chars[start..]));
        out
    }

    /// Each line as the pieces it is drawn in. A piece ends where the link or
    /// the selection changes, at the cursor, and after each space, so a long
    /// line can wrap between words.
    pub fn runs(&self) -> Vec<(usize, Vec<Run>)> {
        let selection = self.selection();
        let selected = |i: usize| selection.is_some_and(|(a, b)| i >= a && i < b);
        self.lines()
            .into_iter()
            .map(|(start, line)| {
                let mut runs: Vec<Run> = Vec::new();
                for (offset, ch) in line.iter().enumerate() {
                    let at = start + offset;
                    let joins = runs.last().is_some_and(|run| {
                        run.url == ch.url
                            && run.mark == ch.mark
                            && run.selected == selected(at)
                            && at != self.cursor
                            && !run.text.ends_with(' ')
                    });
                    if joins {
                        let run = runs.last_mut().unwrap();
                        run.text.push(ch.c);
                        run.end = at + 1;
                    } else {
                        runs.push(Run {
                            text: ch.c.to_string(),
                            url: ch.url.clone(),
                            selected: selected(at),
                            mark: ch.mark,
                            end: at + 1,
                        });
                    }
                }
                (start, runs)
            })
            .collect()
    }

    /// The draft as text with each link written `[words](address)`, which
    /// Slack turns into a link when it is pasted.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        let mut open: Option<Rc<str>> = None;
        let close = |out: &mut String, url: Rc<str>| out.push_str(&format!("]({})", url.replace(')', "%29")));
        for ch in &self.chars {
            // A link stops at the end of its line, so one never spans two.
            if open != ch.url || ch.c == '\n' {
                if let Some(url) = open.take() {
                    close(&mut out, url);
                }
                if ch.c != '\n' {
                    open = ch.url.clone();
                    if open.is_some() {
                        out.push('[');
                    }
                }
            }
            // A bracket inside the words would end the link early.
            if open.is_some() && matches!(ch.c, '[' | ']') {
                out.push('\\');
            }
            out.push(ch.c);
        }
        if let Some(url) = open {
            close(&mut out, url);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prs() -> Vec<ReviewPr> {
        vec![
            ReviewPr {
                label: "o/r#7".into(),
                title: Some("fix <it>".into()),
                url: "https://github.com/o/r/pull/7".into(),
            },
            ReviewPr { label: "o/r#8".into(), title: None, url: "https://github.com/o/r/pull/8".into() },
        ]
    }

    fn text(d: &Draft) -> String {
        d.chars.iter().map(|ch| ch.c).collect()
    }

    #[test]
    fn the_board_draft_links_each_number() {
        let d = Draft::for_prs(&prs());
        assert_eq!(text(&d), "Could I get some eyes on these PRs?\n\u{2022} #7 fix <it>\n\u{2022} #8");
        assert_eq!(
            d.markdown(),
            "Could I get some eyes on these PRs?\n\
             \u{2022} [#7](https://github.com/o/r/pull/7) fix <it>\n\
             \u{2022} [#8](https://github.com/o/r/pull/8)"
        );
    }

    #[test]
    fn a_pr_leaves_and_rejoins_without_losing_what_was_typed() {
        let prs = prs();
        let mut d = Draft::for_prs(&prs);
        d.insert("\nthanks!");
        d.set_pr(&prs[0], false, 2, 1);
        assert_eq!(text(&d), "Could I get some eyes on this PR?\n\u{2022} #8\nthanks!");
        d.set_pr(&prs[0], true, 1, 2);
        assert_eq!(text(&d), "Could I get some eyes on these PRs?\n\u{2022} #8\nthanks!\n\u{2022} #7 fix <it>");
        // A reworded ask is left alone.
        d.move_to(0, false);
        d.insert("Hi. ");
        d.set_pr(&prs[1], false, 2, 1);
        assert_eq!(text(&d), "Hi. Could I get some eyes on these PRs?\nthanks!\n\u{2022} #7 fix <it>");
    }

    #[test]
    fn typing_deleting_and_moving_edit_in_place() {
        let mut d = Draft::default();
        d.insert("hello world");
        d.move_to(5, false);
        d.insert(",");
        assert_eq!(text(&d), "hello, world");
        d.backspace();
        d.delete();
        assert_eq!(text(&d), "helloworld");
        d.home(false);
        d.insert("> ");
        d.end(false);
        d.insert("\nsecond");
        assert_eq!(text(&d), "> helloworld\nsecond");
        // Up keeps the column, and stops at the end of a shorter line.
        d.vertical(false, false);
        assert_eq!(d.cursor, 6);
        d.end(false);
        d.vertical(true, false);
        assert_eq!(d.cursor, text(&d).len());
        d.vertical(true, false);
        assert_eq!(d.cursor, text(&d).len());
    }

    #[test]
    fn words_are_moved_over_selected_and_deleted() {
        let mut d = Draft::plain("fix the_thing, now\nnext");
        d.move_to(0, false);
        d.word(true, false);
        assert_eq!(d.cursor, 3);
        d.word(true, true);
        assert_eq!(d.selected_text(), " the_thing");
        d.word(false, false);
        assert_eq!(d.cursor, 4);
        d.select_word(6);
        assert_eq!(d.selected_text(), "the_thing");
        d.select_word(13);
        assert_eq!(d.selected_text(), ",");
        d.move_to(18, false);
        d.delete_word();
        assert_eq!(d.text(), "fix the_thing, \nnext");
        d.delete_to_line_start();
        assert_eq!(d.text(), "\nnext");
        d.move_to(usize::MAX, false);
        d.delete_to_line_start();
        assert_eq!(d.text(), "\n");
    }

    #[test]
    fn a_selection_is_replaced_by_what_is_typed() {
        let mut d = Draft::default();
        d.insert("one two three");
        d.move_to(4, false);
        d.move_to(7, true);
        assert_eq!(d.selected_text(), "two");
        d.insert("2");
        assert_eq!(text(&d), "one 2 three");
        d.select_all();
        d.backspace();
        assert!(d.chars.is_empty() && d.cursor == 0);
        // An arrow without shift collapses a selection to its edge.
        d.insert("abc");
        d.select_all();
        d.left(false);
        assert_eq!((d.cursor, d.anchor), (0, None));
    }

    #[test]
    fn a_selection_can_be_linked_and_unlinked() {
        let mut d = Draft::default();
        d.insert("see the docs here");
        d.move_to(8, false);
        d.move_to(12, true);
        d.link(" https://example.com/a?b=1&c=2 ");
        assert_eq!(d.markdown(), "see the [docs](https://example.com/a?b=1&c=2) here");
        // Typing inside a link joins it; typing at its end does not.
        d.move_to(10, false);
        d.insert("X");
        d.move_to(13, false);
        d.insert("!");
        assert_eq!(d.markdown(), "see the [doXcs](https://example.com/a?b=1&c=2)! here");
        d.move_to(8, false);
        d.move_to(13, true);
        d.link("");
        assert_eq!(d.markdown(), "see the doXcs! here");
    }

    #[test]
    fn runs_break_at_links_words_the_selection_and_the_cursor() {
        let mut d = Draft::default();
        d.insert("ab cd");
        d.move_to(3, false);
        d.move_to(5, true);
        d.link("https://x");
        d.move_to(1, false);
        let (_, runs) = &d.runs()[0];
        let shown: Vec<(&str, bool)> = runs.iter().map(|r| (r.text.as_str(), r.url.is_some())).collect();
        assert_eq!(shown, [("a", false), ("b ", false), ("cd", true)]);
        assert_eq!(runs.last().unwrap().end, 5);
        // An empty line is still a line.
        let mut blank = Draft::default();
        blank.insert("a\n\nb");
        assert_eq!(blank.runs().len(), 3);
        assert_eq!(blank.markdown(), "a\n\nb");
    }

    #[test]
    fn a_link_survives_brackets_a_line_break_and_a_closing_paren() {
        let mut d = Draft::default();
        d.insert("a [b]\nc");
        d.move_to(0, false);
        d.move_to(7, true);
        d.link("https://x/(y)");
        assert_eq!(d.markdown(), "[a \\[b\\]](https://x/(y%29)\n[c](https://x/(y%29)");
    }
}

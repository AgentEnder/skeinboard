//! The text of a Slack draft: plain text, with stretches of it linked.
//!
//! The kit's text area edits it. A link is one of its inline tokens, so a link
//! is selected, moved past and deleted as one piece.

use std::ops::Range;

use gpui::component::input::{InlineToken, InlineTokenClickEvent, InputContent, InputEvent, Textarea, TextareaState};
use gpui::{AnyElement, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable, Subscription, Window, div};
use gpui::{prelude::*, px};

use crate::BoardView;
use crate::slack::{ReviewPr, default_ask};

#[derive(Default)]
pub struct Linked {
    pub text: String,
    /// The linked stretches of `text` as byte ranges, in order, each with its address.
    pub links: Vec<(Range<usize>, String)>,
    /// The text was changed from outside the control, which has yet to be told.
    stale: bool,
    /// The draft as the board last wrote it whole, which tells whether it was edited since.
    written: String,
    control: Option<(Entity<TextareaState>, Subscription)>,
}

/// What a PR's line opens with when it is stacked on `depth` others the
/// message names, which is a markdown list item nested that deep.
fn lead(depth: usize) -> String {
    format!("{}- ", "    ".repeat(depth))
}

/// The line that names a repository above its PRs, in bold.
fn named(repo: &str) -> String {
    format!("**{repo}**")
}

/// Where a PR's repository keeps its PRs, which is what two PRs of one repository share.
fn home(url: &str) -> &str {
    url.rsplit_once('/').map_or(url, |(home, _)| home)
}

fn depth_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count() / 4
}

impl Linked {
    /// The draft the board writes, as markdown: the ask, a blank line, then a
    /// list item per PR with its number linked. A PR stacked on another is
    /// nested under it. PRs from more than one repository go under a line
    /// naming each, with a blank line between them.
    pub fn for_prs(prs: &[ReviewPr]) -> Self {
        let mut draft = Self { text: default_ask(prs.len()), ..Self::default() };
        match prs.first() {
            Some(first) if prs.iter().any(|pr| pr.repo() != first.repo()) => {
                draft.text.push_str(&format!("\n\n{}", named(first.repo())));
            }
            Some(_) => draft.text.push('\n'),
            None => {}
        }
        for pr in prs {
            draft.put_pr(pr, &[]);
        }
        draft.written = draft.markdown();
        draft
    }

    /// The end of the line at `at` and of the deeper lines that follow it.
    fn block_end(&self, at: usize) -> usize {
        let under = self.line_at(at);
        let depth = depth_of(&self.text[under.clone()]);
        let mut end = under.end;
        while end < self.text.len() {
            let next = self.line_at(end + 1);
            if depth_of(&self.text[next.clone()]) <= depth {
                break;
            }
            end = next.end;
        }
        end
    }

    /// The line around the byte `at`, without its break.
    fn line_at(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        start..self.text[at..].find('\n').map_or(self.text.len(), |i| at + i)
    }

    /// Where the first link to one of `urls` starts.
    fn first_of(&self, urls: &[String]) -> Option<usize> {
        self.links.iter().filter(|(_, url)| urls.contains(url)).map(|(link, _)| link.start).min()
    }

    fn insert(&mut self, at: usize, text: &str) {
        self.text.insert_str(at, text);
        for (link, _) in self.links.iter_mut().filter(|(link, _)| link.start >= at) {
            *link = link.start + text.len()..link.end + text.len();
        }
    }

    /// Write a PR's line: before the first PR stacked on it, or else at the
    /// end of what is under the PR it is stacked on, or else after the last
    /// PR of its repository, or else last. `above` are the PRs stacked on it.
    /// The first PR of a repository beside others is put under its name.
    fn put_pr(&mut self, pr: &ReviewPr, above: &[String]) {
        let open = lead(pr.on.iter().filter(|url| self.first_of(std::slice::from_ref(url)).is_some()).count());
        let line = format!("{open}{}{}", pr.number(), pr.title.as_ref().map(|t| format!(" {t}")).unwrap_or_default());
        let base = pr.on.iter().find_map(|url| self.first_of(std::slice::from_ref(url)));
        let (at, text, line_at) = match (self.first_of(above), base) {
            (Some(first), _) => {
                let start = self.line_at(first).start;
                (start, format!("{line}\n"), start)
            }
            (None, Some(base)) => {
                let end = self.block_end(base);
                (end, format!("\n{line}"), end + 1)
            }
            (None, None) => {
                let beside =
                    self.links.iter().rev().find(|(_, url)| home(url) == home(&pr.url)).map(|(link, _)| link.start);
                let end = beside.map_or(self.text.len(), |at| self.block_end(at));
                // Other repositories are named in the message, so this one is too.
                let name = if beside.is_none() && !self.links.is_empty() {
                    format!("\n\n{}", named(pr.repo()))
                } else {
                    String::new()
                };
                (end, format!("{name}\n{line}"), end + name.len() + 1)
            }
        };
        self.insert(at, &text);
        let number = line_at + open.len()..line_at + open.len() + pr.number().len();
        self.links.push((number, pr.url.clone()));
        self.links.sort_by_key(|(link, _)| link.start);
        self.stale = true;
    }

    /// Move the lines of `urls` one step in or out. A line whose opening was retyped is left alone.
    fn step(&mut self, urls: &[String], deeper: bool) {
        let mut lines: Vec<usize> = self
            .links
            .iter()
            .filter(|(_, url)| urls.contains(url))
            .map(|(link, _)| self.line_at(link.start).start)
            .collect();
        lines.dedup();
        for start in lines.into_iter().rev() {
            let line = &self.text[self.line_at(start)];
            let depth = depth_of(line);
            let was = lead(depth);
            if !line.starts_with(&was) || (!deeper && depth == 0) {
                continue;
            }
            self.remove(start..start + was.len());
            self.insert(start, &lead(if deeper { depth + 1 } else { depth - 1 }));
        }
    }

    /// Take out the bytes in `cut`, with any link that reaches into them.
    fn remove(&mut self, cut: Range<usize>) {
        self.text.replace_range(cut.clone(), "");
        self.links.retain(|(link, _)| link.end <= cut.start || link.start >= cut.end);
        for (link, _) in self.links.iter_mut().filter(|(link, _)| link.start >= cut.end) {
            *link = link.start - cut.len()..link.end - cut.len();
        }
    }

    /// Put a PR's line in or take it out, leaving the rest of the text as it
    /// was typed. `above` are the PRs stacked on it, which move a step in or
    /// out with it. `picked` are the PRs the message names now and `before`
    /// is how many it named, so an ask nobody reworded keeps agreeing with
    /// the count. A draft nobody edited is written again whole.
    pub fn set_pr(&mut self, pr: &ReviewPr, on: bool, above: &[String], picked: &[ReviewPr], before: usize) {
        let after = picked.len();
        if self.markdown() == self.written {
            let control = self.control.take();
            *self = Self { control, stale: true, ..Self::for_prs(picked) };
            return;
        }
        if on {
            self.put_pr(pr, above);
            self.step(above, true);
        } else {
            let mine: Vec<usize> = self.links.iter().filter(|(_, url)| *url == pr.url).map(|(l, _)| l.start).collect();
            // Last first, so the earlier lines stay where they were found.
            for at in mine.into_iter().rev() {
                let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
                let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
                // A line takes the break before it, or the one after when it is first.
                self.remove(if start > 0 { start - 1..end } else { start..(end + 1).min(self.text.len()) });
            }
            self.step(above, false);
            // The last PR of a repository takes the line that names it along, with the blank line above it.
            let name = named(pr.repo());
            let line = self
                .text
                .match_indices(&name)
                .map(|(at, _)| self.line_at(at))
                .find(|line| self.text[line.clone()] == name);
            if let Some(line) = line.filter(|_| !self.links.iter().any(|(_, url)| home(url) == home(&pr.url))) {
                let before = &self.text[..line.start];
                let breaks = (before.len() - before.trim_end_matches('\n').len()).min(2);
                let end = if breaks == 0 { (line.end + 1).min(self.text.len()) } else { line.end };
                self.remove(line.start - breaks..end);
            }
        }
        let (was, now) = (default_ask(before), default_ask(after));
        let first = self.text.find('\n').unwrap_or(self.text.len());
        if before != after && self.text[..first] == was {
            self.text.replace_range(..first, &now);
            for (link, _) in &mut self.links {
                *link = link.start + now.len() - was.len()..link.end + now.len() - was.len();
            }
        }
        self.stale = true;
    }

    /// The draft as text with each link written `[words](address)`, which
    /// Slack turns into a link when it is pasted.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        let mut at = 0;
        for (link, url) in &self.links {
            out.push_str(&self.text[at..link.start]);
            // A bracket inside the words would end the link early.
            let words = self.text[link.clone()].replace('[', "\\[").replace(']', "\\]");
            out.push_str(&format!("[{words}]({})", url.replace(')', "%29")));
            at = link.end;
        }
        out.push_str(&self.text[at..]);
        out
    }

    fn content(&self) -> InputContent {
        let mut content = InputContent::new(self.text.clone());
        for (range, url) in &self.links {
            let token = InlineToken::new(url.clone(), self.text[range.clone()].to_string());
            // A link the control cannot hold stays plain text there.
            content = content.clone().with_token(range.clone(), token).unwrap_or(content);
        }
        content
    }

    /// Take the control's text and tokens as the draft.
    fn hear(&mut self, content: &InputContent) {
        self.text = content.text().to_string();
        self.links = content.tokens().iter().map(|span| (span.range(), span.token().id().to_string())).collect();
        self.stale = false;
    }

    pub fn id(&self) -> Option<EntityId> {
        self.control.as_ref().map(|(state, _)| state.entity_id())
    }

    pub fn focus_handle(&self, cx: &gpui::App) -> Option<FocusHandle> {
        self.control.as_ref().map(|(state, _)| state.read(cx).focus_handle(cx))
    }

    /// The selected words, when some are.
    pub fn selected(&self, cx: &gpui::App) -> Option<String> {
        let (state, _) = self.control.as_ref()?;
        let range = state.read(cx).selected_range();
        let words = self.text.get(range.start..range.end)?;
        (!words.is_empty()).then(|| words.to_string())
    }

    /// Link the selection to `url`, or unlink it when `url` is empty.
    pub fn link(&mut self, url: &str, window: &mut Window, cx: &mut Context<BoardView>) -> Result<(), &'static str> {
        let Some(state) = self.control.as_ref().map(|(state, _)| state.clone()) else { return Ok(()) };
        let Some(words) = self.selected(cx) else { return Err("select the text to link first") };
        let url = url.trim();
        let content = state.update(cx, |state, cx| {
            let range = state.selected_range();
            let kept = state.content();
            if url.is_empty() {
                let mut plain = InputContent::new(kept.text().clone());
                let outside = kept.tokens().iter().filter(|span| {
                    let link = span.range();
                    link.end <= range.start || link.start >= range.end
                });
                for span in outside {
                    plain = plain.clone().with_token(span.range(), span.token().clone()).unwrap_or(plain);
                }
                state.set_tokens(plain, cx).map_err(|_| "that link cannot be taken off")?;
            } else {
                let token = InlineToken::new(url.to_string(), words);
                state.replace_with_token(token, window, cx).map_err(|_| "a link stays on one line")?;
            }
            Ok::<_, &'static str>(state.content())
        })?;
        self.hear(&content);
        Ok(())
    }

    /// Make the control if there is none, and bring it in step with the draft.
    pub fn wake(&mut self, window: &mut Window, cx: &mut Context<BoardView>) {
        if self.control.is_none() {
            let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 18));
            let heard = cx.subscribe_in(&state, window, |view, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let content = state.read(cx).content();
                    if let Some(composer) = view.composing.as_mut().filter(|c| c.draft.id() == Some(state.entity_id()))
                    {
                        composer.draft.hear(&content);
                    }
                    cx.notify();
                }
            });
            self.control = Some((state, heard));
            self.stale = true;
        }
        if std::mem::take(&mut self.stale)
            && let Some((state, _)) = &self.control
        {
            let (content, end) = (self.content(), self.text.len());
            state.update(cx, |state, cx| {
                state.set_value(content, window, cx);
                state.set_selected_range(end..end, cx);
            });
        }
    }

    /// The text area, drawn bare so the composer frames it.
    pub fn lines(&self) -> Vec<AnyElement> {
        let bare = div().debug_selector(|| "draft".to_string()).w_full();
        let drawn = match &self.control {
            Some((state, _)) => {
                // Cmd-click opens a link. A plain click selects it, as it does any text.
                let open = |event: &InlineTokenClickEvent, _: &mut Window, cx: &mut gpui::App| {
                    if crate::keys::held(&event.click().modifiers()) {
                        cx.open_url(event.token().id());
                    }
                };
                bare.child(Textarea::new(state).appearance(false).text_size(px(13.)).on_token_click(open))
            }
            None => bare.child(gpui::SharedString::from(self.text.clone())),
        };
        vec![drawn.into_any_element()]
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
                on: Vec::new(),
            },
            ReviewPr {
                label: "o/r#8".into(),
                title: None,
                url: "https://github.com/o/r/pull/8".into(),
                on: Vec::new(),
            },
        ]
    }

    #[test]
    fn a_stacked_pr_is_indented_under_the_one_it_is_on_and_follows_it_in_and_out() {
        let url = |n: u32| format!("https://github.com/o/r/pull/{n}");
        let pr = |n: u32, on: &[u32]| ReviewPr {
            label: format!("o/r#{n}"),
            title: Some(format!("t{n}")),
            url: url(n),
            on: on.iter().map(|n| url(*n)).collect(),
        };
        let (base, mid, top, alone) = (pr(1, &[]), pr(2, &[1]), pr(3, &[2, 1]), pr(9, &[]));
        let all = [base.clone(), mid.clone(), top.clone(), alone.clone()];
        let without = |out: &ReviewPr| all.iter().filter(|pr| *pr != out).cloned().collect::<Vec<_>>();
        let ask = "Could I get some eyes on these PRs?";
        let whole = format!("{ask}\n\n- #1 t1\n    - #2 t2\n        - #3 t3\n- #9 t9");
        let linked = |d: &Linked| d.links.iter().map(|(link, _)| d.text[link.clone()].to_string()).collect::<Vec<_>>();

        // A draft nobody edited is written again whole. An edited one is changed in place.
        for typed in ["", "\nthanks!"] {
            let mut d = Linked::for_prs(&all);
            assert_eq!(d.text, whole);
            d.text.push_str(typed);
            let full = format!("{whole}{typed}");

            // Without the PR in the middle, the one on top of it moves a step out.
            d.set_pr(&mid, false, &[url(3)], &without(&mid), 4);
            assert_eq!(d.text, format!("{ask}\n\n- #1 t1\n    - #3 t3\n- #9 t9{typed}"));
            assert_eq!(linked(&d), ["#1", "#3", "#9"]);
            // Back in, it takes its place between them.
            d.set_pr(&mid, true, &[url(3)], &all, 3);
            assert_eq!(d.text, full);
            assert_eq!(linked(&d), ["#1", "#2", "#3", "#9"]);

            // The top of a stack rejoins at the end of what is under its base, and the base before its stack.
            d.set_pr(&top, false, &[], &without(&top), 4);
            d.set_pr(&top, true, &[], &all, 3);
            assert_eq!(d.text, full);
            d.set_pr(&base, false, &[url(2), url(3)], &without(&base), 4);
            assert_eq!(d.text, format!("{ask}\n\n- #2 t2\n    - #3 t3\n- #9 t9{typed}"));
            d.set_pr(&base, true, &[url(2), url(3)], &all, 3);
            assert_eq!(d.text, full);
            assert_eq!(linked(&d), ["#1", "#2", "#3", "#9"]);
        }
    }

    #[test]
    fn prs_of_more_than_one_repository_go_under_its_name() {
        let pr = |repo: &str, n: u32| ReviewPr {
            label: format!("{repo}#{n}"),
            title: None,
            url: format!("https://github.com/{repo}/pull/{n}"),
            on: Vec::new(),
        };
        let (a1, a2, b1) = (pr("o/a", 1), pr("o/a", 2), pr("o/b", 5));
        let all = [a1.clone(), a2.clone(), b1.clone()];
        let ask = "Could I get some eyes on these PRs?";
        let whole = format!("{ask}\n\n**o/a**\n- #1\n- #2\n\n**o/b**\n- #5");
        let mut d = Linked::for_prs(&all);
        assert_eq!(d.text, whole);
        // One repository needs no name, and gets it back with a second.
        d.set_pr(&b1, false, &[], &all[..2], 3);
        assert_eq!(d.text, format!("{ask}\n\n- #1\n- #2"));
        d.set_pr(&b1, true, &[], &all, 2);
        assert_eq!(d.text, whole);

        // In an edited draft a repository's last PR takes its name along, and a PR joins its own.
        d.text.push_str("\nthanks!");
        d.set_pr(&b1, false, &[], &all[..2], 3);
        assert_eq!(d.text, format!("{ask}\n\n**o/a**\n- #1\n- #2\nthanks!"));
        d.set_pr(&a1, false, &[], &all[1..2], 2);
        d.set_pr(&a1, true, &[], &all[..2], 1);
        assert_eq!(d.text, format!("Could I get some eyes on these PRs?\n\n**o/a**\n- #2\n- #1\nthanks!"));
        d.set_pr(&b1, true, &[], &all, 2);
        assert_eq!(d.text, format!("{ask}\n\n**o/a**\n- #2\n- #1\nthanks!\n\n**o/b**\n- #5"));
        assert_eq!(d.links.iter().map(|(link, _)| &d.text[link.clone()]).collect::<Vec<_>>(), ["#2", "#1", "#5"]);
    }

    #[test]
    fn the_board_draft_links_each_number() {
        let d = Linked::for_prs(&prs());
        assert_eq!(d.text, "Could I get some eyes on these PRs?\n\n- #7 fix <it>\n- #8");
        assert_eq!(
            d.markdown(),
            "Could I get some eyes on these PRs?\n\n\
             - [#7](https://github.com/o/r/pull/7) fix <it>\n\
             - [#8](https://github.com/o/r/pull/8)"
        );
        assert_eq!(d.content().tokens().len(), 2, "every link is a token the control can hold");
    }

    #[test]
    fn a_pr_leaves_and_rejoins_without_losing_what_was_typed() {
        let prs = prs();
        let mut d = Linked::for_prs(&prs);
        d.text.push_str("\nthanks!");
        d.set_pr(&prs[0], false, &[], &prs[1..], 2);
        assert_eq!(d.text, "Could I get some eyes on this PR?\n\n- #8\nthanks!");
        assert_eq!(&d.text[d.links[0].0.clone()], "#8");
        d.set_pr(&prs[0], true, &[], &prs, 1);
        assert_eq!(d.text, "Could I get some eyes on these PRs?\n\n- #8\n- #7 fix <it>\nthanks!");
        // A reworded ask is left alone.
        d.text.insert_str(0, "Hi. ");
        for (link, _) in &mut d.links {
            *link = link.start + 4..link.end + 4;
        }
        d.set_pr(&prs[1], false, &[], &prs[..1], 2);
        assert_eq!(d.text, "Hi. Could I get some eyes on these PRs?\n\n- #7 fix <it>\nthanks!");
        assert_eq!(d.markdown().matches("](").count(), 1);
    }

    #[test]
    fn a_link_is_written_so_slack_reads_it() {
        let text = "see the a [b] here".to_string();
        let d = Linked { links: vec![(8..13, "https://x/(y)".into())], text, ..Linked::default() };
        assert_eq!(d.markdown(), "see the [a \\[b\\]](https://x/(y%29) here");
    }
}

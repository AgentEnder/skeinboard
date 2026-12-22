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
    control: Option<(Entity<TextareaState>, Subscription)>,
}

impl Linked {
    /// The draft the board writes: the ask, then a line per PR with its number linked.
    pub fn for_prs(prs: &[ReviewPr]) -> Self {
        let mut draft = Self { text: default_ask(prs.len()), ..Self::default() };
        for pr in prs {
            draft.push_pr(pr);
        }
        draft
    }

    fn push_pr(&mut self, pr: &ReviewPr) {
        self.text.push_str("\n\u{2022} ");
        let start = self.text.len();
        self.text.push_str(&pr.number());
        self.links.push((start..self.text.len(), pr.url.clone()));
        if let Some(title) = &pr.title {
            self.text.push_str(&format!(" {title}"));
        }
        self.stale = true;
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
    /// was typed. `before` and `after` are how many PRs the message names, so
    /// an ask nobody reworded keeps agreeing with the count.
    pub fn set_pr(&mut self, pr: &ReviewPr, on: bool, before: usize, after: usize) {
        if on {
            self.push_pr(pr);
        } else {
            let mine: Vec<usize> = self.links.iter().filter(|(_, url)| *url == pr.url).map(|(l, _)| l.start).collect();
            // Last first, so the earlier lines stay where they were found.
            for at in mine.into_iter().rev() {
                let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
                let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
                // A line takes the break before it, or the one after when it is first.
                self.remove(if start > 0 { start - 1..end } else { start..(end + 1).min(self.text.len()) });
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
            },
            ReviewPr { label: "o/r#8".into(), title: None, url: "https://github.com/o/r/pull/8".into() },
        ]
    }

    #[test]
    fn the_board_draft_links_each_number() {
        let d = Linked::for_prs(&prs());
        assert_eq!(d.text, "Could I get some eyes on these PRs?\n\u{2022} #7 fix <it>\n\u{2022} #8");
        assert_eq!(
            d.markdown(),
            "Could I get some eyes on these PRs?\n\
             \u{2022} [#7](https://github.com/o/r/pull/7) fix <it>\n\
             \u{2022} [#8](https://github.com/o/r/pull/8)"
        );
        assert_eq!(d.content().tokens().len(), 2, "every link is a token the control can hold");
    }

    #[test]
    fn a_pr_leaves_and_rejoins_without_losing_what_was_typed() {
        let prs = prs();
        let mut d = Linked::for_prs(&prs);
        d.text.push_str("\nthanks!");
        d.set_pr(&prs[0], false, 2, 1);
        assert_eq!(d.text, "Could I get some eyes on this PR?\n\u{2022} #8\nthanks!");
        assert_eq!(&d.text[d.links[0].0.clone()], "#8");
        d.set_pr(&prs[0], true, 1, 2);
        assert_eq!(d.text, "Could I get some eyes on these PRs?\n\u{2022} #8\nthanks!\n\u{2022} #7 fix <it>");
        // A reworded ask is left alone.
        d.text.insert_str(0, "Hi. ");
        for (link, _) in &mut d.links {
            *link = link.start + 4..link.end + 4;
        }
        d.set_pr(&prs[1], false, 2, 1);
        assert_eq!(d.text, "Hi. Could I get some eyes on these PRs?\nthanks!\n\u{2022} #7 fix <it>");
        assert_eq!(d.markdown().matches("](").count(), 1);
    }

    #[test]
    fn a_link_is_written_so_slack_reads_it() {
        let text = "see the a [b] here".to_string();
        let d = Linked { links: vec![(8..13, "https://x/(y)".into())], text, ..Linked::default() };
        assert_eq!(d.markdown(), "see the [a \\[b\\]](https://x/(y%29) here");
    }
}

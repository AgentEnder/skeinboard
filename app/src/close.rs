//! Closing the issue of a task that was found not reproducible: the board
//! shows the comment that goes with the close, to be read and edited first.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::github::{self, CloseIssue};

use crate::draft::Draft;
use crate::textbox::{self, Typed};
use crate::theme::BLACK;
use crate::{BoardView, cli};

pub struct Closing {
    pub id: String,
    /// The issue as `owner/repo#N`.
    pub issue: String,
    /// The comment posted with the close. It is public.
    pub draft: Draft,
    /// Close as not planned instead of completed.
    pub not_planned: bool,
}

impl BoardView {
    /// Open the prompt with the task's note as the comment to start from.
    pub fn ask_close(&mut self, id: &str, issue: &str, cx: &mut Context<Self>) {
        let note = self.task(id).and_then(|t| t.note.clone()).unwrap_or_default();
        self.closing = Some(Closing {
            id: id.to_string(),
            issue: issue.to_string(),
            draft: Draft::plain(&note),
            not_planned: false,
        });
        self.audio.play("press");
        cx.notify();
    }

    pub fn close_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(closing) = self.closing.as_mut() else { return };
        match textbox::key(&mut closing.draft, event, cx) {
            Typed::Cancel => self.closing = None,
            Typed::Submit => return self.close_issue(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    fn close_issue(&mut self, cx: &mut Context<Self>) {
        let Some(closing) = &self.closing else { return };
        let comment = closing.draft.text().trim().to_string();
        if comment.is_empty() {
            return self.say("the reporter is owed a reason \u{2014} write the comment first", cx);
        }
        let Some(Closing { id, issue, not_planned, .. }) = self.closing.take() else { return };
        let reason = if not_planned { "not planned" } else { "completed" };
        let task = id.clone();
        self.act_on(&task, format!("close {issue}"), format!("closed {issue} as {reason}"), cx, move || {
            let close =
                CloseIssue { id, issue: Some(issue), comment, reason: Some(reason.to_string()), dry_run: false };
            cli::run(|ops| github::close_issue(ops, &close))
        });
    }

    pub fn close_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let closing = self.closing.as_ref()?;
        let p = self.palette;
        let lines = self.textbox("close", &closing.draft, |view| view.closing.as_mut().map(|c| &mut c.draft), cx);
        let reason = if closing.not_planned { "not planned" } else { "completed" };
        Some(
            div()
                .id("close-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_click(cx.listener(|view, _, _, cx| {
                    view.closing = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("close-box")
                        .debug_selector(|| "close-box".to_string())
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .w(px(640.))
                        .px(px(22.))
                        .py(px(18.))
                        .rounded(px(13.))
                        .border_1()
                        .border_color(p.accent_dk)
                        .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(crate::card::lettering(format!("close {}", closing.issue), 13., &p))
                        .child(div().text_size(px(12.)).text_color(p.ink_dim).child(
                            "This comment is posted on the issue with the close. It is public, so read it as the reporter will.",
                        ))
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .min_h(px(110.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.accent)
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .text_size(px(13.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .id("close-text")
                                .max_h(px(380.))
                                .overflow_y_scroll()
                                .children(lines),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    self.button("close-reason", SharedString::from(format!("as {reason}")))
                                        .tooltip(crate::overlay::tip("completed, or not planned \u{2014} click to switch", &p))
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            if let Some(closing) = &mut view.closing {
                                                closing.not_planned = !closing.not_planned;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1())
                                .child(self.button("close-cancel", "cancel  esc").on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.closing = None;
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    self.gold("close-go", "comment and close  \u{2318}\u{21b5}")
                                        .on_click(cx.listener(|view, _, _, cx| view.close_issue(cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

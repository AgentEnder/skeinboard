//! Starting an agent for a task by hand: the card's menu asks what to tell
//! it, and `skbd spawn --action ask` hands it that and what the task holds.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::BoardView;
use crate::card::MONO;
use crate::draft::Draft;
use crate::textbox::{self, Typed};
use crate::theme::BLACK;

impl BoardView {
    pub fn open_launch(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.can_spawn {
            return self.say("agents are off, so there is nowhere to start one", cx);
        }
        self.fresh = false;
        self.launching = Some((id.to_string(), Draft::default()));
        self.audio.play("press");
        cx.notify();
    }

    pub fn launch_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some((_, draft)) = self.launching.as_mut() else { return };
        match textbox::key(draft, event, cx) {
            Typed::Cancel => self.launching = None,
            Typed::Submit => return self.start_launch(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// Empty instructions are allowed: the agent reads the task and reports.
    pub fn start_launch(&mut self, cx: &mut Context<Self>) {
        let Some((id, draft)) = self.launching.take() else { return };
        let say = Some(draft.text().trim().to_string()).filter(|text| !text.is_empty());
        let fresh = std::mem::take(&mut self.fresh);
        self.spawn_agent_told(&id, "ask", say, fresh, cx);
    }

    pub fn launch_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, draft) = self.launching.as_ref()?;
        let lines = self.textbox("launch", draft, |view| view.launching.as_mut().map(|(_, d)| d), cx);
        let p = self.palette;
        let task = self.task(id);
        let live = !self.fresh && task.is_some_and(|t| t.herdr().is_some_and(|h| h.status.is_some()));
        let gone = !self.fresh && !live && task.is_some_and(crate::menu::resumable);
        let title = task.map(|t| t.title.clone()).unwrap_or_default();
        let note = if self.fresh {
            "A new agent starts with this and what the task holds. The old agent keeps its tab but is no longer tied to the card."
        } else if live {
            "This task's agent is still there, so it is told this instead of a second one starting."
        } else if gone {
            "This task's agent has stopped, so it is resumed in its own session and told this."
        } else if draft.chars.iter().all(|ch| ch.c.is_whitespace()) {
            "With nothing typed, the agent reads the task, says what it needs next, and waits."
        } else {
            "The agent gets this, then the task's tickets, issues, PRs and notes. Its tab is tied to the card."
        };
        Some(
            div()
                .id("launch-shade")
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
                    view.launching = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("launch-box")
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .w(px(600.))
                        .px(px(22.))
                        .py(px(18.))
                        .rounded(px(13.))
                        .border_1()
                        .border_color(p.accent_dk)
                        .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(crate::card::lettering(
                            if self.fresh {
                                "hand to a fresh agent"
                            } else if live || gone {
                                "tell its agent"
                            } else {
                                "launch an agent"
                            }
                            .to_string(),
                            13.,
                            &p,
                        ))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.ink_dim)
                                .overflow_hidden()
                                .line_clamp(1)
                                .text_ellipsis()
                                .child(SharedString::from(format!("{id}  {title}"))),
                        )
                        .child(
                            div()
                                .debug_selector(|| "launch-input".to_string())
                                .px(px(10.))
                                .py(px(8.))
                                .min_h(px(90.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.accent)
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .font_family(MONO)
                                .text_size(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .id("launch-text")
                                .max_h(px(380.))
                                .overflow_y_scroll()
                                .children(lines),
                        )
                        .child(div().text_size(px(12.)).text_color(p.ink_faint).child(note))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(self.button("launch-cancel", "cancel  esc").on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.launching = None;
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    self.gold(
                                        "launch-go",
                                        if live || gone {
                                            "tell it  \u{2318}\u{21b5}"
                                        } else {
                                            "launch  \u{2318}\u{21b5}"
                                        },
                                    )
                                    .on_click(cx.listener(|view, _, _, cx| view.start_launch(cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

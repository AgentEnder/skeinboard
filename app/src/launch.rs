//! Starting an agent for a task by hand: the card's menu asks what to tell
//! it, and `skbd spawn --action ask` hands it that and what the task holds.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::BoardView;
use crate::card::MONO;
use crate::field::Field;
use crate::field::{self, Typed};
use crate::theme::BLACK;

/// The agent being added beside a task's live one.
pub struct Adding {
    /// The agents that can be started, by their adapters' names.
    pub kinds: Vec<String>,
    pub kind: usize,
    /// What the agent is there for. It names the agent and its tab.
    pub role: String,
    /// The role has the keyboard, and not the instructions.
    pub naming: bool,
}

impl BoardView {
    /// Ask which agent to start beside the task's live one, what it is for, and what to tell it.
    pub fn open_add_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_launch(id, cx);
        if self.launching.is_none() {
            return;
        }
        let kinds = skbd_agents::agents::names();
        // The second opinion is most often another kind of agent than the first.
        let lead = self.shown_task(id).and_then(|t| t.herdr()).and_then(|h| h.kind.clone());
        let kind = kinds.iter().position(|kind| Some(kind) != lead.as_ref()).unwrap_or(0);
        self.fresh = true;
        self.adding = Some(Adding { kinds, kind, role: String::new(), naming: true });
    }

    pub fn open_launch(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.can_spawn {
            return self.say("agents are off, so there is nowhere to start one", cx);
        }
        self.fresh = false;
        self.adding = None;
        self.launching = Some((id.to_string(), Field::default()));
        self.refocus = true;
        self.audio.play("press");
        cx.notify();
    }

    pub fn launch_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.launching.is_none() {
            return;
        }
        let stroke = &event.keystroke;
        if let Some(adding) = self.adding.as_mut() {
            if stroke.key == "tab" {
                adding.naming = !adding.naming;
                return cx.notify();
            }
            if adding.naming {
                let last = adding.kinds.len().saturating_sub(1);
                match stroke.key.as_str() {
                    "escape" => self.launching = None,
                    "enter" if stroke.modifiers.platform => return self.start_launch(cx),
                    "enter" => adding.naming = false,
                    "left" => adding.kind = adding.kind.saturating_sub(1),
                    "right" => adding.kind = (adding.kind + 1).min(last),
                    "backspace" => drop(adding.role.pop()),
                    _ if !stroke.modifiers.platform && !stroke.modifiers.control => {
                        let typed = stroke.key_char.as_deref().unwrap_or("");
                        let fits = |c: &char| c.is_ascii_alphanumeric() || *c == '-';
                        adding.role.extend(typed.chars().filter(fits).map(|c| c.to_ascii_lowercase()));
                        adding.role.truncate(24);
                    }
                    _ => {}
                }
                return cx.notify();
            }
        }
        match field::key(event) {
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
        let beside = self.adding.take().and_then(|adding| {
            let role = Some(adding.role.trim_matches('-').to_string()).filter(|role| !role.is_empty());
            Some((adding.kinds.get(adding.kind)?.clone(), role))
        });
        self.spawn_agent_in(&id, "ask", say, fresh, None, None, beside, cx);
    }

    pub fn launch_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, draft) = self.launching.as_ref()?;
        let lines = draft.lines("launch");
        let p = self.palette;
        let task = self.shown_task(id);
        let live = !self.fresh && task.is_some_and(|t| t.herdr().is_some_and(|h| h.status.is_some()));
        let gone = !self.fresh && !live && task.is_some_and(crate::menu::resumable);
        let title = task.map(|t| t.title.clone()).unwrap_or_default();
        let adding = self.adding.as_ref();
        let naming = adding.is_some_and(|adding| adding.naming);
        let kinds = adding.map(|adding| {
            let chips = adding.kinds.iter().enumerate().map(|(at, kind)| {
                self.repo_chip(format!("add-agent-kind-{kind}"), kind, at == adding.kind).on_click(cx.listener(
                    move |view, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(adding) = view.adding.as_mut() {
                            adding.kind = at;
                        }
                        cx.notify();
                    },
                ))
            });
            let caret = || {
                div()
                    .debug_selector(|| "add-agent-caret".to_string())
                    .flex_none()
                    .w(px(1.))
                    .h(px(14.))
                    .mr(px(1.))
                    .bg(p.accent)
            };
            let role = if adding.role.is_empty() { "a role, such as review".to_string() } else { adding.role.clone() };
            div().flex().items_center().gap(px(8.)).children(chips.collect::<Vec<_>>()).child(
                div()
                    .id("add-agent-role")
                    .debug_selector(|| "add-agent-role".to_string())
                    .flex()
                    .items_center()
                    .flex_1()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if naming { p.accent } else { p.line })
                    .bg(gpui::Rgba { a: 0.35, ..BLACK })
                    .font_family(MONO)
                    .text_size(px(12.))
                    .text_color(if adding.role.is_empty() { p.ink_faint } else { p.ink })
                    // The role only grows and shrinks at its end, so its caret sits there.
                    .when(naming && adding.role.is_empty(), |role| role.child(caret()))
                    .child(SharedString::from(role))
                    .when(naming && !adding.role.is_empty(), |role| role.child(caret()))
                    .on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(adding) = view.adding.as_mut() {
                            adding.naming = true;
                        }
                        cx.notify();
                    })),
            )
        });
        let note = if adding.is_some() {
            "A second agent starts in a tab of its own beside the one already there, with this and what the task holds. \u{21e5} moves between the role and the words, and \u{2190} \u{2192} pick the agent."
        } else if self.fresh {
            "A new agent starts with this and what the task holds. The old agent keeps its tab but is no longer tied to the card."
        } else if live {
            "This task's agent is still there, so it is told this instead of a second one starting."
        } else if gone {
            "This task's agent has stopped, so it is resumed in its own session and told this."
        } else if draft.text().trim().is_empty() {
            "With nothing typed, the agent reads the task, says what it needs next, and waits."
        } else {
            "The agent gets this, then the task's tickets, issues, PRs and notes. Its tab is tied to the card."
        };
        Some(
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
                    if adding.is_some() {
                        "add another agent"
                    } else if self.fresh {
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
                .children(kinds)
                .child(
                    div()
                        .debug_selector(|| "launch-input".to_string())
                        .px(px(10.))
                        .py(px(8.))
                        .min_h(px(90.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(if naming { p.line } else { p.accent })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|view, _, _, cx| {
                                if let Some(adding) = view.adding.as_mut() {
                                    adding.naming = false;
                                }
                                cx.notify();
                            }),
                        )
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
                        .child(self.button("launch-cancel", "cancel  esc").on_click(cx.listener(|view, _, _, cx| {
                            view.launching = None;
                            view.refocus = true;
                            cx.notify();
                        })))
                        .child(
                            self.gold(
                                "launch-go",
                                if live || gone { "tell it  \u{2318}\u{21b5}" } else { "launch  \u{2318}\u{21b5}" },
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.start_launch(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

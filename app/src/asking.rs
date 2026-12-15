//! Answering what an agent asked with `skbd ask-user`: a form in the task's
//! details, under the agent's terminal, with each choice as a button and a
//! box to type an answer in.

use gpui::component::scroll::ScrollableElement as _;
use gpui::{AnyElement, Context, KeyDownEvent, SharedString, Window, div, prelude::*, px};
use skbd_ops::asks::{self, Ask, Reply};

use crate::field::Field;
use crate::field::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli, notice};

/// A question that waits for an answer, with what has been picked and typed so far.
pub struct Asking {
    pub ask: Ask,
    /// The choices picked for each question, by their place among its options.
    pub picks: Vec<Vec<usize>>,
    /// What has been typed for each question.
    pub typed: Vec<Field>,
}

/// The selector of the text box of each question an ask can hold.
const BOXES: [&str; asks::MOST] = ["ask-text-0", "ask-text-1", "ask-text-2", "ask-text-3"];

impl Asking {
    fn of(ask: Ask) -> Self {
        let count = ask.questions.len();
        Asking { ask, picks: vec![Vec::new(); count], typed: (0..count).map(|_| Field::default()).collect() }
    }

    /// Pick a choice. A question that takes one answer keeps only the last pick.
    fn pick(&mut self, question: usize, choice: usize) {
        let multi = self.ask.questions[question].multi_select;
        let picks = &mut self.picks[question];
        match picks.iter().position(|had| *had == choice) {
            Some(at) => drop(picks.remove(at)),
            None if multi => picks.push(choice),
            None => *picks = vec![choice],
        }
        picks.sort_unstable();
    }

    pub fn replies(&self) -> Vec<Reply> {
        let reply = |(n, question): (usize, &asks::Question)| {
            let picked = self.picks[n].iter().filter_map(|at| question.options.get(*at)).map(|c| c.label.clone());
            let text = self.typed[n].text().trim().to_string();
            Reply { picked: picked.collect(), text: (!text.is_empty()).then_some(text) }
        };
        self.ask.questions.iter().enumerate().map(reply).collect()
    }
}

impl BoardView {
    /// The first question waiting on a task.
    pub fn asking_on(&self, task: &str) -> Option<&Asking> {
        self.asks.iter().find(|asking| asking.ask.task == task)
    }

    fn asking_mut(&mut self, id: &str) -> Option<&mut Asking> {
        self.asks.iter_mut().find(|asking| asking.ask.id == id)
    }

    /// Bring the questions in step with the store. What was picked or typed for
    /// one that still waits is kept, and a new one is announced.
    pub fn sync_asks(&mut self, cx: &mut Context<Self>) {
        let waiting = asks::waiting(&cli::store_dir());
        let known = |id: &str| self.asks.iter().any(|asking| asking.ask.id == id);
        let fresh = waiting.iter().find(|ask| !known(&ask.id));
        if let (Some(ask), true) = (fresh, self.asks_read) {
            self.audio.play("alert");
            let question = ask.questions.first().map(|q| q.question.clone()).unwrap_or_default();
            if self.notices {
                let notice = notice::Notice {
                    id: ask.id.clone(),
                    title: "Your agent asks".into(),
                    subtitle: ask.task.clone(),
                    body: question.clone(),
                };
                notice::post(&notice, self.audio.muted());
            }
            self.say(format!("{} asks: {question}", ask.task), cx);
        }
        self.asks_read = true;
        let mut kept: Vec<Asking> = std::mem::take(&mut self.asks);
        kept.retain(|asking| waiting.iter().any(|ask| ask.id == asking.ask.id));
        for ask in waiting {
            if !kept.iter().any(|asking| asking.ask.id == ask.id) {
                kept.push(Asking::of(ask));
            }
        }
        self.asks = kept;
        if self.answering.as_ref().is_some_and(|(id, _)| !self.asks.iter().any(|a| &a.ask.id == id)) {
            self.answering = None;
            self.refocus = true;
        }
    }

    /// Shown in the header while a question waits. It opens the asking agent's terminal.
    pub fn asks_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = &self.asks.first()?.ask;
        let (task, term) = (first.task.clone(), first.term.clone());
        let p = self.palette;
        let label = match self.asks.len() {
            1 => "? 1 question".to_string(),
            n => format!("? {n} questions"),
        };
        Some(
            self.button("asks", label)
                .debug_selector(|| "asks".to_string())
                .text_color(p.mine)
                .border_color(mix(p.mine, CLEAR, 0.4))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.close_overlays();
                    let shown = term.clone().filter(|term| view.hub.read(cx).info(term).is_some());
                    match shown {
                        Some(term) => view.open_terminal(&task, &term, cx),
                        None => view.open_detail(&task, cx),
                    }
                }))
                .into_any_element(),
        )
    }

    fn send_answers(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.asks.iter().position(|asking| asking.ask.id == id) else { return };
        let replies = self.asks[at].replies();
        if replies.iter().any(Reply::is_empty) {
            self.audio.play("error");
            return self.say("answer every question first", cx);
        }
        let asking = self.asks.remove(at);
        self.answering = None;
        self.refocus = true;
        match asks::answer(&cli::store_dir(), id, replies) {
            Ok(told) => {
                // The question and its answer stay on the task once the agent has read them.
                let kept = asks::report(&asks::Outcome::Answered(Box::new(told)));
                let kept = kept.split_once("\n\n").map_or("", |(_, rest)| rest).to_string();
                let task = asking.ask.task.clone();
                let _ =
                    cli::run(|ops| skbd_ops::edit::note(ops, &task, &format!("{}\n\n{kept}", skbd_ops::thread::ASKED)));
                cli::log("action", &format!("answered {}'s question", asking.ask.task));
                self.audio.play("act");
                self.say(format!("answered {}", asking.ask.task), cx);
                self.tell_late(asking.ask, kept, cx);
            }
            Err(err) => {
                cli::log("action", &format!("FAILED: answering {}'s question: {err}", asking.ask.task));
                self.audio.play("error");
                self.say(format!("{err}"), cx);
            }
        }
    }

    /// An answer no command reads within a moment goes to the agent as a
    /// message, because the command that asked timed out or was stopped.
    fn tell_late(&mut self, ask: Ask, answers: String, cx: &mut Context<Self>) {
        let (dir, id) = (cli::store_dir(), ask.id.clone());
        let unread = move || asks::read(&dir, &id).is_some();
        let (dir, id) = (cli::store_dir(), ask.id.clone());
        let text = move || {
            asks::discard(&dir, &id);
            let cite = asks::cite(&id);
            format!(
                "Your `skbd ask-user` command stopped waiting before I answered. My answers:\n\n{answers}\n\n{cite}"
            )
        };
        self.send_unread(Some(ask.task), ask.term, unread, text, cx);
    }

    /// Send what a command was to read to its agent instead, when two seconds
    /// on the command has not read it. `text` takes the unread file down and
    /// gives the words to send.
    pub fn send_unread(
        &mut self,
        task: Option<String>,
        term: Option<String>,
        unread: impl Fn() -> bool + 'static,
        text: impl FnOnce() -> String + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            // A command that still waits reads the file and clears it away.
            for _ in 0..5 {
                cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                if !unread() {
                    return;
                }
            }
            let to = task.clone();
            let sent = cx
                .background_executor()
                .spawn(async move {
                    let text = text();
                    let Some(to) = to else { return Ok(false) };
                    cli::run(|ops| reach(ops, &to, term.as_deref(), &text))
                })
                .await;
            let task = task.unwrap_or_else(|| "no task".into());
            this.update(cx, |view, cx| match sent {
                Ok(true) => {
                    cli::log("action", &format!("sent {task}'s agent what its command no longer waited for"));
                    view.say(format!("sent it to {task}'s agent"), cx);
                }
                Ok(false) => cli::log("action", &format!("{task}: no agent to send a late answer to")),
                Err(err) => view.fail(&task, err, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Take the question down with no answer. The agent is told it was cancelled.
    fn dismiss_ask(&mut self, id: &str, cx: &mut Context<Self>) {
        asks::discard(&cli::store_dir(), id);
        self.asks.retain(|asking| asking.ask.id != id);
        self.answering = None;
        self.refocus = true;
        self.say("dismissed the question", cx);
    }

    /// Keys for the text box that has the keyboard.
    pub fn ask_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some((id, n)) = self.answering.clone() else { return };
        if self.asking_mut(&id).is_none_or(|asking| asking.typed.len() <= n) {
            self.answering = None;
            return;
        }
        match field::key(event) {
            // The keyboard goes back to the terminal, or to the board.
            Typed::Cancel => {
                self.answering = None;
                self.refocus = true;
            }
            Typed::Submit => return self.send_answers(&id, cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// The form for the question waiting on a task, drawn in its details.
    pub fn ask_form(&self, task: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asking = self.asking_on(task)?;
        let p = self.palette;
        let id = asking.ask.id.clone();
        let more = self.asks.iter().filter(|a| a.ask.task == task).count() - 1;
        let questions: Vec<AnyElement> = asking
            .ask
            .questions
            .iter()
            .enumerate()
            .take(asks::MOST)
            .map(|(n, question)| {
                let choices: Vec<AnyElement> = question
                    .options
                    .iter()
                    .enumerate()
                    .map(|(at, choice)| {
                        let lit = asking.picks[n].contains(&at);
                        let ask = id.clone();
                        let mark = match (question.multi_select, lit) {
                            (true, true) => "\u{2611} ",
                            (true, false) => "\u{2610} ",
                            (false, true) => "\u{25c9} ",
                            (false, false) => "\u{25cb} ",
                        };
                        div()
                            .id(SharedString::from(format!("ask-{n}-choice-{at}")))
                            .debug_selector(move || format!("ask-{n}-choice-{at}"))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .px(px(9.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if lit { p.accent } else { p.line })
                            .when(lit, |row| row.bg(mix(p.accent, CLEAR, 0.16)))
                            .cursor_pointer()
                            .hover(move |row| row.border_color(p.accent_lt))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(if lit { p.ink } else { p.ink_dim })
                                    .child(SharedString::from(format!("{mark}{}", choice.label))),
                            )
                            .children(choice.description.as_ref().map(|about| {
                                // The description sits under its label, in line with the label's words.
                                div()
                                    .pl(px(17.))
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(p.ink_faint)
                                    .child(SharedString::from(about.clone()))
                            }))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(asking) = view.asking_mut(&ask) {
                                    asking.pick(n, at);
                                }
                                view.audio.play("press");
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect();
                let name = BOXES[n];
                let typing = self.answering.as_ref() == Some(&(id.clone(), n));
                let empty = asking.typed[n].is_empty();
                let ask = id.clone();
                let placeholder = if question.options.is_empty() { "type your answer" } else { "or type an answer" };
                let lines = if typing {
                    asking.typed[n].lines(name)
                } else if empty {
                    vec![div().text_color(p.ink_faint).child(placeholder).into_any_element()]
                } else {
                    vec![div().child(SharedString::from(asking.typed[n].text())).into_any_element()]
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .children(question.header.as_ref().filter(|h| !h.is_empty()).map(|header| {
                                div()
                                    .flex_none()
                                    .mt(px(3.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(mix(p.mine, CLEAR, 0.2))
                                    .text_size(px(10.))
                                    .text_color(p.mine)
                                    .child(SharedString::from(header.clone()))
                            }))
                            .child(
                                div()
                                    .debug_selector(move || format!("ask-{n}-question"))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .text_color(p.ink)
                                    .child(SharedString::from(question.question.clone())),
                            )
                            .when(question.multi_select, |row| {
                                row.child(div().text_size(px(10.)).text_color(p.ink_faint).child("pick any"))
                            }),
                    )
                    .children(choices)
                    .child(
                        div()
                            .id(SharedString::from(name))
                            .debug_selector(move || name.to_string())
                            .px(px(9.))
                            .py(px(5.))
                            .min_h(px(28.))
                            .max_h(px(96.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if typing { p.accent } else { p.line })
                            .bg(gpui::Rgba { a: 0.35, ..BLACK })
                            .font_family(crate::card::MONO)
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .overflow_y_scroll()
                            .cursor_text()
                            // The box takes the keyboard from the terminal before a press lands in it.
                            .capture_any_mouse_down(cx.listener(move |view, _, window: &mut Window, cx| {
                                view.answering = Some((ask.clone(), n));
                                window.focus(&view.focus.clone(), cx);
                                cx.notify();
                            }))
                            .children(lines),
                    )
                    .into_any_element()
            })
            .collect();
        let (send, dismiss) = (id.clone(), id.clone());
        Some(
            div()
                .id("ask-form")
                .debug_selector(|| "ask-form".to_string())
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(9.))
                .max_h(gpui::relative(0.6))
                .overflow_y_scrollbar()
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(mix(p.mine, CLEAR, 0.6))
                .bg(mix(p.mine, CLEAR, 0.08))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(div().text_size(px(10.)).text_color(p.mine).child("THE AGENT ASKS"))
                        .when(more > 0, |row| {
                            row.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(p.ink_faint)
                                    .child(SharedString::from(format!("{more} more after this"))),
                            )
                        }),
                )
                .children(questions)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            self.button("ask-dismiss", "dismiss")
                                .debug_selector(|| "ask-dismiss".to_string())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.dismiss_ask(&dismiss, cx);
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.ink_faint)
                                .child("\u{2318}\u{21b5} in a box sends \u{b7} esc leaves the box"),
                        )
                        .child(
                            self.gold("ask-send", "send the answer")
                                .debug_selector(|| "ask-send".to_string())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.send_answers(&send, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skbd_ops::asks::{Choice, Question};

    #[test]
    fn picks_and_typed_text_become_the_replies() {
        let choice = |label: &str| Choice { label: label.into(), description: None };
        let one = Question {
            question: "Base?".into(),
            options: vec![choice("master"), choice("release")],
            ..Question::default()
        };
        let many = Question { multi_select: true, ..one.clone() };
        let open = Question { question: "Skip what?".into(), ..Question::default() };
        let mut asking = Asking::of(Ask { questions: vec![one, many, open], ..Ask::default() });
        // A question with one answer keeps the last pick, and a second press takes a pick back.
        asking.pick(0, 0);
        asking.pick(0, 1);
        asking.pick(1, 1);
        asking.pick(1, 0);
        asking.pick(1, 1);
        asking.typed[2].set(" the e2e suite ");
        let replies = asking.replies();
        assert_eq!(replies[0].picked, ["release"]);
        assert_eq!(replies[1].picked, ["master"]);
        assert_eq!(replies[2], Reply { picked: Vec::new(), text: Some("the e2e suite".into()) });
        assert!(!replies.iter().any(Reply::is_empty));
        assert!(Asking::of(Ask { questions: vec![Question::default()], ..Ask::default() }).replies()[0].is_empty());
    }
}

/// Send `text` to the agent in `term`, or to the task's acting lead when that
/// one is gone. `false` when no agent of the task has a terminal that answers.
fn reach(ops: &skbd_ops::Ops, task: &str, term: Option<&str>, text: &str) -> skbd_ops::Result<bool> {
    let record = ops.must_read(Some(task))?;
    let statuses = ops.statuses(&record.front);
    let asked = record
        .front
        .agents
        .iter()
        .position(|agent| term.is_some() && agent.mux.as_ref().and_then(|block| block.field("term")) == term);
    let live = |at: &usize| statuses.get(*at).is_some_and(Option::is_some);
    let Some(who) = asked.filter(live).or_else(|| skbd_agents::mux::acting_lead(&statuses)) else { return Ok(false) };
    let text: String = text.chars().take(3800).collect();
    skbd_ops::agents::say(ops, task, &text, Some(who))?;
    Ok(true)
}

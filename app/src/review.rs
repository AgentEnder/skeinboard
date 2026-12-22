//! Asking for a review of somebody's pull request: paste its link, and the
//! board makes a task for it and opens a tab running `/review-pr`.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::agents::{self, Review, Spawn};
use skbd_ops::edit;

use crate::card::MONO;
use crate::field::Field;
use crate::field::{self, Typed};
use crate::model::Task;
use crate::theme::BLACK;
use crate::{BoardView, cli, first_line};

/// The pull requests named in what was typed or pasted, as `skbd review` takes
/// them: a GitHub link or `owner/repo#N`, split on spaces, commas and lines.
pub fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()) {
        let word = word.trim_matches(|c| matches!(c, '<' | '>' | '(' | ')')).to_string();
        if is_link(&word) && !out.contains(&word) {
            out.push(word);
        }
    }
    out
}

fn is_link(word: &str) -> bool {
    let number = |n: &str| !n.is_empty() && n.chars().take_while(|c| c.is_ascii_digit()).count() > 0;
    if let Some(rest) = word.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = rest.split('/').collect();
        return parts.len() >= 4 && parts[2] == "pull" && number(parts[3]);
    }
    match word.split_once('#') {
        Some((repo, n)) => repo.split('/').count() == 2 && n.chars().all(|c| c.is_ascii_digit()) && number(n),
        None => false,
    }
}

/// How many reviews may be working at once.
pub const AT_ONCE: usize = 3;

/// How many "fix CI" agents the board keeps working by itself.
pub const CI_AT_ONCE: usize = 2;

/// A tab this young counts as working: herdr reports a new agent as idle
/// until the command has been typed into it.
const SETTLING_SECS: i64 = 90;

/// The reviews waiting for a place, in the order they will be taken, and how
/// many places are held.
///
/// A blocked or idle agent is not working, so it does not hold a place.
/// `starting` is how many tabs are being opened right now.
pub fn queue<'a>(tasks: impl Iterator<Item = &'a Task>, starting: usize, now: i64) -> (Vec<String>, usize) {
    let mut working = starting;
    let mut queued: Vec<&Task> = Vec::new();
    for t in tasks {
        if t.request.as_ref().is_some_and(|r| r.action == "review") || owed(t, "review") {
            queued.push(t);
        } else if let Some(h) = t.herdr().filter(|h| h.action.as_deref() == Some("review")) {
            let young =
                h.started_at.as_deref().and_then(crate::derive::epoch_of).is_some_and(|at| now - at < SETTLING_SECS);
            if h.status.as_deref() == Some("working") || (h.status.is_some() && young) {
                working += 1;
            }
        }
    }
    queued.sort_by_key(|t| {
        let r = t.request.as_ref();
        (r.and_then(|r| r.at.clone()), r.and_then(|r| r.order), t.id.clone())
    });
    (queued.iter().map(|t| t.id.clone()).collect(), working)
}

/// The queued review to open next, if fewer than [`AT_ONCE`] are working.
pub fn next_queued<'a>(tasks: impl Iterator<Item = &'a Task>, starting: usize, now: i64) -> Option<String> {
    let (waiting, working) = queue(tasks, starting, now);
    waiting.into_iter().next().filter(|_| working < AT_ONCE)
}

/// What a card says about a step the board owes its task, as a chip and the
/// chip's tooltip.
pub fn wait_of(at: Option<usize>, waiting: usize, working: usize, can_spawn: bool) -> Option<(String, String)> {
    let at = at?;
    if !can_spawn {
        let why = "No agent can be opened right now, so no review will start.";
        return Some(("review queued".to_string(), why.to_string()));
    }
    if at == 0 && working < AT_ONCE {
        return Some(("review starting".to_string(), "Next in line.".to_string()));
    }
    let why = format!("At most {AT_ONCE} reviews run at once.");
    Some((format!("review queued {}/{waiting}", at + 1), why))
}

/// Whether the board owes the task this step now. An agent still finishing its
/// turn is left to finish it, and one with a question up is left until it has
/// its answer.
pub fn owed(t: &Task, step: &str) -> bool {
    let busy = t.herdr().is_some_and(|h| matches!(h.status.as_deref(), Some("working" | "blocked")));
    t.next.as_deref() == Some(step) && !busy
}

/// What to do about a task that is to be told to restack.
#[derive(Debug, PartialEq)]
pub enum Restack {
    /// Tell its agent now.
    Go,
    /// Its agent is busy, or the board owes it another step first.
    Wait,
    /// There is nothing left to restack, or it is not the board's to move.
    Drop,
}

/// Whether `t` can be told to restack on the task `under` it, which pushed.
pub fn restack_of(t: Option<&Task>, under: &str) -> Restack {
    let Some(t) = t else { return Restack::Drop };
    let on_it = t.stack.as_ref().is_some_and(|stack| stack.on.iter().any(|link| link.id == under));
    let takes_a_push = t.prs.iter().any(|r| r.is_open() && !r.theirs && !r.read_only);
    if !on_it || !takes_a_push || t.held || t.lane == "done" {
        return Restack::Drop;
    }
    let busy = t.agents.iter().any(|a| matches!(a.status.as_deref(), Some("working" | "blocked")));
    if busy || crate::derive::moving(t) || t.request.is_some() || t.next.is_some() {
        return Restack::Wait;
    }
    Restack::Go
}

/// An agent for `id` on one job.
fn job(id: &str, action: &str) -> Spawn {
    Spawn { id: id.to_string(), action: Some(action.to_string()), ..Spawn::default() }
}

impl BoardView {
    /// What the card of `t` says about a review or a fix the board owes it.
    /// A job that is starting is said by its button when the card has one,
    /// which `on_button` tells, and by a chip otherwise.
    pub fn wait_on(&self, t: &Task, on_button: bool) -> Option<(String, String)> {
        if let Some(action) = self.starting.get(&t.id) {
            let chip = (format!("{action} starting"), format!("Sending the agent the {action}."));
            return (!on_button).then_some(chip);
        }
        if owed(t, "fix") && self.can_spawn {
            let why = "The agent is about to be sent what the review found.";
            return Some(("fix starting".to_string(), why.to_string()));
        }
        let (waiting, working) = &self.review_queue;
        wait_of(waiting.iter().position(|id| *id == t.id), waiting.len(), *working, self.can_spawn)
    }

    /// Keep each PR's last commit from when an agent took its task up, which
    /// is what a push is measured against once the agent lets go.
    pub(crate) fn note_runs(&mut self) {
        let lanes = crate::model::OPEN.iter().chain(&["done"]);
        let tasks: Vec<&Task> = lanes.flat_map(|lane| self.board.lane(lane)).collect();
        self.ran.retain(|id, _| tasks.iter().any(|t| t.id == *id));
        for t in tasks.into_iter().filter(|t| crate::derive::moving(t)) {
            self.ran.entry(t.id.clone()).or_insert_with(|| crate::derive::tips(t));
        }
    }

    /// An agent has let go of `id` and its PRs have been read again. If it
    /// pushed, the tasks stacked on it are to be told. The `work.restack`
    /// setting turns it off.
    pub(crate) fn note_push(&mut self, id: &str) {
        let Some(t) = self.task(id) else { return };
        if crate::derive::moving(t) {
            return;
        }
        let Some(before) = self.ran.remove(id) else { return };
        let Some(t) = self.task(id) else { return };
        if !crate::derive::pushed(&before, t) || skbd_config::config::text("work.restack").as_deref() != Some("on") {
            return;
        }
        let above: Vec<String> = t.stack.iter().flat_map(|stack| &stack.under).map(|link| link.id.clone()).collect();
        for child in above {
            self.restacks.insert(child, id.to_string());
        }
    }

    /// Tell each task that waits for it to restack, once its agent is free.
    fn drain_restacks(&mut self, cx: &mut Context<Self>) {
        if !self.can_spawn {
            return;
        }
        for (id, under) in self.restacks.clone() {
            if self.starting.contains_key(&id) {
                continue;
            }
            let verdict = restack_of(self.task(&id), &under);
            if verdict == Restack::Wait {
                continue;
            }
            self.restacks.remove(&id);
            if verdict == Restack::Go {
                cli::log("action", &format!("{under} was pushed, so {id} on top of it is told to restack"));
                self.spawn_agent_told(&id, "restack", None, false, cx);
            }
        }
    }

    /// Send each task whose review asked for changes back to its agent to fix
    /// them. A fix goes to the task's own agent, so it takes no review place.
    fn drain_fixes(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = crate::model::OPEN
            .iter()
            .flat_map(|lane| self.board.lane(lane))
            .filter(|t| owed(t, "fix") && !self.starting.contains_key(&t.id))
            .map(|t| t.id.clone())
            .collect();
        for id in ids {
            self.starting.insert(id.clone(), "fix");
            self.remeasure = true;
            cx.spawn(async move |this, cx| {
                let target = id.clone();
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        let sent = cli::run(|ops| agents::spawn(ops, &job(&target, "fix")));
                        // A fix that cannot start ends the loop, or it would be tried forever.
                        if sent.is_err() {
                            let _ = cli::run(|ops| edit::review_loop(ops, &target, false));
                        }
                        sent
                    })
                    .await;
                this.update(cx, |view, cx| {
                    match outcome {
                        Ok(_) => cli::log("action", &format!("fixing what the review of {id} found")),
                        Err(err) => {
                            let text = format!("{err:#}");
                            cli::log("action", &format!("FAILED: fix of {id}: {text}"));
                            view.audio.play("error");
                            view.say(first_line(&text), cx);
                        }
                    }
                    view.settle(&id, cx);
                })
                .ok();
            })
            .detach();
        }
    }

    /// Start "fix CI" on tasks whose own PR has failing checks, a few at a
    /// time. A start that fails is not tried again until the app restarts.
    fn drain_ci(&mut self, cx: &mut Context<Self>) {
        let tasks = || crate::model::OPEN.iter().flat_map(|lane| self.board.lane(lane));
        let fixing = tasks()
            .filter(|t| {
                t.herdr().is_some_and(|h| h.action.as_deref() == Some("work") && h.status.as_deref() == Some("working"))
            })
            .filter(|t| t.job == "ci")
            .count()
            + self.starting.values().filter(|action| **action == "ci").count();
        let ids: Vec<String> = tasks()
            .filter(|t| owed(t, "ci") && !self.starting.contains_key(&t.id) && !self.ci_refused.contains(&t.id))
            .map(|t| t.id.clone())
            .take(CI_AT_ONCE.saturating_sub(fixing))
            .collect();
        for id in ids {
            self.starting.insert(id.clone(), "ci");
            self.remeasure = true;
            cx.spawn(async move |this, cx| {
                let target = id.clone();
                let outcome = cx
                    .background_executor()
                    .spawn(async move { cli::run(|ops| agents::spawn(ops, &job(&target, "work"))) })
                    .await;
                this.update(cx, |view, cx| {
                    match outcome {
                        Ok(_) => cli::log("action", &format!("fixing CI on {id}, which a sweep found failing")),
                        Err(err) => {
                            let text = format!("{err:#}");
                            cli::log("action", &format!("FAILED: fix CI on {id}: {text}"));
                            view.ci_refused.insert(id.clone());
                            view.audio.play("error");
                            view.say(first_line(&text), cx);
                        }
                    }
                    view.settle(&id, cx);
                })
                .ok();
            })
            .detach();
        }
    }

    /// Open the next queued review if there is room for it. Called after
    /// every load, so a review that finishes or blocks lets the next one in.
    pub fn drain_reviews(&mut self, cx: &mut Context<Self>) {
        let starting = self.starting.values().filter(|action| **action == "review").count();
        let tasks = crate::model::OPEN.iter().flat_map(|lane| self.board.lane(lane));
        let seen = queue(tasks.filter(|t| !self.starting.contains_key(&t.id)), starting, crate::derive::now());
        if seen != self.review_queue {
            self.review_queue = seen;
            self.remeasure = true;
        }
        if !self.can_spawn {
            return;
        }
        self.drain_restacks(cx);
        self.drain_fixes(cx);
        self.drain_ci(cx);
        let tasks = crate::model::OPEN.iter().flat_map(|lane| self.board.lane(lane));
        let Some(id) =
            next_queued(tasks.filter(|t| !self.starting.contains_key(&t.id)), starting, crate::derive::now())
        else {
            return;
        };
        self.starting.insert(id.clone(), "review");
        self.remeasure = true;
        cx.spawn(async move |this, cx| {
            let target = id.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let opened = cli::run(|ops| agents::spawn(ops, &job(&target, "review")));
                    // A review that cannot start leaves the queue, or it would be tried forever.
                    if opened.is_err() {
                        let _ = cli::run(|ops| edit::clear_request(ops, &target));
                        let _ = cli::run(|ops| edit::review_loop(ops, &target, false));
                        let _ = cli::run(|ops| edit::skip_auto_review(ops, &target));
                    }
                    opened
                })
                .await;
            this.update(cx, |view, cx| {
                match outcome {
                    Ok(_) => {
                        cli::log("action", &format!("reviewing {id}"));
                        view.audio.play("act");
                    }
                    Err(err) => {
                        let text = format!("{err:#}");
                        cli::log("action", &format!("FAILED: review of {id}: {text}"));
                        view.audio.play("error");
                        view.say(first_line(&text), cx);
                    }
                }
                view.settle(&id, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Put a task in line for an agent review, which starts at once when a place is free.
    pub(crate) fn queue_review(&mut self, id: &str, cx: &mut Context<Self>) {
        let (id, said) = (id.to_string(), format!("{id} is queued for review"));
        self.act(said, cx, move || cli::run(|ops| edit::request(ops, &id, "review", "board").map(drop)));
    }

    /// Send on the comments that could not go to their agent when they were written.
    pub(crate) fn drain_comments(&mut self, cx: &mut Context<Self>) {
        const REST: std::time::Duration = std::time::Duration::from_secs(8);
        if !self.can_spawn || cfg!(test) {
            return;
        }
        let waits = self.board.talks.iter().filter(|(_, talk)| talk.waits).map(|(id, _)| id.clone());
        for id in waits.collect::<Vec<_>>() {
            if self.sent_on.get(&id).is_some_and(|at| at.elapsed() < REST) {
                continue;
            }
            self.sent_on.insert(id.clone(), std::time::Instant::now());
            cx.background_executor()
                .spawn(async move {
                    // The comment keeps why it could not go, and its card says so.
                    let _ = cli::run(|ops| skbd_ops::comments::send(ops, &id));
                })
                .detach();
        }
    }

    /// Look at the agents again every few seconds while any review is queued
    /// or any agent is alive. Nothing on disk changes when an agent stops
    /// working, so the file watcher alone would never let the next review in.
    pub fn watch_agents(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
                let alive = this.update(cx, |view, cx| {
                    let busy = crate::model::OPEN.iter().flat_map(|lane| view.board.lane(lane)).any(|t| {
                        t.request.as_ref().is_some_and(|r| r.action == "review")
                            || t.next.is_some()
                            || view.board.talks.get(&t.id).is_some_and(|talk| talk.waits)
                            || t.herdr().is_some_and(|h| h.status.is_some())
                    });
                    if busy {
                        view.reload(cx);
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Open the prompt. A link already on the clipboard is offered, since
    /// that is usually where it just came from.
    pub fn open_review(&mut self, cx: &mut Context<Self>) {
        if !self.can_spawn {
            return self.say("agents are off, so there is no tab to review in", cx);
        }
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        self.reviewing = Some(Field::area(&links(&copied).join("\n")).hint("GitHub PR links, one per line"));
        self.audio.play("press");
        cx.notify();
    }

    pub fn review_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.reviewing.is_none() {
            return;
        }
        match field::key(event) {
            Typed::Cancel => self.reviewing = None,
            Typed::Submit => return self.start_review(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// Queue the links for review, which makes their tasks.
    /// The tabs are opened by [`Self::drain_reviews`] as places come free.
    pub fn start_review(&mut self, cx: &mut Context<Self>) {
        let found = links(&self.reviewing.as_ref().map(Field::text).unwrap_or_default());
        if found.is_empty() {
            return self.say("that is not a GitHub PR link", cx);
        }
        self.reviewing = None;
        self.queue_reviews(found, cx);
    }

    /// Queue links that [`links`] picked out.
    pub fn queue_reviews(&mut self, found: Vec<String>, cx: &mut Context<Self>) {
        let ok =
            if found.len() == 1 { "queued a review".to_string() } else { format!("queued {} reviews", found.len()) };
        self.act(ok, cx, move || {
            cli::run(|ops| {
                let queue = Review { queue: true, ..Review::default() };
                for (order, url) in agents::review_targets(&found)?.iter().enumerate() {
                    agents::review(ops, url, order, &queue)?;
                }
                Ok(())
            })
        });
    }

    pub fn review_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.reviewing.as_ref()?;
        let text = &draft.text();
        let lines = draft.lines("review");
        let p = self.palette;
        let count = links(text).len();
        let note: Option<SharedString> = match count {
            0 if text.trim().is_empty() => None,
            0 => Some("no PR link found".into()),
            1 => None,
            n if n <= AT_ONCE => Some(format!("{n} reviews").into()),
            n => Some(format!("{n} reviews, {AT_ONCE} at a time").into()),
        };
        Some(
            div()
                .id("review-box")
                .flex()
                .flex_col()
                .gap(px(12.))
                .w(px(560.))
                .px(px(22.))
                .py(px(18.))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(crate::card::lettering("review PRs".to_string(), 13., &p))
                .child(
                    div()
                        .debug_selector(|| "review-input".to_string())
                        .px(px(10.))
                        .py(px(8.))
                        .min_h(px(34.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .id("review-text")
                        .max_h(px(380.))
                        .overflow_y_scroll()
                        .children(lines),
                )
                .children(note.map(|note| div().text_size(px(12.)).text_color(p.ink_faint).child(note)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(self.button("review-cancel", "cancel  esc").on_click(cx.listener(|view, _, _, cx| {
                            view.reviewing = None;
                            cx.notify();
                        })))
                        .child(
                            self.gold("review-go", crate::keys::shown("review  \u{2318}\u{21b5}"))
                                .on_click(cx.listener(|view, _, _, cx| view.start_review(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Herdr, Request};

    #[test]
    fn a_task_is_told_to_restack_once_it_is_free_and_only_if_it_is_yours_to_move() {
        use crate::model::{Ref, Stack, StackLink};
        let pr =
            |theirs: bool, read_only: bool| Ref { state: Some("open".into()), theirs, read_only, ..Ref::default() };
        let on = |under: &str| {
            Some(Stack { on: vec![StackLink { id: under.into(), ..StackLink::default() }], ..Stack::default() })
        };
        let top = Task {
            stack: on("t-under"),
            prs: vec![pr(false, false)],
            status: Some("pr-open".into()),
            ..Task::default()
        };
        assert_eq!(restack_of(Some(&top), "t-under"), Restack::Go);

        let agent = |status: &str| vec![Herdr { status: Some(status.into()), ..Herdr::default() }];
        assert_eq!(restack_of(Some(&Task { agents: agent("idle"), ..top.clone() }), "t-under"), Restack::Go);
        assert_eq!(restack_of(Some(&Task { agents: agent("working"), ..top.clone() }), "t-under"), Restack::Wait);
        assert_eq!(restack_of(Some(&Task { agents: agent("blocked"), ..top.clone() }), "t-under"), Restack::Wait);
        assert_eq!(restack_of(Some(&Task { status: Some("running".into()), ..top.clone() }), "t-under"), Restack::Wait);
        assert_eq!(restack_of(Some(&Task { next: Some("fix".into()), ..top.clone() }), "t-under"), Restack::Wait);

        assert_eq!(restack_of(None, "t-under"), Restack::Drop);
        assert_eq!(restack_of(Some(&top), "t-other"), Restack::Drop, "it no longer sits on the task that pushed");
        assert_eq!(restack_of(Some(&Task { held: true, ..top.clone() }), "t-under"), Restack::Drop);
        assert_eq!(restack_of(Some(&Task { lane: "done".into(), ..top.clone() }), "t-under"), Restack::Drop);
        let theirs = Task { prs: vec![pr(true, false)], ..top.clone() };
        assert_eq!(restack_of(Some(&theirs), "t-under"), Restack::Drop, "somebody else's branch is theirs to move");
        let locked = Task { prs: vec![pr(false, true)], ..top.clone() };
        assert_eq!(restack_of(Some(&locked), "t-under"), Restack::Drop);
    }

    #[test]
    fn links_are_picked_out_of_whatever_was_pasted() {
        let pasted = "see https://github.com/o/r/pull/7/files, <https://github.com/o/r/pull/8>\no/r#9 and o/r#9";
        assert_eq!(links(pasted), ["https://github.com/o/r/pull/7/files", "https://github.com/o/r/pull/8", "o/r#9"]);
        assert!(links("https://github.com/o/r/issues/7 https://example.com/o/r/pull/7 #7 o/r#x").is_empty());
    }

    fn queued(id: &str, order: i64) -> Task {
        let request = Request { action: "review".into(), at: Some("2026-11-23T10:00:00Z".into()), order: Some(order) };
        Task { id: id.into(), request: Some(request), ..Task::default() }
    }

    fn agent(id: &str, action: &str, status: Option<&str>, started_at: &str) -> Task {
        let herdr = Herdr {
            action: Some(action.into()),
            status: status.map(Into::into),
            started_at: Some(started_at.into()),
            ..Herdr::default()
        };
        Task { id: id.into(), agents: vec![herdr], ..Task::default() }
    }

    #[test]
    fn a_review_loop_waits_for_its_agent_and_then_takes_a_place() {
        let now = crate::derive::epoch_of("2026-11-23T10:30:00Z").unwrap();
        let looping = |status: &str| Task {
            next: Some("review".into()),
            ..agent("t-loop", "work", Some(status), "2026-11-23T09:00:00Z")
        };
        assert_eq!(next_queued([looping("working")].iter(), 0, now), None, "its agent is still finishing");
        assert_eq!(next_queued([looping("blocked")].iter(), 0, now), None, "its agent has a question up");
        assert_eq!(next_queued([looping("idle")].iter(), 0, now).as_deref(), Some("t-loop"));
        assert_eq!(
            next_queued([looping("idle")].iter(), AT_ONCE, now),
            None,
            "the loop's review counts against the limit"
        );
        assert!(owed(&Task { next: Some("fix".into()), ..Task::default() }, "fix"), "an agent that is gone is resumed");
        assert!(!owed(&looping("idle"), "fix"));
    }

    #[test]
    fn a_waiting_review_says_where_it_is_in_the_queue() {
        let chip = |at, waiting, working| wait_of(at, waiting, working, true).map(|(chip, _)| chip);
        assert_eq!(chip(None, 2, 3), None, "a task with no review owed says nothing");
        assert_eq!(chip(Some(0), 2, 1).as_deref(), Some("review starting"));
        assert_eq!(chip(Some(1), 2, 1).as_deref(), Some("review queued 2/2"), "only the first takes the free place");
        assert_eq!(chip(Some(0), 2, 3).as_deref(), Some("review queued 1/2"));
        let (chip, why) = wait_of(Some(0), 1, 0, false).unwrap();
        assert_eq!(chip, "review queued");
        assert!(why.contains("No agent can be opened"));
    }

    #[test]
    fn at_most_three_reviews_work_at_once() {
        let old = "2026-11-23T09:00:00Z";
        let now = crate::derive::epoch_of("2026-11-23T10:30:00Z").unwrap();
        let waiting = [queued("t-b", 1), queued("t-a", 0)];
        let next = |agents: &[Task], starting: usize| next_queued(agents.iter().chain(&waiting), starting, now);

        // The queue is taken in the order the links were given.
        assert_eq!(next(&[], 0).as_deref(), Some("t-a"));
        let working =
            |n: usize| (0..n).map(|i| agent(&format!("t-w{i}"), "review", Some("working"), old)).collect::<Vec<_>>();
        assert_eq!(next(&working(2), 0).as_deref(), Some("t-a"));
        assert_eq!(next(&working(3), 0), None);
        // A tab still being opened holds a place too.
        assert_eq!(next(&working(2), 1), None);

        // Blocked, idle and gone agents do not, and neither does other work.
        let mut mixed = working(2);
        mixed.push(agent("t-blocked", "review", Some("blocked"), old));
        mixed.push(agent("t-idle", "review", Some("idle"), old));
        mixed.push(agent("t-gone", "review", None, old));
        mixed.push(agent("t-fix", "work", Some("working"), old));
        assert_eq!(next(&mixed, 0).as_deref(), Some("t-a"));

        // A tab opened a moment ago reads as idle and is on its way to working.
        let mut settling = working(2);
        settling.push(agent("t-new", "review", Some("idle"), "2026-11-23T10:29:30Z"));
        assert_eq!(next(&settling, 0), None);
    }
}

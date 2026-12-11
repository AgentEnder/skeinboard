//! Asking for a review of somebody's pull request: paste its link, and the
//! board makes a task for it and opens a herdr tab running `/review-pr`.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::agents::{self, Review, Spawn};
use skbd_ops::edit;

use crate::card::MONO;
use crate::draft::Draft;
use crate::model::Task;
use crate::textbox::{self, Typed};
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
        return Some(("review starting".to_string(), "Its review is next, and a place is free.".to_string()));
    }
    let why = format!(
        "{} of {AT_ONCE} review places are taken. This review is number {} of {waiting} waiting, and it starts when a place comes free.",
        working.min(AT_ONCE),
        at + 1
    );
    Some((format!("review queued {}/{waiting}", at + 1), why))
}

/// Whether the task's review loop is owed this step now. An agent still
/// finishing its turn is left to finish it.
pub fn owed(t: &Task, step: &str) -> bool {
    let working = t.herdr().is_some_and(|h| h.status.as_deref() == Some("working"));
    t.next.as_deref() == Some(step) && !working
}

/// An agent for `id` on one job.
fn job(id: &str, action: &str) -> Spawn {
    Spawn { id: id.to_string(), action: Some(action.to_string()), ..Spawn::default() }
}

impl BoardView {
    /// What the card of `t` says about a review or a fix the board owes it.
    pub fn wait_on(&self, t: &Task) -> Option<(String, String)> {
        if let Some(action) = self.starting.get(&t.id) {
            return Some((format!("{action} starting"), format!("The board is sending its agent the {action} now.")));
        }
        if owed(t, "fix") && self.can_spawn {
            let why = "The review asked for changes, and its agent is about to be sent to make them.";
            return Some(("fix starting".to_string(), why.to_string()));
        }
        let (waiting, working) = &self.review_queue;
        wait_of(waiting.iter().position(|id| *id == t.id), waiting.len(), *working, self.can_spawn)
    }

    /// Send each task whose review asked for changes back to its agent to fix
    /// them. A fix goes to the task's own agent, so it takes no review place.
    fn drain_fixes(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = crate::model::COLUMNS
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
                    view.starting.remove(&id);
                    match outcome {
                        Ok(_) => cli::log("action", &format!("fixing what the review of {id} found")),
                        Err(err) => {
                            let text = format!("{err:#}");
                            cli::log("action", &format!("FAILED: fix of {id}: {text}"));
                            view.audio.play("error");
                            view.say(first_line(&text), cx);
                        }
                    }
                    view.reload(cx);
                })
                .ok();
            })
            .detach();
        }
    }

    /// Start "fix CI" on tasks whose own PR has failing checks, a few at a
    /// time. A start that fails is not tried again until the app restarts.
    fn drain_ci(&mut self, cx: &mut Context<Self>) {
        let tasks = || crate::model::COLUMNS.iter().flat_map(|lane| self.board.lane(lane));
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
                    view.starting.remove(&id);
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
                    view.reload(cx);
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
        let tasks = crate::model::COLUMNS.iter().flat_map(|lane| self.board.lane(lane));
        let seen = queue(tasks.filter(|t| !self.starting.contains_key(&t.id)), starting, crate::derive::now());
        if seen != self.review_queue {
            self.review_queue = seen;
            self.remeasure = true;
        }
        if !self.can_spawn {
            return;
        }
        self.drain_fixes(cx);
        self.drain_ci(cx);
        let tasks = crate::model::COLUMNS.iter().flat_map(|lane| self.board.lane(lane));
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
                    }
                    opened
                })
                .await;
            this.update(cx, |view, cx| {
                view.starting.remove(&id);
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
                view.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Look at the agents again every few seconds while any review is queued
    /// or any agent is alive. Nothing on disk changes when an agent stops
    /// working, so the file watcher alone would never let the next review in.
    pub fn watch_agents(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
                let alive = this.update(cx, |view, cx| {
                    let busy = crate::model::COLUMNS.iter().flat_map(|lane| view.board.lane(lane)).any(|t| {
                        t.request.as_ref().is_some_and(|r| r.action == "review")
                            || t.next.is_some()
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
            return self.say("herdr is off, so there is no tab to review in", cx);
        }
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        self.reviewing = Some(Draft::plain(&links(&copied).join("\n")));
        self.audio.play("press");
        cx.notify();
    }

    pub fn review_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(draft) = self.reviewing.as_mut() else { return };
        if stroke.key == "v" && stroke.modifiers.platform {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                // Each link pasted lands on a line of its own.
                let pasted = pasted.split_whitespace().collect::<Vec<_>>().join("\n");
                let mid_line = draft.cursor > 0 && draft.chars[draft.cursor - 1].c != '\n';
                draft.insert(&if mid_line && draft.selection().is_none() { format!("\n{pasted}") } else { pasted });
            }
            return cx.notify();
        }
        match textbox::key(draft, event, cx) {
            Typed::Cancel => self.reviewing = None,
            Typed::Submit => return self.start_review(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// Queue the links for review, which makes their tasks.
    /// The tabs are opened by [`Self::drain_reviews`] as places come free.
    pub fn start_review(&mut self, cx: &mut Context<Self>) {
        let found = links(&self.reviewing.as_ref().map(Draft::text).unwrap_or_default());
        if found.is_empty() {
            return self.say("that is not a GitHub pull request link", cx);
        }
        self.reviewing = None;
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
        let lines = self.textbox("review", draft, |view| view.reviewing.as_mut(), cx);
        let p = self.palette;
        let count = links(text).len();
        let note: SharedString = match count {
            0 if text.trim().is_empty() => "one GitHub pull request link per line".into(),
            0 => "no pull request link in that yet".into(),
            1 => "one tab in a worktree on the PR's head, running /review-pr on it".into(),
            n if n <= AT_ONCE => format!("{n} tabs, each in a worktree on its PR's head, running /review-pr").into(),
            n => format!("{n} reviews, {AT_ONCE} working at a time; the rest wait their turn").into(),
        };
        Some(
            div()
                .id("review-shade")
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
                    view.reviewing = None;
                    cx.notify();
                }))
                .child(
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
                        .child(crate::card::lettering("review a pull request".to_string(), 13., &p))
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
                        .child(div().text_size(px(12.)).text_color(p.ink_faint).child(note))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(self.button("review-cancel", "cancel  esc").on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.reviewing = None;
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    self.gold("review-go", "review  \u{2318}\u{21b5}")
                                        .on_click(cx.listener(|view, _, _, cx| view.start_review(cx))),
                                ),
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

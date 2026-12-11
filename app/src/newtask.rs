//! Starting a task that has no issue, ticket or PR behind it: say what to do,
//! pick the repos it needs a worktree in, and `skbd launch` makes the task,
//! the worktrees and the agent.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::agents::{self, Launch, Launched};

use crate::card::MONO;
use crate::draft::Draft;
use crate::textbox::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli};

/// The open new-task dialog.
pub struct NewTask {
    pub draft: Draft,
    /// The repos picked for a worktree, in the order they were picked.
    pub repos: Vec<String>,
    /// The task is being made. Fetching each repo takes a few seconds.
    pub busy: bool,
    /// Why the last try was refused.
    pub error: Option<String>,
}

impl BoardView {
    pub fn open_new_task(&mut self, cx: &mut Context<Self>) {
        // The repo a bare number means is where most new work goes.
        let usual = self.board.default_repo.clone().filter(|repo| self.board.repos.contains(repo));
        self.creating =
            Some(NewTask { draft: Draft::default(), repos: usual.into_iter().collect(), busy: false, error: None });
        self.audio.play("press");
        cx.notify();
    }

    pub fn new_task_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(new) = self.creating.as_mut() else { return };
        if new.busy {
            return;
        }
        match textbox::key(&mut new.draft, event, cx) {
            Typed::Cancel => self.creating = None,
            Typed::Submit => return self.start_new_task(cx),
            Typed::Edited => new.error = None,
        }
        cx.notify();
    }

    fn pick_repo(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(new) = self.creating.as_mut().filter(|new| !new.busy) else { return };
        match new.repos.iter().position(|picked| picked == repo) {
            Some(at) => drop(new.repos.remove(at)),
            None => new.repos.push(repo.to_string()),
        }
        self.audio.play("press");
        cx.notify();
    }

    pub fn start_new_task(&mut self, cx: &mut Context<Self>) {
        let Some(new) = self.creating.as_mut().filter(|new| !new.busy) else { return };
        let text = new.draft.text().trim().to_string();
        if text.is_empty() {
            new.error = Some("Say what the agent should do.".into());
            return cx.notify();
        }
        new.busy = true;
        new.error = None;
        let launch = Launch { say: text, repos: new.repos.clone(), ..Launch::default() };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome =
                cx.background_executor().spawn(async move { cli::run(|ops| agents::launch(ops, &launch)) }).await;
            this.update(cx, |view, cx| {
                match outcome {
                    Ok(launched) => {
                        let (Launched::Would { id, .. } | Launched::Created { id, .. }) = launched;
                        cli::log("action", &format!("started the new task {id}"));
                        view.audio.play("act");
                        view.creating = None;
                        view.selected = Some(id);
                        view.reload(cx);
                    }
                    Err(err) => {
                        cli::log("action", &format!("FAILED: starting a new task: {err:#}"));
                        view.audio.play("error");
                        if let Some(new) = view.creating.as_mut() {
                            new.busy = false;
                            new.error = Some(format!("{err:#}"));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A repo to pick for a worktree, as a chip that shows whether it is picked.
    pub fn repo_chip(&self, id: String, label: &str, on: bool) -> gpui::Stateful<gpui::Div> {
        let p = self.palette;
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .px(px(9.))
            .py(px(3.))
            .rounded(px(12.))
            .border_1()
            .border_color(if on { p.accent } else { p.line })
            .bg(if on { mix(p.accent, CLEAR, 0.18) } else { CLEAR })
            .font_family(MONO)
            .text_size(px(11.))
            .text_color(if on { p.accent_lt } else { p.ink_dim })
            .cursor_pointer()
            .hover(move |chip| chip.border_color(p.accent))
            .child(SharedString::from(if on { format!("\u{2713} {label}") } else { label.to_string() }))
    }

    pub fn new_task_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let new = self.creating.as_ref()?;
        let p = self.palette;
        let lines = self.textbox("new-task", &new.draft, |view| view.creating.as_mut().map(|new| &mut new.draft), cx);
        let repos = self.board.repos.iter().map(|repo| {
            let picked = repo.clone();
            self.repo_chip(format!("new-task-repo-{repo}"), repo, new.repos.contains(repo)).on_click(cx.listener(
                move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.pick_repo(&picked, cx);
                },
            ))
        });
        let note = match (new.busy, new.repos.len(), self.can_spawn) {
            (true, _, _) => "Making the task and its worktrees\u{2026}".to_string(),
            (_, 0, true) => "With no repo picked the agent gets no worktree and starts in your home folder.".into(),
            (_, n, true) => format!(
                "The agent gets a worktree on one new branch in {}, cut from the default branch. The first line is the task's title.",
                if n == 1 { "that repo".to_string() } else { format!("each of those {n} repos") }
            ),
            (_, _, false) => "Agents are off, so this makes the task and its worktrees and starts nothing.".into(),
        };
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            if !view.creating.as_ref().is_some_and(|new| new.busy) {
                view.creating = None;
            }
            cx.notify();
        };
        Some(
            div()
                .id("new-task-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                .child(
                    div()
                        .id("new-task-box")
                        .debug_selector(|| "new-task-box".to_string())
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
                        .child(crate::card::lettering("new task".to_string(), 13., &p))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.ink_dim)
                                .child("For work with no issue or ticket behind it. Say what the agent should do."),
                        )
                        .child(
                            div()
                                .id("new-task-text")
                                .debug_selector(|| "new-task-input".to_string())
                                .px(px(10.))
                                .py(px(8.))
                                .min_h(px(110.))
                                .max_h(px(380.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.accent)
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .font_family(MONO)
                                .text_size(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .overflow_y_scroll()
                                .children(lines),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(div().text_size(px(11.)).text_color(p.ink_faint).child("worktrees in"))
                                .child(div().flex().flex_wrap().gap(px(6.)).children(repos)),
                        )
                        .child(div().text_size(px(12.)).text_color(p.ink_faint).child(SharedString::from(note)))
                        .children(new.error.as_ref().map(|error| {
                            div().text_size(px(12.)).text_color(p.bad).child(SharedString::from(error.clone()))
                        }))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    self.button("new-task-cancel", "cancel  esc")
                                        .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                                )
                                .child({
                                    let go = self.gold("new-task-go", "start  \u{2318}\u{21b5}");
                                    let go =
                                        if new.busy { crate::throb::busy(go, "new-task-go", p.accent_lt) } else { go };
                                    go.on_click(cx.listener(|view, _, _, cx| view.start_new_task(cx)))
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}

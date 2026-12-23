//! Starting a task that has no issue, ticket or PR behind it: say what to do,
//! pick the repos it needs a worktree in, and `skbd launch` makes the task,
//! the worktrees and the agent. The repos are found by typing, and tab moves
//! between the two boxes.

use gpui::assets::IconName;
use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_ops::agents::{self, Launch, Launched};

use crate::card::MONO;
use crate::field::Field;
use crate::field::{self, Typed};
use crate::kit::Label;
use crate::theme::{BLACK, CLEAR, mix};
use crate::workin::{Finder, FinderBox, Found, Stroke};
use crate::{BoardView, cli};

/// The open new-task dialog.
pub struct NewTask {
    pub draft: Field,
    /// The repos picked for a worktree, in the order they were picked.
    pub repos: Finder,
    /// The repos have the keyboard, and not what is written.
    pub on_repos: bool,
    /// The task is being made. Fetching each repo takes a few seconds.
    pub busy: bool,
    /// Why the last try was refused.
    pub error: Option<String>,
}

impl BoardView {
    pub fn open_new_task(&mut self, cx: &mut Context<Self>) {
        // The repo a bare number means is where most new work goes.
        let usual = self.board.default_repo.clone().filter(|repo| self.board.repos.contains(repo));
        let repos = Finder { picked: usual.into_iter().collect(), ..Finder::default() };
        self.creating = Some(NewTask {
            draft: Field::default().hint("instructions"),
            repos,
            on_repos: false,
            busy: false,
            error: None,
        });
        self.audio.play("press");
        cx.notify();
    }

    /// The repos on offer for what is typed.
    pub fn new_task_matches(&self) -> Vec<Found> {
        self.creating.as_ref().map(|new| new.repos.repos(&self.board.repos)).unwrap_or_default()
    }

    pub fn new_task_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let found = self.new_task_matches();
        let Some(new) = self.creating.as_mut() else { return };
        if new.busy {
            return;
        }
        if !new.on_repos {
            match field::key(event) {
                _ if event.keystroke.key == "tab" => new.on_repos = true,
                Typed::Cancel => self.creating = None,
                Typed::Submit => return self.start_new_task(cx),
                Typed::Edited => new.error = None,
            }
            return cx.notify();
        }
        if event.keystroke.key == "tab" && event.keystroke.modifiers.shift {
            new.on_repos = false;
            return cx.notify();
        }
        match new.repos.key(event, &found, cx) {
            Stroke::Cancel => self.creating = None,
            Stroke::Start => return self.start_new_task(cx),
            Stroke::Pick(repo) => return self.pick_repo(&repo, cx),
            Stroke::Drop(repo) => return self.drop_repo(&repo, cx),
            Stroke::Next => new.on_repos = false,
            Stroke::Edited => {
                let found = self.new_task_matches().len();
                if let Some(new) = self.creating.as_mut() {
                    new.repos.typed(found);
                }
            }
            Stroke::Other => {}
        }
        cx.notify();
    }

    /// Pick the repo a row names, and go back to an empty box.
    fn pick_repo(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(new) = self.creating.as_mut().filter(|new| !new.busy) else { return };
        if !new.repos.picked.iter().any(|picked| picked.eq_ignore_ascii_case(repo)) {
            new.repos.picked.push(repo.to_string());
        }
        new.repos.text.clear();
        new.repos.at = None;
        new.on_repos = true;
        self.audio.play("press");
        cx.notify();
    }

    fn drop_repo(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(new) = self.creating.as_mut().filter(|new| !new.busy) else { return };
        new.repos.picked.retain(|picked| picked != repo);
        self.audio.play("press");
        cx.notify();
    }

    /// A press that gives one of the dialog's two boxes the keyboard.
    fn new_task_focus(
        &self,
        on_repos: bool,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
        cx.listener(move |view, _: &gpui::MouseDownEvent, _, cx| {
            if let Some(new) = view.creating.as_mut().filter(|new| !new.busy) {
                new.on_repos = on_repos;
            }
            cx.notify();
        })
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
        let launch = Launch { say: text, repos: new.repos.picked.clone(), ..Launch::default() };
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

    /// One of a few choices, as a chip that shows whether it is picked.
    pub fn choice_chip(&self, id: String, label: &str, on: bool) -> gpui::base::Button {
        let label = SharedString::from(label.to_string());
        let label = if on { (IconName::Check, label).into() } else { Label::from(label) };
        self.chip_frame(id, on).child(label.draw())
    }

    /// The frame of a chip, lit when what it stands for is picked.
    pub fn chip_frame(&self, id: String, on: bool) -> gpui::base::Button {
        let p = self.palette;
        crate::kit::button(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .block()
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
    }

    pub fn new_task_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let new = self.creating.as_ref()?;
        let p = self.palette;
        let lines = new.draft.lines("new-task");
        let found = self.new_task_matches();
        let nothing = (new.on_repos && found.is_empty() && !new.repos.text.trim().is_empty())
            .then_some("no match; type owner/repo in full");
        let look = FinderBox {
            finder: &new.repos,
            label: "repos",
            name: "new-task-repos",
            prefix: "new-task-repo",
            active: new.on_repos,
            fixed: None,
            nothing,
            pick: Self::pick_repo,
            drop: Self::drop_repo,
        };
        let repos = self.finder_box(&look, str::to_string, &found, self.new_task_focus(true, cx), cx);
        let note = match (new.busy, new.repos.picked.len(), self.can_spawn) {
            (true, _, _) => Some("creating\u{2026}"),
            (_, _, false) => Some("agents are off"),
            (_, 0, true) => Some("starts in your home folder"),
            _ => None,
        };
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            if !view.creating.as_ref().is_some_and(|new| new.busy) {
                view.creating = None;
            }
            cx.notify();
        };
        Some(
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
                        .id("new-task-text")
                        .debug_selector(|| "new-task-input".to_string())
                        .px(px(10.))
                        .py(px(8.))
                        .min_h(px(110.))
                        .max_h(px(380.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(if new.on_repos { p.line } else { p.accent })
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .overflow_y_scroll()
                        .on_mouse_down(gpui::MouseButton::Left, self.new_task_focus(false, cx))
                        .children(lines),
                )
                .child(repos)
                .children(note.map(|note| div().text_size(px(12.)).text_color(p.ink_faint).child(note)))
                .children(
                    new.error.as_ref().map(|error| {
                        div().text_size(px(12.)).text_color(p.bad).child(SharedString::from(error.clone()))
                    }),
                )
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
                            let go = self.gold_as(
                                crate::throb::Face::busy_if(new.busy),
                                "new-task-go",
                                if self.can_spawn {
                                    crate::keys::shown("start  \u{2318}\u{21b5}")
                                } else {
                                    crate::keys::shown("create  \u{2318}\u{21b5}")
                                },
                            );
                            go.on_click(cx.listener(|view, _, _, cx| view.start_new_task(cx)))
                        }),
                )
                .into_any_element(),
        )
    }
}

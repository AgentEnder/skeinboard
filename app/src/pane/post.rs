//! What covers the pane before something goes out: the last look at a review,
//! the text of a new pull request, and one commit read by itself.

use gpui::assets::IconName;
use gpui::component::Sizable as _;
use gpui::component::checkbox::Checkbox;
use gpui::component::diff::{Diff, DiffFile, DiffState};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::scroll::ScrollableElement as _;
use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use skbd_ops::comments::{self, By, Comment};
use skbd_ops::posting::{self, Event, Plan, Way};

use super::ReviewPane;
use super::agent::Watch;
use crate::card::MONO;
use crate::cli;
use crate::overlay::tip;
use crate::theme::{BLACK, CLEAR, mix};

pub(super) enum Sheet {
    /// Everything a review would post, before it does.
    Look {
        plan: Option<Plan>,
        summary: Entity<TextareaState>,
        event: Event,
        _heard: [Subscription; 2],
    },
    /// The pull request that is about to be opened.
    NewPr(NewPr),
    Commit {
        sha: String,
        state: Option<Entity<DiffState>>,
    },
    /// The terminal of an agent of the task.
    Agent(Watch),
}

pub(super) struct NewPr {
    title: Entity<TextareaState>,
    body: Entity<TextareaState>,
    draft: bool,
    /// The agent was asked for the text and has not given it yet.
    asked: bool,
    /// Text that came in and is not in the boxes yet.
    came: Option<(String, String)>,
    /// What the boxes held when they were last filled, which tells whether the person has typed since.
    filled: (String, String),
    _heard: Subscription,
}

impl Sheet {
    pub fn boxes(&self) -> Vec<Entity<TextareaState>> {
        match self {
            Sheet::Look { summary, .. } => vec![summary.clone()],
            Sheet::NewPr(new) => vec![new.title.clone(), new.body.clone()],
            Sheet::Commit { .. } | Sheet::Agent(_) => Vec::new(),
        }
    }
}

impl ReviewPane {
    // --- the last look ------------------------------------------------------

    pub(super) fn open_last_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let theirs = reading.subject().theirs();
        let verdict = self.card.as_ref().and_then(|card| card.review.as_ref()).filter(|_| theirs);
        let event = match verdict {
            Some(review) if review.passed() => Event::Approve,
            Some(_) => Event::RequestChanges,
            None => Event::Comment,
        };
        let kept = reading.book.summary.clone();
        let summary =
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 12).placeholder("summary").default_value(kept));
        let heard = cx.subscribe_in(&summary, window, |pane, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { secondary: true, .. } => pane.post(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let heard = [heard, Self::completes(&summary, window, cx)];
        self.sheet = Some(Sheet::Look { plan: None, summary, event, _heard: heard });
        self.plan(cx);
        cx.notify();
    }

    /// Work out again what the review would post.
    fn plan(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        let job = move || cli::run(|ops| posting::plan(ops, &subject));
        self.act("plan", cx, job, |pane, made, _| {
            if let Some(Sheet::Look { plan, .. }) = &mut pane.sheet {
                *plan = Some(made);
            }
        });
    }

    fn hold(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let (task, id) = (self.task.clone(), id.to_string());
        let job = move || cli::run(|ops| comments::edit(ops, &task, &id, |comment| comment.in_review = on));
        self.act("hold", cx, job, |pane, (), cx| pane.plan(cx));
    }

    fn post(&mut self, cx: &mut Context<Self>) {
        let (Some(subject), Some(Sheet::Look { summary, event, .. })) = (self.on().cloned(), &self.sheet) else {
            return;
        };
        let (event, summary) = (*event, summary.read(cx).value().to_string());
        let job = move || cli::run(|ops| posting::post(ops, &subject, event, &summary));
        self.act("post", cx, job, |pane, _, cx| {
            (pane.sheet, pane.left_box) = (None, true);
            pane.refresh(cx);
        });
    }

    /// Close whatever covers the pane. A summary that was not posted is kept.
    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        self.left_box = true;
        if let Some(Sheet::Look { summary, .. }) = self.sheet.take() {
            let (task, words) = (self.task.clone(), summary.read(cx).value().to_string());
            let job = move || {
                cli::run(|ops| {
                    Ok(comments::change(&ops.store.dir, &task, |book| {
                        book.summary = words;
                        Ok(())
                    })?)
                })
            };
            self.act("summary", cx, job, |_, (), _| {});
        }
        cx.notify();
    }

    pub(super) fn leave_sheet(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.sheet.is_some();
        if open {
            self.close_sheet(cx);
        }
        open
    }

    // --- a new pull request -------------------------------------------------

    pub(super) fn open_new_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        let title = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).placeholder("title"));
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(12, 26).placeholder("description"));
        let filled = Default::default();
        let heard = Self::completes(&body, window, cx);
        self.sheet =
            Some(Sheet::NewPr(NewPr { title, body, draft: true, asked: false, came: None, filled, _heard: heard }));
        let asks = !self.live_agents().is_empty();
        self.act(
            "proposed",
            cx,
            move || cli::run(|ops| posting::proposed(ops, &subject)),
            move |pane, text, cx| {
                let written = pane.reading.as_ref().is_some_and(|reading| reading.book.proposal.is_some());
                if let Some(Sheet::NewPr(new)) = &mut pane.sheet {
                    new.came = Some(text);
                }
                if asks && !written {
                    pane.ask_for_text(cx);
                }
            },
        );
        cx.notify();
    }

    fn ask_for_text(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        if let Some(Sheet::NewPr(new)) = &mut self.sheet {
            new.asked = true;
        }
        let job = move || cli::run(|ops| posting::ask_for_text(ops, &subject));
        self.act("ask-text", cx, job, |_, (), _| {});
    }

    /// Put text that came in for a new pull request into its boxes. Words the person typed are never replaced.
    pub(super) fn tend_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let proposal = self.reading.as_ref().and_then(|reading| reading.book.proposal.clone());
        let Some(Sheet::NewPr(new)) = &mut self.sheet else { return };
        if let Some(written) = proposal.filter(|_| new.asked && !self.doing.contains("ask-text")) {
            new.asked = false;
            new.came = Some((written.title, written.body));
        }
        let Some((title, body)) = new.came.take() else { return };
        let held = (new.title.read(cx).value().to_string(), new.body.read(cx).value().to_string());
        if held != new.filled {
            return;
        }
        new.title.update(cx, |state, cx| state.set_value(title, window, cx));
        new.body.update(cx, |state, cx| state.set_value(body, window, cx));
        new.filled = (new.title.read(cx).value().to_string(), new.body.read(cx).value().to_string());
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let (Some(subject), Some(Sheet::NewPr(new))) = (self.on().cloned(), &self.sheet) else { return };
        let title = new.title.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
        let (body, draft) = (new.body.read(cx).value().to_string(), new.draft);
        let job = move || cli::run(|ops| posting::create_pr(ops, &subject, &title, &body, draft));
        self.act("create", cx, job, |pane, _, _| (pane.sheet, pane.left_box) = (None, true));
    }

    // --- one commit ---------------------------------------------------------

    pub(super) fn open_commit(&mut self, sha: &str, cx: &mut Context<Self>) {
        let Some(place) = self.on().map(|subject| subject.place.clone()) else { return };
        let (dir, wanted) = (place.worktree.unwrap_or(place.checkout), sha.to_string());
        self.sheet = Some(Sheet::Commit { sha: sha.to_string(), state: None });
        let job = move || {
            let patch = skbd_worktrees::changes::commit_patch(&dir, &wanted);
            let patch = patch.map_err(|err| cli::Failure::from(err.to_string()))?;
            DiffFile::parse(&patch).map_err(|err| cli::Failure::from(err.to_string()))
        };
        self.act("commit", cx, job, |pane, files, cx| {
            if let Some(Sheet::Commit { state, .. }) = &mut pane.sheet {
                *state = Some(cx.new(|cx| DiffState::new(files, cx)));
            }
        });
    }

    #[cfg(feature = "pictures")]
    pub(super) fn scroll_commit(&mut self, path: &str, line: usize, cx: &mut Context<Self>) {
        use gpui::component::diff::{DiffLinePosition, DiffSide};
        let Some(Sheet::Commit { state: Some(state), .. }) = &self.sheet else { return };
        let at = DiffLinePosition::new(path.to_string(), DiffSide::Modified, line);
        state.update(cx, |state, cx| state.scroll_to_line(at, cx));
    }

    // --- drawing ------------------------------------------------------------

    pub(super) fn sheet_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let (name, title, body, foot) = match self.sheet.as_ref()? {
            Sheet::Look { plan, summary, event, .. } => {
                let (body, foot) = self.look_view(plan.as_ref(), summary, *event, cx);
                ("pane-look", "post review".into_any_element(), body, foot)
            }
            Sheet::NewPr(new) => {
                let (body, foot) = self.new_pr_view(new, cx);
                ("pane-new-pr", "create PR".into_any_element(), body, foot)
            }
            Sheet::Commit { sha, state } => {
                let body = match state {
                    Some(state) => {
                        // The bar with a file's name stays over its lines, and takes this colour.
                        let diff = Diff::new(state).soft_wrap(self.wrap).bg(p.panel).size_full();
                        div().h(px(560.)).child(diff).into_any_element()
                    }
                    None => crate::throb::spinner(p.ink_dim).into_any_element(),
                };
                let name = SharedString::from(sha.get(..12).unwrap_or(sha).to_string());
                ("pane-commit", name.into_any_element(), vec![body], None)
            }
            Sheet::Agent(watch) => {
                ("pane-agent-sheet", self.agent_tabs(watch, cx), vec![watch.surface.clone().into_any_element()], None)
            }
        };
        // A terminal fills its sheet and scrolls by itself.
        let fills = matches!(self.sheet, Some(Sheet::Agent(_)));
        let inside = div().id(name).flex_1().min_h(px(0.));
        let inside = if fills {
            inside.p(px(6.)).children(body).into_any_element()
        } else {
            let body = div().flex().flex_col().gap(px(10.)).p(px(16.)).children(body);
            inside.overflow_y_scrollbar().child(body).into_any_element()
        };
        let sheet = div()
            .debug_selector(move || name.to_string())
            .occlude()
            .flex()
            .flex_col()
            .map(|sheet| if fills { sheet.w(px(1160.)).h(gpui::relative(0.88)) } else { sheet.w(px(860.)) })
            .max_w(gpui::relative(0.94))
            .max_h(gpui::relative(0.92))
            .rounded(px(10.))
            .border_1()
            .border_color(p.line)
            .bg(p.panel)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.line)
                    .font_weight(FontWeight::BOLD)
                    .child(title)
                    .child(div().flex_1())
                    .child(
                        self.sign("sheet-close", IconName::X)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx))),
                    ),
            )
            .child(inside)
            .children(foot.map(|foot| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(p.line)
                    .children(foot)
            }));
        Some(
            div()
                .id("pane-over")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(mix(BLACK, CLEAR, 0.55))
                .child(sheet)
                .into_any_element(),
        )
    }

    fn area(&self, state: &Entity<TextareaState>) -> gpui::Div {
        let p = self.palette;
        div()
            .rounded(px(7.))
            .border_1()
            .border_color(p.line)
            .bg(p.bg)
            .child(Textarea::new(state).appearance(false).text_size(px(13.)))
    }

    fn look_view(
        &self,
        plan: Option<&Plan>,
        summary: &Entity<TextareaState>,
        event: Event,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<Vec<AnyElement>>) {
        let p = self.palette;
        let theirs = self.on().is_some_and(|subject| subject.theirs());
        let mut body = vec![self.area(summary).children(self.offer_view(summary, cx)).into_any_element()];
        let Some(plan) = plan else {
            body.push(crate::throb::spinner(p.ink_dim).into_any_element());
            return (body, None);
        };
        let heading = |text: String| {
            div()
                .pt(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.ink_faint)
                .child(SharedString::from(text))
                .into_any_element()
        };
        body.push(heading(format!("in this review ({})", plan.count())));
        for out in &plan.comments {
            let note = match out.way {
                Way::Inline { .. } => None,
                Way::Summary => Some(("in the summary", p.review, "its lines are not in the pull request's diff")),
                Way::Held => Some(("held back", p.mine, "its lines are not pushed yet")),
            };
            body.push(self.plan_line(&out.comment, &out.comment.posted_text(), Some(false), note, cx));
        }
        for (comment, reply) in &plan.replies {
            body.push(self.plan_line(comment, &format!("reply: {}", reply.text), None, None, cx));
        }
        if !plan.left_out.is_empty() {
            body.push(heading(format!("findings not included ({})", plan.left_out.len())));
            for comment in &plan.left_out {
                body.push(self.plan_line(comment, &comment.text, Some(true), None, cx));
            }
        }
        if !plan.resolved.is_empty() {
            body.push(heading(format!("findings resolved ({})", plan.resolved.len())));
            for comment in &plan.resolved {
                body.push(self.plan_line(comment, &comment.text, None, None, cx));
            }
        }
        let choices =
            [(Event::Approve, "approve"), (Event::RequestChanges, "request changes"), (Event::Comment, "comment")];
        // GitHub takes only a comment on the person's own pull request.
        let choices = choices.into_iter().filter(|(one, _)| theirs || *one == Event::Comment).map(|(one, label)| {
            let on = one == event;
            self.button(&format!("event-{}", label.replace(' ', "-")), label)
                .when(on, |b| b.border_color(p.accent).text_color(p.ink).bg(p.card_hi))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if let Some(Sheet::Look { event, .. }) = &mut pane.sheet {
                        *event = one;
                    }
                    cx.notify();
                }))
                .into_any_element()
        });
        let said = plan.count() > 0 || !summary.read(cx).value().trim().is_empty();
        let mut foot: Vec<AnyElement> = choices.collect();
        foot.push(div().flex_1().into_any_element());
        let post = if said || event == Event::Approve {
            self.gold("post-now", "post").on_click(cx.listener(|pane, _, _, cx| pane.post(cx)))
        } else {
            self.button("post-now", "post").text_color(p.ink_faint).tooltip(tip("there is nothing to post"))
        };
        let post = if self.doing.contains("post") {
            crate::throb::spinner(p.accent).into_any_element()
        } else {
            post.into_any_element()
        };
        foot.push(post);
        (body, Some(foot))
    }

    /// One line of the last look. `add` says what its button does: put it in
    /// the review or take it out. One with none has nothing to change here.
    fn plan_line(
        &self,
        comment: &Comment,
        text: &str,
        add: Option<bool>,
        note: Option<(&'static str, gpui::Rgba, &'static str)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let (id, opened) = (comment.id.clone(), comment.id.clone());
        let selector = format!("plan-{id}");
        let from = match &comment.by {
            By::Agent(name) => Some(self.chip(name.clone(), p.ink_faint)),
            _ => None,
        };
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .border_1()
            .border_color(p.line)
            .bg(p.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        self.word(&format!("plan-open-{opened}"), comments::place_text(&comment.place))
                            .font_family(MONO)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.close_sheet(cx);
                                pane.open_thread(&opened, cx);
                            })),
                    )
                    .children(from)
                    .children(comment.blocking.then(|| self.chip("blocking", p.bad)))
                    .children(note.map(|(word, color, why)| {
                        div()
                            .id(SharedString::from(format!("way-{id}")))
                            .child(self.chip(word, color))
                            .tooltip(tip(why))
                    }))
                    .child(div().flex_1())
                    .children(add.map(|on| {
                        let id = id.clone();
                        self.word(
                            &format!("plan-hold-{id}"),
                            match on {
                                true => (IconName::MessageSquarePlus, "add to review"),
                                false => (IconName::MessageSquareX, "take out of review"),
                            },
                        )
                        .on_click(cx.listener(move |pane, _, _, cx| pane.hold(&id, on, cx)))
                    })),
            )
            .child(self.words(format!("plan-text-{}", comment.id), text, cx))
            .into_any_element()
    }

    fn new_pr_view(&self, new: &NewPr, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<Vec<AnyElement>>) {
        let p = self.palette;
        let offer = self.offer_view(&new.body, cx);
        let words = self.area(&new.body).children(offer);
        let mut body = vec![self.area(&new.title).into_any_element(), words.into_any_element()];
        if new.asked {
            body.push(
                div()
                    .debug_selector(|| "pane-pr-asked".to_string())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .text_color(p.ink_dim)
                    .child(crate::throb::spinner(p.active))
                    .child("the agent is writing")
                    .into_any_element(),
            );
        }
        let draft = Checkbox::new("pane-draft").label("draft").xsmall().checked(new.draft).on_click(cx.listener(
            |pane, on: &bool, _, cx| {
                if let Some(Sheet::NewPr(new)) = &mut pane.sheet {
                    new.draft = *on;
                }
                cx.notify();
            },
        ));
        let named = !new.title.read(cx).value().trim().is_empty();
        let create = if named {
            self.gold("create", "create").on_click(cx.listener(|pane, _, _, cx| pane.create(cx)))
        } else {
            self.button("create", "create").text_color(p.ink_faint)
        };
        let mut foot = vec![div().debug_selector(|| "pane-draft".to_string()).child(draft).into_any_element()];
        if !new.asked {
            let ask = cx.listener(|pane, _, _, cx| pane.ask_for_text(cx));
            foot.push(
                self.word("ask-text", (IconName::Bot, "ask agent to write this")).on_click(ask).into_any_element(),
            );
        }
        foot.extend([div().flex_1().into_any_element(), create.into_any_element()]);
        (body, Some(foot))
    }
}

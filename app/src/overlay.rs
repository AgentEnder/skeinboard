//! What floats over the board: a card's menu, the offer that asks before a
//! write, the help sheet, and the list of what is done.

use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, ClipboardItem, Context, MouseButton, Pixels, Point, Rgba, SharedString, Window, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};

use skbd_ops::agents::{self, Adopt};
use skbd_ops::edit::{self, SetStatus};
use skbd_ops::{github, view};

use crate::card::MONO;
use crate::draft::Draft;
use crate::menu::{self, Action};
use crate::textbox::{self, Typed};
use crate::theme::{BLACK, CLEAR, alpha, mix};
use crate::{BoardView, cli, derive, slack};

/// The open Slack draft.
pub struct Composer {
    pub draft: Draft,
    /// Every PR out for review, and whether the message names it.
    pub picks: Vec<slack::Pick>,
    /// The address being typed for a link, while one is.
    pub linking: Option<String>,
}

impl Composer {
    pub fn new(picks: Vec<slack::Pick>) -> Self {
        let on: Vec<slack::ReviewPr> = picks.iter().filter(|pick| pick.on).map(|pick| pick.pr.clone()).collect();
        Self { draft: Draft::for_prs(&on), picks, linking: None }
    }

    fn picked(&self) -> usize {
        self.picks.iter().filter(|pick| pick.on).count()
    }

    pub fn toggle(&mut self, at: usize) {
        let before = self.picked();
        let Some(pick) = self.picks.get_mut(at) else { return };
        pick.on = !pick.on;
        let (pr, on) = (pick.pr.clone(), pick.on);
        self.draft.set_pr(&pr, on, before, self.picked());
    }
}

/// A question the board asks before doing something, with its one answer.
pub struct Offer {
    pub text: SharedString,
    pub label: &'static str,
    pub run: OfferRun,
}

#[derive(Clone)]
pub enum OfferRun {
    Resume { id: String },
}

/// The small label that appears when the pointer rests on something.
pub struct Tip {
    text: SharedString,
    panel: Rgba,
    line: Rgba,
    ink: Rgba,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(self.line)
            .bg(self.panel)
            .shadow_lg()
            .text_size(px(11.))
            .text_color(self.ink)
            .child(self.text.clone())
    }
}

/// What an element's `.tooltip(..)` takes, for a line of text in the theme's colours.
pub fn tip(
    text: impl Into<SharedString>,
    p: &crate::theme::Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, panel, line, ink) = (text.into(), p.card_hi, p.line, p.ink);
    move |_, cx| cx.new(|_| Tip { text: text.clone(), panel, line, ink }).into()
}

pub const KEYS: [(&str, &str); 27] = [
    ("j k", "move down / up the column"),
    ("h l", "move between columns"),
    ("1 \u{2013} 6", "jump to a column"),
    ("enter", "open the PR, or the issue if there is none"),
    ("w", "work it \u{2014} opens a herdr tab, or queues it"),
    ("b", "rebase it"),
    ("f", "focus its agent: its terminal tab here, or its multiplexer"),
    ("\u{2318}J", "open the terminal of the agent that most needs a look"),
    ("c", "copy the task id"),
    ("right-click", "a card's menu: open, refetch, work, rebase, mark"),
    ("/", "search the cards by text; esc clears"),
    ("F", "open the filter menu: organizations, repositories, teams and more"),
    ("a", "only tasks with a PR you authored"),
    ("g", "scan GitHub and Linear now"),
    ("r", "reload from disk"),
    ("d", "show what is done"),
    ("t", "another game"),
    ("m", "sound and music on / off"),
    ("i", "the inbox: every task as a thread, or back to the board"),
    ("v", "backdrop on / off"),
    ("o", "order: smart, last update, last commit, priority"),
    ("s", "draft a Slack message asking for review"),
    ("R", "review a pull request: paste its link"),
    ("n", "start a new task with no issue or ticket behind it"),
    ("?", "this"),
    ("esc", "close whatever is open, a terminal tab too"),
    ("\u{21e7}esc", "send escape to the program in a terminal"),
];

impl BoardView {
    // --- offers -------------------------------------------------------------

    /// Ask, and let the question lapse if nobody answers.
    pub fn offer(&mut self, offer: Offer, cx: &mut Context<Self>) {
        self.offer = Some(offer);
        self.offer_seq += 1;
        let seq = self.offer_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(9)).await;
            this.update(cx, |view, cx| {
                if view.offer_seq == seq {
                    view.offer = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The first press of a button that writes to GitHub. The button then
    /// reads `confirm?` for a few seconds, and a second press does it.
    pub fn ask(&mut self, id: &str, action: Action, cx: &mut Context<Self>) {
        if self.confirming.as_ref().is_some_and(|(task, asked)| task == id && *asked == action) {
            return self.confirmed(cx);
        }
        if !matches!(action, Action::AskReady(_) | Action::AskApprove(_)) {
            return;
        }
        self.audio.play("press");
        self.confirming = Some((id.to_string(), action));
        self.confirm_seq += 1;
        let seq = self.confirm_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            this.update(cx, |view, cx| {
                if view.confirm_seq == seq {
                    view.confirming = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn confirmed(&mut self, cx: &mut Context<Self>) {
        let Some((id, action)) = self.confirming.take() else { return };
        let task = id.clone();
        match action {
            Action::AskReady(pr) => {
                let ok = format!("{pr} is ready for review");
                self.act_on(&task, format!("ready {pr}"), ok, cx, move || {
                    cli::run(|ops| github::ready(ops, &id, Some(&pr)))
                });
            }
            Action::AskApprove(pr) => {
                let ok = format!("approved the workflow runs on {pr}");
                self.act_on(&task, format!("approve {pr}"), ok, cx, move || {
                    cli::run(|ops| github::approve_ci(ops, &id, Some(&pr)))
                });
            }
            _ => {}
        }
    }

    /// The action waiting on a second press of this task's button of that kind.
    pub fn asked(&self, id: &str, kind: &str) -> Option<Action> {
        let (task, action) = self.confirming.as_ref()?;
        (task == id && action.doing()?.split(' ').next() == Some(kind)).then(|| action.clone())
    }

    fn accept_offer(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.offer.take() else { return };
        match offer.run {
            OfferRun::Resume { id } => self.spawn_agent(&id, "resume", cx),
        }
    }

    pub fn offer_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.offer.as_ref()?;
        let p = self.palette;
        Some(
            div()
                .absolute()
                .bottom(px(20.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(mix(p.accent, BLACK, 0.6))
                        .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.card, 1.)))
                        .shadow_lg()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .child(offer.text.clone())
                        .child(
                            self.button("offer-yes", offer.label)
                                .on_click(cx.listener(|view, _, _, cx| view.accept_offer(cx))),
                        )
                        .child(self.button("offer-no", "dismiss").on_click(cx.listener(|view, _, _, cx| {
                            view.offer = None;
                            cx.notify();
                        }))),
                )
                .into_any_element(),
        )
    }

    // --- a card's menu ------------------------------------------------------

    /// Arrow keys and enter work inside an open menu.
    pub fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((id, _)) = self.menu.clone() else { return };
        let items: Vec<menu::Item> =
            self.task(&id).map(|t| menu::items(t, self.can_spawn)).unwrap_or_default().into_iter().flatten().collect();
        let last = items.len().saturating_sub(1);
        match key {
            "escape" => self.menu = None,
            "down" | "j" => {
                self.menu_at = if self.menu_at >= last { 0 } else { self.menu_at + 1 };
                self.audio.play("hover");
            }
            "up" | "k" => {
                self.menu_at = if self.menu_at == 0 { last } else { self.menu_at - 1 };
                self.audio.play("hover");
            }
            "enter" => {
                if let Some(item) = items.get(self.menu_at) {
                    return self.run_menu(&id, item.action.clone(), cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn open_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.menu_at = 0;
        self.menu = Some((id.to_string(), at));
        self.audio.play("press");
        cx.notify();
    }

    pub(crate) fn run_menu(&mut self, id: &str, action: Action, cx: &mut Context<Self>) {
        self.menu = None;
        let owned = id.to_string();
        match action {
            Action::Open(url) => cx.open_url(&url),
            action @ (Action::AskReady(_) | Action::AskApprove(_)) => self.ask(id, action, cx),
            Action::Merge(pr) => self.merge(id, &pr, cx),
            Action::AskClose(issue) => self.ask_close(id, &issue, cx),
            Action::Details => self.open_detail(id, cx),
            Action::Refetch => self.refetch(id, cx),
            Action::Launch => self.open_launch(id, cx),
            Action::Fresh => {
                self.open_launch(id, cx);
                self.fresh = self.launching.is_some();
            }
            Action::Detach => {
                let (id, ok) = (id.to_string(), format!("detached {id} from its agent"));
                self.act(ok, cx, move || {
                    cli::run(|ops| agents::adopt(ops, &Adopt { target: Some(id), clear: true, ..Adopt::default() }))
                });
            }
            Action::Focus => self.focus_agent(id, cx),
            Action::Resume => self.spawn_agent(id, "resume", cx),
            Action::Work => self.spawn_agent(id, "work", cx),
            Action::Rebase => self.spawn_agent(id, "rebase", cx),
            Action::Address => self.spawn_agent(id, "address", cx),
            Action::Review => self.spawn_agent(id, "review", cx),
            Action::StartLoop => {
                self.act("review loop started", cx, move || cli::run(|ops| edit::review_loop(ops, &owned, true)))
            }
            Action::StopLoop => {
                self.act("review loop stopped", cx, move || cli::run(|ops| edit::review_loop(ops, &owned, false)))
            }
            Action::DismissFeedback => {
                self.act("feedback set aside", cx, move || cli::run(|ops| view::dismiss_feedback(ops, Some(&owned))))
            }
            Action::Hold(true) => {
                self.act("held until their branch moves", cx, move || cli::run(|ops| edit::hold(ops, &owned, None)))
            }
            Action::Hold(false) => self.act("released", cx, move || cli::run(|ops| edit::release(ops, &owned))),
            Action::CopyId => {
                cx.write_to_clipboard(ClipboardItem::new_string(owned.clone()));
                self.say(format!("copied {owned}"), cx);
            }
            Action::CopyLink(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                self.say("copied the link", cx);
            }
            Action::Mark(status) => {
                self.act_on(id, format!("mark {status}"), format!("{owned} \u{2192} {status}"), cx, move || {
                    let set = SetStatus { id: owned, status: status.to_string(), note: None };
                    cli::run(|ops| edit::set_status(ops, &set))
                })
            }
        }
        cx.notify();
    }

    pub fn menu_layer(&self, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.menu.as_ref()?;
        let task = self.task(id)?;
        let p = self.palette;
        let groups = menu::items(task, self.can_spawn);
        let rows: usize = groups.iter().map(Vec::len).sum();
        // Kept on screen: the menu opens up or left when the click was near an edge,
        // and scrolls when the window is shorter than it.
        let room = (f32::from(viewport.height) - 8.).max(60.);
        let height = (34. + rows as f32 * 27. + groups.len() as f32 * 9.).min(room);
        let left = f32::from(at.x).min(f32::from(viewport.width) - 270.).max(4.);
        let top = f32::from(at.y).min(f32::from(viewport.height) - height - 4.).max(4.);

        let mut body = div()
            .id("menu")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(262.))
            .max_h(px(f32::from(viewport.height) - top - 4.))
            .overflow_y_scroll()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .p(px(5.))
            .rounded(px(p.radius + 1.))
            .border_1()
            .border_color(mix(p.accent, BLACK, 0.6))
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            // A press inside the menu must not reach the shade behind it,
            // which closes the menu before the click on an item can land.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.))
                    .text_color(p.ink_faint)
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .child(SharedString::from(task.title.clone())),
            );
        let mut row = 0;
        for (at, group) in groups.into_iter().enumerate() {
            if at > 0 {
                body = body.child(div().my(px(4.)).h(px(1.)).bg(p.line));
            }
            for item in group {
                let lit = row == self.menu_at;
                row += 1;
                let id = id.clone();
                let action = item.action.clone();
                body = body.child(
                    div()
                        .id(SharedString::from(format!("menu-{}", item.label)))
                        .debug_selector({
                            let label = item.label.clone();
                            move || format!("menu-{label}")
                        })
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(5.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .when(lit, |row| row.bg(mix(p.accent, CLEAR, 0.16)).text_color(p.accent_lt))
                        .hover(|row| row.bg(mix(p.accent, CLEAR, 0.16)).text_color(p.accent_lt))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .line_clamp(1)
                                .text_ellipsis()
                                .child(SharedString::from(item.label.clone())),
                        )
                        .children(item.hint.map(|hint| {
                            div().flex_none().font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(hint)
                        }))
                        .on_click(cx.listener(move |view, _, _, cx| view.run_menu(&id, action.clone(), cx))),
                );
            }
        }
        Some(
            div()
                .id("menu-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, _, cx| {
                        view.menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|view, _, _, cx| {
                        view.menu = None;
                        cx.notify();
                    }),
                )
                .child(body)
                .into_any_element(),
        )
    }

    // --- asking for review --------------------------------------------------

    pub fn open_composer(&mut self, cx: &mut Context<Self>) {
        let prs = slack::review_prs(&self.visible_tasks("review"));
        if prs.is_empty() {
            return self.say("no PRs of yours are out for review", cx);
        }
        self.composing = Some(Composer::new(slack::picks(prs, &self.settings, derive::now())));
        self.audio.play("press");
        cx.notify();
    }

    fn copy_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(composer) = &mut self.composing {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(composer.draft.markdown()));
            slack::mark_asked(&mut composer.picks, &mut self.settings, derive::now());
            self.audio.play("act");
            self.say("copied the Slack message", cx);
        }
    }

    /// Ask what the selection should link to. An address already on the
    /// clipboard is offered, since that is usually where it just came from.
    fn start_link(&mut self, cx: &mut Context<Self>) {
        let Some(composer) = &mut self.composing else { return };
        if composer.draft.selection().is_none() {
            return self.say("select the text to link first", cx);
        }
        let offered = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .filter(|t| t.starts_with("http") && !t.contains(char::is_whitespace));
        composer.linking = Some(offered.unwrap_or_default());
    }

    /// The composer owns the keyboard while it is open: it is a small editor.
    pub fn compose_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let cmd = stroke.modifiers.platform;
        let key = stroke.key.as_str();
        let pasted = || cx.read_from_clipboard().and_then(|c| c.text());

        // While a link is being typed, the keys go to its address.
        if let Some(composer) = self.composing.as_mut().filter(|c| c.linking.is_some()) {
            let address = composer.linking.as_mut().unwrap();
            match key {
                "escape" => composer.linking = None,
                "enter" => {
                    let url = composer.linking.take().unwrap_or_default();
                    composer.draft.link(&url);
                }
                "backspace" => {
                    address.pop();
                }
                "v" if cmd => address.push_str(pasted().unwrap_or_default().lines().next().unwrap_or("")),
                _ if !cmd && !stroke.modifiers.control => {
                    if let Some(typed) = &stroke.key_char {
                        address.push_str(typed);
                    }
                }
                _ => {}
            }
            return cx.notify();
        }

        if key == "k" && cmd {
            self.start_link(cx);
            return cx.notify();
        }
        let Some(composer) = &mut self.composing else { return };
        match textbox::key(&mut composer.draft, event, cx) {
            Typed::Cancel => self.composing = None,
            Typed::Submit => self.copy_draft(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    pub fn review_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = slack::review_prs(&self.visible_tasks("review")).len();
        if count == 0 {
            return None;
        }
        Some(
            self.button("ask-review", format!("ask for review {count}"))
                .tooltip(tip("draft a Slack message for the PRs in review \u{2014} press s", &self.palette))
                .on_click(cx.listener(|view, _, _, cx| view.open_composer(cx)))
                .into_any_element(),
        )
    }

    pub fn composer_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let composer = self.composing.as_ref()?;
        let p = self.palette;
        let lines = self.textbox("draft", &composer.draft, |view| view.composing.as_mut().map(|c| &mut c.draft), cx);
        let now = derive::now();
        let picks: Vec<AnyElement> = composer
            .picks
            .iter()
            .enumerate()
            .map(|(at, pick)| {
                let ink = if pick.on { p.ink } else { p.ink_faint };
                div()
                    .id(SharedString::from(format!("pick-{at}")))
                    .debug_selector(|| format!("pick-{at}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(ink)
                    .hover(|s| s.bg(alpha(p.accent, 0.12)))
                    .child(
                        div()
                            .font_family(MONO)
                            .text_color(if pick.on { p.accent } else { p.ink_faint })
                            .child(if pick.on { "[\u{2713}]" } else { "[ ]" }),
                    )
                    .child(div().font_family(MONO).child(pick.pr.number()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .line_clamp(1)
                            .text_ellipsis()
                            .child(SharedString::from(pick.pr.title.clone().unwrap_or_default())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(if pick.asked.is_some() { p.ink_dim } else { p.ink_faint })
                            .child(slack::asked_label(pick.asked, now)),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(composer) = &mut view.composing {
                            composer.toggle(at);
                            view.audio.play("press");
                            cx.notify();
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let linking = composer.linking.clone().map(|address| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(p.accent)
                .bg(alpha(BLACK, 0.35))
                .font_family(MONO)
                .text_size(px(12.))
                .child(div().text_color(p.ink_faint).child("link to"))
                .child(SharedString::from(format!("{address}\u{2502}")))
                .child(div().flex_1())
                .child(div().text_color(p.ink_faint).child("enter links \u{b7} empty unlinks \u{b7} esc cancels"))
        });
        Some(
            div()
                .id("slack-shade")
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
                    view.composing = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("slack-box")
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .w(px(680.))
                        .p(px(20.))
                        .rounded(px(p.radius + 4.))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.panel)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(crate::card::lettering("ask for review", 15., &p))
                        .child(div().text_size(px(12.)).text_color(p.ink_dim).child(format!(
                            "{} of {} PR{} in review picked. Click one to put it in or take it out. Edit freely; the links paste into Slack as links. \u{2318}K links the selection, \u{2318}+click opens a link.",
                            composer.picked(),
                            composer.picks.len(),
                            if composer.picks.len() == 1 { "" } else { "s" }
                        )))
                        .child(
                            div()
                                .id("picks")
                                .flex()
                                .flex_col()
                                .max_h(px(170.))
                                .overflow_y_scroll()
                                .children(picks),
                        )
                        .child(
                            div()
                                .id("draft")
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .min_h(px(150.))
                                .max_h(px(420.))
                                .p(px(12.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.accent)
                                .bg(alpha(BLACK, 0.35))
                                .overflow_y_scroll()
                                .children(lines),
                        )
                        .children(linking)
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    self.button("draft-reset", "reset")
                                        .tooltip(tip("rebuild the picks and the draft from the board", &p))
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.composing = None;
                                            view.open_composer(cx);
                                        })),
                                )
                                .child(
                                    self.button("draft-link", "link")
                                        .tooltip(tip("link the selected text \u{2014} \u{2318}K", &p))
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.start_link(cx);
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1())
                                .child(self.button("draft-close", "close").on_click(cx.listener(|view, _, _, cx| {
                                    view.composing = None;
                                    cx.notify();
                                })))
                                .child(
                                    self.gold("draft-copy", "copy  \u{2318}\u{21b5}")
                                        .tooltip(tip("copy \u{2014} \u{2318}\u{21b5}", &p))
                                        .on_click(cx.listener(|view, _, _, cx| view.copy_draft(cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    // --- help ---------------------------------------------------------------

    pub fn help_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help {
            return None;
        }
        let p = self.palette;
        let manifest = self.pack.as_ref().map(|pack| &pack.manifest);
        let name = manifest.map_or("skbd board".to_string(), |m| m.name.clone());
        let blurb = manifest.map(|m| m.blurb.clone()).unwrap_or_default();
        Some(
            div()
                .id("help-shade")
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
                    view.help = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("help-box")
                        .flex()
                        .flex_col()
                        .min_w(px(410.))
                        .max_w(px(520.))
                        .px(px(24.))
                        .py(px(20.))
                        .rounded(px(13.))
                        .border_1()
                        .border_color(p.accent_dk)
                        .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(crate::card::lettering(name, 13., &p))
                        .child(div().mt(px(4.)).mb(px(16.)).text_size(px(12.)).italic().text_color(p.ink_faint).child(SharedString::from(blurb)))
                        .child(div().flex().flex_col().gap(px(8.)).children(KEYS.iter().map(|(key, what)| {
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(14.))
                                .child(div().flex_none().w(px(70.)).font_family(MONO).text_size(px(11.)).text_color(p.accent).child(*key))
                                .child(div().text_size(px(12.)).text_color(p.ink_dim).child(*what))
                        })))
                        // Without herdr the work keys behave differently, so the sheet says so.
                        .when(!self.can_spawn, |sheet| {
                            sheet.child(
                                div()
                                    .mt(px(16.))
                                    .pt(px(14.))
                                    .border_t_1()
                                    .border_color(p.line)
                                    .text_size(px(12.))
                                    .text_color(p.ink_faint)
                                    .child("herdr is not running, so w and b queue the task instead of opening a tab. Drain the queue with `skbd take`."),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    // --- what is done -------------------------------------------------------

    pub fn done_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.drawer {
            return None;
        }
        let p = self.palette;
        let now = derive::now();
        Some(
            div()
                .id("donelist")
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .max_h(px(150.))
                .px(px(14.))
                .pb(px(12.))
                .overflow_y_scroll()
                .children(self.filters.lane(&self.board, "done").into_iter().take(60).map(|t| {
                    let id = t.id.clone();
                    div()
                        .id(SharedString::from(format!("done-{}", t.id)))
                        .debug_selector(|| "done-row".to_string())
                        .cursor_pointer()
                        .hover(|row| row.bg(alpha(BLACK, 0.4)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.open_detail(&id, cx);
                        }))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .w(px(330.))
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .bg(alpha(BLACK, 0.22))
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(p.line)
                                .font_family(MONO)
                                .text_size(px(10.))
                                .text_color(p.ink_dim)
                                .child(SharedString::from(t.status.clone().unwrap_or_default())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(p.ink_dim)
                                .overflow_hidden()
                                .line_clamp(1)
                                .text_ellipsis()
                                .child(SharedString::from(t.title.clone())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(MONO)
                                .text_size(px(10.))
                                .text_color(p.ink_faint)
                                .child(derive::rel(t.updated.as_deref(), now)),
                        )
                }))
                .into_any_element(),
        )
    }
}

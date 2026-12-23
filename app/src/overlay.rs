//! What floats over the board: a card's menu, the offer that asks before a
//! write, the help sheet, and the list of what is done.

use std::time::Duration;

use gpui::assets::IconName;
use gpui::component::Sizable as _;
use gpui::component::checkbox::Checkbox;
use gpui::component::scroll::ScrollableElement as _;
use gpui::{
    AnyElement, AnyView, App, ClipboardItem, Context, Pixels, Point, SharedString, Window, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};

use skbd_ops::agents::{self, Adopt};
use skbd_ops::edit::{self, SetStatus};
use skbd_ops::{github, view};

use crate::card::MONO;
use crate::field::{self, Field, Typed};
use crate::linked::Linked;
use crate::menu::Action;
use crate::theme::{BLACK, alpha, mix};
use crate::{BoardView, cli, derive, slack};

/// The open Slack draft.
pub struct Composer {
    pub draft: Linked,
    /// Every PR out for review, and whether the message names it.
    pub picks: Vec<slack::Pick>,
    /// The address being typed for a link, while one is.
    pub(crate) linking: Option<Field>,
}

impl Composer {
    pub fn new(picks: Vec<slack::Pick>) -> Self {
        let on: Vec<slack::ReviewPr> = picks.iter().filter(|pick| pick.on).map(|pick| pick.pr.clone()).collect();
        Self { draft: Linked::for_prs(&on), picks, linking: None }
    }

    fn picked(&self) -> usize {
        self.picks.iter().filter(|pick| pick.on).count()
    }

    pub fn toggle(&mut self, at: usize) {
        let before = self.picked();
        let Some(pick) = self.picks.get_mut(at) else { return };
        pick.on = !pick.on;
        let (pr, on) = (pick.pr.clone(), pick.on);
        let above: Vec<String> =
            self.picks.iter().filter(|pick| pick.pr.on.contains(&pr.url)).map(|pick| pick.pr.url.clone()).collect();
        let picked: Vec<slack::ReviewPr> =
            self.picks.iter().filter(|pick| pick.on).map(|pick| pick.pr.clone()).collect();
        self.draft.set_pr(&pr, on, &above, &picked, before);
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

/// What an element's `.tooltip(..)` takes, for a line of text in the kit's tooltip.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| gpui::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

/// A heading in the help, and each key under it with what the key does.
type Keys = (&'static str, &'static [(&'static str, &'static str)]);

/// The keys the help lists, by what they are for. The two halves stand side by side.
const KEYS: [[Keys; 2]; 2] = [
    [
        (
            "cards",
            &[
                ("j k", "move down or up the column"),
                ("h l", "move between columns"),
                ("1 \u{2013} 6", "go to a column"),
                ("enter", "open the PR or issue"),
                ("w", "start work"),
                ("b", "rebase"),
                ("f", "focus agent"),
                ("c", "copy the task id"),
                ("x", "choose the card"),
                ("\u{2318}click", "choose several cards"),
                ("right-click", "card menu"),
            ],
        ),
        (
            "find and order",
            &[
                ("/", "search"),
                ("F", "filter"),
                ("a", "only my PRs"),
                ("o", "change the sort order"),
                ("d", "show done"),
            ],
        ),
    ],
    [
        (
            "go to",
            &[
                ("\u{2318}K", "command palette"),
                ("\u{2318}J", "the agent that most needs you"),
                ("\u{2318}1-9", "a tab"),
                ("i", "inbox or board"),
                ("p", "review board or main board"),
                ("esc", "close"),
                ("\u{21e7}esc", "send esc to the terminal"),
                ("?", "keyboard shortcuts"),
            ],
        ),
        (
            "board",
            &[
                ("n", "new task"),
                ("R", "review PRs"),
                ("s", "ask for review on Slack"),
                ("g", "scan now"),
                ("r", "reload from disk"),
                ("t", "switch theme"),
                ("v", "backdrop on or off"),
                ("m", "sound on or off"),
            ],
        ),
    ],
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
                .bottom(px(52.))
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
                        .child(self.button("offer-no", (IconName::X, "")).tooltip(tip("dismiss")).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.offer = None;
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        )
    }

    // --- a card's menu ------------------------------------------------------

    /// Arrow keys and enter work inside an open menu.
    /// The menu steers itself by the arrows, enter and escape. The board's own `j` and `k` steer it too.
    pub fn menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "j" => window.dispatch_action(Box::new(gpui::base::actions::SelectDown), cx),
            "k" => window.dispatch_action(Box::new(gpui::base::actions::SelectUp), cx),
            _ => return,
        }
        self.audio.play("hover");
    }

    pub fn open_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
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
            Action::Rename => self.open_rename(id, cx),
            Action::Fresh => {
                self.open_launch(id, cx);
                self.fresh = self.launching.is_some();
            }
            Action::Add => self.open_add_agent(id, cx),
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
            Action::Review => self.queue_review(id, cx),
            Action::OpenReview => self.open_pane(id, None, cx),
            Action::StartLoop => {
                self.act("review loop started", cx, move || cli::run(|ops| edit::review_loop(ops, &owned, true)))
            }
            Action::StopLoop => {
                self.act("review loop stopped", cx, move || cli::run(|ops| edit::review_loop(ops, &owned, false)))
            }
            Action::AutoReview(on) => {
                let said = if on { "auto review on" } else { "auto review off" };
                self.act(said, cx, move || cli::run(|ops| edit::auto_review(ops, &owned, on)))
            }
            Action::DismissFeedback => self
                .act("dismissed the feedback", cx, move || cli::run(|ops| view::dismiss_feedback(ops, Some(&owned)))),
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
        if composer.draft.selected(cx).is_none() {
            return self.say("select the text to link first", cx);
        }
        let offered = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .filter(|t| t.starts_with("http") && !t.contains(char::is_whitespace));
        composer.linking = Some(Field::line(&offered.unwrap_or_default()));
    }

    /// Link the selected text to the address typed.
    fn finish_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composing.as_mut() else { return };
        let Some(address) = composer.linking.take() else { return };
        if let Err(why) = composer.draft.link(address.text(), window, cx) {
            self.say(why, cx);
        }
        cx.notify();
    }

    /// The draft and the link's address edit themselves. The keys that come up here end something.
    pub fn compose_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(composer) = self.composing.as_mut() else { return };
        if composer.linking.is_some() {
            match stroke.key.as_str() {
                "escape" => composer.linking = None,
                "enter" => self.finish_link(window, cx),
                _ => {}
            }
            return cx.notify();
        }
        if stroke.key == "k" && crate::keys::held(&stroke.modifiers) {
            self.start_link(cx);
            return cx.notify();
        }
        match field::key(event) {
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
            self.button("ask-review", (IconName::Megaphone, format!("ask for review ({count})")))
                .tooltip(tip("draft a Slack message (s)"))
                .on_click(cx.listener(|view, _, _, cx| view.open_composer(cx)))
                .into_any_element(),
        )
    }

    pub fn composer_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let composer = self.composing.as_ref()?;
        let p = self.palette;
        let lines = composer.draft.lines();
        let now = derive::now();
        let picks: Vec<AnyElement> =
            composer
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
                        .pl(px(8. + 16. * pick.pr.on.len() as f32))
                        .pr(px(8.))
                        .py(px(3.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(ink)
                        .hover(|s| s.bg(alpha(p.accent, 0.12)))
                        .child(div().flex_none().child(
                            Checkbox::new(SharedString::from(format!("pick-check-{at}"))).checked(pick.on).small(),
                        ))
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
        let linking = composer.linking.as_ref().map(|address| address.lines("draft-link-to")).map(|address| {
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
                .child(div().flex_1().children(address))
                .child(self.button("draft-link-cancel", "cancel  esc").px(px(7.)).py(px(3.)).on_click(cx.listener(
                    |view, _, _, cx| {
                        if let Some(composer) = &mut view.composing {
                            composer.linking = None;
                        }
                        cx.notify();
                    },
                )))
                .child(
                    self.gold("draft-link-done", "link  \u{21b5}")
                        .px(px(7.))
                        .py(px(3.))
                        .on_click(cx.listener(|view, _, window, cx| view.finish_link(window, cx))),
                )
        });
        Some(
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
                .child(div().id("picks").flex().flex_col().max_h(px(170.)).overflow_y_scrollbar().children(picks))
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
                                .tooltip(tip("discard your changes to the picks and the draft"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.composing = None;
                                    view.open_composer(cx);
                                })),
                        )
                        .when(composer.linking.is_none(), |row| {
                            row.child(
                                self.button("draft-link", (IconName::Link, crate::keys::shown("link  \u{2318}K")))
                                    .tooltip(tip("link the selected text"))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.start_link(cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .child(self.button("draft-close", "close  esc").on_click(cx.listener(|view, _, _, cx| {
                            view.composing = None;
                            cx.notify();
                        })))
                        .child(
                            self.gold("draft-copy", (IconName::Copy, crate::keys::shown("copy  \u{2318}\u{21b5}")))
                                .on_click(cx.listener(|view, _, _, cx| view.copy_draft(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    // --- help ---------------------------------------------------------------

    /// One overlay's box and how wide it is, when that overlay is open.
    fn sheet(&self, name: &str, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> Option<(Pixels, AnyElement)> {
        let most = |most: f32| px((f32::from(viewport.width) * 0.94).min(most));
        let (wide, inside) = match name {
            "picker" => (most(1060.), self.picking.then(|| self.picker(viewport, cx))),
            "mixer" => (most(620.), self.mixer_layer(viewport, cx)),
            "slack" => (most(680.), self.composer_layer(cx)),
            "review" => (most(560.), self.review_layer(cx)),
            "launch" => (most(600.), self.launch_layer(cx)),
            "rename" => (most(560.), self.rename_layer(cx)),
            "new-task" => (most(640.), self.new_task_layer(cx)),
            "work-in" => (most(560.), self.work_in_layer(cx)),
            "checkout" => (most(680.), self.checkout_layer(cx)),
            "close" => (most(640.), self.close_layer(cx)),
            "spotlight" => (most(620.), self.spotlight_layer(cx)),
            "detail" => (most(720.), self.detail_layer(Some(viewport), cx)),
            "draft" => (most(860.), self.prose_layer(Some(viewport), cx)),
            _ => (most(980.), self.config_layer(viewport, cx)),
        };
        Some((wide, inside?))
    }

    /// Take the keyboard back from an overlay that is closing. The kit moves
    /// focus as it finishes the close, to the dialog around whatever overlay
    /// is left, and the board's keys are not heard there. So the board takes
    /// it now and again once the kit is done.
    fn refocus_once_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus = true;
        cx.defer_in(window, |view, _, cx| {
            view.refocus = true;
            cx.notify();
        });
    }

    /// Keep each open overlay in the kit's dialog, which gives it the backdrop and holds focus inside.
    pub fn tend_sheets(&mut self, viewport: gpui::Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::component::WindowExt as _;
        use gpui::component::dialog::DialogEntrance;

        // A later name opens over an earlier one.
        const SHEETS: [&str; 14] = [
            "detail",
            "draft",
            "picker",
            "mixer",
            "slack",
            "review",
            "launch",
            "rename",
            "new-task",
            "work-in",
            "checkout",
            "close",
            "config",
            "spotlight",
        ];
        for name in SHEETS {
            let wanted = self.sheet(name, viewport, cx).is_some();
            if wanted == self.sheets.contains_key(name) {
                continue;
            }
            if let Some(open) = self.sheets.remove(name) {
                window.close_dialog_by_id(open, cx);
                self.refocus_once_closed(window, cx);
                continue;
            }
            let board = cx.entity().downgrade();
            let open = window.open_dialog(cx, move |dialog, window, cx| {
                let viewport = window.viewport_size();
                // The board draws the box, so its buttons and keys reach the board.
                let drawn = board
                    .update(cx, |view, cx| {
                        let (wide, inside) = view.sheet(name, viewport, cx)?;
                        Some((wide, view.keyed(div(), cx).track_focus(&view.sheet_focus).child(inside)))
                    })
                    .ok()
                    .flatten();
                let shut = board.clone();
                dialog
                    .close_button(false)
                    .centered()
                    .entrance(DialogEntrance::Fade)
                    .keyboard(false)
                    .p_0()
                    .border_0()
                    .bg(crate::theme::CLEAR)
                    // A press on the backdrop is escape to the overlay.
                    .on_close(move |_, window, cx| {
                        shut.update(cx, |view, cx| {
                            view.sheets.remove(name);
                            view.refocus_once_closed(window, cx);
                            let escape = gpui::KeyDownEvent {
                                keystroke: gpui::Keystroke::parse("escape").unwrap(),
                                is_held: false,
                                prefer_character_input: false,
                            };
                            view.on_key(&escape, window, cx);
                            cx.notify();
                        })
                        .ok();
                    })
                    // The kit draws a dialog until its backdrop has faded, and by then the overlay has no box.
                    .map(|dialog| match drawn {
                        Some((wide, inside)) => dialog.w(wide).child(inside),
                        None => dialog.invisible(),
                    })
            });
            self.sheets.insert(name, open);
            self.refocus = true;
        }
    }

    /// Open the help sheet in the kit's dialog, and close it when it is no longer wanted.
    pub fn tend_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::component::WindowExt as _;

        if self.help == self.help_up.is_some() {
            return;
        }
        let Some(open) = self.help_up.take() else {
            self.help_up = Some(self.open_help(window, cx));
            return;
        };
        window.close_dialog_by_id(open, cx);
        // The keyboard goes back to the board.
        window.focus(&self.focus.clone(), cx);
    }

    fn open_help(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::component::dialog::DialogId {
        use gpui::component::WindowExt as _;

        let p = self.palette;
        let can_spawn = self.can_spawn;
        let board = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let (shut, key) = (board.clone(), board.clone());
            let close = move |board: &gpui::WeakEntity<Self>, cx: &mut App| {
                board
                    .update(cx, |view, cx| {
                        view.help = false;
                        cx.notify();
                    })
                    .ok();
            };
            let sheet = div()
                .id("help-box")
                .debug_selector(|| "help-box".to_string())
                .flex()
                .flex_col()
                // `?` shuts the sheet, as it opened it.
                .on_key_down(move |event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key_char.as_deref() == Some("?") {
                        close(&key, cx);
                    }
                })
                .child(div().mb(px(16.)).child(crate::card::lettering("keyboard shortcuts".to_string(), 13., &p)))
                .child(div().flex().gap(px(28.)).children(KEYS.iter().map(|half| {
                    div().flex().flex_col().flex_1().min_w(px(0.)).gap(px(18.)).children(half.iter().map(
                        |(section, keys)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(div().text_size(px(12.)).text_color(p.ink_faint).child(*section))
                                .children(keys.iter().map(|(key, what)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .child(
                                            div().flex().flex_none().w(px(84.)).child(
                                                gpui::component::kbd::Kbd::label(crate::keys::shown(key))
                                                    .font_family(MONO)
                                                    .text_size(px(11.))
                                                    .text_color(p.accent),
                                            ),
                                        )
                                        .child(div().text_size(px(12.)).text_color(p.ink_dim).child(*what))
                                }))
                        },
                    ))
                })))
                // With agents off the work keys behave differently, so the sheet says so.
                .when(!can_spawn, |sheet| {
                    sheet.child(
                        div()
                            .mt(px(16.))
                            .pt(px(14.))
                            .border_t_1()
                            .border_color(p.line)
                            .text_size(px(12.))
                            .text_color(p.ink_faint)
                            .child("Agents are off, so w and b queue the task for skbd take."),
                    )
                });
            dialog
                .close_button(false)
                .w(px(700.))
                .px(px(24.))
                .py(px(20.))
                .rounded(px(13.))
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .on_close(move |_, _, cx| close(&shut, cx))
                .child(sheet)
        })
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
                .overflow_y_scrollbar()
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

//! Everything a task holds, in full: the reasons a card cuts short, every
//! ref with its whole title, and the notes written on the record.
//!
//! Each action sits beside the thing it acts on: copying the id by the id,
//! marking a status in the status row, the agent's controls in the agent row.
//! What moves the task on is at the foot, whichever PR or issue it acts on.
//!
//! A task whose agents run in built-in terminals has a strip of tabs: the
//! details first, then one terminal for each of those agents.

use gpui::assets::IconName;
use gpui::component::scroll::ScrollableElement as _;
use gpui::{
    AnyElement, App, Context, Keystroke, SharedString, Window, div, linear_color_stop, linear_gradient, prelude::*, px,
};
use skbd_agents::mux;
use skbd_ops::thread::{self, From};

use crate::BoardView;
use crate::card::MONO;
use crate::derive;
use crate::inbox;
use crate::kit::{Label, marked};
use crate::menu::{self, Action, Item};
use crate::model::{Herdr, OPEN, Ref, Task};
use crate::term;
use crate::theme::{CLEAR, Palette, WHITE, mix};
use crate::throb::Face;

/// A key that changes the tab of the details.
pub enum TabKey {
    /// The tab at this place, counted from 0.
    At(usize),
    Step(i32),
}

impl TabKey {
    /// The shortcut key with `1` to `9` picks a tab, and with `shift-[` and
    /// `shift-]` steps through them. No terminal program is sent any of these.
    pub fn of(stroke: &Keystroke) -> Option<Self> {
        if !crate::keys::held(&stroke.modifiers) {
            return None;
        }
        match stroke.key.as_str() {
            "[" if stroke.modifiers.shift => Some(Self::Step(-1)),
            "]" if stroke.modifiers.shift => Some(Self::Step(1)),
            "{" => Some(Self::Step(-1)),
            "}" => Some(Self::Step(1)),
            digit if digit.len() == 1 && (b'1'..=b'9').contains(&digit.as_bytes()[0]) => {
                Some(Self::At((digit.as_bytes()[0] - b'1') as usize))
            }
            _ => None,
        }
    }
}

/// One agent's tab of a task's details.
pub struct TermTab {
    /// What names the tab: its terminal, or the agent's place among the task's.
    pub key: String,
    /// The built-in terminal the tab shows. An agent elsewhere has none.
    pub term: Option<String>,
    /// The agent's place in the task's list, counted from 1, which names it to a command.
    pub agent: Option<String>,
    pub driver: Option<String>,
    /// Gone, with a session to come back in.
    pub resumable: bool,
    pub label: String,
    pub state: &'static str,
}

fn heading(text: &'static str, p: &Palette) -> gpui::Div {
    div().mt(px(6.)).font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(text)
}

/// One `name value` line, with the actions that belong to it after the value.
fn fact(name: &'static str, value: impl IntoElement, actions: Vec<AnyElement>, p: &Palette) -> gpui::Div {
    // The row keeps its full height in the scrolling column, and the value
    // takes the width that is left, so long text wraps inside its own row.
    div()
        .flex()
        .flex_none()
        .items_start()
        .gap(px(10.))
        .min_h(px(22.))
        .py(px(3.))
        .font_family(MONO)
        .text_size(px(11.))
        .child(div().flex_none().w(px(92.)).text_color(p.ink_faint).py(px(2.)).child(name))
        .child(div().flex_1().min_w(px(0.)).py(px(2.)).text_color(p.ink_dim).child(value))
        .children(actions)
}

impl BoardView {
    pub fn open_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        self.inbox_typing = false;
        self.detail = Some(id.to_string());
        self.detail_tab = None;
        self.tab_to_come = None;
        self.refocus = true;
        self.marking = false;
        self.linking = None;
        self.show_draft_beside(false);
        cx.notify();
    }

    /// Close the details, whichever tab is showing. The board has the keyboard again.
    pub fn close_detail(&mut self) {
        if self.renaming_inline() {
            self.renaming = None;
        }
        self.answering = None;
        self.linking = None;
        self.detail = None;
        self.detail_tab = None;
        self.tab_to_come = None;
        self.refocus = true;
    }

    /// Open a task's details on the tab of one of its terminals.
    pub fn open_terminal(&mut self, id: &str, term: &str, cx: &mut Context<Self>) {
        self.inbox_typing = false;
        self.detail = Some(id.to_string());
        self.marking = false;
        self.show_draft_beside(false);
        self.show_tab(Some(term.to_string()), cx);
    }

    /// Show the tab of the running terminal `term` in the open details, or of the first one
    /// that runs. The details stay on their own tab when there is none.
    pub fn show_agent_tab(&mut self, term: Option<&str>, cx: &mut Context<Self>) {
        let tabs = self.detail_tabs(cx);
        let mut running = tabs.iter().filter(|tab| tab.term.is_some() && tab.state != "ended");
        let wanted = running.clone().find(|tab| tab.term.as_deref() == term).or_else(|| running.next());
        if let Some(key) = wanted.map(|tab| tab.key.clone()) {
            self.show_tab(Some(key), cx);
        }
    }

    /// The built-in terminal the open tab shows, when it shows one.
    pub fn tab_terminal(&self, cx: &App) -> Option<String> {
        let key = self.detail_tab.as_ref()?;
        self.detail_tabs(cx).into_iter().find(|tab| tab.key == *key)?.term
    }

    /// Show one tab of the open details, and give it the keyboard.
    pub(crate) fn show_tab(&mut self, tab: Option<String>, cx: &mut Context<Self>) {
        let term = tab.as_ref().and_then(|key| self.detail_tabs(cx).into_iter().find(|tab| tab.key == *key)?.term);
        if let Some(term) = &term {
            let session = self.hub.update(cx, |hub, _| hub.session(term));
            self.surface.update(cx, |surface, cx| surface.show(Some(session), cx));
            self.terminals.update(cx, |pane, cx| pane.hide(cx));
        }
        self.detail_tab = tab;
        self.tab_to_come = None;
        self.drafting = false;
        self.refocus = true;
        cx.notify();
    }

    /// Move between the tabs of the open details. Stepping wraps round.
    pub fn go_tab(&mut self, to: TabKey, cx: &mut Context<Self>) {
        let mut tabs = vec![None];
        tabs.extend(self.detail_tabs(cx).into_iter().map(|tab| Some(tab.key)));
        let at = tabs.iter().position(|tab| *tab == self.detail_tab).unwrap_or(0);
        let to = match to {
            TabKey::At(to) => to,
            TabKey::Step(by) => (at as i32 + by).rem_euclid(tabs.len() as i32) as usize,
        };
        if let Some(tab) = tabs.get(to) {
            self.show_tab(tab.clone(), cx);
        }
    }

    /// What an agent is doing now. The daemon hears of a built-in terminal's
    /// state before the board next loads.
    fn status_now(&self, a: &Herdr, cx: &App) -> Option<String> {
        match a.builtin_term().and_then(|term| self.hub.read(cx).info(term)) {
            Some(info) if info.exited.is_some() => None,
            Some(info) => info.state.clone().or_else(|| a.status.clone()),
            None => a.status.clone(),
        }
    }

    /// A tab for each agent of a task with a terminal on record. One in a
    /// built-in terminal shows it, and one elsewhere offers the way there.
    fn tabs_of(&self, t: &Task, cx: &App) -> Vec<TermTab> {
        let hub = self.hub.read(cx);
        let tab = |(n, a): (usize, &Herdr)| {
            let info = a.builtin_term().and_then(|term| hub.info(term));
            let state = match (info, a.status.as_deref()) {
                (Some(info), told) => term::state_of(info, told),
                (None, Some("blocked")) => "asking",
                (None, Some("working")) => "working",
                (None, Some("idle")) => "idle",
                (None, _) => "gone",
            };
            TermTab {
                key: info.map_or_else(|| format!("agent-{n}"), |info| info.term.clone()),
                term: info.map(|info| info.term.clone()),
                agent: Some((n + 1).to_string()),
                driver: a.driver.clone(),
                resumable: a.resumable,
                label: a.label(),
                state,
            }
        };
        t.agents.iter().enumerate().filter(|(_, a)| !a.bare).map(tab).collect()
    }

    /// What can be done to the agent of one tab, as the rows of its menu.
    pub(crate) fn agent_menu_rows(&self, tab: &TermTab) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        match (&tab.term, tab.state) {
            (Some(_), "ended") => rows.push(("end", "forget terminal".to_string())),
            (Some(_), _) => rows.push(("end", "end terminal".to_string())),
            (None, "gone") if tab.resumable && self.can_spawn => {
                let herdr = &self.board.herdr;
                let picked = self.resume_mux.clone().filter(|m| herdr.drivers.contains(m));
                rows.push(("resume", format!("resume in {}", picked.unwrap_or(herdr.driver.clone()))));
            }
            (None, "gone") => {}
            (None, _) => {
                let driver = tab.driver.as_deref().unwrap_or("the multiplexer");
                rows.push(("open", format!("open in {driver}")));
            }
        }
        rows.push(("detach", "detach from this task".to_string()));
        if self.can_spawn {
            rows.push(("add", "add agent\u{2026}".to_string()));
        }
        rows
    }

    pub(crate) fn run_agent_menu(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let Some((key, _)) = self.agent_menu.take() else { return };
        let Some(id) = self.detail.clone() else { return };
        let Some(tab) = self.detail_tabs(cx).into_iter().find(|tab| tab.key == key) else { return };
        match what {
            "open" => self.focus_elsewhere(&id, tab.agent, cx),
            "resume" => {
                let herdr = &self.board.herdr;
                let picked = self.resume_mux.clone().filter(|m| herdr.drivers.contains(m));
                let mux = picked.unwrap_or(herdr.driver.clone());
                self.resume_agent_in(&id, tab.agent, mux, cx);
            }
            "add" => self.open_add_agent(&id, cx),
            "end" => {
                if let Some(term) = tab.term {
                    self.hub.update(cx, |hub, cx| hub.end(&term, cx));
                }
            }
            _ => {
                let ok = format!("detached {} from {id}", tab.label);
                self.act(ok, cx, move || {
                    crate::cli::run(|ops| skbd_ops::agents::let_go(ops, &id, tab.agent.as_deref()))
                });
            }
        }
        cx.notify();
    }

    /// The terminal tabs of the task whose details are open.
    pub fn detail_tabs(&self, cx: &App) -> Vec<TermTab> {
        self.detail.as_deref().map(|id| self.agent_tabs(id, cx)).unwrap_or_default()
    }

    /// The terminal tabs of one task.
    pub(crate) fn agent_tabs(&self, id: &str, cx: &App) -> Vec<TermTab> {
        self.shown_task(id).map(|t| self.tabs_of(t, cx)).unwrap_or_default()
    }

    /// The built-in terminal of the agent `skbd focus` would pick on a task:
    /// a blocked one, then an idle one, then a working one. `None` when that
    /// agent runs in another multiplexer, or no agent answers.
    pub fn needing(&self, t: &Task, cx: &App) -> Option<String> {
        let statuses: Vec<Option<String>> = t.agents.iter().map(|a| self.status_now(a, cx)).collect();
        let term = t.agents[mux::needing(&statuses)?].builtin_term()?;
        self.hub.read(cx).info(term).map(|info| info.term.clone())
    }

    /// The task and the built-in terminal that most need a look, in the same order.
    fn neediest(&self, cx: &App) -> Option<(String, String)> {
        let hub = self.hub.read(cx);
        let tasks = OPEN.iter().chain(&["done"]).flat_map(|lane| self.board.lane(lane));
        tasks
            .flat_map(|t| t.agents.iter().map(move |a| (t, a)))
            .filter_map(|(t, a)| {
                let info = hub.info(a.builtin_term()?)?;
                Some((mux::rank_status(self.status_now(a, cx).as_deref()), t.id.clone(), info.term.clone()))
            })
            .min_by_key(|(rank, ..)| *rank)
            .map(|(_, id, term)| (id, term))
    }

    /// What `cmd-j` and the terminals chip do: open the details of the task
    /// whose agent most needs a look, on that agent's tab. With no agent in a
    /// built-in terminal, the pane of the other terminals opens or closes.
    pub fn toggle_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The details would open under a dialog, with the keyboard out of sight.
        let dialog = self.composing.is_some()
            || self.reviewing.is_some()
            || self.renaming.is_some()
            || self.launching.is_some()
            || self.creating.is_some()
            || self.closing.is_some()
            || self.choosing.is_some()
            || self.configuring.is_some();
        if dialog {
            return;
        }
        match self.neediest(cx) {
            Some((id, term)) => self.open_terminal(&id, &term, cx),
            None => self.terminals.update(cx, |pane, cx| pane.toggle(window, cx)),
        }
    }

    /// The task one of whose agents runs in a terminal.
    fn owner_of(&self, term: &str) -> Option<String> {
        let tasks = OPEN.iter().chain(&["done"]).flat_map(|lane| self.board.lane(lane));
        tasks.into_iter().find(|t| t.agents.iter().any(|a| a.builtin_term() == Some(term))).map(|t| t.id.clone())
    }

    /// Show a terminal somebody asked the daemon to bring up: as a tab of its
    /// task's details, or in the pane when no task owns it.
    pub fn show_terminal(&mut self, term: &str, cx: &mut Context<Self>) {
        if let Some(id) = self.owner_of(term) {
            return self.open_terminal(&id, term, cx);
        }
        // An agent started a moment ago is on a record the board has yet to load.
        let term = term.to_string();
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_executor().spawn(async { crate::cli::board() }).await;
            this.update(cx, |view, cx| {
                view.take(loaded, cx);
                match view.owner_of(&term) {
                    Some(id) => view.open_terminal(&id, &term, cx),
                    None => view.terminals.update(cx, |pane, cx| pane.show(&term, cx)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether a button that starts `action` shows as busy on the task.
    pub fn is_starting(&self, id: &str, action: &str) -> bool {
        let Some(under_way) = self.starting.get(id) else { return false };
        self.task(id).map_or(*under_way == action, |t| menu::same_job(t, under_way, action))
    }

    /// Whether this action is the one under way on the task right now.
    fn under_way(&self, id: &str, action: &Action) -> bool {
        let Some(doing) = action.doing() else { return false };
        self.doing.get(id) == Some(&doing) || self.is_starting(id, &doing)
    }

    /// A small button that runs one of the card menu's actions on the task.
    fn detail_act(&self, label: impl Into<Label>, item: &Item, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let busy = self.under_way(id, &item.action);
        let done = item.action.doing().is_some_and(|doing| self.finished.get(id) == Some(&doing));
        let face = if done && !busy { Face::Done } else { Face::busy_if(busy) };
        let armed = self.confirming.as_ref().is_some_and(|(task, asked)| task == id && *asked == item.action);
        let label = if armed { "confirm?".into() } else { label.into() };
        let (id, action, name) = (id.to_string(), item.action.clone(), item.label.clone());
        div()
            .id(SharedString::from(format!("detail-{name}")))
            .debug_selector(move || format!("detail-{name}"))
            .flex_none()
            .px(px(7.))
            .py(px(2.))
            .rounded(px(5.))
            .border_1()
            .border_color(mix(p.accent, CLEAR, 0.4))
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(p.accent_lt)
            .cursor_pointer()
            .when(face == Face::Words, |b| b.hover(|b| b.bg(mix(p.accent, CLEAR, 0.18))))
            .child(label.draw())
            .map(|button| face.on(button, p.accent_lt))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                // The status row stays open while a mark runs, so its button can show it.
                view.marking = matches!(action, Action::Mark(_));
                // Only what takes you elsewhere closes the details. The rest
                // shows its progress and its result here.
                if matches!(action, Action::Launch | Action::Add | Action::Focus) {
                    view.close_detail();
                }
                view.run_menu(&id, action.clone(), cx);
            }))
            .into_any_element()
    }

    /// The button that copies what it sits beside.
    fn detail_copy(&self, item: &Item, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let about = item.label.clone();
        div()
            .id(SharedString::from(format!("copy-{about}")))
            .flex_none()
            .tooltip(crate::overlay::tip(about))
            .child(self.detail_act((IconName::Copy, ""), item, id, cx))
            .into_any_element()
    }

    fn detail_ref(&self, r: &Ref, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let state = match derive::pr_state(r).filter(|_| r.kind == "pr") {
            Some((icon, word, _)) => marked(icon, word),
            None => div().child(SharedString::from(r.state.clone().unwrap_or_default())),
        };
        let who = r.author.as_ref().filter(|_| r.theirs).map(|a| format!("@{a}"));
        let copy = r.url.clone().map(|url| {
            let item = Item { label: format!("copy link to {}", r.label), hint: None, action: Action::CopyLink(url) };
            self.detail_copy(&item, "", cx)
        });
        div()
            .id(SharedString::from(format!("detail-ref-{}", r.label)))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(mix(p.ink, CLEAR, 0.05))
            .when_some(r.url.clone(), |row, url| {
                row.cursor_pointer().hover(|s| s.bg(mix(p.accent, CLEAR, 0.12))).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&url);
                })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .child(div().flex_none().text_color(p.ink_faint).child(crate::kit::sign(derive::ref_icon(r), 13.)))
                    .child(div().text_color(p.ink).child(self.selectable(
                        format!("ref-{}", r.label),
                        r.label.clone(),
                        cx,
                    )))
                    .child(state.text_color(p.ink_dim))
                    .children(derive::ci_badge(r).map(|(icon, word, shape)| {
                        match shape {
                            derive::CiShape::Run => div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(p.ink_dim)
                                .child(crate::throb::arc(p.active, 11.))
                                .child(word),
                            _ => marked(icon, word).text_color(p.ink_dim),
                        }
                    }))
                    .children(derive::read_only_badge(r).map(|word| div().text_color(p.ink_dim).child(word)))
                    .children(who.map(|who| div().text_color(p.ink_faint).child(SharedString::from(who))))
                    .child(div().flex_1())
                    .children(copy),
            )
            .children(r.title.clone().filter(|title| !title.is_empty()).map(|title| {
                let title = self.selectable(format!("ref-title-{}", r.label), title, cx);
                div().text_size(px(12.)).text_color(p.ink_dim).child(title)
            }))
            .into_any_element()
    }

    /// The open task's details. A task with terminals, or with its draft beside it, is a pane
    /// under the header, drawn when `float` is none. Any other floats in a kit dialog, and is
    /// drawn when `float` holds the window's size.
    pub fn detail_layer(&self, float: Option<gpui::Size<gpui::Pixels>>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.shown_task(self.detail.as_deref()?)?;
        let p = self.palette;
        let id = t.id.as_str();
        let tabs = self.tabs_of(t, cx);
        let on_tab = self.detail_tab.as_ref().and_then(|key| tabs.iter().find(|tab| tab.key == *key));
        let on_term = on_tab.map(|tab| tab.key.clone());
        // What can be done is the card menu's answer, so the two never disagree.
        let items: Vec<Item> = menu::items(t, self.can_spawn);
        let find = |want: fn(&Action) -> bool| items.iter().find(|item| want(&item.action));
        let act = |label: &'static str, item: Option<&Item>, cx: &mut Context<Self>| {
            item.map(|item| self.detail_act(label, item, id, cx))
        };

        // The form for a question shows it in full, so the reason that quotes it is left out.
        let asking = self.asking_on(id).is_some();
        let reasons: Vec<gpui::Div> = (0..t.reasons.len())
            .filter(|n| !(asking && t.reasons[*n].starts_with(skbd_ops::asks::REASON)))
            .map(|n| {
                let reason = &t.reasons[n];
                div()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(mix(p.mine, CLEAR, 0.34))
                    .bg(mix(p.mine, CLEAR, 0.14))
                    .text_size(px(12.))
                    .text_color(mix(p.mine, WHITE, 0.42))
                    .child(self.selectable(format!("reason-{n}"), reason.clone(), cx))
            })
            .collect();

        // The last thing that failed on the task, in full.
        let failure = self.failed.get(id).map(|failure| {
            let text = &failure.text;
            let (key, whole) = (id.to_string(), text.clone());
            div()
                .debug_selector(|| "detail-failed".to_string())
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(5.))
                .border_1()
                .border_color(p.bad)
                .bg(mix(p.bad, CLEAR, 0.1))
                .font_family(MONO)
                .text_size(px(11.))
                .text_color(p.bad)
                .child(self.selectable(format!("failed-{id}"), text.clone(), cx))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .mt(px(4.))
                        .children(self.checkout_button(id, failure, p.accent_lt, cx))
                        .child(
                            div()
                                .id("detail-failed-copy")
                                .debug_selector(|| "detail-failed-copy".to_string())
                                .cursor_pointer()
                                .text_color(p.accent_lt)
                                .child(marked(IconName::Copy, "copy"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(whole.clone()));
                                    view.say("copied the error", cx);
                                })),
                        )
                        .child(
                            div()
                                .id("detail-failed-dismiss")
                                .debug_selector(|| "detail-failed-dismiss".to_string())
                                .cursor_pointer()
                                .text_color(p.ink_dim)
                                .child(marked(IconName::X, "dismiss"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.failed.remove(&key);
                                    view.remeasure = true;
                                    cx.notify();
                                })),
                        ),
                )
        });

        let mut facts: Vec<gpui::Div> = Vec::new();
        facts.push(fact(
            "task",
            self.selectable("fact-task", t.id.clone(), cx),
            find(|a| matches!(a, Action::CopyId)).map(|item| self.detail_copy(item, id, cx)).into_iter().collect(),
            &p,
        ));

        // The status is a pill. Pressing it lays the other statuses out beside it.
        let marks: Vec<AnyElement> = if self.marking {
            items
                .iter()
                .filter_map(|item| match &item.action {
                    Action::Mark(status) => Some(self.detail_act(*status, item, id, cx)),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let status = div()
            .id("detail-status")
            // The words sit on the same line as the name of the row.
            .my(px(-3.))
            .debug_selector(|| "detail-status".to_string())
            .px(px(7.))
            .py(px(2.))
            .rounded(px(5.))
            .border_1()
            .border_color(p.line)
            .text_color(p.ink)
            .cursor_pointer()
            .hover(|b| b.border_color(p.accent))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(SharedString::from(t.status.clone().unwrap_or_else(|| "unknown".into())))
            .child(crate::kit::sign(if self.marking { IconName::ChevronRight } else { IconName::ChevronDown }, 12.))
            .on_click(cx.listener(|view, _, _, cx| {
                cx.stop_propagation();
                view.marking = !view.marking;
                cx.notify();
            }));
        facts.push(fact("status", div().flex().child(status), marks, &p));

        // What can be asked of the task's agents. Each one has a tab, and so does adding one.
        let agent_acts: Vec<AnyElement> = [
            act("focus", find(|a| matches!(a, Action::Focus)), cx),
            act("resume", find(|a| matches!(a, Action::Resume)), cx),
            find(|a| matches!(a, Action::Launch)).and_then(|item| {
                let label = if item.label.starts_with("message") { "message\u{2026}" } else { "launch\u{2026}" };
                act(label, Some(item), cx)
            }),
            act("add\u{2026}", find(|a| matches!(a, Action::Add)).filter(|_| tabs.is_empty()), cx),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !agent_acts.is_empty() {
            let mut names: Vec<&str> = t.agents.iter().filter_map(|agent| agent.kind.as_deref()).collect();
            names.dedup();
            let names = if names.is_empty() { "none".to_string() } else { names.join(", ") };
            facts.push(fact("agents", names, agent_acts, &p));
        }

        if let Some(item) = find(|a| matches!(a, Action::Hold(_))) {
            let held = matches!(item.action, Action::Hold(false));
            let (value, label) = if held { ("the community", "take back") } else { ("you", "hand to the community") };
            facts.push(fact("waiting on", value, act(label, Some(item), cx).into_iter().collect(), &p));
        }

        if let Some(item) = find(|a| matches!(a, Action::AutoReview(_))) {
            let (task, action) = (id.to_string(), item.action.clone());
            let switch = self.switch("detail-auto-review", t.auto_review, None, None, cx, move |view, cx| {
                view.run_menu(&task, action.clone(), cx)
            });
            facts.push(fact("auto review", switch, Vec::new(), &p));
        }

        let mut add = |name: &'static str, value: Option<String>, cx: &Context<Self>| {
            facts.extend(
                value
                    .filter(|v| !v.is_empty())
                    .map(|v| fact(name, self.selectable(format!("fact-{name}"), v, cx), Vec::new(), &p)),
            );
        };
        add("priority", t.priority.as_ref().map(|priority| priority.name.clone()), cx);
        add("projects", Some(t.projects.join(", ")), cx);
        add("labels", Some(t.labels.join(", ")), cx);
        add("branch", t.branch.clone(), cx);
        add("worktree", t.worktree.clone(), cx);
        add(
            "review",
            t.review.as_ref().map(|r| {
                // The row is named for the review, so the verdict leaves the word out.
                let verdict = r.label().trim_start_matches("review ").to_string();
                [Some(verdict), r.note.clone()].into_iter().flatten().collect::<Vec<_>>().join(": ")
            }),
            cx,
        );
        // The notes below already hold a note that was written to the task's record.
        add("note", t.note.clone().filter(|note| !t.body.contains(note.trim())), cx);

        let refs: Vec<AnyElement> = t.issues.iter().chain(&t.prs).map(|r| self.detail_ref(r, cx)).collect();
        let links: Vec<AnyElement> = t.links.iter().enumerate().map(|(n, l)| self.link_row(id, n, l, cx)).collect();
        let (links_head, link_box) = (self.links_head(id, cx), self.link_box(cx));

        // The record's notes, read the way the inbox reads them.
        let now = derive::now();
        let notes: Vec<AnyElement> = thread::of(&t.body)
            .into_iter()
            .enumerate()
            .map(|(n, note)| {
                let from = (note.from != From::Record).then(|| SharedString::from(inbox::who(&note.from)));
                let when = note.at.as_deref().map(|at| self.when(format!("note-when-{n}"), at, now));
                let head = (from.is_some() || when.is_some()).then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(10.))
                        .text_color(p.accent_lt)
                        .children(from)
                        .children(when)
                });
                div()
                    .debug_selector(move || format!("detail-note-{n}"))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .children(head)
                    .child(self.markdown(format!("note-text-{n}"), note.text, px(13.), cx))
                    .into_any_element()
            })
            .collect();

        // The foot: bring the task up to date, or move it on.
        let run = |item: &Item| {
            let (id, action) = (id.to_string(), item.action.clone());
            cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
                view.run_menu(&id, action.clone(), cx);
            })
        };
        let foot = |name: String, label: Label, item: &Item, gold: bool| {
            let face = Face::busy_if(self.under_way(id, &item.action));
            let button = if gold { self.gold_as(face, name, label) } else { self.button_as(face, name, label) };
            button.on_click(run(item))
        };
        let refetch = find(|a| matches!(a, Action::Refetch)).map(|item| {
            foot("detail-refetch".into(), (IconName::RefreshCw, "refetch").into(), item, false)
                .debug_selector(|| "detail-refetch".to_string())
        });
        let rebase = find(|a| matches!(a, Action::Rebase))
            .map(|item| foot("detail-rebase".into(), (IconName::GitBranch, "rebase").into(), item, false));
        let review = find(|a| matches!(a, Action::Review)).map(|item| {
            let label = if t.review.is_some() { "review again" } else { "review PR" };
            foot("detail-review".into(), (IconName::Bot, label).into(), item, false)
                .debug_selector(|| "detail-review".to_string())
        });
        let open_review = find(|a| matches!(a, Action::OpenReview))
            .map(|item| foot("detail-open-review".into(), (IconName::FileDiff, "open review").into(), item, false));
        // With changes requested the job is the feedback, and its button says so.
        let answers = t.job == "review" && !t.feedback.is_empty();
        let dismiss = find(|a| matches!(a, Action::DismissFeedback)).map(|item| {
            foot("detail-dismiss".into(), "dismiss feedback".into(), item, false)
                .debug_selector(|| "detail-dismiss".to_string())
        });
        // What moves the task on is at the foot, as on its card, wherever else it also shows.
        let moves: Vec<gpui::base::Button> = {
            let kind = |action: &Action| match action {
                Action::AskApprove(on) => Some(("approve", "approve CI", on.clone(), false)),
                Action::AskReady(on) => Some(("ready", "mark ready", on.clone(), false)),
                Action::Merge(on) => Some(("merge", "merge", on.clone(), true)),
                Action::AskClose(on) => Some(("close-issue", "close issue", on.clone(), true)),
                Action::Address => Some(("address", "address feedback", String::new(), false)),
                Action::Work if answers => Some(("address", "address feedback", String::new(), false)),
                _ => None,
            };
            let found: Vec<_> = items.iter().filter_map(|item| Some((item, kind(&item.action)?))).collect();
            let button = |(item, (key, label, on, gold)): &(&Item, (&str, &str, String, bool))| {
                // With several of a kind, each says which PR or issue it is for.
                let several = found.iter().filter(|(_, other)| other.0 == *key).count() > 1;
                let which = on.rsplit_once('#').map_or_else(|| on.clone(), |(_, number)| format!("#{number}"));
                let armed = self.confirming.as_ref().is_some_and(|(task, asked)| task == id && *asked == item.action);
                let (name, text) = match (armed, several) {
                    (true, true) => (format!("detail-foot-{key}-{which}"), "confirm?".to_string()),
                    (true, false) => (format!("detail-foot-{key}"), "confirm?".to_string()),
                    (false, true) => (format!("detail-foot-{key}-{which}"), format!("{label} {which}")),
                    (false, false) => (format!("detail-foot-{key}"), label.to_string()),
                };
                foot(name, text.into(), item, *gold)
            };
            found.iter().map(button).collect()
        };
        // A press on the title edits it. A drag across it selects its text.
        let title = self.rename_inline(cx).unwrap_or_else(|| {
            let id = id.to_string();
            div()
                .id("detail-rename")
                .cursor_text()
                .child(self.selectable("detail-title", t.title.clone(), cx))
                .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                    let dragged = match event {
                        gpui::ClickEvent::Mouse(press) => {
                            let moved = press.up.position - press.down.position;
                            f32::from(moved.x).abs() + f32::from(moved.y).abs() > 3.
                        }
                        _ => false,
                    };
                    if !dragged {
                        view.open_rename(&id, cx);
                    }
                }))
                .into_any_element()
        });
        let said: Vec<AnyElement> = t
            .feedback
            .iter()
            .enumerate()
            .map(|(n, f)| {
                let (lines, more) = derive::excerpt(&f.body, 12);
                let open = f.url.clone().map(|url| {
                    div()
                        .id(SharedString::from(format!("detail-feedback-open-{n}")))
                        .cursor_pointer()
                        .text_color(p.accent_lt)
                        .tooltip(crate::overlay::tip("open in the browser"))
                        .child(crate::kit::sign(IconName::ExternalLink, 12.))
                        .on_click(cx.listener(move |_, _: &gpui::ClickEvent, _, cx| cx.open_url(&url)))
                });
                let on = f.on.trim_start_matches("github:").trim_start_matches("linear:").to_string();
                let when = derive::rel(f.at.as_deref(), now);
                let about: Vec<&str> = [&on, &f.kind, &when].into_iter().map(String::as_str).collect();
                let about = about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
                div()
                    .id(SharedString::from(format!("detail-feedback-{n}")))
                    .debug_selector(move || format!("detail-feedback-{n}"))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(mix(p.mine, CLEAR, 0.34))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .font_family(MONO)
                            .text_size(px(10.))
                            .child(div().text_color(p.ink).child(SharedString::from(f.author.clone())))
                            .child(div().text_color(p.ink_faint).child(SharedString::from(about)))
                            .children(open),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .text_size(px(12.))
                            .text_color(p.ink_dim)
                            .child(self.markdown(format!("feedback-{n}"), lines.join("\n"), px(13.), cx))
                            .when(more > 0, |body| {
                                body.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(p.ink_faint)
                                        .child(SharedString::from(format!("\u{2026} {more} more lines"))),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        let feedback = (!said.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(said)
                .child(div().flex().gap(px(8.)).pt(px(2.)).children(dismiss))
        });
        let work = find(|a| matches!(a, Action::Work))
            .filter(|_| !answers)
            .map(|item| foot("detail-work".into(), item.label.clone().into(), item, true));

        let on_details = on_term.is_none();
        let tabbed = !tabs.is_empty();
        if float.is_some() == (tabbed || self.draft_beside()) {
            return None;
        }
        let strip = (!tabs.is_empty()).then(|| {
            let details = term::tab_button("detail-tab-details", "details")
                .bg(term::tab_fill(on_details, &p))
                .text_color(if on_details { p.ink } else { p.ink_dim })
                .on_click(cx.listener(|view, _, _, cx| view.show_tab(None, cx)));
            let terminals = tabs.iter().enumerate().map(|(n, tab)| {
                let n = n + 1;
                let (term, ending) = (tab.key.clone(), tab.term.clone());
                let shown = on_term.as_ref() == Some(&tab.key);
                let (menu, dots) = (tab.key.clone(), tab.key.clone());
                // The same menu a right click opens, for whoever does not think to right click.
                let more = div()
                    .id(SharedString::from(format!("detail-tab-menu-{n}")))
                    .debug_selector(move || format!("detail-tab-menu-{n}"))
                    .absolute()
                    .left(px(3.))
                    .top(px(3.))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    // Opaque, because it covers the dot under it.
                    .bg(p.card)
                    .text_color(p.ink_dim)
                    .opacity(0.)
                    .group_hover(term::TAB, |more| more.opacity(1.))
                    .hover(|more| more.text_color(p.ink))
                    .child(crate::kit::sign(IconName::Ellipsis, 12.))
                    .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        view.agent_menu = Some((dots.clone(), event.position()));
                        view.audio.play("press");
                        cx.notify();
                    }));
                term::term_tab(format!("detail-tab-{n}"), tab.label.clone(), tab.state, shown, &p)
                    .on_click(cx.listener(move |view, _, _, cx| view.show_tab(Some(term.clone()), cx)))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            view.agent_menu = Some((menu.clone(), event.position));
                            view.audio.play("press");
                            cx.notify();
                        }),
                    )
                    .child(more)
                    .when_some(ending.filter(|_| tab.state == "ended"), |tab, ending| {
                        tab.child(
                            div()
                                .id(SharedString::from(format!("detail-tab-end-{n}")))
                                .debug_selector(move || format!("detail-tab-end-{n}"))
                                .text_color(p.ink_dim)
                                .child(crate::kit::sign(IconName::X, 11.))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.hub.update(cx, |hub, cx| hub.end(&ending, cx));
                                })),
                        )
                    })
            });
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(176.))
                .gap(px(3.))
                .pr(px(10.))
                .border_r_1()
                .border_color(p.line)
                .child(details)
                .children(terminals)
                .when(self.can_spawn, |strip| {
                    let task = id.to_string();
                    strip.child(
                        term::tab_button("detail-tab-add", (IconName::Plus, "add agent"))
                            .text_color(p.ink_dim)
                            .hover(|add| add.text_color(p.ink).bg(p.card))
                            .on_click(cx.listener(move |view, _, _, cx| view.open_add_agent(&task, cx))),
                    )
                })
                .child(div().flex_1())
                .when(!on_details, |strip| {
                    strip.child(
                        term::tab_button("detail-hide", crate::keys::shown_in_terminal("hide  \u{2318}J"))
                            .text_color(p.ink_dim)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.close_detail();
                                cx.notify();
                            })),
                    )
                })
        });

        // An agent in another multiplexer has no terminal here, only the way to it.
        let elsewhere = on_tab.filter(|tab| tab.term.is_none()).map(|tab| {
            let (task, agent) = (id.to_string(), tab.agent.clone());
            let centred = div().flex().flex_col().flex_1().items_center().justify_center().gap(px(10.));
            if tab.state != "gone" {
                let label = match tab.driver.as_deref().filter(|driver| *driver != "builtin") {
                    Some(driver) => format!("open in {driver}"),
                    None => "open tab".to_string(),
                };
                return centred.child(
                    self.button("detail-open-elsewhere", (IconName::SquareTerminal, label))
                        .on_click(cx.listener(move |view, _, _, cx| view.focus_elsewhere(&task, agent.clone(), cx))),
                );
            }
            let gone = div().text_color(p.ink_dim).child("the tab is gone");
            if !tab.resumable || !self.can_spawn {
                return centred
                    .child(gone)
                    .child(div().text_size(px(11.)).text_color(p.ink_faint).child("no session to resume"));
            }
            // It comes back where new agents open, unless another multiplexer is picked.
            let herdr = &self.board.herdr;
            let picked = self.resume_mux.clone().filter(|m| herdr.drivers.contains(m)).unwrap_or(herdr.driver.clone());
            let choices = herdr.drivers.iter().enumerate().map(|(n, driver)| {
                let (lit, to) = (*driver == picked, driver.clone());
                term::tab_button(format!("detail-resume-mux-{n}"), driver.clone())
                    .bg(if lit { p.card_hi } else { p.card })
                    .text_color(if lit { p.ink } else { p.ink_dim })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.resume_mux = Some(to.clone());
                        cx.notify();
                    }))
            });
            let busy = self.starting.contains_key(id);
            let label = if busy { "resuming\u{2026}".to_string() } else { format!("resume in {picked}") };
            centred.child(gone).child(div().flex().gap(px(4.)).children(choices)).child(
                self.gold("detail-resume-here", label).on_click(cx.listener(move |view, _, _, cx| {
                    view.resume_agent_in(&task, agent.clone(), picked.clone(), cx);
                })),
            )
        });
        let asked = self.ask_form(id, cx);
        // A terminal tab fills what the tab column leaves of the box.
        let terminal = on_tab.filter(|tab| tab.term.is_some()).map(|_| {
            let trouble = self.hub.read(cx).trouble();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .children(trouble.map(|text| div().py(px(4.)).text_color(p.bad).child(text)))
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        // A press on the terminal takes the keyboard back from a question's text box.
                        .capture_any_mouse_down(cx.listener(|view, _, window, cx| {
                            if view.answering.take().is_some() {
                                let focus = view.surface.read(cx).focus.clone();
                                window.focus(&focus, cx);
                                cx.notify();
                            }
                        }))
                        .child(self.surface.clone()),
                )
        });
        let scroll = div()
            .id("detail-scroll")
            .flex()
            .flex_col()
            .gap(px(4.))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .children(failure)
            .children(reasons)
            .children(facts)
            .when_some(feedback, |body, feedback| body.child(heading("feedback", &p)).child(feedback))
            .child(links_head)
            .children(link_box)
            .children(refs)
            .children(links)
            .when(!notes.is_empty(), |body| body.child(heading("notes", &p)).children(notes));
        // Buttons that do not fit beside each other go to a second line.
        let row = || div().flex().flex_wrap().items_center().gap(px(8.));
        let foot = row()
            .pt(px(6.))
            .child(row().children(refetch).children(rebase).children(open_review).children(review))
            .child(
                row()
                    .ml_auto()
                    .justify_end()
                    .child(self.button("detail-close", "close  esc").on_click(cx.listener(|view, _, _, cx| {
                        view.close_detail();
                        cx.notify();
                    })))
                    .children(moves)
                    .children(work),
            );

        let details = div()
            .id("detail-box")
            .debug_selector(|| "detail-box".to_string())
            .flex()
            .flex_col()
            .gap(px(8.))
            // A task with terminals keeps one size on every tab.
            .map(|b| match float {
                Some(window) => b.w_full().max_h(px(f32::from(window.height) * 0.88)),
                None => b.size_full(),
            })
            .px(px(22.))
            .py(px(18.))
            .rounded(px(13.))
            .border_1()
            .border_color(p.accent_dk)
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(div().text_size(px(16.)).text_color(p.ink).child(title))
            .child(div().flex().flex_1().min_h(px(0.)).gap(px(12.)).children(strip).child(
                div().flex().flex_col().flex_1().min_w(px(0.)).min_h(px(0.)).gap(px(8.)).map(|b| {
                    // What the task's agent asks sits under whatever the tab shows.
                    match (terminal, elsewhere) {
                        (Some(terminal), _) => b.child(terminal).children(asked),
                        (None, Some(elsewhere)) => b.child(elsewhere).children(asked),
                        (None, None) => b.child(scroll).children(asked).child(foot),
                    }
                }),
            ));
        if float.is_some() {
            return Some(details.into_any_element());
        }
        Some(
            div()
                .id("detail-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                // A draft of this task that is being read has the right half.
                .when(self.draft_beside(), |shade| shade.w(gpui::relative(self.split)))
                .flex()
                .items_center()
                .justify_center()
                .pt(px(54.))
                .pb(px(36.))
                .px(px(10.))
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .capture_any_mouse_down(cx.listener(|view, _, _, cx| view.press_draft(false, cx)))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.close_detail();
                    cx.notify();
                }))
                .child(details)
                .into_any_element(),
        )
    }
}

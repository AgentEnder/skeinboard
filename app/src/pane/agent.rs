//! The task's agents at work: their terminals, over the pane.

use gpui::assets::IconName;
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*, px};

use super::ReviewPane;
use super::post::Sheet;
use crate::detail::TermTab;
use crate::overlay::tip;
use crate::term::{Surface, term_tab};

/// The terminal that is open over the pane.
pub(super) struct Watch {
    pub surface: Entity<Surface>,
    /// The key of the tab that is shown.
    shown: String,
}

impl ReviewPane {
    /// The agents that can be looked at. One that is gone has no terminal left.
    fn agents_here(&self, cx: &App) -> Vec<TermTab> {
        let Some(board) = self.board.upgrade() else { return Vec::new() };
        let mut tabs = board.read(cx).agent_tabs(&self.task, cx);
        tabs.retain(|tab| tab.state != "gone");
        tabs
    }

    /// The button that opens the agent's terminal.
    pub(super) fn agent_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tabs = self.agents_here(cx);
        let first = tabs.first()?;
        let about = match &first.driver {
            Some(driver) if tabs.iter().all(|tab| tab.term.is_none()) => format!("open in {driver}"),
            _ => "show the agent's terminal".to_string(),
        };
        let button = self.button("agent", (IconName::SquareTerminal, "agent")).tooltip(tip(about));
        Some(button.on_click(cx.listener(|pane, _, window, cx| pane.watch_agent(window, cx))).into_any_element())
    }

    /// Open the terminal of the agent that most needs a look.
    pub(super) fn watch_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board.upgrade() else { return };
        let needing = self.card.as_ref().and_then(|card| board.read(cx).needing(card, cx));
        let mut tabs = self.agents_here(cx);
        let at = tabs.iter().position(|tab| tab.term.is_some() && tab.term == needing);
        let at = at.or_else(|| tabs.iter().position(|tab| tab.term.is_some())).unwrap_or(0);
        if at < tabs.len() {
            self.show_agent(tabs.swap_remove(at), window, cx);
        }
    }

    /// Show one agent's terminal. One in another multiplexer is brought up there.
    fn show_agent(&mut self, tab: TermTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board.upgrade() else { return };
        let Some(term) = tab.term else {
            let task = self.task.clone();
            return cx.defer(move |cx| board.update(cx, |view, cx| view.focus_elsewhere(&task, tab.agent, cx)));
        };
        let hub = board.read(cx).hub.clone();
        let session = hub.update(cx, |hub, _| hub.session(&term));
        let surface = match &self.sheet {
            Some(Sheet::Agent(watch)) => watch.surface.clone(),
            _ => cx.new(|cx| Surface::new(&hub, self.palette, cx)),
        };
        surface.update(cx, |surface, cx| surface.show(Some(session), cx));
        window.focus(&surface.read(cx).focus.clone(), cx);
        self.sheet = Some(Sheet::Agent(Watch { surface, shown: tab.key }));
        cx.notify();
    }

    /// A tab for each agent, over the terminal.
    pub(super) fn agent_tabs(&self, watch: &Watch, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let tabs = self.agents_here(cx).into_iter().map(|tab| {
            let on = tab.key == watch.shown;
            term_tab(format!("pane-agent-{}", tab.key), tab.label.clone(), tab.state, on, &p).on_click(cx.listener(
                move |pane, _, window, cx| {
                    let there = pane.agents_here(cx).into_iter().find(|one| one.key == tab.key);
                    if let Some(there) = there {
                        pane.show_agent(there, window, cx);
                    }
                },
            ))
        });
        div().flex().gap(px(4.)).children(tabs).into_any_element()
    }
}

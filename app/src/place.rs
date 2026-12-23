//! Where the person was, kept so a relaunch comes back to it.

use gpui::Context;
use serde::{Deserialize, Serialize};

use crate::BoardView;

/// The setting the place is under.
const PLACE: &str = "place";

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Place {
    /// The task whose review is in front.
    pane: Option<String>,
    /// The task whose details are open, and the tab of them that shows.
    detail: Option<String>,
    detail_tab: Option<String>,
    /// The inbox thread that is open.
    thread: Option<String>,
    selected: Option<String>,
}

impl BoardView {
    /// Keep the place, and what each open review was on. A relaunch replaces
    /// the process, so nothing that waits for the app to quit is run by one.
    pub(crate) fn keep_place(&mut self, cx: &mut Context<Self>) {
        let place = Place {
            pane: self.pane_at.clone(),
            detail: self.detail.clone(),
            detail_tab: self.detail_tab.clone().or(self.tab_to_come.clone()),
            thread: self.inbox_at.clone(),
            selected: self.selected.clone(),
        };
        self.settings.set(PLACE, serde_json::to_string(&place).ok().as_deref());
        self.save_panes(cx);
    }

    /// Go back to the place that was kept, as far as its tasks are still there.
    pub(crate) fn take_place(&mut self, cx: &mut Context<Self>) {
        let kept = self.settings.get(PLACE).and_then(|text| serde_json::from_str::<Place>(text).ok());
        let Some(place) = kept else { return };
        let there = |view: &Self, id: Option<String>| id.filter(|id| view.shown_task(id).is_some());
        if let Some(id) = there(self, place.selected) {
            self.selected = Some(id);
        }
        if let Some(id) = there(self, place.thread) {
            if self.inbox {
                self.open_thread(&id, cx);
            } else {
                self.inbox_at = Some(id);
            }
        }
        if let Some(id) = place.pane.filter(|id| self.pane_tabs().contains(id)) {
            self.came_from = self.tab();
            self.pane_at = Some(id);
        }
        if let Some(id) = there(self, place.detail) {
            self.open_detail(&id, cx);
            self.tab_to_come = place.detail_tab;
            self.take_tab(cx);
        }
    }

    /// Show the tab the details had, once the daemon has told of its terminal.
    pub(crate) fn take_tab(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.tab_to_come.clone() else { return };
        if self.detail_tabs(cx).iter().any(|tab| tab.key == key) {
            self.show_tab(Some(key), cx);
        }
    }
}

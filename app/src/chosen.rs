//! Choosing several cards, and what can be done to all of them at once.
//!
//! A click with the shortcut key held chooses a card, and so does `x`. While
//! any are chosen a bar over the footer offers what every one of them can do.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};

use crate::BoardView;
use crate::menu::{self, Action, Item};
use crate::model::Task;
use crate::theme::{CLEAR, WHITE, mix};
use crate::workin::unstarted;

/// What can be done to every one of these tasks, in the order of the card menu.
fn shared(tasks: &[&Task], can_spawn: bool) -> Vec<Item> {
    let several = |item: &Item| {
        matches!(
            item.action,
            Action::Rebase
                | Action::Address
                | Action::Review
                | Action::AutoReview(_)
                | Action::Refetch
                | Action::Hold(_)
                | Action::Mark(_)
        )
    };
    let mut each = tasks.iter().map(|t| menu::items(t, can_spawn).concat());
    let mut out: Vec<Item> = each.next().unwrap_or_default().into_iter().filter(several).collect();
    for items in each {
        out.retain_mut(|item| {
            let Some(other) = items.iter().find(|other| other.action == item.action) else { return false };
            // A PR that was reviewed before has another name for it.
            if other.label != item.label {
                item.label = "review PR".into();
            }
            true
        });
    }
    out
}

/// Whether these can be merged and settled in one PR, which takes work nobody has started.
fn joinable(tasks: &[&Task], can_spawn: bool) -> bool {
    can_spawn && tasks.len() > 1 && tasks.iter().all(|t| unstarted(t))
}

impl BoardView {
    fn chosen_tasks(&self) -> Vec<&Task> {
        self.chosen.iter().filter_map(|id| self.shown_task(id)).collect()
    }

    /// Choose a card, or let go of one that is chosen.
    pub fn toggle_chosen(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.chosen.iter().position(|chosen| chosen == id) {
            Some(at) => _ = self.chosen.remove(at),
            None => self.chosen.push(id.to_string()),
        }
        self.audio.play("press");
        cx.notify();
    }

    /// Merge the chosen tasks into the first one chosen, and start one agent on it for one PR.
    fn merge_chosen(&mut self, cx: &mut Context<Self>) {
        let Some((lead, rest)) = self.chosen.split_first() else { return };
        let (lead, rest) = (lead.clone(), rest.to_vec());
        self.open_work_in(&lead, cx);
        if let Some(ask) = &mut self.working_in {
            ask.related.picked = rest;
        }
    }

    /// Do one thing to every chosen task, and let go of them.
    fn run_chosen(&mut self, action: &Action, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.chosen) {
            self.run_menu(&id, action.clone(), cx);
        }
        cx.notify();
    }

    /// `w` while cards are chosen.
    pub fn work_chosen(&mut self, cx: &mut Context<Self>) {
        if let [only] = self.chosen.as_slice() {
            let only = only.clone();
            return self.run_menu(&only, Action::Work, cx);
        }
        if joinable(&self.chosen_tasks(), self.can_spawn) {
            return self.merge_chosen(cx);
        }
        self.say("only issues nobody has started can be merged", cx);
    }

    /// `b` while cards are chosen.
    pub fn rebase_chosen(&mut self, cx: &mut Context<Self>) {
        if shared(&self.chosen_tasks(), self.can_spawn).iter().any(|item| item.action == Action::Rebase) {
            return self.run_chosen(&Action::Rebase, cx);
        }
        self.say("not every chosen task has a PR to rebase", cx);
    }

    /// The bar over the footer while cards are chosen.
    pub fn chosen_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tasks = self.chosen_tasks();
        if tasks.is_empty() || self.inbox {
            return None;
        }
        let p = &self.palette;
        let shown = self
            .columns()
            .into_iter()
            .chain(["done"])
            .flat_map(|lane| self.visible_tasks(lane))
            .filter(|t| self.chosen.contains(&t.id))
            .count();
        let hidden = tasks.len() - shown;
        let count = match hidden {
            0 => format!("{} chosen", tasks.len()),
            _ => format!("{} chosen, {hidden} filtered out", tasks.len()),
        };
        let together = joinable(&tasks, self.can_spawn);
        let actions = shared(&tasks, self.can_spawn).into_iter().map(|item| {
            let label =
                if together && item.action == Action::Work { "work separately".to_string() } else { item.label };
            let id = format!("chosen-{}", label.replace(' ', "-"));
            self.button(id.clone(), label)
                .debug_selector(move || id)
                .on_click(cx.listener(move |view, _, _, cx| view.run_chosen(&item.action, cx)))
        });
        Some(
            div()
                .debug_selector(|| "chosen-bar".to_string())
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .mx(px(10.))
                .mb(px(10.))
                .px(px(14.))
                .py(px(8.))
                .rounded(px(p.radius))
                .border_1()
                .border_color(p.accent_dk)
                .bg(p.panel)
                .child(div().text_color(p.accent_lt).child(SharedString::from(count)))
                .child(div().flex_1())
                .children(together.then(|| {
                    self.gold("chosen-merge", format!("merge {} issues and work on them", tasks.len()))
                        .debug_selector(|| "chosen-merge".to_string())
                        .on_click(cx.listener(|view, _, _, cx| view.merge_chosen(cx)))
                }))
                .children(actions)
                .child(
                    self.button("chosen-clear", "clear  esc").debug_selector(|| "chosen-clear".to_string()).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.chosen.clear();
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element(),
        )
    }

    /// What is drawn over a chosen card: a wash, an edge and a tick at its corner.
    pub fn chosen_mark(&self) -> Vec<gpui::Div> {
        let p = &self.palette;
        vec![
            div()
                .absolute()
                .inset_0()
                .rounded(px(p.radius))
                .border_2()
                .border_color(p.accent)
                .bg(mix(p.accent, CLEAR, 0.12)),
            div()
                .absolute()
                .top(px(-5.))
                .left(px(-5.))
                .size(px(18.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.accent_dk)
                .text_size(px(11.))
                .text_color(WHITE)
                .child(crate::kit::sign(gpui::assets::IconName::Check, 12.)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ref;

    fn task(job: &str, pr: Option<bool>) -> Task {
        let link = |kind: &str| Ref { kind: kind.into(), state: Some("open".into()), ..Ref::default() };
        Task {
            job: job.into(),
            lane: "mine".into(),
            issues: vec![link("issue")],
            prs: pr.map(|theirs| Ref { theirs, ..link("pr") }).into_iter().collect(),
            ..Task::default()
        }
    }

    #[test]
    fn only_what_every_chosen_task_can_do_is_offered() {
        let labels = |tasks: &[&Task]| shared(tasks, true).into_iter().map(|item| item.label).collect::<Vec<_>>();
        let (fresh, red) = (task("issue", None), task("ci", Some(false)));
        assert!(labels(&[&red, &red]).contains(&"rebase".to_string()));
        let mixed = labels(&[&fresh, &red]);
        assert!(!mixed.contains(&"rebase".to_string()), "one has no PR: {mixed:?}");
        assert!(!mixed.contains(&"start work".to_string()), "work on several is one merged job: {mixed:?}");
        assert!(mixed.contains(&"mark done".to_string()));
        assert!(!mixed.iter().any(|label| label.starts_with("rename")), "a name is one task's: {mixed:?}");
        assert!(joinable(&[&fresh, &fresh], true) && !joinable(&[&fresh], true) && !joinable(&[&fresh, &red], true));
    }
}

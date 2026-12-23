//! The stack a pull request is in and the ways through it, and what can be
//! done with the pull request itself.

use gpui::assets::IconName;
use gpui::{AnyElement, Context, Modifiers, SharedString, div, prelude::*, px};
use skbd_ops::changes::Subject;

use super::ReviewPane;
use crate::card::MONO;
use crate::model::{Ref, Task};
use crate::overlay::tip;
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, derive, kit};

/// A list that opens under the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    Stack,
    Subject,
}

/// One pull request of a stack, and the task that holds it.
#[derive(Clone, Debug)]
pub struct Level {
    pub task: String,
    pub pr: Ref,
    /// How many forks lie between it and the bottom.
    pub depth: usize,
}

/// The stack a pull request is in, from the bottom up. A stack that forks
/// lists one branch after the other. Empty when the pull request stands alone.
pub fn levels<'a>(tasks: impl Iterator<Item = &'a Task>, task: &str, key: &str) -> Vec<Level> {
    // Two tasks can hold one pull request. The one that is asked for goes first.
    let (own, others): (Vec<&Task>, Vec<&Task>) = tasks.partition(|one| one.id == task);
    let mut open: Vec<(&Task, &Ref)> = Vec::new();
    for one in own.into_iter().chain(others) {
        for pr in one.prs.iter().filter(|pr| pr.is_open()) {
            if !open.iter().any(|(_, had)| had.r#ref == pr.r#ref) {
                open.push((one, pr));
            }
        }
    }
    let find = |key: &str| open.iter().find(|(_, pr)| pr.r#ref == key);
    let Some(mut bottom) = find(key) else { return Vec::new() };
    // Two branches that are each based on the other have no bottom, so the climb down is bounded.
    for _ in 0..open.len() {
        let Some(under) = bottom.1.under.as_deref().and_then(find) else { break };
        bottom = under;
    }
    let mut found: Vec<Level> = Vec::new();
    let mut next = vec![(bottom, 0)];
    while let Some(((task, pr), depth)) = next.pop() {
        if found.iter().any(|level| level.pr.r#ref == pr.r#ref) {
            continue;
        }
        found.push(Level { task: task.id.clone(), pr: (*pr).clone(), depth });
        let above: Vec<_> = open.iter().filter(|(_, one)| one.under.as_deref() == Some(&pr.r#ref)).collect();
        let depth = depth + usize::from(above.len() > 1);
        next.extend(above.into_iter().rev().map(|one| (one, depth)));
    }
    if found.len() > 1 { found } else { Vec::new() }
}

/// A pull request as `nx#123`.
fn short(pr: &Ref) -> String {
    derive::short_label(pr).to_string()
}

impl BoardView {
    /// Show another pull request in the tab of a task, or in a tab of its own.
    /// A task that has a tab already keeps to it.
    pub(crate) fn turn_pane(&mut self, from: &str, to: &str, key: &str, beside: bool, cx: &mut Context<Self>) {
        if beside || from == to {
            return self.open_pane_on(to, key, cx);
        }
        self.replace_pane(from, to);
        self.open_pane_on(to, key, cx);
    }
}

impl ReviewPane {
    /// The stack of what is being read, from the bottom up.
    fn stack(&self, cx: &gpui::App) -> Vec<Level> {
        let (Some(key), Some(board)) = (&self.subject, self.board.upgrade()) else { return Vec::new() };
        levels(board.read(cx).board.groups.values().flatten(), &self.task, key)
    }

    fn turn_to_level(&mut self, level: &Level, beside: bool, cx: &mut Context<Self>) {
        self.dropped = None;
        cx.notify();
        let (board, from) = (self.board.clone(), self.task.clone());
        let (to, key) = (level.task.clone(), level.pr.r#ref.clone());
        // The board may drop this pane, which cannot happen while the pane is at work.
        cx.defer(move |cx| {
            board.update(cx, |view, cx| view.turn_pane(&from, &to, &key, beside, cx)).ok();
        });
    }

    /// Go to the pull request above or below. Where the stack forks, the list opens to choose from.
    pub(super) fn climb(&mut self, up: bool, beside: bool, cx: &mut Context<Self>) {
        let levels = self.stack(cx);
        let next = ways(&levels, self.subject.as_deref(), up);
        match next.as_slice() {
            [] => {}
            [one] => self.turn_to_level(&(*one).clone(), beside, cx),
            _ => {
                self.dropped = Some(Drop::Stack);
                cx.notify();
            }
        }
    }

    /// Where the pull request is in its stack, with the ways up and down and the list of it all.
    pub(super) fn stack_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let levels = self.stack(cx);
        let at = levels.iter().position(|level| Some(&level.pr.r#ref) == self.subject.as_ref())?;
        let arrow = |up: bool, name: &str, icon: IconName, keys: &str| {
            let there = ways(&levels, self.subject.as_deref(), up);
            let about = match there.as_slice() {
                [one] => format!("{}  {}", short(&one.pr), one.pr.title.clone().unwrap_or_default()),
                [] => if up { "top of the stack" } else { "bottom of the stack" }.to_string(),
                many => format!("{} pull requests above", many.len()),
            };
            self.sign(name, icon)
                .px(px(5.))
                .py(px(3.))
                .text_color(if there.is_empty() { mix(p.ink_faint, CLEAR, 0.5) } else { p.ink_dim })
                .tooltip(tip(crate::keys::shown(&format!("{about} ({keys})"))))
                .on_click(cx.listener(move |pane, event: &gpui::ClickEvent, _, cx| {
                    pane.climb(up, aside(event.modifiers()), cx);
                }))
        };
        let down = arrow(false, "stack-down", IconName::ArrowDown, "\u{2325}\u{2193}");
        let up = arrow(true, "stack-up", IconName::ArrowUp, "\u{2325}\u{2191}");
        let label = format!("{} of {}", at + 1, levels.len());
        let count = self
            .word("stack", label)
            .px(px(4.))
            .py(px(3.))
            .font_family(MONO)
            .tooltip(tip("pull requests in this stack"))
            .on_click(cx.listener(|pane, _, _, cx| pane.turn_drop(Drop::Stack, cx)));
        let list = (self.dropped == Some(Drop::Stack)).then(|| self.stack_list(&levels, at, cx));
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(p.line)
                .child(down)
                .child(count)
                .child(up)
                .children(list)
                .into_any_element(),
        )
    }

    /// The whole stack, with the top of it first.
    fn stack_list(&self, levels: &[Level], at: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let rows = levels.iter().enumerate().rev().map(|(row, level)| {
            let (here, name) = (row == at, format!("stack-{}", level.pr.r#ref));
            let state = match (level.pr.state.as_deref(), level.pr.review_decision.as_deref()) {
                (Some("draft"), _) => Some(("draft", p.ink_faint)),
                (_, Some("APPROVED")) => Some(("approved", p.good)),
                (_, Some("CHANGES_REQUESTED")) => Some(("changes", p.bad)),
                _ => None,
            };
            let (selector, level_there) = (name.clone(), level.clone());
            kit::button(SharedString::from(name))
                .debug_selector(move || selector)
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .pl(px(10. + 14. * level.depth as f32))
                .pr(px(10.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(if here { p.ink } else { p.ink_dim })
                .cursor_pointer()
                .when(here, |row| row.bg(mix(p.accent, CLEAR, 0.16)))
                .hover(|row| row.text_color(p.ink).bg(mix(p.accent, CLEAR, 0.16)))
                .child(div().flex_none().font_family(MONO).child(SharedString::from(short(&level.pr))))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(SharedString::from(level.pr.title.clone().unwrap_or_default())),
                )
                .children(state.map(|(word, color)| div().flex_none().text_size(px(11.)).text_color(color).child(word)))
                .on_click(cx.listener(move |pane, event: &gpui::ClickEvent, _, cx| {
                    pane.turn_to_level(&level_there, aside(event.modifiers()), cx);
                }))
                .into_any_element()
        });
        self.drop_list("pane-stack-list", 440., rows.collect(), cx)
    }

    fn turn_drop(&mut self, which: Drop, cx: &mut Context<Self>) {
        self.dropped = if self.dropped == Some(which) { None } else { Some(which) };
        cx.notify();
    }

    /// What a list over the pane is drawn on.
    pub(super) fn floating(&self) -> gpui::Div {
        let p = self.palette;
        div().occlude().py(px(4.)).rounded(px(8.)).border_1().border_color(p.line).bg(p.panel).shadow(vec![
            gpui::BoxShadow {
                color: mix(BLACK, CLEAR, 0.5).into(),
                offset: gpui::point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
    }

    /// A list under what opened it. A press anywhere else only shuts it.
    fn drop_list(&self, name: &'static str, wide: f32, rows: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let around = div().absolute().left(px(-8000.)).top(px(-8000.)).size(px(16000.)).occlude().on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|pane, _, _, cx| {
                pane.dropped = None;
                cx.notify();
            }),
        );
        let list = self
            .floating()
            .id(name)
            .debug_selector(move || name.to_string())
            .absolute()
            .top(px(32.))
            .left_0()
            .w(px(wide))
            .max_h(px(420.))
            .overflow_y_scroll()
            .children(rows);
        let whole = div().absolute().top_0().left_0().child(around).child(list);
        gpui::deferred(whole).with_priority(2).into_any_element()
    }

    /// The name of what is being read, which opens what can be done with it.
    pub(super) fn subject_view(&self, subject: &Subject, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let open = self.dropped == Some(Drop::Subject);
        let label = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(SharedString::from(subject.name()))
            .child(kit::sign(IconName::ChevronDown, 11.).text_color(p.ink_faint));
        let name = kit::button("pane-subject")
            .debug_selector(|| "pane-subject".to_string())
            .flex_none()
            .px(px(5.))
            .py(px(3.))
            .rounded(px(5.))
            .font_family(MONO)
            .text_size(px(12.))
            .text_color(p.ink)
            .cursor_pointer()
            .when(open, |name| name.bg(p.card_hi))
            .hover(|name| name.bg(p.card_hi))
            .child(label)
            .on_click(cx.listener(|pane, _, _, cx| pane.turn_drop(Drop::Subject, cx)));
        let list = open.then(|| self.subject_list(subject, cx));
        div().relative().flex_none().child(name).children(list).into_any_element()
    }

    fn subject_list(&self, subject: &Subject, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let row = |name: &'static str, icon: IconName, label: &'static str| {
            kit::button(name)
                .debug_selector(move || name.to_string())
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(p.ink_dim)
                .cursor_pointer()
                .hover(|row| row.text_color(p.ink).bg(mix(p.accent, CLEAR, 0.16)))
                .child(kit::sign(icon, 13.))
                .child(label)
        };
        let mut rows = Vec::new();
        if let Some(url) = subject.pr.as_ref().and_then(|pr| pr.url.clone()) {
            let page = url.clone();
            let open = row("subject-open", IconName::ExternalLink, "open on GitHub");
            rows.push(open.on_click(cx.listener(move |pane, _, _, cx| {
                pane.dropped = None;
                cx.open_url(&page);
                cx.notify();
            })));
            let copy = row("subject-copy", IconName::Link, "copy link");
            rows.push(copy.on_click(cx.listener(move |pane, _, _, cx| pane.copy(&url, "copied the link", cx))));
        }
        if let Some(branch) = subject.pr.as_ref().and_then(|pr| pr.head_ref_name.clone()) {
            let copy = row("subject-branch", IconName::GitBranch, "copy branch name");
            rows.push(
                copy.on_click(cx.listener(move |pane, _, _, cx| pane.copy(&branch, "copied the branch name", cx))),
            );
        }
        let task = row("subject-task", IconName::Info, "task details");
        rows.push(task.on_click(cx.listener(|pane, _, _, cx| {
            pane.dropped = None;
            pane.show_task(cx);
        })));
        if subject.pr.is_some() {
            let again = row("subject-refresh", IconName::RefreshCw, "refresh from GitHub");
            rows.push(again.on_click(cx.listener(|pane, _, _, cx| {
                pane.dropped = None;
                pane.refresh(cx);
                cx.notify();
            })));
        }
        self.drop_list("pane-subject-list", 200., rows.into_iter().map(IntoElement::into_any_element).collect(), cx)
    }

    fn copy(&mut self, text: &str, said: &'static str, cx: &mut Context<Self>) {
        self.dropped = None;
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        self.board.update(cx, |view, cx| view.say(said, cx)).ok();
        cx.notify();
    }
}

/// The pull requests one step up or down from another.
fn ways<'a>(levels: &'a [Level], key: Option<&str>, up: bool) -> Vec<&'a Level> {
    let under = levels.iter().find(|level| Some(level.pr.r#ref.as_str()) == key).and_then(|on| on.pr.under.as_deref());
    let is_next = |level: &&Level| {
        if up { level.pr.under.as_deref() == key } else { Some(level.pr.r#ref.as_str()) == under }
    };
    levels.iter().filter(is_next).collect()
}

/// Whether a press asks for a tab of its own.
fn aside(modifiers: Modifiers) -> bool {
    crate::keys::held(&modifiers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, prs: &[(u32, Option<u32>)]) -> Task {
        let named = |n: u32| format!("github:o/r#{n}");
        let pr = |(n, under): &(u32, Option<u32>)| Ref {
            r#ref: named(*n),
            under: under.map(named),
            state: Some("open".into()),
            ..Ref::default()
        };
        Task { id: id.into(), prs: prs.iter().map(pr).collect(), ..Task::default() }
    }

    fn order(tasks: &[Task], task: &str, n: u32) -> Vec<(String, String, usize)> {
        let found = levels(tasks.iter(), task, &format!("github:o/r#{n}"));
        found.into_iter().map(|one| (one.task, one.pr.r#ref.replace("github:o/r", ""), one.depth)).collect()
    }

    fn named(levels: &[(&str, &str, usize)]) -> Vec<(String, String, usize)> {
        levels.iter().map(|(task, pr, depth)| (task.to_string(), pr.to_string(), *depth)).collect()
    }

    #[test]
    fn a_stack_is_the_same_from_every_level_and_crosses_tasks() {
        let tasks = [task("t-c", &[(3, Some(2))]), task("t-a", &[(1, None), (2, Some(1))]), task("t-x", &[(9, None)])];
        let whole = named(&[("t-a", "#1", 0), ("t-a", "#2", 0), ("t-c", "#3", 0)]);
        assert_eq!(order(&tasks, "t-a", 1), whole);
        assert_eq!(order(&tasks, "t-a", 2), whole);
        assert_eq!(order(&tasks, "t-c", 3), whole);
        assert!(order(&tasks, "t-x", 9).is_empty(), "one alone is no stack");
    }

    #[test]
    fn a_fork_lists_one_branch_after_the_other() {
        let tasks = [task("t-a", &[(1, None), (2, Some(1)), (3, Some(2)), (4, Some(1))])];
        let whole = named(&[("t-a", "#1", 0), ("t-a", "#2", 1), ("t-a", "#3", 1), ("t-a", "#4", 1)]);
        assert_eq!(order(&tasks, "t-a", 3), whole);
        let levels = levels(tasks.iter(), "t-a", "github:o/r#1");
        assert_eq!(ways(&levels, Some("github:o/r#1"), true).len(), 2);
        assert_eq!(ways(&levels, Some("github:o/r#4"), false)[0].pr.r#ref, "github:o/r#1");
        assert!(ways(&levels, Some("github:o/r#1"), false).is_empty());
    }

    #[test]
    fn branches_based_on_each_other_end() {
        let tasks = [task("t-a", &[(1, Some(2)), (2, Some(1))])];
        assert_eq!(order(&tasks, "t-a", 1).len(), 2);
    }

    #[test]
    fn a_pull_request_two_tasks_hold_stays_with_the_one_that_is_open() {
        let tasks = [task("t-a", &[(1, None), (2, Some(1))]), task("t-b", &[(2, Some(1))])];
        assert_eq!(order(&tasks, "t-b", 2), named(&[("t-a", "#1", 0), ("t-b", "#2", 0)]));
    }
}

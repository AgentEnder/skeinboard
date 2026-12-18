//! The command palette: type to find something to do, and enter does it.
//!
//! It offers what the card menu offers for the task at hand, then the menu
//! bar's commands, then the tasks whose name matches what is typed.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::card::MONO;
use crate::menubar::{self, Command};
use crate::model::Task;
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, menu};

/// The rows shown at once.
const SHOWN: usize = 9;
/// The tasks offered to go to.
const TASKS: usize = 6;

/// The open palette.
pub struct Spotlight {
    /// The task its actions are for: the open details, the open thread, or the selected card.
    pub task: Option<String>,
    pub text: String,
    /// The row that enter runs.
    pub at: usize,
}

/// What a row does.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// One of the card menu's actions, on the task at hand.
    Task(String, menu::Action),
    Board(Command),
    /// Open a task.
    Go(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub label: String,
    /// What the row acts on, shown dimmed beside it.
    pub on: String,
    pub run: Do,
}

/// Whether every word typed is somewhere in the label, in any order.
fn matches(label: &str, typed: &str) -> bool {
    let label = label.to_lowercase();
    typed.to_lowercase().split_whitespace().all(|word| label.contains(word))
}

/// The rows for what is typed. A label that starts with it comes first within its kind.
pub fn entries(
    task: Option<&Task>,
    can_spawn: bool,
    board: &[(String, Command)],
    tasks: &[&Task],
    typed: &str,
) -> Vec<Entry> {
    let typed = typed.trim();
    let mut out: Vec<Entry> = Vec::new();
    let mut add = |mut found: Vec<Entry>| {
        found.sort_by_key(|entry| !entry.label.to_lowercase().starts_with(&typed.to_lowercase()));
        out.extend(found);
    };
    if let Some(t) = task {
        let offered = menu::items(t, can_spawn).concat().into_iter().filter(|item| matches(&item.label, typed));
        add(offered
            .map(|item| Entry { label: item.label, on: t.id.clone(), run: Do::Task(t.id.clone(), item.action) })
            .collect());
    }
    let commands = board.iter().filter(|(label, _)| matches(label, typed));
    add(commands
        .map(|(label, run)| Entry { label: label.clone(), on: "board".into(), run: Do::Board(run.clone()) })
        .collect());
    // With nothing typed, every task would match.
    if !typed.is_empty() {
        let named = tasks.iter().filter(|t| matches(&format!("{} {}", t.title, t.id), typed)).take(TASKS);
        add(named
            .map(|t| Entry { label: t.title.clone(), on: format!("go to {}", t.id), run: Do::Go(t.id.clone()) })
            .collect());
    }
    out
}

impl BoardView {
    fn spotlight_entries(&self) -> Vec<Entry> {
        let Some(open) = &self.spotlight else { return Vec::new() };
        let board = menubar::commands(&menubar::menus(&menubar::Shown::of(self)));
        let lanes = crate::model::COLUMNS.iter().chain(&["done"]);
        let tasks: Vec<&Task> = lanes.flat_map(|lane| self.board.lane(lane)).collect();
        let task = open.task.as_deref().and_then(|id| self.shown_task(id));
        entries(task, self.can_spawn, &board, &tasks, &open.text)
    }

    pub fn open_spotlight(&mut self, cx: &mut Context<Self>) {
        let showing = self.detail.clone().or_else(|| self.inbox_at.clone().filter(|_| self.inbox));
        let task = showing.or_else(|| self.selected_task().map(|t| t.id.clone()));
        self.menu = None;
        self.spotlight = Some(Spotlight { task, text: String::new(), at: 0 });
        self.audio.play("press");
        cx.notify();
    }

    fn run_spotlight(&mut self, run: Do, cx: &mut Context<Self>) {
        self.spotlight = None;
        match run {
            Do::Task(id, action) => self.run_menu(&id, action, cx),
            Do::Board(command) => self.run(command, cx),
            Do::Go(id) if self.inbox => self.open_thread(&id, cx),
            Do::Go(id) => self.open_detail(&id, cx),
        }
        cx.notify();
    }

    pub fn spotlight_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let found = self.spotlight_entries();
        let Some(open) = self.spotlight.as_mut() else { return };
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        let last = found.len().saturating_sub(1);
        match stroke.key.as_str() {
            "escape" => self.spotlight = None,
            "k" if mods.platform => self.spotlight = None,
            "enter" => {
                if let Some(entry) = found.get(open.at).cloned() {
                    return self.run_spotlight(entry.run, cx);
                }
            }
            "down" | "tab" => open.at = (open.at + 1).min(last),
            "up" => open.at = open.at.saturating_sub(1),
            "n" if mods.control => open.at = (open.at + 1).min(last),
            "p" if mods.control => open.at = open.at.saturating_sub(1),
            "backspace" => {
                if mods.platform || mods.alt {
                    open.text.clear();
                } else {
                    open.text.pop();
                }
                open.at = 0;
            }
            "v" if mods.platform => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    open.text.push_str(pasted.lines().next().unwrap_or_default().trim());
                    open.at = 0;
                }
            }
            _ if !mods.platform && !mods.control => {
                if let Some(key_char) = &stroke.key_char {
                    open.text.push_str(key_char);
                    open.at = 0;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn spotlight_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.spotlight.as_ref()?;
        let p = self.palette;
        let found = self.spotlight_entries();
        let first = (open.at + 1).saturating_sub(SHOWN);
        let end = found.len().min(first + SHOWN);
        let rows = found[first..end].iter().enumerate().map(|(offset, entry)| {
            let at = first + offset;
            let on = open.at == at;
            let (id, run) = (format!("spotlight-row-{at}"), entry.run.clone());
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(26.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(if on { mix(p.accent, CLEAR, 0.22) } else { CLEAR })
                .text_size(px(13.))
                .text_color(if on { p.ink } else { p.ink_dim })
                .cursor_pointer()
                .hover(move |row| row.text_color(p.ink))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.run_spotlight(run.clone(), cx);
                }))
                .child(div().flex_1().min_w(px(0.)).truncate().child(SharedString::from(entry.label.clone())))
                .child(
                    div()
                        .flex_none()
                        .font_family(MONO)
                        .text_size(px(10.))
                        .text_color(p.ink_faint)
                        .child(SharedString::from(entry.on.clone())),
                )
        });
        let more = found.len().saturating_sub(end);
        let about = match open.task.as_deref().and_then(|id| self.shown_task(id)) {
            Some(t) => format!("for {}  \u{b7}  {}", t.title, t.id),
            None => "No task is selected, so these are the board's own commands.".to_string(),
        };
        let nothing = found.is_empty().then(|| {
            div().px(px(10.)).text_size(px(12.)).text_color(p.ink_faint).child("Nothing matches what you typed.")
        });
        let prompt =
            open.text.is_empty().then(|| div().text_color(p.ink_faint).child("Type what to do, or the name of a task"));
        Some(
            div()
                .id("spotlight-box")
                .debug_selector(|| "spotlight-box".to_string())
                .flex()
                .flex_col()
                .gap(px(8.))
                .w(px(620.))
                .px(px(16.))
                .py(px(14.))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .debug_selector(|| "spotlight-input".to_string())
                        .flex()
                        .items_center()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .text_size(px(14.))
                        .text_color(p.ink)
                        .child(SharedString::from(open.text.clone()))
                        .child(div().w(px(7.)).h(px(16.)).mr(px(6.)).bg(p.accent_lt))
                        .children(prompt),
                )
                .child(div().truncate().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(about)))
                // The list keeps its height, so the box does not jump as the matches change.
                .child(div().flex().flex_col().h(px(26. * SHOWN as f32)).children(rows).children(nothing))
                .child(
                    div()
                        .flex()
                        .text_size(px(11.))
                        .text_color(p.ink_faint)
                        .child("\u{21b5} run  \u{b7}  \u{2191}\u{2193} move  \u{b7}  esc close")
                        .child(div().flex_1())
                        .children((more > 0).then(|| SharedString::from(format!("{more} more")))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ref;

    fn labels(found: &[Entry]) -> Vec<&str> {
        found.iter().map(|entry| entry.label.as_str()).collect()
    }

    #[test]
    fn the_task_at_hand_comes_first_then_the_board_then_tasks_by_name() {
        let pr = Ref {
            label: "o/r#7".into(),
            url: Some("https://github.com/o/r/pull/7".into()),
            state: Some("open".into()),
            ..Ref::default()
        };
        let t = Task { id: "t-o-r-7".into(), title: "fix the copy button".into(), prs: vec![pr], ..Task::default() };
        let other = Task { id: "t-o-r-8".into(), title: "copy edits".into(), ..Task::default() };
        let board = vec![("Reload".to_string(), Command::Reload), ("Show Inbox".to_string(), Command::Inbox)];
        let tasks = [&t, &other];

        let all = entries(Some(&t), true, &board, &tasks, "");
        assert_eq!(all[0].run, Do::Task("t-o-r-7".into(), menu::Action::Open("https://github.com/o/r/pull/7".into())));
        assert!(labels(&all).contains(&"Reload"));
        assert!(!all.iter().any(|entry| matches!(entry.run, Do::Go(_))), "with nothing typed no task is offered");

        let copy = entries(Some(&t), true, &board, &tasks, "copy");
        assert_eq!(labels(&copy), ["copy task id", "copy link", "copy edits", "fix the copy button"]);
        assert_eq!(copy[2].run, Do::Go("t-o-r-8".into()));

        assert_eq!(
            labels(&entries(None, true, &board, &tasks, "inbox show")),
            ["Show Inbox"],
            "words match in any order"
        );
        assert_eq!(
            labels(&entries(None, true, &board, &tasks, "T-O-R-8")),
            ["copy edits"],
            "a task is found by its id"
        );
        assert!(entries(None, true, &board, &tasks, "nothing like it").is_empty());
    }
}

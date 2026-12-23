//! The command palette: type to find something to do, and enter does it.
//!
//! It offers what the card menu offers for the task at hand, then the menu
//! bar's commands, then the tasks whose name matches what is typed. A link
//! or an id that a provider knows gets rows of its own, for the task that
//! holds it or for making one.

use gpui::assets::IconName;
use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use skbd_ops::edit::{self, New, NewTask};

use crate::card::MONO;
use crate::menubar::{self, Command};
use crate::model::Task;
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli, menu};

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
    /// How each provider writes its links and ids.
    pub links: skbd_ops::Links,
}

/// What the text names when all of it is a link or an id that a provider knows.
pub struct Linked<'a> {
    /// The link or the id as typed, which is what making a task takes.
    pub typed: String,
    /// How its provider writes it, such as `o/r#7`.
    pub label: String,
    /// An issue or a ticket, which an agent can work.
    pub work: bool,
    /// A pull request, or a number on GitHub that may be one.
    pub review: bool,
    pub holders: Vec<&'a Task>,
}

impl<'a> Linked<'a> {
    pub fn of(links: &skbd_ops::Links, typed: &str, tasks: &[&'a Task]) -> Option<Self> {
        let typed = typed.trim();
        let named = links.named(typed)?;
        let holds = |t: &&&Task| {
            let mut refs = t.issues.iter().chain(&t.prs);
            refs.any(|r| format!("{}:{}", r.provider, r.label).eq_ignore_ascii_case(&named.r#ref))
        };
        Some(Linked {
            typed: typed.to_string(),
            label: named.bare().to_string(),
            work: !named.is_pr(),
            review: named.is_pr() || (named.is_github() && !typed.starts_with("http")),
            holders: tasks.iter().filter(holds).copied().collect(),
        })
    }
}

/// What a row does.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// One of the card menu's actions, on the task at hand.
    Task(String, menu::Action),
    Board(Command),
    /// Open a task.
    Go(String),
    /// Make a task for a link and start an agent on it.
    Work(String),
    /// Queue a review of a pull request, which makes its task.
    Review(String),
    /// Make a task for a link.
    Track(String),
    /// Open a link in the browser.
    Browse(String),
}

impl Do {
    fn icon(&self) -> IconName {
        match self {
            Self::Task(_, action) => action.icon(),
            Self::Board(command) => command.icon(),
            Self::Go(_) => IconName::Info,
            Self::Work(_) => IconName::Play,
            Self::Review(_) => IconName::Bot,
            Self::Track(_) => IconName::Plus,
            Self::Browse(_) => IconName::ExternalLink,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub label: String,
    /// What the row acts on, or the key that does the same, shown dimmed beside it.
    pub on: String,
    pub run: Do,
}

/// Whether every word typed is somewhere in the label, in any order.
fn matches(label: &str, typed: &str) -> bool {
    let label = label.to_lowercase();
    typed.to_lowercase().split_whitespace().all(|word| label.contains(word))
}

/// The rows for a link: the tasks that hold it and what the first can do,
/// or the ways to make a task for it when none does.
pub fn link_entries(link: &Linked, can_spawn: bool) -> Vec<Entry> {
    let row = |label: &str, run: Do| Entry { label: label.to_string(), on: link.label.clone(), run };
    let mut out: Vec<Entry> = Vec::new();
    for t in &link.holders {
        let name = if t.title.is_empty() { &t.id } else { &t.title };
        out.push(Entry {
            label: format!("open {name}"),
            on: format!("holds {}", link.label),
            run: Do::Go(t.id.clone()),
        });
    }
    if let Some(t) = link.holders.first() {
        let offered = menu::items(t, can_spawn).into_iter();
        out.extend(offered.filter(|item| item.action != menu::Action::Details).map(|item| Entry {
            label: item.label,
            on: t.id.clone(),
            run: Do::Task(t.id.clone(), item.action),
        }));
    } else {
        if link.work && can_spawn {
            out.push(row("start work", Do::Work(link.typed.clone())));
        }
        if link.review && can_spawn {
            out.push(row("review", Do::Review(link.typed.clone())));
        }
        out.push(row("track as a task", Do::Track(link.typed.clone())));
    }
    if link.typed.starts_with("http") {
        out.push(row("open in browser", Do::Browse(link.typed.clone())));
    }
    out
}

/// The task that a row for `t` opens. A task merged into another has nothing
/// left of its own, so its row opens the one that took it.
fn stands_for<'a>(t: &'a Task, tasks: &[&'a Task]) -> &'a Task {
    let mut at = t;
    // A task that took one may itself have been merged since.
    for _ in 0..4 {
        let note = at.note.as_deref().filter(|_| at.status.as_deref() == Some("dismissed"));
        let into =
            note.and_then(|note| note.strip_prefix(skbd_ops::FOLD_NOTE)).and_then(|id| id.split_whitespace().next());
        let Some(next) = into.and_then(|id| tasks.iter().find(|other| other.id == id)) else { break };
        at = next;
    }
    at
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
        let offered = menu::items(t, can_spawn).into_iter().filter(|item| matches(&item.label, typed));
        add(offered
            .map(|item| {
                // The line under the box names the task. Enter runs the lit row here, so it is no key of its own.
                let on = item.hint.filter(|key| *key != "enter").unwrap_or_default().to_string();
                Entry { label: item.label, on, run: Do::Task(t.id.clone(), item.action) }
            })
            .collect());
    }
    let commands = board.iter().filter(|(label, _)| matches(label, typed));
    add(commands
        .map(|(label, run)| Entry {
            label: label.clone(),
            on: run.key().map(crate::keys::shown).unwrap_or_default(),
            run: Do::Board(run.clone()),
        })
        .collect());
    // With nothing typed, every task would match.
    if !typed.is_empty() {
        let named = tasks.iter().filter(|t| matches(&format!("{} {}", t.title, t.id), typed)).take(TASKS);
        add(named
            .map(|t| {
                let opens = stands_for(t, tasks);
                let on = if opens.id == t.id { format!("go to {}", t.id) } else { format!("merged into {}", opens.id) };
                Entry { label: t.title.clone(), on, run: Do::Go(opens.id.clone()) }
            })
            .collect());
    }
    out
}

impl BoardView {
    pub(crate) fn spotlight_entries(&self) -> Vec<Entry> {
        let Some(open) = &self.spotlight else { return Vec::new() };
        let board = menubar::commands(&menubar::menus(&menubar::Shown::of(self)));
        let lanes = crate::model::OPEN.iter().chain(&["done"]);
        let tasks: Vec<&Task> = lanes.flat_map(|lane| self.board.lane(lane)).collect();
        let task = open.task.as_deref().and_then(|id| self.shown_task(id));
        let linked = Linked::of(&open.links, &open.text, &tasks);
        let mut found = linked.map(|link| link_entries(&link, self.can_spawn)).unwrap_or_default();
        found.extend(entries(task, self.can_spawn, &board, &tasks, &open.text));
        found
    }

    /// What the line under the box says of a link that was typed.
    fn spotlight_link(&self) -> Option<String> {
        let open = self.spotlight.as_ref()?;
        let lanes = crate::model::OPEN.iter().chain(&["done"]);
        let tasks: Vec<&Task> = lanes.flat_map(|lane| self.board.lane(lane)).collect();
        let link = Linked::of(&open.links, &open.text, &tasks)?;
        Some(match link.holders.as_slice() {
            [] => format!("No task on the board holds {}.", link.label),
            [t] => format!("{} is held by {}", link.label, t.id),
            many => format!("{} is held by {} tasks", link.label, many.len()),
        })
    }

    /// Make the task for a link, or find the one that holds it, and open it.
    /// With `work`, an agent starts on it.
    fn track_link(&mut self, typed: String, work: bool, cx: &mut Context<Self>) {
        let token = self.linear_token.clone();
        cx.spawn(async move |this, cx| {
            let job = async move {
                let made = cli::run(|ops| edit::new(ops, &New { url: typed, ..New::default() }));
                // A task made from a link is only a number until it is read.
                if let Ok(NewTask::Created { id, .. }) = &made
                    && let Err(err) = cli::scan(Some(id), token.as_deref())
                {
                    cli::log("action", &format!("{id} was made and could not be read yet: {err:#}"));
                }
                (made, cli::board())
            };
            let (made, loaded) = cx.background_executor().spawn(job).await;
            this.update(cx, |view, cx| {
                let made = match made {
                    Ok(made) => made,
                    Err(failure) => return view.fail("", failure, cx),
                };
                let fresh = matches!(made, NewTask::Created { .. });
                let (NewTask::Held { id, .. } | NewTask::Created { id, .. }) = made;
                cli::log(
                    "action",
                    &format!("{id} {} a link from the palette", if fresh { "was made for" } else { "holds" }),
                );
                view.take(loaded, cx);
                if view.task(&id).is_none() {
                    return view.say(format!("{id} holds it, and it is not on the board"), cx);
                }
                view.audio.play("act");
                view.selected = Some(id.clone());
                if work {
                    view.spawn_agent(&id, "work", cx);
                } else {
                    view.open_detail(&id, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn open_spotlight(&mut self, cx: &mut Context<Self>) {
        let showing = self.detail.clone().or_else(|| self.inbox_at.clone().filter(|_| self.inbox));
        let task = showing.or_else(|| self.selected_task().map(|t| t.id.clone()));
        self.menu = None;
        self.spotlight = Some(Spotlight { task, text: String::new(), at: 0, links: skbd_ops::Links::load() });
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
            Do::Work(typed) => self.track_link(typed, true, cx),
            Do::Review(typed) => self.queue_reviews(vec![typed], cx),
            Do::Track(typed) => self.track_link(typed, false, cx),
            Do::Browse(url) => cx.open_url(&url),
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
            "k" if crate::keys::held(&mods) => self.spotlight = None,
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
                if crate::keys::held(&mods) || mods.alt {
                    open.text.clear();
                } else {
                    open.text.pop();
                }
                open.at = 0;
            }
            "v" if crate::keys::held(&mods) => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    open.text.push_str(pasted.lines().next().unwrap_or_default().trim());
                    open.at = 0;
                }
            }
            _ if crate::keys::types(&mods) => {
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
                .child(div().flex_none().opacity(0.7).child(crate::kit::sign(entry.run.icon(), 13.)))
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
        let about = match (self.spotlight_link(), open.task.as_deref().and_then(|id| self.shown_task(id))) {
            (Some(link), _) => Some(link),
            (None, Some(t)) => Some(format!("{}  \u{b7}  {}", t.title, t.id)),
            (None, None) => None,
        };
        let nothing =
            found.is_empty().then(|| div().px(px(10.)).text_size(px(12.)).text_color(p.ink_faint).child("no matches"));
        let prompt = open
            .text
            .is_empty()
            .then(|| div().text_color(p.ink_faint).child("search tasks and commands, or paste a link"));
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
                .children(about.map(|about| {
                    div().truncate().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(about))
                }))
                // The list keeps its height, so the box does not jump as the matches change.
                .child(div().flex().flex_col().h(px(26. * SHOWN as f32)).children(rows).children(nothing))
                .children((more > 0).then(|| {
                    div()
                        .px(px(10.))
                        .text_size(px(11.))
                        .text_color(p.ink_faint)
                        .child(SharedString::from(format!("{more} more")))
                }))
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
        let board = vec![
            ("Reload".to_string(), Command::Reload),
            ("Show Inbox".to_string(), Command::Inbox),
            ("Show Review Board".to_string(), Command::Reviews),
        ];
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

    #[test]
    fn a_task_merged_into_another_opens_the_one_that_took_it() {
        let gone = |id: &str, into: &str| Task {
            id: id.into(),
            title: format!("old {id}"),
            status: Some("dismissed".into()),
            note: Some(format!("merged into {into}")),
            ..Task::default()
        };
        let (first, second) = (gone("t-a", "t-b"), gone("t-b", "t-c"));
        let kept = Task { id: "t-c".into(), title: "the fix".into(), ..Task::default() };
        // A task dismissed by hand keeps its own row, whatever its note says.
        let closed = Task { note: Some("not planned".into()), ..gone("t-d", "") };
        let lost = gone("t-e", "t-nowhere");
        let tasks = [&first, &second, &kept, &closed, &lost];

        let found = entries(None, true, &[], &tasks, "old");
        let rows: Vec<_> = found.iter().map(|entry| (entry.label.as_str(), entry.on.as_str(), &entry.run)).collect();
        let go = |id: &str| Do::Go(id.into());
        assert_eq!(
            rows,
            [
                ("old t-a", "merged into t-c", &go("t-c")),
                ("old t-b", "merged into t-c", &go("t-c")),
                ("old t-d", "go to t-d", &go("t-d")),
                ("old t-e", "go to t-e", &go("t-e")),
            ]
        );
    }

    #[test]
    fn a_link_offers_the_task_that_holds_it_or_the_ways_to_make_one() {
        let t = Task { id: "t-o-r-7".into(), title: "fix the copy button".into(), ..Task::default() };
        let link = |typed: &str, work, review, holders| Linked {
            typed: typed.into(),
            label: "o/r#7".into(),
            work,
            review,
            holders,
        };

        let held = link_entries(&link("https://github.com/o/r/issues/7", true, false, vec![&t]), true);
        assert_eq!(held[0].run, Do::Go("t-o-r-7".into()));
        assert_eq!(held[0].label, "open fix the copy button");
        assert!(held.iter().any(|entry| entry.run == Do::Task("t-o-r-7".into(), menu::Action::Refetch)));
        assert!(!held.iter().any(|entry| matches!(entry.run, Do::Work(_) | Do::Track(_))));
        assert_eq!(held.last().unwrap().run, Do::Browse("https://github.com/o/r/issues/7".into()));

        let issue = link_entries(&link("https://github.com/o/r/issues/7", true, false, vec![]), true);
        assert_eq!(labels(&issue), ["start work", "track as a task", "open in browser"]);
        let pr = link_entries(&link("https://github.com/o/r/pull/7", false, true, vec![]), true);
        assert_eq!(labels(&pr), ["review", "track as a task", "open in browser"]);
        // A bare number on GitHub may be either, and an id is no link to open.
        let bare = link_entries(&link("o/r#7", true, true, vec![]), true);
        assert_eq!(labels(&bare), ["start work", "review", "track as a task"]);
        // With agents off, a task can still be made.
        assert_eq!(labels(&link_entries(&link("o/r#7", true, true, vec![]), false)), ["track as a task"]);
    }
}

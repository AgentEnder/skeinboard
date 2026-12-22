//! Asking which repos a task's work needs before "work it" starts an agent,
//! which other tasks to settle in the same PR, and what else the agent should
//! know. Repos and tasks are found by typing. Each repo picked gets a worktree,
//! and the agent starts in the first. Each task picked is merged into this one.
//! What is written under them goes into the agent's brief.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::card::MONO;
use crate::field::Field;
use crate::field::{self, Typed};
use crate::model::{COLUMNS, Task};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, menu};

/// The matches shown at once.
const SHOWN: usize = 6;

/// The box of the dialog that has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Repos,
    Related,
    Say,
}

/// Picking from a list by typing.
#[derive(Default)]
pub struct Finder {
    /// What is picked: repos as `owner/repo`, or task ids.
    pub picked: Vec<String>,
    /// What is typed to find another.
    pub text: String,
    /// The match that enter picks. With none, enter starts the work.
    pub at: Option<usize>,
}

/// A match on offer.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// What is picked with it.
    pub key: String,
    /// What its row says first, such as `o/r#12`.
    pub name: String,
    /// The title of a task.
    pub title: String,
}

/// The open "work it" dialog.
pub struct WorkIn {
    pub id: String,
    /// The repo of the task's issue. Its worktree is always made.
    pub own: Option<String>,
    /// The repos picked for a worktree, the task's own first.
    pub repos: Finder,
    /// The tasks merged into this one when the work starts.
    pub related: Finder,
    /// Instructions for the agent, added to its brief.
    pub say: Field,
    pub on: On,
}

impl On {
    fn after(self) -> Self {
        match self {
            On::Repos => On::Related,
            On::Related => On::Say,
            On::Say => On::Repos,
        }
    }

    fn before(self) -> Self {
        self.after().after()
    }
}

impl WorkIn {
    /// The list the keyboard is picking from, when it is in one.
    fn finder(&mut self) -> Option<&mut Finder> {
        match self.on {
            On::Repos => Some(&mut self.repos),
            On::Related => Some(&mut self.related),
            On::Say => None,
        }
    }
}

impl Finder {
    /// The repos that match what is typed and are not picked yet. A name that
    /// starts with it comes first, and an `owner/repo` typed in full is
    /// offered even when no checkout of it is known.
    pub fn repos(&self, known: &[String]) -> Vec<Found> {
        let typed = self.text.trim().to_lowercase();
        let free = |repo: &&String| !self.picked.iter().any(|picked| picked.eq_ignore_ascii_case(repo));
        let name = |repo: &str| repo.split('/').nth(1).unwrap_or(repo).to_lowercase();
        let mut found: Vec<String> =
            known.iter().filter(free).filter(|repo| repo.to_lowercase().contains(&typed)).cloned().collect();
        found.sort_by_key(|repo| !name(repo).starts_with(&typed));
        let mut parts = typed.split('/');
        let whole = matches!((parts.next(), parts.next(), parts.next()), (Some(o), Some(r), None) if !o.is_empty() && !r.is_empty());
        let typed_out = self.text.trim().to_string();
        if whole && free(&&typed_out) && !found.iter().any(|repo| repo.eq_ignore_ascii_case(&typed_out)) {
            found.push(typed_out);
        }
        found.into_iter().map(|repo| Found { key: repo.clone(), name: repo, title: String::new() }).collect()
    }

    /// The tasks that have every typed word in their title or a link's name.
    /// Those that share a repo or a project with the task being started come first.
    pub fn tasks(&self, lead: &Task, open: &[&Task]) -> Vec<Found> {
        let typed = self.text.to_lowercase();
        let near = |t: &Task| {
            let repo = own_repo(t).is_some_and(|repo| own_repo(lead).as_ref() == Some(&repo));
            repo || t.projects.iter().any(|project| lead.projects.contains(project))
        };
        let mut found: Vec<&&Task> = open
            .iter()
            .filter(|t| t.id != lead.id && !self.picked.contains(&t.id))
            .filter(|t| {
                let names: Vec<&str> = t.issues.iter().map(|r| r.label.as_str()).collect();
                let text = format!("{} {}", t.title, names.join(" ")).to_lowercase();
                typed.split_whitespace().all(|word| text.contains(word))
            })
            .collect();
        found.sort_by_key(|t| !near(t));
        found.into_iter().map(|t| Found { key: t.id.clone(), name: name_of(t), title: t.title.clone() }).collect()
    }

    /// The rows on screen and the index of the first, kept around the highlight.
    fn window(&self, found: usize) -> (usize, usize) {
        let first = (self.at.unwrap_or(0) + 1).saturating_sub(SHOWN);
        (first, found.min(first + SHOWN))
    }

    /// Put the highlight on the first match of what was just typed.
    fn typed(&mut self, found: usize) {
        self.at = (found > 0 && !self.text.trim().is_empty()).then_some(0);
    }
}

/// What a task is called in the dialog: its first issue or ticket, or its id.
fn name_of(t: &Task) -> String {
    t.issues.first().map_or_else(|| t.id.clone(), |r| r.label.clone())
}

/// Whether nobody has started on an issue or a ticket. Only then can it be
/// started with repos and tasks picked for it, or be merged into another.
pub fn unstarted(t: &Task) -> bool {
    let fresh = t.worktree.is_none() && t.herdr().is_none() && !menu::resumable(t);
    fresh && !t.issues.is_empty() && matches!(t.job.as_str(), "issue" | "ticket")
}

/// `owner/repo` from a GitHub link.
fn repo_of(url: &str) -> Option<String> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !repo.is_empty()).then(|| format!("{owner}/{repo}"))
}

/// The repo the task's first GitHub issue or PR is in.
fn own_repo(t: &Task) -> Option<String> {
    t.issues.iter().chain(&t.prs).filter(|r| r.provider == "github").find_map(|r| repo_of(r.url.as_deref()?))
}

impl BoardView {
    /// Whether "work it" on this task asks for its repos first. It does when
    /// the work is about to start for the first time.
    pub fn asks_repos(&self, id: &str) -> bool {
        self.can_spawn && self.shown_task(id).is_some_and(unstarted)
    }

    /// What the box with the keyboard offers for what is typed in it.
    pub fn work_in_matches(&self) -> Vec<Found> {
        let Some(ask) = &self.working_in else { return Vec::new() };
        match (ask.on, self.shown_task(&ask.id)) {
            (On::Repos, _) => ask.repos.repos(&self.board.repos),
            (On::Related, Some(lead)) => {
                let open = COLUMNS.iter().flat_map(|lane| self.board.lane(lane));
                let open: Vec<&Task> = open.filter(|t| unstarted(t) && !self.starting.contains_key(&t.id)).collect();
                ask.related.tasks(lead, &open)
            }
            _ => Vec::new(),
        }
    }

    pub fn open_work_in(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.shown_task(id) else { return };
        let own = own_repo(t);
        // A ticket names no repo, so the usual one is offered.
        let usual = self.board.default_repo.clone().filter(|repo| self.board.repos.contains(repo));
        let picked = own.clone().or(usual).into_iter().collect();
        self.working_in = Some(WorkIn {
            id: t.id.clone(),
            own,
            repos: Finder { picked, ..Finder::default() },
            related: Finder::default(),
            say: Field::default(),
            on: On::Repos,
        });
        self.audio.play("press");
        cx.notify();
    }

    /// Pick what a row names, and go back to an empty box.
    fn pick_work_in(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(finder) = self.working_in.as_mut().and_then(WorkIn::finder) else { return };
        if !finder.picked.iter().any(|picked| picked.eq_ignore_ascii_case(key)) {
            finder.picked.push(key.to_string());
        }
        finder.text.clear();
        finder.at = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Take a pick back. The task's own repo stays.
    fn drop_work_in(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(ask) = self.working_in.as_mut() else { return };
        if ask.own.as_deref() != Some(key) {
            ask.repos.picked.retain(|picked| picked != key);
            ask.related.picked.retain(|picked| picked != key);
            self.audio.play("press");
        }
        cx.notify();
    }

    pub fn work_in_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let found = self.work_in_matches();
        let Some(ask) = self.working_in.as_mut() else { return };
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if stroke.key == "tab" && mods.shift {
            ask.on = ask.on.before();
            return cx.notify();
        }
        let next = ask.on.after();
        let Some(finder) = ask.finder() else {
            if stroke.key == "tab" {
                ask.on = next;
                return cx.notify();
            }
            match field::key(event) {
                Typed::Cancel => self.working_in = None,
                Typed::Submit => return self.start_work_in(cx),
                Typed::Edited => {}
            }
            return cx.notify();
        };
        let last = found.len().checked_sub(1);
        let mut edited = false;
        match stroke.key.as_str() {
            "escape" => self.working_in = None,
            "enter" if crate::keys::held(&mods) => return self.start_work_in(cx),
            "enter" | "tab" => match finder.at.and_then(|at| found.get(at)) {
                Some(row) => return self.pick_work_in(&row.key, cx),
                None if stroke.key == "enter" && finder.text.trim().is_empty() => return self.start_work_in(cx),
                // Tab with no match to take moves on to the next box.
                None if stroke.key == "tab" => ask.on = next,
                None => {}
            },
            "down" => finder.at = last.map(|last| finder.at.map_or(0, |at| (at + 1).min(last))),
            "up" => finder.at = finder.at.and_then(|at| at.checked_sub(1)),
            "n" if mods.control => finder.at = last.map(|last| finder.at.map_or(0, |at| (at + 1).min(last))),
            "p" if mods.control => finder.at = finder.at.and_then(|at| at.checked_sub(1)),
            // With nothing typed, backspace takes the last pick back.
            "backspace" if finder.text.is_empty() => {
                if let Some(key) = finder.picked.last().cloned() {
                    return self.drop_work_in(&key, cx);
                }
            }
            "backspace" => {
                if crate::keys::held(&mods) || mods.alt {
                    finder.text.clear();
                } else {
                    finder.text.pop();
                }
                edited = true;
            }
            "v" if crate::keys::held(&mods) => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    finder.text = pasted.trim().to_string();
                    edited = true;
                }
            }
            _ if crate::keys::types(&mods) => {
                if let Some(key_char) = &stroke.key_char {
                    finder.text.push_str(key_char);
                    edited = true;
                }
            }
            _ => {}
        }
        if edited {
            let found = self.work_in_matches().len();
            if let Some(finder) = self.working_in.as_mut().and_then(WorkIn::finder) {
                finder.typed(found);
            }
        }
        cx.notify();
    }

    pub fn start_work_in(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.working_in.take() else { return };
        self.chosen.clear();
        let say = Some(ask.say.text().trim().to_string()).filter(|say| !say.is_empty());
        self.start_work_with(&ask.id, say, ask.repos.picked, ask.related.picked, cx);
    }

    /// A press that gives a box the keyboard.
    fn work_in_focus(
        &self,
        on: On,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
        cx.listener(move |view, _: &gpui::MouseDownEvent, _, cx| {
            if let Some(ask) = view.working_in.as_mut() {
                ask.on = on;
            }
            cx.notify();
        })
    }

    /// A box that is typed into to pick repos or tasks, with its matches under it while it has the keyboard.
    fn work_in_finder(&self, ask: &WorkIn, on: On, found: &[Found], cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let (finder, label, name) = match on {
            On::Related => (&ask.related, "related tasks", "related"),
            _ => (&ask.repos, "repos", "input"),
        };
        let active = ask.on == on;
        let focus = self.work_in_focus(on, cx);
        let faint = |text: String| div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(text));
        let picked = finder.picked.iter().map(|key| {
            let own = on == On::Repos && ask.own.as_ref() == Some(key);
            let shown = match on {
                On::Related => self.shown_task(key).map_or_else(|| key.clone(), name_of),
                _ => key.clone(),
            };
            let taken = key.clone();
            let label = if own { shown } else { format!("{shown}  \u{00d7}") };
            self.repo_chip(format!("work-in-picked-{key}"), &label, true).on_click(cx.listener(
                move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.drop_work_in(&taken, cx);
                },
            ))
        });
        let (first, end) = if active { finder.window(found.len()) } else { (0, 0) };
        let rows = found.iter().enumerate().take(end).skip(first).map(|(at, row)| {
            let lit = finder.at == Some(at);
            let (id, taken) = (format!("work-in-match-{}", row.key), row.key.clone());
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .flex()
                .gap(px(10.))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(if lit { mix(p.accent, CLEAR, 0.22) } else { CLEAR })
                .text_size(px(12.))
                .text_color(if lit { p.ink } else { p.ink_dim })
                .cursor_pointer()
                .hover(move |row| row.text_color(p.ink))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.pick_work_in(&taken, cx);
                }))
                .child(div().flex_none().font_family(MONO).child(SharedString::from(row.name.clone())))
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(row.title.clone())))
        });
        let more = found.len().saturating_sub(end);
        let nothing = match on {
            _ if !active || !found.is_empty() => None,
            On::Related if finder.text.trim().is_empty() => Some("no other task is waiting to start"),
            On::Related => Some("no match"),
            _ if finder.text.trim().is_empty() => None,
            _ => Some("no match; type owner/repo in full"),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(faint(label.to_string()))
            .child(
                div()
                    .debug_selector(move || format!("work-in-{name}"))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(34.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if active { p.accent } else { p.line })
                    .bg(gpui::Rgba { a: 0.35, ..BLACK })
                    .on_mouse_down(gpui::MouseButton::Left, focus)
                    .children(picked)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .child(SharedString::from(finder.text.clone()))
                            .children(active.then(|| div().w(px(7.)).h(px(15.)).bg(p.accent_lt))),
                    )
                    .children(
                        (!active && finder.picked.is_empty() && finder.text.is_empty()).then(|| {
                            div().font_family(MONO).text_size(px(12.)).text_color(p.ink_faint).child("optional")
                        }),
                    ),
            )
            .children(active.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .min_h(px(26.))
                    .children(rows)
                    .children((more > 0).then(|| faint(format!("{more} more")).px(px(10.))))
                    .children(nothing.map(|text| faint(text.to_string()).px(px(10.))))
            }))
    }

    pub fn work_in_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.working_in.as_ref()?;
        let p = self.palette;
        let lines = ask.say.lines("work-in-say");
        let title = self.task(&ask.id).map(|t| t.title.clone()).unwrap_or_default();
        let found = self.work_in_matches();
        let note = match (ask.repos.picked.first(), ask.repos.picked.len()) {
            (None, _) => {
                let usual = self.board.default_repo.as_deref().unwrap_or("the default repo");
                Some(format!("The agent starts in the main checkout of {usual}."))
            }
            (Some(_), 1) => None,
            (Some(first), _) => Some(format!("The agent starts in {first}.")),
        };
        let merging = match ask.related.picked.len() {
            0 => None,
            1 => Some("1 task merges into this one, for one PR.".to_string()),
            n => Some(format!("{n} tasks merge into this one, for one PR.")),
        };
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.working_in = None;
            cx.notify();
        };
        let unsaid = ask.say.is_empty() && ask.on != On::Say;
        Some(
            div()
                .id("work-in-box")
                .debug_selector(|| "work-in-box".to_string())
                .flex()
                .flex_col()
                .gap(px(10.))
                .w(px(560.))
                .px(px(22.))
                .py(px(18.))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(crate::card::lettering("work it".to_string(), 13., &p))
                .child(div().text_size(px(12.)).text_color(p.ink_dim).child(SharedString::from(title)))
                .child(self.work_in_finder(ask, On::Repos, &found, cx))
                .child(self.work_in_finder(ask, On::Related, &found, cx))
                .child(div().text_size(px(11.)).text_color(p.ink_faint).child("instructions"))
                .child(
                    div()
                        .id("work-in-say")
                        .debug_selector(|| "work-in-say".to_string())
                        .px(px(10.))
                        .py(px(8.))
                        .min_h(px(64.))
                        .max_h(px(220.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(if ask.on == On::Say { p.accent } else { p.line })
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(p.ink)
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .overflow_y_scroll()
                        .on_mouse_down(gpui::MouseButton::Left, self.work_in_focus(On::Say, cx))
                        .children(if unsaid {
                            vec![div().text_color(p.ink_faint).child("optional").into_any_element()]
                        } else {
                            lines
                        }),
                )
                .children(
                    note.into_iter()
                        .chain(merging)
                        .map(|note| div().text_size(px(12.)).text_color(p.ink_faint).child(SharedString::from(note))),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            self.button("work-in-cancel", "cancel  esc")
                                .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                        )
                        .child(
                            self.gold("work-in-go", crate::keys::shown("start  \u{2318}\u{21b5}"))
                                .on_click(cx.listener(|view, _, _, cx| view.start_work_in(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ref;

    fn finder(text: &str, picked: &[&str]) -> Finder {
        Finder { picked: picked.iter().map(|r| r.to_string()).collect(), text: text.into(), at: None }
    }

    fn keys(found: Vec<Found>) -> Vec<String> {
        found.into_iter().map(|row| row.key).collect()
    }

    #[test]
    fn what_is_typed_finds_repos_by_any_part_of_their_name() {
        let known: Vec<String> = ["nrwl/nx", "acme/api", "nrwl/nx-console", "o/my-nx"].map(String::from).to_vec();
        let of = |text: &str, picked: &[&str]| keys(finder(text, picked).repos(&known));
        assert_eq!(of("", &[]), known, "nothing typed lists them all");
        assert_eq!(of("nx", &[]), ["nrwl/nx", "nrwl/nx-console", "o/my-nx"], "a name it starts comes first");
        assert_eq!(of("NX", &["nrwl/nx"]), ["nrwl/nx-console", "o/my-nx"], "a picked repo is not offered");
        assert_eq!(of("o/new", &[]), ["o/new"], "a whole owner/repo is offered as typed");
        assert_eq!(of("zzz", &[]), Vec::<String>::new());
    }

    #[test]
    fn tasks_are_found_by_title_or_link_and_the_nearest_come_first() {
        let task = |id: &str, repo: &str, n: u32, title: &str| Task {
            id: id.into(),
            title: title.into(),
            issues: vec![Ref {
                provider: "github".into(),
                label: format!("{repo}#{n}"),
                url: Some(format!("https://github.com/{repo}/issues/{n}")),
                ..Ref::default()
            }],
            ..Task::default()
        };
        let lead = task("lead", "o/web", 1, "Login fails");
        let (api, web) = (task("api", "o/api", 2, "Login is slow"), task("web", "o/web", 3, "Logout loops"));
        let open = [&lead, &api, &web];
        let of = |text: &str, picked: &[&str]| keys(finder(text, picked).tasks(&lead, &open));
        assert_eq!(of("", &[]), ["web", "api"], "its own repo first, and never itself");
        assert_eq!(of("slow login", &[]), ["api"], "words in any order");
        assert_eq!(of("web#3", &[]), ["web"]);
        assert_eq!(of("", &["web"]), ["api"], "a picked task is not offered");
    }
}

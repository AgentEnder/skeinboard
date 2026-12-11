//! Asking which repos a task's work needs before "work it" starts an agent,
//! and what else the agent should know. Repos are found by typing. Each one
//! picked gets a worktree, and the agent starts in the first. What is written
//! under them goes into the agent's brief.

use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::card::MONO;
use crate::draft::Draft;
use crate::model::Task;
use crate::textbox::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, menu};

/// The matches shown at once.
const SHOWN: usize = 6;

/// The open "work it" dialog.
pub struct WorkIn {
    pub id: String,
    /// The repo of the task's issue. Its worktree is always made.
    pub own: Option<String>,
    /// The repos picked for a worktree, the task's own first.
    pub repos: Vec<String>,
    /// What is typed to find a repo.
    pub text: String,
    /// The match that enter picks. With none, enter starts the work.
    pub at: Option<usize>,
    /// Instructions for the agent, added to its brief.
    pub say: Draft,
    /// The instructions have the keyboard, and not the repos.
    pub saying: bool,
}

impl WorkIn {
    /// The repos that match what is typed and are not picked yet. A name that
    /// starts with it comes first, and an `owner/repo` typed in full is
    /// offered even when no checkout of it is known.
    pub fn matches(&self, known: &[String]) -> Vec<String> {
        let typed = self.text.trim().to_lowercase();
        let free = |repo: &&String| !self.repos.iter().any(|picked| picked.eq_ignore_ascii_case(repo));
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
        found
    }

    /// The rows on screen and the index of the first, kept around the highlight.
    fn window(&self, found: usize) -> (usize, usize) {
        let first = (self.at.unwrap_or(0) + 1).saturating_sub(SHOWN);
        (first, found.min(first + SHOWN))
    }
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
        let Some(t) = self.task(id) else { return false };
        let fresh = t.worktree.is_none() && t.herdr().is_none() && !menu::resumable(t);
        self.can_spawn && fresh && matches!(t.job.as_str(), "issue" | "ticket")
    }

    pub fn open_work_in(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.task(id) else { return };
        let own = own_repo(t);
        // A ticket names no repo, so the usual one is offered.
        let usual = self.board.default_repo.clone().filter(|repo| self.board.repos.contains(repo));
        let repos = own.clone().or(usual).into_iter().collect();
        self.working_in = Some(WorkIn {
            id: t.id.clone(),
            own,
            repos,
            text: String::new(),
            at: None,
            say: Draft::default(),
            saying: false,
        });
        self.audio.play("press");
        cx.notify();
    }

    /// Pick the repo a row names, and go back to an empty box.
    fn pick_work_in(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(ask) = self.working_in.as_mut() else { return };
        if !ask.repos.iter().any(|picked| picked.eq_ignore_ascii_case(repo)) {
            ask.repos.push(repo.to_string());
        }
        ask.text.clear();
        ask.at = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Take a picked repo back. The task's own stays.
    fn drop_work_in(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(ask) = self.working_in.as_mut() else { return };
        if ask.own.as_deref() != Some(repo) {
            ask.repos.retain(|picked| picked != repo);
            self.audio.play("press");
        }
        cx.notify();
    }

    pub fn work_in_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let known = self.board.repos.clone();
        let Some(ask) = self.working_in.as_mut() else { return };
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if ask.saying {
            if stroke.key == "tab" {
                ask.saying = false;
                return cx.notify();
            }
            match textbox::key(&mut ask.say, event, cx) {
                Typed::Cancel => self.working_in = None,
                Typed::Submit => return self.start_work_in(cx),
                Typed::Edited => {}
            }
            return cx.notify();
        }
        let found = ask.matches(&known);
        let last = found.len().checked_sub(1);
        let typed = |ask: &mut WorkIn, found: usize| ask.at = (found > 0 && !ask.text.trim().is_empty()).then_some(0);
        match stroke.key.as_str() {
            "escape" => self.working_in = None,
            "enter" if mods.platform => return self.start_work_in(cx),
            "enter" | "tab" => match ask.at.and_then(|at| found.get(at)).cloned() {
                Some(repo) => return self.pick_work_in(&repo, cx),
                None if stroke.key == "enter" && ask.text.trim().is_empty() => return self.start_work_in(cx),
                // Tab with no match to take moves on to the instructions.
                None if stroke.key == "tab" => ask.saying = true,
                None => {}
            },
            "down" => ask.at = last.map(|last| ask.at.map_or(0, |at| (at + 1).min(last))),
            "up" => ask.at = ask.at.and_then(|at| at.checked_sub(1)),
            "n" if mods.control => ask.at = last.map(|last| ask.at.map_or(0, |at| (at + 1).min(last))),
            "p" if mods.control => ask.at = ask.at.and_then(|at| at.checked_sub(1)),
            // With nothing typed, backspace takes the last pick back.
            "backspace" if ask.text.is_empty() => {
                if let Some(repo) = ask.repos.last().cloned() {
                    return self.drop_work_in(&repo, cx);
                }
            }
            "backspace" => {
                if mods.platform || mods.alt {
                    ask.text.clear();
                } else {
                    ask.text.pop();
                }
                let found = ask.matches(&known).len();
                typed(ask, found);
            }
            "v" if mods.platform => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    ask.text = pasted.trim().to_string();
                    let found = ask.matches(&known).len();
                    typed(ask, found);
                }
            }
            _ if !mods.platform && !mods.control => {
                if let Some(key_char) = &stroke.key_char {
                    ask.text.push_str(key_char);
                    let found = ask.matches(&known).len();
                    typed(ask, found);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn start_work_in(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.working_in.take() else { return };
        let say = Some(ask.say.text().trim().to_string()).filter(|say| !say.is_empty());
        self.spawn_agent_in(&ask.id, "work", say, false, None, Some(ask.repos), cx);
    }

    pub fn work_in_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.working_in.as_ref()?;
        let p = self.palette;
        let lines = self.textbox("work-in-say", &ask.say, |view| view.working_in.as_mut().map(|ask| &mut ask.say), cx);
        let title = self.task(&ask.id).map(|t| t.title.clone()).unwrap_or_default();
        let picked = ask.repos.iter().map(|repo| {
            let own = ask.own.as_ref() == Some(repo);
            let taken = repo.clone();
            let label = if own { repo.clone() } else { format!("{repo}  \u{00d7}") };
            self.repo_chip(format!("work-in-picked-{repo}"), &label, true).on_click(cx.listener(
                move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.drop_work_in(&taken, cx);
                },
            ))
        });
        let found = ask.matches(&self.board.repos);
        let (first, end) = ask.window(found.len());
        let rows = found[first..end].iter().enumerate().map(|(offset, repo)| {
            let on = ask.at == Some(first + offset);
            let (id, taken) = (format!("work-in-match-{repo}"), repo.clone());
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(if on { mix(p.accent, CLEAR, 0.22) } else { CLEAR })
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(if on { p.ink } else { p.ink_dim })
                .cursor_pointer()
                .hover(move |row| row.text_color(p.ink))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.pick_work_in(&taken, cx);
                }))
                .child(SharedString::from(repo.clone()))
        });
        let more = found.len().saturating_sub(end);
        let hint = match (ask.at.is_some(), ask.text.trim().is_empty(), found.is_empty()) {
            _ if ask.saying => {
                "\u{21b5} new line  \u{00b7}  \u{21e5} back to the repos  \u{00b7}  \u{2318}\u{21b5} start"
            }
            (true, _, _) => "\u{21b5} add this repo  \u{00b7}  \u{2191}\u{2193} move  \u{00b7}  \u{2318}\u{21b5} start",
            (false, false, true) => "No repo matches. Type owner/repo in full to add one that is not listed.",
            (false, false, false) => "\u{2193} to a match  \u{00b7}  \u{2318}\u{21b5} start",
            (false, true, _) => {
                "Type to add a repo  \u{00b7}  \u{232b} takes the last one back  \u{00b7}  \u{21e5} instructions  \u{00b7}  \u{21b5} start"
            }
        };
        let usual = self.board.default_repo.clone().unwrap_or_else(|| "the usual repo".to_string());
        let note = match (ask.repos.first(), ask.repos.len()) {
            (None, _) => {
                format!(
                    "With no repo picked the agent starts in the main checkout of {usual} and finds the repo itself."
                )
            }
            (Some(first), 1) => format!("The agent starts in a worktree of {first}."),
            (Some(first), n) => format!(
                "The agent starts in a worktree of {first}, and the other {} on the same branch.",
                if n == 2 { "repo gets one".to_string() } else { format!("{} repos get one each", n - 1) }
            ),
        };
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.working_in = None;
            cx.notify();
        };
        let unsaid = ask.say.chars.is_empty() && !ask.saying;
        let focus = |saying: bool| {
            cx.listener(move |view, _: &gpui::MouseDownEvent, _, cx| {
                if let Some(ask) = view.working_in.as_mut() {
                    ask.saying = saying;
                }
                cx.notify();
            })
        };
        let edge = |on: bool| if on { p.accent } else { p.line };
        Some(
            div()
                .id("work-in-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                .child(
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
                        .child(div().text_size(px(11.)).text_color(p.ink_faint).child("worktrees in"))
                        .child(
                            div()
                                .debug_selector(|| "work-in-input".to_string())
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(edge(!ask.saying))
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .on_mouse_down(gpui::MouseButton::Left, focus(false))
                                .children(picked)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .font_family(MONO)
                                        .text_size(px(12.))
                                        .text_color(p.ink)
                                        .child(SharedString::from(ask.text.clone()))
                                        .children((!ask.saying).then(|| div().w(px(7.)).h(px(15.)).bg(p.accent_lt))),
                                ),
                        )
                        .child(div().flex().flex_col().min_h(px(26.)).children(rows).children((more > 0).then(|| {
                            div()
                                .px(px(10.))
                                .text_size(px(11.))
                                .text_color(p.ink_faint)
                                .child(SharedString::from(format!("{more} more")))
                        })))
                        .child(div().text_size(px(11.)).text_color(p.ink_faint).child("instructions for the agent"))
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
                                .border_color(edge(ask.saying))
                                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                                .font_family(MONO)
                                .text_size(px(12.))
                                .text_color(p.ink)
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .overflow_y_scroll()
                                .on_mouse_down(gpui::MouseButton::Left, focus(true))
                                .children(if unsaid {
                                    vec![
                                        div()
                                            .text_color(p.ink_faint)
                                            .child("Optional. Anything the task does not say, added to the brief.")
                                            .into_any_element(),
                                    ]
                                } else {
                                    lines
                                }),
                        )
                        .child(div().text_size(px(11.)).text_color(p.ink_faint).child(hint))
                        .child(div().text_size(px(12.)).text_color(p.ink_faint).child(SharedString::from(note)))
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
                                    self.gold("work-in-go", "start  \u{2318}\u{21b5}")
                                        .on_click(cx.listener(|view, _, _, cx| view.start_work_in(cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str, repos: &[&str]) -> WorkIn {
        WorkIn {
            id: "t-1".into(),
            own: None,
            repos: repos.iter().map(|r| r.to_string()).collect(),
            text: text.into(),
            at: None,
            say: Draft::default(),
            saying: false,
        }
    }

    #[test]
    fn what_is_typed_finds_repos_by_any_part_of_their_name() {
        let known: Vec<String> = ["nrwl/nx", "nrwl/ocean", "nrwl/nx-console", "o/my-nx"].map(String::from).to_vec();
        assert_eq!(ask("", &[]).matches(&known), known, "nothing typed lists them all");
        assert_eq!(
            ask("nx", &[]).matches(&known),
            ["nrwl/nx", "nrwl/nx-console", "o/my-nx"],
            "a name it starts comes first"
        );
        assert_eq!(
            ask("NX", &["nrwl/nx"]).matches(&known),
            ["nrwl/nx-console", "o/my-nx"],
            "a picked repo is not offered"
        );
        assert_eq!(ask("o/new", &[]).matches(&known), ["o/new"], "a whole owner/repo is offered as typed");
        assert_eq!(ask("zzz", &[]).matches(&known), Vec::<String>::new());
    }
}

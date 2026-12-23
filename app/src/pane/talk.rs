//! The talk about a task's changes: each comment's thread, and what was said
//! to the agent and by it outside any.

use gpui::assets::IconName;
use gpui::component::Sizable as _;
use gpui::component::input::Textarea;
use gpui::component::scroll::ScrollableElement as _;
use gpui::component::switch::Switch;
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use skbd_ops::comments::{self, Asked, By, Comment, Reply, Spot};
use skbd_ops::thread::{Entry, From};

use super::ReviewPane;
use super::mention::target;
use super::source::{Kind, Way};
use crate::card::MONO;
use crate::overlay::tip;
use crate::theme::{CLEAR, mix};
use crate::{cli, derive, kit};

/// How many messages and threads show before the earlier ones are asked for.
const MOST: usize = 40;
/// A message longer than this is cut until it is opened.
const LONG: usize = 700;

/// One line of the chat. A line that compares equal is drawn as it was.
#[derive(Clone, PartialEq)]
pub(super) enum Line {
    Empty,
    /// How many lines come before the first one shown.
    Earlier(usize),
    /// A thread by its id, and when something was last said in it.
    Thread(String, String),
    Said(Entry),
    /// A comment that is being written on a folder.
    Writing(usize),
    /// The thread that is open.
    Open(String),
}

/// The start of a long message, up to the end of a paragraph or else of a word.
fn start_of(text: &str) -> Option<&str> {
    let (cut, _) = text.char_indices().nth(LONG)?;
    let start = &text[..cut];
    let paragraph = start.rfind("\n\n").filter(|at| *at > cut / 3);
    let mut end = paragraph.or_else(|| start.rfind(char::is_whitespace)).unwrap_or(cut);
    // Half of a code span would be drawn with its backtick.
    let line = start[..end].rfind('\n').map_or(0, |at| at + 1);
    if start[line..end].matches('`').count() % 2 == 1 {
        end = line + start[line..end].rfind('`').unwrap_or_default();
    }
    Some(start[..end].trim_end()).filter(|start| !start.is_empty())
}

fn who(by: &By) -> String {
    match by {
        By::You => "you".to_string(),
        By::Agent(name) | By::Github(name) => name.clone(),
    }
}

fn first_line(text: &str) -> String {
    derive::plain_line(text)
}

impl ReviewPane {
    /// Count what a thread holds as read.
    pub(super) fn read_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.comment(id).is_some_and(Comment::unread) {
            return;
        }
        let (task, id) = (self.task.clone(), id.to_string());
        let job = move || cli::run(|ops| comments::edit(ops, &task, &id, |c| c.seen_at = Some(comments::now())));
        self.act("read", cx, job, |_, _, _| {});
    }

    /// Change one comment, and send what that leaves waiting for an agent.
    fn change(
        &mut self,
        name: String,
        id: &str,
        sends: bool,
        cx: &mut Context<Self>,
        with: impl FnOnce(&mut Comment) + Send + 'static,
    ) {
        let (task, id) = (self.task.clone(), id.to_string());
        let job = move || cli::run(|ops| comments::edit(ops, &task, &id, with));
        self.act(&name, cx, job, move |pane, (), cx| {
            if sends {
                pane.send(cx);
            }
        });
    }

    fn resolve(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let (task, id) = (self.task.clone(), id.to_string());
        self.folds.remove(&id);
        let name = format!("resolve-{id}");
        let job = move || cli::run(|ops| comments::resolve(ops, &task, &id, on));
        self.act(&name, cx, job, |_, _, _| {});
    }

    fn apply(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        let (name, id) = (format!("apply-{id}"), id.to_string());
        self.act(&name, cx, move || cli::run(|ops| comments::apply(ops, &subject, &id)), |_, _, _| {});
    }

    fn undo(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(subject) = self.on().cloned() else { return };
        let (name, id) = (format!("undo-{id}"), id.to_string());
        self.act(&name, cx, move || cli::run(|ops| comments::undo(ops, &subject, &id)), |_, _, _| {});
    }

    /// Take away a comment or a reply of the person's that nobody has seen.
    fn drop_said(&mut self, id: &str, cx: &mut Context<Self>) {
        let (task, id) = (self.task.clone(), id.to_string());
        if self.here.thread.as_deref() == Some(&id) {
            self.here.thread = None;
        }
        let name = format!("drop-{id}");
        let job = move || {
            cli::run(|ops| {
                Ok(comments::change(&ops.store.dir, &task, |book| {
                    book.comments.retain(|comment| comment.id != id);
                    for comment in &mut book.comments {
                        comment.replies.retain(|reply| reply.id != id);
                    }
                    Ok(())
                })?)
            })
        };
        self.act(&name, cx, job, |_, (), _| {});
    }

    /// Send what is typed under the talk: a reply when a thread is open, a message to the agent otherwise.
    pub(super) fn say(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let way = match self.open_one() {
            Some(comment) if comment.thread.is_some() && self.on().is_some_and(|on| on.theirs()) => Way::Hold,
            _ => Way::Ask,
        };
        self.say_to(way, window, cx);
    }

    fn say_to(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.say.read(cx).value().trim().to_string();
        if text.is_empty() || self.doing.contains("say") {
            return;
        }
        let (task, thread) = (self.task.clone(), self.open_one().map(|comment| comment.id.clone()));
        if thread.is_none() && self.agent_off() {
            return;
        }
        let asked = (way == Way::Ask).then(Asked::default);
        let words = text.clone();
        let job = move || {
            cli::run(|ops| match &thread {
                Some(id) => comments::reply(ops, &task, id, &words, asked, way == Way::Hold).map(|()| true),
                None => match skbd_ops::agents::say(ops, &task, &words, None)? {
                    skbd_ops::agents::Told::Noted { why, .. } => Err(anyhow::anyhow!("not sent, because {why}").into()),
                    _ => Ok(false),
                },
            })
        };
        // The box empties only once the words are kept somewhere else.
        let (own, say) = (window.window_handle(), self.say.clone());
        self.act("say", cx, job, move |pane, reply, cx| {
            cx.defer(move |cx| {
                own.update(cx, |_, window, cx| {
                    say.update(cx, |state, cx| {
                        if state.value().trim() == text {
                            state.set_value("", window, cx);
                        }
                    });
                })
                .ok();
            });
            if reply && way == Way::Ask {
                pane.send(cx);
            }
            pane.said_at = None;
            pane.hear_said(cx);
        });
    }

    /// The comment whose thread is open.
    fn open_one(&self) -> Option<&Comment> {
        self.comment(self.here.thread.as_deref()?)
    }

    fn spot_of(&self, id: &str) -> Option<&Spot> {
        Some(&self.reading.as_ref()?.look.as_ref()?.spots.get(id)?.1)
    }

    /// Where a comment is, by the name its file has now.
    fn place_now(&self, comment: &Comment) -> String {
        let look = self.reading.as_ref().and_then(|reading| reading.look.as_ref());
        match look.and_then(|look| look.spots.get(&comment.id)) {
            Some((path, spot)) if *path != comment.place.path => {
                let lines = match spot {
                    Spot::Same { lines } | Spot::Changed { lines } => Some(*lines),
                    Spot::Gone | Spot::File => None,
                };
                comments::place_text(&comments::Place { path: path.clone(), lines, ..comment.place.clone() })
            }
            _ => comments::place_text(&comment.place),
        }
    }

    pub(super) fn folded(&self, comment: &Comment) -> bool {
        let old = comment.resolved() || comment.thread.as_ref().is_some_and(|thread| thread.outdated);
        self.folds.get(&comment.id).copied().unwrap_or(old)
    }

    /// What a comment's state is, in chips.
    fn chips(&self, comment: &Comment) -> Vec<gpui::Div> {
        let p = self.palette;
        let mut chips = Vec::new();
        if comment.resolved() {
            chips.push(self.chip("resolved", p.ink_faint));
        }
        if comment.needs_you() {
            chips.push(self.chip("needs you", p.mine));
        }
        if comment.finding {
            let (word, color) = if comment.blocking { ("blocking", p.bad) } else { ("finding", p.review) };
            chips.push(self.chip(word, color));
        }
        if comment.addressed.is_some() && !comment.resolved() {
            chips.push(self.chip("addressed", p.good));
        }
        match self.spot_of(&comment.id) {
            Some(Spot::Changed { .. }) => chips.push(self.chip("changed since", p.mine)),
            Some(Spot::Gone) => chips.push(self.chip("not in this version", p.ink_dim)),
            _ => {}
        }
        if comment.thread.as_ref().is_some_and(|thread| thread.outdated) {
            chips.push(self.chip("outdated", p.ink_faint));
        }
        if comment.goes_out() {
            chips.push(self.chip("in review", p.accent_lt));
        } else if comment.on_github() {
            chips.push(self.chip("GitHub", p.ink_dim));
        }
        chips.extend(comment.asked.as_ref().map(|asked| self.chip(self.told(asked), p.active)));
        chips
    }

    /// Whether a message for the agent has reached it.
    fn told(&self, asked: &Asked) -> &'static str {
        match asked.sent_at {
            Some(_) => "sent to agent",
            None if self.agent_off() => "saved for agent",
            None => "waiting for agent",
        }
    }

    /// Where a reply went: to the pull request, to the agent, or nowhere yet.
    fn went(&self, comment: &Comment, reply: &Reply) -> Option<(&'static str, gpui::Rgba)> {
        let p = self.palette;
        if reply.on_github() {
            return Some(("GitHub", p.ink_dim));
        }
        if reply.in_review {
            return Some(("in review", p.accent_lt));
        }
        if let Some(asked) = &reply.asked {
            return Some((self.told(asked), p.active));
        }
        // Only a thread that others read leaves any doubt about who can see an agent's answer.
        comment.on_github().then_some(("not on GitHub", p.active))
    }

    fn when(&self, name: String, at: &str) -> AnyElement {
        div()
            .id(SharedString::from(name))
            .flex_none()
            .text_size(px(10.))
            .text_color(self.palette.ink_faint)
            .child(SharedString::from(derive::rel(Some(at), derive::now())))
            .tooltip(tip(derive::local(at)))
            .into_any_element()
    }

    /// Lines of code as they were, or as they would be.
    fn code(&self, text: &str, most: usize) -> AnyElement {
        let p = self.palette;
        let lines: Vec<&str> = text.lines().collect();
        let mut shown: Vec<String> = lines.iter().take(most).map(|line| line.to_string()).collect();
        if lines.len() > most {
            shown.push(format!("\u{2026} {} more", lines.len() - most));
        }
        div()
            .w_full()
            .overflow_hidden()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .bg(p.bg)
            .font_family(MONO)
            .text_size(px(11.))
            .text_color(p.ink_dim)
            .children(shown.into_iter().map(|line| div().whitespace_nowrap().child(SharedString::from(line))))
            .into_any_element()
    }

    /// The code a comment was written on beside the code that stands there now.
    fn then_and_now(&self, comment: &Comment) -> AnyElement {
        use similar::ChangeTag;
        let p = self.palette;
        let now = match (
            self.spot_of(&comment.id),
            self.pages.iter().find(|shown| {
                let path = self.reading.as_ref().and_then(|r| r.look.as_ref()?.spots.get(&comment.id));
                path.is_some_and(|(path, _)| *path == shown.page.path)
            }),
        ) {
            (Some(Spot::Changed { lines }), Some(shown)) => {
                comments::lines_of(shown.page.text(comment.place.side), *lines)
            }
            _ => String::new(),
        };
        let lines = comments::between(&comment.place.quote, &now).into_iter().map(|(tag, line)| {
            let (sign, color) = match tag {
                ChangeTag::Equal => (" ", p.ink_dim),
                ChangeTag::Delete => ("\u{2212}", p.bad),
                ChangeTag::Insert => ("+", p.good),
            };
            let line = format!("{sign} {}", line.trim_end_matches('\n'));
            div().whitespace_nowrap().text_color(color).child(SharedString::from(line))
        });
        div()
            .debug_selector(|| "pane-original".to_string())
            .w_full()
            .overflow_hidden()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .bg(p.bg)
            .font_family(MONO)
            .text_size(px(11.))
            .children(lines)
            .into_any_element()
    }

    /// Prose, at one size wherever it is drawn.
    pub(super) fn words(&self, id: String, text: &str, cx: &Context<Self>) -> AnyElement {
        let names = self.reading.as_ref().and_then(|reading| Some(reading.look.as_ref()?.names.clone()));
        let linked = names.and_then(|names| names.link(text)).unwrap_or_else(|| text.to_string());
        let pane = cx.weak_entity();
        let text = crate::blocks::markdown(&self.palette, id, linked, px(13.), cx)
            .on_link_click(move |address, _, _, cx| match target(address) {
                Some((path, line)) => drop(pane.update(cx, |pane, cx| {
                    // The press gave these words the keyboard, and they leave the screen.
                    pane.left_box = true;
                    pane.open_file(path, line, cx);
                })),
                None => cx.open_url(address),
            })
            .link_tooltip(|address, window, cx| {
                let about = match target(address) {
                    Some((path, Some(line))) => format!("{path}:{line}"),
                    Some((path, None)) => path.to_string(),
                    None => address.to_string(),
                };
                tip(about)(window, cx)
            });
        div().text_size(px(13.)).child(text).into_any_element()
    }

    /// A comment and its replies. `inline` is under its line in the source, where
    /// the code is already in sight.
    pub(super) fn thread_card(
        &self,
        comment: &Comment,
        inline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let id = comment.id.clone();
        let place = if inline { "at" } else { "of" };
        let folded = inline && self.folded(comment);
        let selector = format!("thread-{place}-{id}");
        let toggled = id.clone();
        let head = div()
            .id(SharedString::from(format!("head-{place}-{id}")))
            .when(inline, |head| {
                head.cursor_pointer().on_click(cx.listener(move |pane, _, _, cx| {
                    pane.folds.insert(toggled.clone(), !folded);
                    cx.notify();
                }))
            })
            .child(self.heading(
                &format!("{place}-{id}"),
                &comment.by,
                folded.then(|| first_line(&comment.text)),
                self.chips(comment).into_iter().map(IntoElement::into_any_element).collect(),
                &comment.at,
            ));
        let card = div()
            .debug_selector(move || selector)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(if self.here.thread.as_ref() == Some(&id) { mix(p.accent, CLEAR, 0.6) } else { p.line })
            .bg(p.card)
            .child(head);
        if folded {
            return card.into_any_element();
        }
        let quoted = !comment.place.quote.is_empty();
        let changed = matches!(self.spot_of(&id), Some(Spot::Changed { .. }));
        let gone = matches!(self.spot_of(&id), Some(Spot::Gone));
        let card = card
            .children((quoted && (gone || !inline)).then(|| self.code(&comment.place.quote, 10)))
            .children((changed && self.originals.contains(&id)).then(|| self.then_and_now(comment)))
            .children((!comment.text.is_empty()).then(|| self.words(format!("text-{place}-{id}"), &comment.text, cx)))
            .children(comment.suggestion.as_ref().map(|new| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_size(px(10.)).text_color(p.good).child("suggested"))
                    .child(self.code(new, 24))
            }));
        let card = card
            .children(comment.replies.iter().map(|reply| self.reply_view(comment, reply, place, cx)))
            .child(self.actions(comment, place, changed && quoted, cx))
            .children(self.writing.iter().filter(|_| inline).filter_map(|writing| {
                let on = match &writing.kind {
                    Kind::Reply(on) | Kind::Review(on) => on,
                    Kind::On(_) => return None,
                };
                (*on == id).then(|| self.writing_view(writing, window, cx))
            }));
        card.into_any_element()
    }

    /// Who said something on the left, and what there is to know about it on
    /// the right. The start of a folded thread's words goes between the two.
    fn heading(&self, name: &str, by: &By, words: Option<String>, about: Vec<AnyElement>, at: &str) -> AnyElement {
        let p = self.palette;
        let (between, right) = (format!("words-{name}"), format!("about-{name}"));
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div().flex_none().text_size(px(12.)).font_weight(FontWeight::BOLD).child(SharedString::from(who(by))),
            )
            .child(
                div()
                    .debug_selector(move || between)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(p.ink_faint)
                    .children(words.map(SharedString::from)),
            )
            .child(
                div()
                    .debug_selector(move || right)
                    .flex()
                    .flex_wrap()
                    .min_w(px(0.))
                    .items_center()
                    .justify_end()
                    .gap(px(7.))
                    .children(about)
                    .child(self.when(format!("when-{name}"), at)),
            )
            .into_any_element()
    }

    fn reply_view(&self, comment: &Comment, reply: &Reply, place: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let id = reply.id.clone();
        let github = comment.on_github();
        let private = github && !reply.on_github() && !reply.in_review;
        let unsent = reply.by == By::You
            && !reply.on_github()
            && reply.asked.as_ref().is_none_or(|asked| asked.sent_at.is_none());
        // What the agent wrote in a GitHub thread is a draft that only the person can send there.
        let drafted = (comment.thread.is_some() && matches!(reply.by, By::Agent(_))).then(|| {
            let (on, words) = (comment.id.clone(), reply.text.clone());
            self.word(&format!("draft-{place}-{id}"), (IconName::MessageSquarePlus, "add to review")).on_click(
                cx.listener(move |pane, _, window, cx| {
                    pane.write_drafted(&on, words.clone(), window, cx);
                }),
            )
        });
        let dropped = id.clone();
        let went = self.went(comment, reply).map(|(word, color)| {
            let selector = format!("went-{id}-{}", word.to_lowercase().replace(' ', "-"));
            self.chip(word, color).debug_selector(move || selector).into_any_element()
        });
        let drop = unsent.then(|| {
            self.sign(&format!("drop-{id}"), IconName::Trash)
                .tooltip(tip("delete reply"))
                .on_click(cx.listener(move |pane, _, _, cx| pane.drop_said(&dropped, cx)))
                .into_any_element()
        });
        let needs = reply.needs_you.then(|| self.chip("needs you", p.mine).into_any_element());
        let drafted = drafted.map(IntoElement::into_any_element);
        let about = [needs, went, drafted, drop].into_iter().flatten().collect();
        div()
            .debug_selector({
                let id = id.clone();
                move || format!("reply-{id}")
            })
            .flex()
            .flex_col()
            .gap(px(3.))
            .pl(px(10.))
            .border_l_2()
            .border_color(if private { p.active } else { p.line })
            .child(self.heading(&format!("{place}-{id}"), &reply.by, None, about, &reply.at))
            .child(self.words(format!("text-{place}-{id}"), &reply.text, cx))
            .into_any_element()
    }

    /// What can be done with a comment.
    fn actions(&self, comment: &Comment, place: &str, changed: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let id = comment.id.clone();
        let mut out: Vec<AnyElement> = Vec::new();
        let named = |what: &str| if place == "at" { format!("{what}-{id}") } else { format!("{what}-of-{id}") };
        let own = comment.by == By::You;
        let takes_a_push = self.on().is_some_and(|subject| subject.takes_a_push());
        if !comment.resolved() {
            let ask = if self.agent_off() { "save for agent" } else { "ask agent" };
            match &comment.asked {
                None => {
                    let on = id.clone();
                    out.push(
                        self.word(&named("ask"), (IconName::Bot, ask))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.change(format!("ask-{on}"), &on, true, cx, |c| c.asked = Some(Asked::default()));
                            }))
                            .into_any_element(),
                    );
                }
                Some(asked) if asked.sent_at.is_none() => {
                    let on = id.clone();
                    let why = asked.problem.clone().unwrap_or_else(|| "it has not been sent".to_string());
                    out.push(
                        self.word(&named("unask"), (IconName::X, "don't send"))
                            .tooltip(tip(why))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.change(format!("unask-{on}"), &on, false, cx, |c| c.asked = None);
                            }))
                            .into_any_element(),
                    );
                }
                Some(_) => {}
            }
        }
        // A thread that is on GitHub already is answered, not posted again.
        if comment.thread.is_none() && comment.posted_at.is_none() && !comment.resolved() {
            let on = id.clone();
            if comment.in_review {
                out.push(
                    self.word(&named("unhold"), (IconName::MessageSquareX, "take out of review"))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.change(format!("unhold-{on}"), &on, false, cx, |c| c.in_review = false);
                        }))
                        .into_any_element(),
                );
            }
            let label = if comment.in_review {
                (IconName::Pencil, "edit")
            } else {
                (IconName::MessageSquarePlus, "add to review")
            };
            let on = id.clone();
            out.push(
                self.word(&named("hold"), label)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        let Some(comment) = pane.comment(&on).cloned() else { return };
                        // The person's own words go in as they are. A finding's are read over first.
                        if comment.by == By::You && !comment.in_review {
                            return pane.change(format!("hold-{on}"), &on, false, cx, |c| c.in_review = true);
                        }
                        pane.folds.insert(on.clone(), false);
                        pane.write_review(&comment, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if comment.suggestion.is_some() && takes_a_push && comment.commits.is_empty() && !comment.resolved() {
            let (on, busy) = (id.clone(), self.busy());
            let word = self.word(&named("apply"), (IconName::Check, "apply"));
            out.push(if busy {
                word.text_color(p.ink_faint).tooltip(tip("an agent is working in the worktree")).into_any_element()
            } else {
                word.on_click(cx.listener(move |pane, _, _, cx| pane.apply(&on, cx))).into_any_element()
            });
        }
        for sha in &comment.commits {
            let (short, whole) = (sha.get(..8).unwrap_or(sha).to_string(), sha.clone());
            out.push(
                self.word(&named(&format!("commit-{short}")), short)
                    .font_family(MONO)
                    .text_color(p.review)
                    .on_click(cx.listener(move |pane, _, _, cx| pane.open_commit(&whole, cx)))
                    .into_any_element(),
            );
        }
        if !comment.commits.is_empty() {
            let on = id.clone();
            out.push(
                self.word(&named("undo"), (IconName::Undo2, "undo"))
                    .on_click(cx.listener(move |pane, _, _, cx| pane.undo(&on, cx)))
                    .into_any_element(),
            );
        }
        // The ones that are only an icon stand together at the end.
        let mut signs = Vec::new();
        if place == "at" && self.here.thread.as_ref() != Some(&id) {
            let on = id.clone();
            signs.push(
                self.sign(&format!("open-{id}"), IconName::MessagesSquare)
                    .tooltip(tip("open in chat"))
                    .on_click(cx.listener(move |pane, _, _, cx| pane.open_thread(&on, cx)))
                    .into_any_element(),
            );
        }
        if changed {
            let on = id.clone();
            let label = if self.originals.contains(&id) { "hide original" } else { "show original" };
            out.push(
                self.word(&named("original"), label)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        if !pane.originals.remove(&on) {
                            pane.originals.insert(on.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if let Some(url) = comment.thread.as_ref().and_then(|thread| thread.url.clone()) {
            signs.push(
                self.sign(&named("github"), IconName::Github)
                    .tooltip(tip("open on GitHub"))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element(),
            );
        }
        let sent = comment.asked.as_ref().is_some_and(|asked| asked.sent_at.is_some());
        if own && !sent && !comment.on_github() && comment.replies.is_empty() {
            let on = id.clone();
            signs.push(
                self.sign(&named("drop"), IconName::Trash)
                    .tooltip(tip("delete comment"))
                    .on_click(cx.listener(move |pane, _, _, cx| pane.drop_said(&on, cx)))
                    .into_any_element(),
            );
        }
        let resolved = comment.resolved();
        // GitHub is where a thread resolved there is opened again.
        if !resolved || comment.thread.is_none() {
            let on = id.clone();
            out.push(
                self.word(
                    &named("resolve"),
                    if resolved { (IconName::RotateCcw, "reopen") } else { (IconName::CircleCheck, "resolve") },
                )
                .on_click(cx.listener(move |pane, _, _, cx| pane.resolve(&on, !resolved, cx)))
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.))
            .gap_y(px(4.))
            .children(out)
            .children(signs)
            .into_any_element()
    }

    // --- the chat -----------------------------------------------------------

    /// Work out the lines of the chat. Lines that stay keep their place, and a
    /// chat that shows its end goes on showing it.
    pub(super) fn lay_talk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_one().map(|comment| comment.id.clone());
        let lines = match open {
            Some(id) => vec![Line::Open(id)],
            None => self.talk_lines(),
        };
        if lines == self.talk {
            return;
        }
        let same = lines.iter().zip(&self.talk).take_while(|(new, old)| new == old).count();
        let left = lines.len().min(self.talk.len()) - same;
        let tail = lines.iter().rev().zip(self.talk.iter().rev()).take(left).take_while(|(new, old)| new == old);
        let tail = tail.count();
        self.talk_list.splice(same..self.talk.len() - tail, lines.len() - tail - same);
        self.talk = lines;
        let hint = if self.here.thread.is_some() { "reply" } else { "message the agent" };
        self.say.update(cx, |say, cx| say.set_placeholder(hint, window, cx));
    }

    fn talk_lines(&self) -> Vec<Line> {
        let threads = self.reading.iter().flat_map(|reading| reading.comments());
        let threads =
            threads.map(|comment| (comment.last_at(), Line::Thread(comment.id.clone(), comment.last_at().to_string())));
        let said = self.said.iter().map(|entry| (entry.at.as_deref().unwrap_or_default(), Line::Said(entry.clone())));
        let mut lines: Vec<(&str, Line)> = threads.chain(said).collect();
        lines.sort_by_key(|(at, _)| *at);
        let before = if self.whole.contains("talk") { 0 } else { lines.len().saturating_sub(MOST) };
        let writing = self.writing.iter().filter(|writing| matches!(&writing.kind, Kind::On(place) if place.folder));
        let mut out: Vec<Line> = (before > 0).then_some(Line::Earlier(before)).into_iter().collect();
        out.extend(lines.into_iter().skip(before).map(|(_, line)| line));
        out.extend(writing.map(|writing| Line::Writing(writing.id)));
        if out.is_empty() {
            out.push(Line::Empty);
        }
        out
    }

    fn talk_line(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(line) = self.talk.get(at) else { return div().into_any_element() };
        let drawn = match line {
            Line::Empty => {
                Some(div().text_size(px(12.)).text_color(p.ink_faint).child("no messages").into_any_element())
            }
            Line::Earlier(many) => Some(
                self.word("earlier", format!("{many} earlier"))
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.whole.insert("talk".to_string());
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            Line::Thread(id, _) => self.comment(id).map(|comment| self.thread_line(comment, cx)),
            Line::Said(entry) => Some(self.said_view(at, entry, cx)),
            Line::Writing(id) => {
                self.writing.iter().find(|writing| writing.id == *id).map(|w| self.writing_view(w, window, cx))
            }
            Line::Open(id) => self.comment(id).map(|comment| self.open_view(comment, window, cx)),
        };
        // The list measures each line alone, so the space between two is padding inside them.
        div().px(px(12.)).py(px(4.)).children(drawn).into_any_element()
    }

    /// The open thread, with the way back to the others.
    fn open_view(&self, comment: &Comment, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let back =
            self.word("threads", (IconName::ChevronLeft, "all threads")).on_click(cx.listener(|pane, _, _, cx| {
                pane.go(super::Stop { thread: None, ..pane.here.clone() }, cx);
            }));
        let place = div()
            .min_w(px(0.))
            .truncate()
            .font_family(MONO)
            .text_size(px(11.))
            .text_color(p.ink_faint)
            .child(SharedString::from(self.place_now(comment)));
        let reviews = self
            .writing
            .iter()
            .filter(|writing| comment.place.folder && writing.kind == Kind::Review(comment.id.clone()))
            .map(|writing| self.writing_view(writing, window, cx))
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().items_center().gap(px(10.)).child(back).child(place))
            .child(self.thread_card(comment, false, window, cx))
            .children(reviews)
            .into_any_element()
    }

    pub(super) fn talk_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let line = cx.processor(|pane: &mut Self, at: usize, window, cx| pane.talk_line(at, window, cx));
        div()
            .debug_selector(|| "pane-talk".to_string())
            .size_full()
            .flex()
            .flex_col()
            .bg(p.panel)
            .child(self.talk_bar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .py(px(4.))
                    .child(gpui::list(self.talk_list.clone(), line).size_full())
                    .vertical_scrollbar(&self.talk_list),
            )
            .child(self.say_box(cx))
            .into_any_element()
    }

    fn talk_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let off = self.agent_off();
        let agents = self.card.iter().flat_map(|card| &card.agents);
        let statuses: Vec<&str> = agents.filter_map(|agent| agent.status.as_deref()).collect();
        let doing = match () {
            _ if statuses.contains(&"blocked") => Some(("waiting on you", p.mine)),
            _ if statuses.contains(&"working") => Some(("working", p.active)),
            _ if statuses.is_empty() => None,
            _ => Some(("idle", p.ink_faint)),
        };
        self.column_bar("chat")
            .child(div().font_weight(FontWeight::BOLD).child("chat"))
            .children(doing.map(|(word, color)| {
                div()
                    .debug_selector(|| "pane-agent-status".to_string())
                    .text_size(px(11.))
                    .text_color(color)
                    .child(word)
            }))
            .children((doing.map(|(word, _)| word) == Some("working")).then(|| crate::throb::spinner(p.active)))
            .child(div().flex_1())
            .child(
                self.sign("terminal", IconName::SquareKanban)
                    .tooltip(tip("show on board"))
                    .on_click(cx.listener(|pane, _, _, cx| pane.show_task(cx))),
            )
            .child(
                div().debug_selector(|| "pane-agent".to_string()).child(
                    Switch::new("pane-agent")
                        .label("agent")
                        .checked(!off)
                        .xsmall()
                        .text_color(p.ink_dim)
                        .tooltip("while this is off, comments are saved and not sent")
                        .on_click(cx.listener(move |pane, _: &bool, _, cx| pane.turn_agent(off, cx))),
                ),
            )
            .into_any_element()
    }

    /// A thread in the list of them: where it is, what it says and what came last.
    fn thread_line(&self, comment: &Comment, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let id = comment.id.clone();
        let name = format!("talk-{id}");
        let selector = name.clone();
        let last = comment.replies.last();
        let text = if comment.text.is_empty() { "a suggested edit".to_string() } else { first_line(&comment.text) };
        let resolved = comment.resolved();
        div()
            .id(SharedString::from(name))
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.line)
            .bg(p.card)
            .cursor_pointer()
            .hover(|line| line.bg(p.card_hi))
            .when(resolved, |line| line.opacity(0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .children(comment.unread().then(|| div().flex_none().size(px(7.)).rounded_full().bg(p.accent_lt)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(p.ink_faint)
                            .child(SharedString::from(self.place_now(comment))),
                    )
                    .child(self.when(format!("when-line-{id}"), comment.last_at())),
            )
            .child(
                div().truncate().text_size(px(12.)).child(SharedString::from(format!("{}: {text}", who(&comment.by)))),
            )
            .children(last.map(|reply| {
                let to = if reply.asked.is_some() { " to agent" } else { "" };
                let line = format!("{}{to}: {}", who(&reply.by), first_line(&reply.text));
                div().truncate().text_size(px(12.)).text_color(p.ink_dim).child(SharedString::from(line))
            }))
            .child(div().flex().flex_wrap().gap(px(5.)).children(self.chips(comment)))
            .on_click(cx.listener(move |pane, _, _, cx| pane.open_thread(&id, cx)))
            .into_any_element()
    }

    /// A message outside any thread.
    fn said_view(&self, at: usize, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let when = entry.at.clone().unwrap_or_default();
        let cut = start_of(&entry.text).filter(|_| !self.whole.contains(&when));
        let text = cut.unwrap_or(&entry.text);
        let key = when.clone();
        div()
            .debug_selector(move || format!("pane-said-{at}"))
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(10.))
            .py(px(6.))
            .when(entry.from == From::You, |said| said.rounded(px(8.)).bg(mix(p.accent, CLEAR, 0.08)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(crate::inbox::who(&entry.from))),
                    )
                    .child(self.when(format!("said-when-{at}"), &when)),
            )
            .child(self.words(format!("said-{when}-{at}"), text, cx))
            .children(cut.map(|_| {
                self.word(&format!("more-{at}"), "more").on_click(cx.listener(move |pane, _, _, cx| {
                    pane.whole.insert(key.clone());
                    cx.notify();
                }))
            }))
            .into_any_element()
    }

    fn say_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let open = self.open_one();
        let github = open.is_some_and(|comment| comment.thread.is_some());
        let theirs = self.on().is_some_and(|on| on.theirs());
        let off = self.agent_off();
        let ways: Vec<Way> = match (github, theirs) {
            (true, true) => vec![Way::Hold, Way::Ask],
            (true, false) => vec![Way::Ask, Way::Hold],
            _ => vec![Way::Ask],
        };
        let empty = self.say.read(cx).value().trim().is_empty();
        let offer = self.offer_view(&self.say, cx);
        // One button goes beside the words, and a choice of two goes under them.
        let beside = open.is_none();
        let buttons = ways.into_iter().enumerate().map(|(at, way)| {
            let label = match way {
                Way::Hold => "add to review",
                _ if off && open.is_some() => "save for agent",
                _ if open.is_some() => "ask agent",
                _ => "send",
            };
            let name = if at == 0 { "say".to_string() } else { format!("say-{}", label.replace(' ', "-")) };
            let still = empty || (off && open.is_none());
            let button = if beside {
                self.send_button(still)
            } else if at == 0 && !still {
                self.gold(&name, crate::keys::shown(&format!("{label}  \u{2318}\u{21b5}")))
            } else {
                self.button(&name, label)
            };
            button.when(!still, |b| b.on_click(cx.listener(move |pane, _, window, cx| pane.say_to(way, window, cx))))
        });
        div()
            .flex_none()
            .p(px(10.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .debug_selector(|| "pane-say-box".to_string())
                    .on_mouse_down(gpui::MouseButton::Left, super::typed_in(&self.say))
                    .flex()
                    .map(|area| if beside { area.items_end() } else { area.flex_col() })
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.bg)
                    .child(
                        div()
                            .min_w(px(0.))
                            .when(beside, |words| words.flex_1())
                            .child(Textarea::new(&self.say).appearance(false).text_size(px(13.)))
                            .children(offer),
                    )
                    .child(div().flex().flex_none().justify_end().gap(px(6.)).p(px(5.)).children(buttons)),
            )
            .into_any_element()
    }

    /// The arrow that sends a message to the agent.
    fn send_button(&self, still: bool) -> gpui::base::Button {
        let p = self.palette;
        let button = if still { self.button("say", kit::ROOM) } else { self.gold("say", kit::ROOM) };
        button
            .when(still, |button| button.text_color(p.ink_faint))
            .tooltip(tip(crate::keys::shown("send (\u{2318}\u{21b5})")))
            .child(kit::over(IconName::ArrowUp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_is_cut_between_words_and_never_inside_code() {
        assert_eq!(start_of("short"), None);
        let words = "word ".repeat(200);
        assert!(start_of(&words).unwrap().ends_with("word"));
        let code = format!("{}`nx affected --base main` ran.", "a".repeat(LONG - 13) + " ");
        assert_eq!(start_of(&code).unwrap(), "a".repeat(LONG - 13));
        let paragraphs = format!("{}\n\n{}", "b ".repeat(200), "c ".repeat(400));
        assert!(start_of(&paragraphs).unwrap().ends_with('b'));
    }
}

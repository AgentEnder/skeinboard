//! The inbox: every task as a thread of messages, ordered by what waits on
//! you. The list is on the left, and the open thread on the right with what
//! its agent noted, what other agents and you said, and what it asked.

use std::collections::HashMap;

use gpui::component::Sizable as _;
use gpui::component::scroll::ScrollableElement;
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use skbd_ops::thread::{self, Entry, From};
use skbd_ops::timeline::{self, Event};

use crate::card::MONO;
use crate::field::Typed;
use crate::model::{OPEN, Talk, Task, ThreadLine};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli, derive};

/// What the list shows of a thread without opening it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    /// When the newest dated message was written.
    pub last_at: Option<String>,
    /// The newest message from somebody other than you, which is what makes a thread unread.
    pub heard_at: Option<String>,
    /// Who the newest message is from, and its first line.
    pub snippet: String,
}

pub(crate) fn who(from: &From) -> String {
    match from {
        From::Agent => "agent's note".to_string(),
        From::Reply { title, session, .. } => match session {
            Some(session) => format!("{title} \u{b7} {session}"),
            None => title.clone(),
        },
        From::Peer(task) => format!("agent on {task}"),
        From::You => "you".to_string(),
        From::Feedback { author, kind, .. } => match kind.as_str() {
            "review" => format!("{author} reviewed"),
            "request" => format!("{author} asks for your review"),
            _ => format!("{author} commented"),
        },
        From::Asked => "the agent asked".to_string(),
        From::Showed => "the agent showed a draft".to_string(),
        From::Record => "record".to_string(),
    }
}

/// Whether a line is nothing but the path of a file, as a review writes above a comment on one.
fn is_path(line: &str) -> bool {
    let name = line.rsplit('/').next().unwrap_or_default();
    line.contains('/') && name.contains('.') && !line.contains(char::is_whitespace) && !line.contains("://")
}

/// A review body as markdown a person reads. HTML comments go, and so do the
/// tags GitHub folds and shrinks text with. The file a comment is on becomes a
/// heading, so each comment of a review stands apart.
fn readable(body: &str) -> String {
    let mut bare = String::new();
    let mut rest = body;
    while let Some(open) = rest.find("<!--") {
        bare.push_str(&rest[..open]);
        rest = rest[open..].find("-->").map_or("", |close| &rest[open + close + 3..]);
    }
    bare.push_str(rest);
    let bare = bare
        .replace("<details>", "")
        .replace("</details>", "")
        .replace("<summary>", "**")
        .replace("</summary>", "**\n")
        .replace("<sub>", "")
        .replace("</sub>", "");
    let lines = bare.lines().map(|line| match line.trim() {
        path if is_path(path) => format!("### `{path}`"),
        _ => line.to_string(),
    });
    // The tags leave runs of blank lines behind.
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if !(line.trim().is_empty() && out.last().is_none_or(|last| last.trim().is_empty())) {
            out.push(line);
        }
    }
    out.join("\n").trim().to_string()
}

/// What reviewers and commenters left on a task and nobody has dealt with, as messages.
fn feedback_of(t: &Task) -> impl Iterator<Item = Entry> + '_ {
    t.feedback.iter().map(|said| Entry {
        at: said.at.clone(),
        from: From::Feedback { author: said.author.clone(), kind: said.kind.clone(), url: said.url.clone() },
        text: readable(&said.body),
    })
}

/// What opens the thread of somebody else's open PR: that it is yours to review.
fn review_asked(t: &Task) -> Option<Entry> {
    let open = |pr: &&crate::model::Ref| pr.state.as_deref().is_some_and(|state| state == "open" || state == "draft");
    let pr = t.prs.iter().filter(|pr| pr.theirs).find(open)?;
    let text = match &pr.title {
        Some(title) => format!("Review requested for {}: {title}", pr.label),
        None => format!("Review requested for {}", pr.label),
    };
    let author = pr.author.clone().unwrap_or_else(|| "the author".to_string());
    Some(Entry { at: None, from: From::Feedback { author, kind: "request".to_string(), url: pr.url.clone() }, text })
}

/// What the app calls setting a task's feedback aside while that is under way.
const SET_ASIDE: &str = "dismiss feedback";

/// The glyph and colour an agent program goes by. One the board does not know gets a plain mark.
fn agent_mark(kind: &str) -> (&'static str, gpui::Rgba) {
    match kind {
        "claude" => ("\u{273b}", gpui::rgb(0xd97757)),
        "codex" => ("\u{25ce}", gpui::rgb(0x19c39a)),
        _ => ("\u{25c6}", gpui::rgb(0x9aa4b2)),
    }
}

impl Summary {
    pub fn of(t: &Task) -> Self {
        // An entry with no date comes before every dated one.
        let mut entries: Vec<Entry> = review_asked(t).into_iter().collect();
        entries.extend(thread::of(&t.body));
        entries.extend(feedback_of(t));
        let heard = entries.iter().filter(|e| e.from != From::You).filter_map(|e| e.at.clone()).max();
        let snippet = match entries.iter().rev().find(|e| e.at.is_some()).or(entries.last()) {
            Some(entry) => format!("{}: {}", who(&entry.from), derive::plain_line(&entry.text)),
            None => t.note.clone().or_else(|| t.reasons.first().cloned()).unwrap_or_default(),
        };
        Summary { last_at: thread::last_at(&entries).map(str::to_string), heard_at: heard, snippet }
    }
}

/// What a line of the open thread is made from, before the lines are in order.
enum Line {
    Said((usize, Entry)),
    Happened((usize, Event)),
    Thread(ThreadLine),
}

/// One line of the open thread, worked out when the thread changes and drawn only while in view.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A message, and whether it is the first of a run from its sender.
    Message {
        n: usize,
        entry: Entry,
        lead: bool,
    },
    Happened(usize, Event),
    Thread(ThreadLine),
    Empty,
}

/// One row of the list: a task, where it ranks, and when it last moved.
struct Row<'a> {
    task: &'a Task,
    rank: u8,
    at: String,
    unread: bool,
    asking: bool,
    showing: bool,
    /// Your move, but only a reminder.
    nudge: bool,
    /// In your column only until the board sends its agent the step it owes.
    passing: bool,
}

/// One thing said in a session, as a message of its thread.
pub fn entry_of(spoken: skbd_ops::said::Spoken) -> Entry {
    let skbd_ops::said::Spoken { said, kind, title, session } = spoken;
    let from = if said.agent { From::Reply { kind, title, session } } else { From::You };
    Entry { at: Some(said.at), from, text: said.text }
}

/// The saved record of what has been read, as `task=time` pairs.
pub fn seen_from(text: &str) -> HashMap<String, String> {
    serde_json::from_str(text).unwrap_or_default()
}

impl BoardView {
    fn save_seen(&mut self) {
        let saved = self.inbox_seen.as_ref().and_then(|seen| serde_json::to_string(seen).ok());
        self.settings.set("inboxSeen", saved.as_deref());
    }

    /// Work out each thread's summary after a load. The first time the inbox
    /// has ever run, everything already written counts as read.
    pub fn sync_threads(&mut self, cx: &mut Context<Self>) {
        let tasks = OPEN.iter().chain(&["done"]).flat_map(|lane| self.board.lane(lane));
        self.threads = tasks.map(|t| (t.id.clone(), Summary::of(t))).collect();
        if self.inbox_seen.is_none() {
            let heard = self.threads.iter().filter_map(|(id, s)| Some((id.clone(), s.heard_at.clone()?)));
            self.inbox_seen = Some(heard.collect());
            self.save_seen();
        }
        self.watch_doing(cx);
        if let Some(id) = self.inbox_at.clone().filter(|_| self.inbox) {
            self.inbox_events = timeline::of(&cli::store_dir(), &id);
            self.lay_thread();
            self.load_said(&id, cx);
        }
    }

    /// While the inbox shows, read every few seconds what each live agent is
    /// doing. A session's end is read off the main thread.
    fn watch_doing(&mut self, cx: &mut Context<Self>) {
        if !self.inbox || self.doing_watched || cfg!(test) {
            return;
        }
        self.doing_watched = true;
        cx.spawn(async move |this, cx| {
            loop {
                let live = this.update(cx, |view, _| {
                    let tasks = OPEN.iter().flat_map(|lane| view.board.lane(lane));
                    let live = tasks.filter(|t| t.herdr().is_some_and(|h| h.status.is_some()));
                    view.inbox.then(|| live.map(|t| t.id.clone()).collect::<Vec<_>>())
                });
                let Ok(Some(live)) = live else { break };
                let read = move || {
                    let store = skbd_ops::Store::at(cli::store_dir());
                    live.into_iter()
                        .map(|id| (skbd_ops::said::doing(&store, &id), id))
                        .map(|(d, id)| (id, d))
                        .collect::<HashMap<_, _>>()
                };
                let doing = cx.background_executor().spawn(async move { read() }).await;
                let told = this.update(cx, |view, cx| {
                    if view.agents_doing != doing {
                        view.agents_doing = doing;
                        cx.notify();
                    }
                });
                if told.is_err() {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            }
            this.update(cx, |view, _| view.doing_watched = false).ok();
        })
        .detach();
    }

    /// What each live agent of a task is doing, in words, with the agent it is.
    /// An agent at rest or one that wants you has no line, because the board
    /// says that elsewhere.
    fn doing_of(&self, t: &Task) -> Vec<(String, String)> {
        use skbd_ops::said::Activity;
        let read = self.agents_doing.get(&t.id);
        let several = t.agents.iter().filter(|a| a.status.is_some()).count() > 1;
        let line = |(at, agent): (usize, &crate::model::Herdr)| {
            let status = agent.status.as_deref()?;
            let doing = read.and_then(|all| all.iter().find(|(place, _)| *place == at)).map(|(_, doing)| doing);
            let words = match (status, doing.map(|d| &d.activity)) {
                ("working", Some(Activity::Thinking)) => "is thinking".to_string(),
                ("working", Some(Activity::Typing)) => "is typing".to_string(),
                ("working", Some(Activity::Running(tool))) if !tool.is_empty() => format!("is running {tool}"),
                // Its turn has ended and the hooks still say working, which is how an
                // agent with subagents or background commands out reads.
                ("working", Some(Activity::Idle)) => "is waiting on background work".to_string(),
                ("working", Some(Activity::Waiting(what))) => format!("is waiting on {what}"),
                ("working", _) => "is working".to_string(),
                // An agent that ended its turn with a command still out reads as idle, and is not.
                ("idle", Some(Activity::Waiting(what))) => format!("is waiting on {what}"),
                _ => return None,
            };
            let kind = doing.map(|d| d.kind.clone()).or_else(|| agent.kind.clone()).unwrap_or_default();
            let title = doing.map_or_else(|| "the agent".to_string(), |d| d.title.clone());
            // With several at work, each line says which job its agent has.
            let job = agent.action.as_deref().filter(|_| several).map(|job| format!(" ({job})")).unwrap_or_default();
            Some((kind, format!("{title}{job} {words}")))
        };
        t.agents.iter().enumerate().filter_map(line).collect()
    }

    /// Read what was said in the sessions of a task's agents. A session file
    /// runs to megabytes, so it is read off the main thread. The thread shows
    /// what it had until the reading is in.
    fn load_said(&mut self, id: &str, cx: &mut Context<Self>) {
        if cfg!(test) && std::env::var_os("SKBD_CLAUDE_PROJECTS").is_none() {
            return;
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let task = id.clone();
            let read = move || skbd_ops::said::of(&skbd_ops::Store::at(cli::store_dir()), &task);
            let said = cx.background_executor().spawn(async move { read() }).await;
            let entries: Vec<Entry> = said.into_iter().map(entry_of).collect();
            this.update(cx, |view, cx| {
                if view.inbox_said.get(&id) == Some(&entries) {
                    return;
                }
                let open = view.inbox_at.as_deref() == Some(&id);
                view.inbox_said.insert(id, entries);
                if open {
                    view.lay_thread();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn unread(&self, id: &str) -> bool {
        let Some(heard) = self.threads.get(id).and_then(|s| s.heard_at.as_deref()) else { return false };
        let seen = self.inbox_seen.as_ref().and_then(|seen| seen.get(id));
        seen.is_none_or(|seen| seen.as_str() < heard)
    }

    /// The threads in the order the list shows them: what waits on you first,
    /// and the newest first within each kind.
    /// Whether the board is about to send the task's agent a step, so the task
    /// is not yours however its column reads between two rounds of a review loop.
    pub fn agent_turn_pending(&self, t: &Task) -> bool {
        self.starting.contains_key(&t.id) || (self.can_spawn && t.next.is_some())
    }

    fn inbox_rows(&self) -> Vec<Row<'_>> {
        let done = self.drawer.then_some("done");
        let lanes = OPEN.iter().copied().chain(done);
        let mut rows: Vec<Row> = lanes
            .flat_map(
                |lane| if lane == "done" { self.board.lane(lane).iter().collect() } else { self.visible_tasks(lane) },
            )
            .map(|task| {
                let talk = self.board.talks.get(&task.id);
                let asking = self.asking_on(&task.id).is_some() || talk.is_some_and(Talk::needs_you);
                let showing = self.drafts.iter().any(|d| d.preview.task.as_deref() == Some(&task.id));
                let unread = self.unread(&task.id);
                let last = self.threads.get(&task.id).and_then(|s| s.last_at.clone());
                let at = last.max(task.updated.clone()).unwrap_or_default();
                let passing = task.lane == "mine" && self.agent_turn_pending(task);
                let lane = if passing { "active" } else { task.lane.as_str() };
                let nudge = lane == "mine" && thread::nudge(&task.reasons);
                let rank = thread::rank(lane, asking, showing, unread, nudge);
                // A plain reply to a comment shows, and does not count as something that wants a look.
                let unread = unread || talk.is_some_and(Talk::unread);
                Row { task, rank, at, unread, asking, showing, nudge, passing }
            })
            .collect();
        rows.sort_by(|a, b| a.rank.cmp(&b.rank).then(b.at.cmp(&a.at)).then(a.task.id.cmp(&b.task.id)));
        rows
    }

    /// How many threads wait on you or have something unread, for the header.
    pub fn inbox_count(&self) -> usize {
        self.inbox_rows().iter().filter(|row| row.rank <= 3).count()
    }

    pub fn toggle_inbox(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();
        self.inbox = !self.inbox;
        self.inbox_typing = false;
        self.settings.set("view", Some(if self.inbox { "inbox" } else { "board" }));
        if !self.inbox && self.reads {
            self.show_reads(false);
        }
        self.watch_doing(cx);
        if self.inbox {
            let open = self.inbox_at.clone().filter(|id| self.shown_task(id).is_some());
            // With no thread open yet, the one that most wants a look opens.
            let first = open.or_else(|| self.inbox_rows().first().map(|r| r.task.id.clone()));
            if let Some(id) = first {
                self.open_thread(&id, cx);
            }
        }
        self.audio.play("lane");
        cx.notify();
    }

    /// Show a thread, and count what it holds as read.
    pub fn open_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        self.inbox_at = Some(id.to_string());
        self.inbox_events = timeline::of(&cli::store_dir(), id);
        self.inbox_parts.clear();
        // A thread opened for the first time shows what the last reading of its sessions kept.
        if !self.inbox_said.contains_key(id) {
            let kept = skbd_ops::said::last_read(&cli::store_dir(), id);
            self.inbox_said.insert(id.to_string(), kept.into_iter().map(entry_of).collect());
        }
        self.lay_thread();
        self.load_said(id, cx);
        self.selected = Some(id.to_string());
        if self.inbox_say.is_empty() {
            self.take_back(id);
        }
        self.show_draft_beside(false);
        if let Some(heard) = self.threads.get(id).and_then(|s| s.heard_at.clone()) {
            let seen = self.inbox_seen.get_or_insert_with(HashMap::new);
            if seen.get(id) != Some(&heard) {
                seen.insert(id.to_string(), heard);
                self.save_seen();
            }
        }
        cx.notify();
    }

    fn step_thread(&mut self, by: i32, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.inbox_rows().iter().map(|row| row.task.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let at = self.inbox_at.as_ref().and_then(|id| ids.iter().position(|had| had == id));
        let to = match at {
            Some(at) => (at as i32 + by).clamp(0, ids.len() as i32 - 1) as usize,
            None => 0,
        };
        self.audio.play("move");
        self.open_thread(&ids[to], cx);
    }

    /// Send what is typed to the thread's agent. It is typed into the agent's
    /// terminal, or an agent comes back or starts to read it.
    fn send_thread(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.inbox_at.clone() else { return };
        let text = self.inbox_say.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.inbox_say = Default::default();
        // The message shows at once. The agent's session takes a moment to record it.
        let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let entry = Entry { at: Some(at), from: From::You, text: text.clone() };
        self.inbox_sent.push((id.clone(), entry.clone()));
        self.lay_thread();
        let (to, read) = (id.clone(), id.clone());
        let who = self.inbox_to.as_ref().filter(|(task, _)| *task == id).map(|(_, at)| *at);
        let job = move || match cli::run(|ops| skbd_ops::agents::say(ops, &to, &text, who))? {
            skbd_ops::agents::Told::Noted { why, .. } => {
                Err(cli::Failure::from(format!("not sent to {to}'s agent, because {why}")))
            }
            _ => Ok(()),
        };
        cx.spawn(async move |this, cx| {
            let sent = cx.background_executor().spawn(async move { cli::guarded(job) }).await;
            this.update(cx, |view, cx| {
                match sent {
                    Ok(()) => {
                        cli::log("action", &format!("sent to {id}'s agent"));
                        view.audio.play("act");
                    }
                    Err(failure) => {
                        view.unsend(&id, &entry);
                        view.fail("", failure, cx);
                    }
                }
                view.reload(cx);
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            this.update(cx, |view, cx| view.load_said(&read, cx)).ok();
        })
        .detach();
    }

    /// Take a message that did not go out of its thread, and give it back to be sent again.
    pub fn unsend(&mut self, id: &str, entry: &Entry) {
        self.inbox_sent.retain(|(to, sent)| to != id || sent != entry);
        self.inbox_unsent
            .entry(id.to_string())
            .and_modify(|had| *had = format!("{had}\n\n{}", entry.text))
            .or_insert_with(|| entry.text.clone());
        if self.inbox_at.as_deref() == Some(id) {
            self.take_back(id);
            self.lay_thread();
        }
    }

    /// Put what could not be sent to a thread back in the box, above what was typed since.
    fn take_back(&mut self, id: &str) {
        let Some(unsent) = self.inbox_unsent.remove(id) else { return };
        let typed = self.inbox_say.text();
        let text = if typed.is_empty() { unsent } else { format!("{unsent}\n\n{typed}") };
        self.inbox_say.set(&text);
    }

    /// Keys for the message box while it has the keyboard.
    pub fn inbox_typing_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        match crate::field::key(event) {
            Typed::Cancel => self.inbox_typing = false,
            Typed::Submit => return self.send_thread(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// Plain keys while the inbox shows. `false` leaves the key to the board.
    pub fn inbox_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "j" | "down" => self.step_thread(1, cx),
            "k" | "up" => self.step_thread(-1, cx),
            "r" => {
                self.inbox_typing = self.inbox_at.is_some();
                cx.notify();
            }
            "escape" => self.toggle_inbox(cx),
            // The columns are not showing, so the keys that move between them do nothing.
            "h" | "l" | "left" | "right" | "1" | "2" | "3" | "4" | "5" | "6" => {}
            _ => return false,
        }
        true
    }

    /// Shown in the header: opens the inbox, and says how many threads want a look.
    pub fn inbox_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let count = self.inbox_count();
        let label = match (self.inbox, count) {
            (true, _) => "\u{25a6} board".to_string(),
            (false, 0) => "\u{2709} inbox".to_string(),
            (false, n) => format!("\u{2709} inbox {n}"),
        };
        self.button("inbox", label)
            .debug_selector(|| "inbox".to_string())
            .when(count > 0 && !self.inbox, |b| b.text_color(p.mine).border_color(mix(p.mine, CLEAR, 0.4)))
            .on_click(cx.listener(|view, _, _, cx| view.toggle_inbox(cx)))
            .into_any_element()
    }

    fn thread_row(&self, row: &Row, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let t = row.task;
        let open = self.inbox_at.as_deref() == Some(&t.id);
        let id = t.id.clone();
        let lane = p.lane(&t.lane);
        let mine = t.lane == "mine" && !row.passing;
        let badge = match (row.asking, row.showing, if mine { "mine" } else { "" }) {
            (true, ..) => Some(("question", p.mine)),
            (_, true, _) => Some(("draft", p.accent_lt)),
            (_, _, "mine") if row.nudge => Some(("reminder", p.ink_faint)),
            (_, _, "mine") => Some(("your move", p.mine)),
            _ => None,
        };
        // A task that waits on you says why. Any other shows its newest message.
        let waits = (mine && !row.asking && !row.showing).then(|| t.reasons.first().cloned()).flatten();
        let snippet = waits.or_else(|| self.threads.get(&t.id).map(|s| s.snippet.clone()));
        // A task nobody has written on says which column it is in.
        let snippet =
            snippet.filter(|text| !text.is_empty()).unwrap_or_else(|| crate::model::heading(&t.lane).to_string());
        let name = t.id.clone();
        // The kit's list row. It lights under the pointer and fills when it is the open thread.
        gpui::component::list::ListItem::new(SharedString::from(format!("thread-{}", t.id)))
            .debug_selector(move || format!("thread-{name}"))
            .selected(open)
            .flex_none()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .border_1()
            .border_color(if open { p.accent } else { CLEAR })
            .text_size(px(13.))
            .text_color(p.ink)
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(if row.unread {
                                p.accent_lt
                            } else {
                                CLEAR
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .line_clamp(1)
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(if row.unread || row.rank <= 2 { p.ink } else { p.ink_dim })
                                    .when(row.unread, |title| title.font_weight(FontWeight::BOLD))
                                    .child(SharedString::from(t.title.clone())),
                            )
                            .children((!self.doing_of(t).is_empty()).then(|| crate::throb::spinner(p.active)))
                            .child(self.when(format!("thread-when-{}", t.id), &row.at, now)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .pl(px(14.))
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(lane))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .line_clamp(1)
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(p.ink_faint)
                                    .child(SharedString::from(snippet)),
                            )
                            .children(badge.map(|(word, color)| {
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .rounded(px(4.))
                                    .bg(mix(color, CLEAR, 0.18))
                                    .text_size(px(10.))
                                    .text_color(color)
                                    .child(word)
                            })),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.inbox_typing = false;
                view.audio.play("press");
                view.open_thread(&id, cx);
            }))
            .into_any_element()
    }

    /// How long ago something was. Hovering it shows the time itself.
    pub(crate) fn when(&self, key: String, at: &str, now: i64) -> gpui::Stateful<gpui::Div> {
        let p = self.palette;
        div()
            .id(SharedString::from(key))
            .flex_none()
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child(SharedString::from(derive::rel(Some(at), now)))
            .tooltip(crate::overlay::tip(derive::local(at)))
    }

    /// A message's text, drawn as the markdown it is. Its text can be selected and copied.
    fn written(&self, n: usize, text: &str, cx: &mut Context<Self>) -> AnyElement {
        self.markdown(format!("message-text-{n}"), text.to_string(), px(13.), cx).into_any_element()
    }

    /// One message. `lead` is the first of a run from one sender, and only it names the sender.
    fn message(&self, n: usize, entry: &Entry, lead: bool, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (color, yours) = match &entry.from {
            From::Agent | From::Reply { .. } => (p.active, false),
            From::Peer(_) | From::Feedback { .. } => (p.review, false),
            From::You => (p.accent_lt, true),
            From::Asked | From::Showed => (p.mine, false),
            From::Record => (p.ink_faint, false),
        };
        let when = entry.at.as_deref().map(|at| self.when(format!("message-when-{n}"), at, now));
        let text = div()
            .flex_1()
            .min_w(px(0.))
            .text_size(px(12.))
            .text_color(if entry.from == From::Record { p.ink_dim } else { p.ink })
            .child(self.written(n, &entry.text, cx));
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .when(lead, |body| {
                // An agent's own mark goes ahead of its name.
                let mark = match &entry.from {
                    From::Reply { kind, .. } => Some(agent_mark(kind)),
                    _ => None,
                };
                body.child(
                    div()
                        .debug_selector(move || format!("message-from-{n}"))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(10.))
                        .text_color(color)
                        .children(mark.map(|(glyph, tint)| div().text_size(px(11.)).text_color(tint).child(glyph)))
                        .child(SharedString::from(who(&entry.from)))
                        .children(match &entry.from {
                            From::Feedback { url: Some(url), .. } => {
                                let url = url.clone();
                                Some(
                                    div()
                                        .id(SharedString::from(format!("message-open-{n}")))
                                        .text_color(p.ink_dim)
                                        .cursor_pointer()
                                        .hover(move |link| link.text_color(p.ink))
                                        .child("open \u{2197}")
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.audio.play("press");
                                            cx.open_url(&url);
                                        })),
                                )
                            }
                            _ => None,
                        }),
                )
            })
            .child(div().flex().items_start().gap(px(10.)).child(text).children(when));
        // What you said is a tinted block on the right, as in any chat. The rest
        // runs down the left with a bar in the sender's colour.
        let margin = div().flex_none().w(gpui::relative(0.12));
        let row = div().debug_selector(move || format!("message-{n}")).flex().flex_none().w_full();
        if yours {
            let block = body.px(px(11.)).py(px(6.)).rounded(px(8.)).bg(mix(color, CLEAR, 0.14));
            row.when(!lead, |row| row.pt(px(3.))).child(margin).child(block).into_any_element()
        } else {
            let bar = div().flex_none().w(px(2.)).bg(mix(color, CLEAR, 0.55));
            row.child(bar).child(body.pl(px(10.)).py(px(3.))).child(margin).into_any_element()
        }
    }

    /// Something that happened between messages, as one quiet line. A press opens its page.
    fn happening(&self, n: usize, event: &Event, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let url = event.url.clone();
        let rule = || div().flex_1().h(px(1.)).bg(mix(p.line, CLEAR, 0.6));
        div()
            .id(SharedString::from(format!("event-{n}")))
            .debug_selector(move || format!("event-{n}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child(rule())
            .child(SharedString::from(event.text.clone()))
            .when(url.is_some(), |line| line.child(div().text_color(p.ink_dim).child("\u{2197}")))
            .child(self.when(format!("event-when-{n}"), &event.at, now))
            .child(rule())
            .when_some(url, |line, url| {
                line.cursor_pointer().hover(move |line| line.text_color(p.ink_dim)).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.audio.play("press");
                        cx.open_url(&url);
                    },
                ))
            })
            .into_any_element()
    }

    /// A comment's thread as one line, which opens the review pane there.
    fn thread_link(&self, thread: &ThreadLine, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (task, id) = (self.inbox_at.clone().unwrap_or_default(), thread.id.clone());
        let selector = format!("comment-{id}");
        let replies = match thread.replies {
            0 => String::new(),
            1 => "1 reply".to_string(),
            n => format!("{n} replies"),
        };
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(if thread.needs_you { mix(p.mine, CLEAR, 0.5) } else { p.line })
            .cursor_pointer()
            .hover(|line| line.bg(p.card_hi))
            .child(div().flex_none().size(px(6.)).rounded_full().bg(if thread.unread { p.accent_lt } else { CLEAR }))
            .child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(p.review)
                    .child(SharedString::from(thread.place.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(p.ink_dim)
                    .child(SharedString::from(thread.text.clone())),
            )
            .child(div().flex_none().text_size(px(10.)).text_color(p.ink_faint).child(SharedString::from(replies)))
            .child(self.when(format!("comment-when-{id}"), &thread.at, now))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                view.open_pane(&task, Some(id.clone()), cx);
            }))
            .into_any_element()
    }

    /// Work out the open thread's lines. A long thread is read and parsed here,
    /// once per change, so that a frame only draws the lines in view.
    fn lay_thread(&mut self) {
        let Some(t) = self.inbox_at.as_deref().and_then(|id| self.shown_task(id)) else {
            self.inbox_parts.clear();
            return self.inbox_list.reset(0);
        };
        // An entry with no date comes before every dated one.
        let mut entries: Vec<Entry> = review_asked(t).into_iter().collect();
        entries.extend(thread::of(&t.body));
        entries.extend(feedback_of(t));
        // What was said in the agents' sessions joins what the record holds.
        entries.extend(self.inbox_said.get(&t.id).into_iter().flatten().cloned());
        // What you just sent shows until a session has it.
        let recorded =
            |sent: &Entry| entries.iter().any(|e| e.from == From::You && skbd_ops::said::is_of(&e.text, &sent.text));
        let waiting: Vec<Entry> = self
            .inbox_sent
            .iter()
            .filter(|(to, sent)| *to == t.id && !recorded(sent))
            .map(|(_, sent)| sent.clone())
            .collect();
        let id = t.id.clone();
        entries.extend(waiting.iter().cloned());
        // Messages and what happened between them, in the order of their times.
        // A message with no date is from before any of them.
        let mut ordered: Vec<(String, Line)> = Vec::new();
        ordered.extend(
            entries.into_iter().enumerate().map(|part| (part.1.at.clone().unwrap_or_default(), Line::Said(part))),
        );
        ordered.extend(
            self.inbox_events.iter().cloned().enumerate().map(|part| (part.1.at.clone(), Line::Happened(part))),
        );
        let threads = self.board.talks.get(&id).into_iter().flat_map(|talk| &talk.threads);
        ordered.extend(threads.map(|thread| (thread.at.clone(), Line::Thread(thread.clone()))));
        ordered.sort_by(|a, b| a.0.cmp(&b.0));
        // A run of messages from one sender names the sender once. Something happening ends the run.
        let mut last: Option<From> = None;
        let mut parts: Vec<Part> = Vec::new();
        for (_, part) in ordered {
            match part {
                Line::Said((n, entry)) => {
                    let lead = last.as_ref() != Some(&entry.from);
                    last = Some(entry.from.clone());
                    parts.push(Part::Message { n, entry, lead });
                }
                Line::Thread(thread) => {
                    parts.push(Part::Thread(thread));
                    last = None;
                }
                Line::Happened((n, event)) => {
                    parts.push(Part::Happened(n, event));
                    last = None;
                }
            }
        }
        if parts.is_empty() {
            parts.push(Part::Empty);
        }
        // A thread that changed is shown from its end, where the change is.
        if parts != self.inbox_parts {
            self.inbox_list.reset(parts.len());
            self.inbox_parts = parts;
        }
        self.inbox_sent.retain(|(to, sent)| *to != id || waiting.contains(sent));
    }

    /// One line of the open thread, for the list to draw when it comes into view.
    fn thread_part(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let now = derive::now();
        let Some(part) = self.inbox_parts.get(at).cloned() else { return div().into_any_element() };
        // The list measures each line alone, so the space above one is padding inside it.
        // The last line keeps clear of the pane's edge.
        let under = if at + 1 == self.inbox_parts.len() { 8. } else { 0. };
        let spaced =
            |above: f32, line: AnyElement| div().pt(px(above)).pb(px(under)).pr(px(4.)).child(line).into_any_element();
        match part {
            Part::Message { n, entry, lead } => {
                spaced(if lead { 10. } else { 0. }, self.message(n, &entry, lead, now, cx))
            }
            Part::Happened(n, event) => spaced(10., self.happening(n, &event, now, cx)),
            Part::Thread(thread) => spaced(10., self.thread_link(&thread, now, cx)),
            Part::Empty => div().text_color(p.ink_faint).child("no messages").into_any_element(),
        }
    }

    fn thread_pane(&self, t: &Task, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let asked = self.ask_form(&t.id, cx);
        let draft = self.drafts.iter().find(|d| d.preview.task.as_deref() == Some(&t.id)).map(|d| {
            let (id, title) = (d.preview.id.clone(), d.preview.title.clone());
            div().flex().flex_none().items_center().gap(px(8.)).child(
                self.gold("thread-draft", format!("\u{270e} {title}"))
                    .debug_selector(|| "thread-draft".to_string())
                    .on_click(cx.listener(move |view, _, _, cx| view.open_draft(&id, cx))),
            )
        });
        let (details, terminal) = (t.id.clone(), t.id.clone());
        let term = self.needing(t, cx);
        let live = t.herdr().is_some_and(|h| h.status.is_some());
        let lines = if self.inbox_typing {
            self.inbox_say.lines("thread-say")
        } else if self.inbox_say.is_empty() {
            let hint = if live { "message agent  (r)" } else { "message an agent  (r)" };
            vec![div().text_color(p.ink_faint).child(hint).into_any_element()]
        } else {
            vec![div().child(SharedString::from(self.inbox_say.text())).into_any_element()]
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            // The title wraps when it is long. Cutting it to one line cut it to a few letters,
                            // because the cut is measured before the row has its width.
                            .child(
                                div().flex().child(
                                    div()
                                        .debug_selector(|| "thread-title".to_string())
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(15.))
                                        .text_color(p.ink)
                                        .child(SharedString::from(t.title.clone())),
                                ),
                            )
                            .child(div().font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(
                                SharedString::from(format!("{}  \u{b7}  {}", t.id, crate::model::heading(&t.lane))),
                            ))
                            // Where the task stands, and so why it is where it is in the list.
                            .children((!t.reasons.is_empty()).then(|| {
                                div()
                                    .debug_selector(|| "thread-stands".to_string())
                                    .pt(px(3.))
                                    .text_size(px(12.))
                                    .text_color(if t.lane == "mine" { p.mine } else { p.ink_dim })
                                    .child(SharedString::from(t.reasons.join(" \u{b7} ")))
                            })),
                    )
                    .children(term.map(|term| {
                        self.button("thread-terminal", "terminal")
                            .on_click(cx.listener(move |view, _, _, cx| view.open_terminal(&terminal, &term, cx)))
                    }))
                    .children(t.prs.iter().find(|r| r.is_open() && r.url.is_some()).map(|pr| {
                        let url = pr.url.clone().unwrap_or_default();
                        // The wide space gives the button a label's height, and the icon sits over it.
                        let icon = gpui::component::Icon::new(gpui::component::IconName::Github).small();
                        let over = div().absolute().top_0().left_0().size_full().flex().items_center().justify_center();
                        self.button("thread-pr", "\u{2003}")
                            .child(over.child(icon))
                            .tooltip(crate::overlay::tip(format!("open PR {} in the browser", pr.label)))
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    }))
                    .children(crate::menu::readable(t).then(|| {
                        let id = t.id.clone();
                        self.button("thread-review", "open review")
                            .on_click(cx.listener(move |view, _, _, cx| view.open_pane(&id, None, cx)))
                    }))
                    .child(
                        self.button("thread-details", "details")
                            .on_click(cx.listener(move |view, _, _, cx| view.open_detail(&details, cx))),
                    ),
            )
            .child(
                div()
                    .id("thread-scroll")
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(gpui::base::ScrollBounce::new(
                        "thread-bounce",
                        &self.inbox_list,
                        gpui::list(
                            self.inbox_list.clone(),
                            cx.processor(|view: &mut BoardView, at: usize, _window, cx| view.thread_part(at, cx)),
                        )
                        .size_full(),
                    ))
                    .vertical_scrollbar(&self.inbox_list),
            )
            .children(self.doing_of(t).into_iter().map(|(kind, words)| {
                let (glyph, tint) = agent_mark(&kind);
                div()
                    .debug_selector(|| "thread-doing".to_string())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(11.))
                    .text_color(p.ink_dim)
                    .child(div().text_color(tint).child(glyph))
                    .child(SharedString::from(words))
                    .child(crate::throb::spinner(p.ink_dim))
            }))
            .children((!t.feedback.is_empty()).then(|| {
                let (address, dismiss) = (t.id.clone(), t.id.clone());
                let waiting = match t.feedback.len() {
                    1 => "1 piece of feedback".to_string(),
                    n => format!("{n} pieces of feedback"),
                };
                let row = div()
                    .debug_selector(|| "thread-feedback".to_string())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.));
                // Once an agent has the feedback, the buttons have done their work.
                let sent = t.agents.iter().any(|a| a.status.is_some() && a.action.as_deref() == Some("address"));
                let starting = self.is_starting(&t.id, "address");
                if sent && !starting {
                    let told = "\u{2713} agent is addressing the feedback";
                    return row.child(div().text_size(px(11.)).text_color(p.ink_dim).child(told));
                }
                let setting_aside = self.doing.get(&t.id).map(String::as_str) == Some(SET_ASIDE);
                let address_button = self
                    .gold_as(crate::throb::Face::busy_if(starting), "thread-address", "address feedback")
                    .debug_selector(|| "thread-address".to_string())
                    .on_click(cx.listener(move |view, _, _, cx| view.spawn_agent(&address, "address", cx)));
                let dismiss_button = self
                    .button_as(crate::throb::Face::busy_if(setting_aside), "thread-dismiss", "dismiss feedback")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let id = dismiss.clone();
                        view.act_on(&dismiss, SET_ASIDE, "dismissed the feedback", cx, move || {
                            cli::run(|ops| skbd_ops::view::dismiss_feedback(ops, Some(&id)))
                        })
                    }));
                row.child(div().text_size(px(11.)).text_color(p.review).child(SharedString::from(waiting)))
                    .child(address_button)
                    .child(dismiss_button)
            }))
            .children(asked)
            .children(draft)
            .children((t.agents.iter().filter(|a| a.status.is_some()).count() > 1).then(|| {
                let aimed = self.inbox_to.as_ref().filter(|(task, _)| *task == t.id).map(|(_, at)| *at);
                let lead = t.agents.iter().position(|a| a.status.is_some());
                let to = aimed.filter(|at| t.agents.get(*at).is_some_and(|a| a.status.is_some())).or(lead);
                let chips = t.agents.iter().enumerate().filter(|(_, a)| a.status.is_some()).map(|(at, agent)| {
                    let (glyph, tint) = agent_mark(agent.kind.as_deref().unwrap_or_default());
                    let on = to == Some(at);
                    let id = t.id.clone();
                    div()
                        .id(SharedString::from(format!("thread-to-{at}")))
                        .debug_selector(move || format!("thread-to-{at}"))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_full()
                        .border_1()
                        .border_color(if on { p.accent } else { p.line })
                        .text_color(if on { p.ink } else { p.ink_dim })
                        .cursor_pointer()
                        .child(div().text_color(tint).child(glyph))
                        .child(SharedString::from(agent.label()))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.audio.play("press");
                            view.inbox_to = Some((id.clone(), at));
                            cx.notify();
                        }))
                });
                div()
                    .debug_selector(|| "thread-to".to_string())
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .child(div().text_color(p.ink_faint).child("to"))
                    .children(chips)
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("thread-say")
                            .debug_selector(|| "thread-say".to_string())
                            .flex_1()
                            .px(px(10.))
                            .py(px(7.))
                            .min_h(px(32.))
                            .max_h(px(140.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(if self.inbox_typing { p.accent } else { p.line })
                            .bg(gpui::Rgba { a: 0.35, ..BLACK })
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .overflow_y_scroll()
                            .cursor_text()
                            .capture_any_mouse_down(cx.listener(|view, _, _, cx| {
                                view.inbox_typing = true;
                                cx.notify();
                            }))
                            .children(lines),
                    )
                    .child(
                        self.gold("thread-send", crate::keys::shown("send  \u{2318}\u{21b5}"))
                            .debug_selector(|| "thread-send".to_string())
                            .on_click(cx.listener(|view, _, _, cx| view.send_thread(cx))),
                    ),
            )
    }

    /// The inbox, in place of the columns.
    pub fn inbox_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let beside = self.detail.is_none() && self.draft_beside();
        let now = derive::now();
        let rows = self.inbox_rows();
        let list: Vec<AnyElement> = rows.iter().map(|row| self.thread_row(row, now, cx)).collect();
        let open = self.inbox_at.as_deref().and_then(|id| self.shown_task(id));
        let pane = match open {
            Some(t) => self.thread_pane(t, cx),
            None => div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(p.ink_faint)
                .child("no thread selected"),
        };
        let panel = |body: AnyElement, wide: bool| {
            div()
                .relative()
                .flex()
                .flex_col()
                .min_h(px(0.))
                .when(wide, |d| d.flex_1().min_w(px(0.)))
                .when(!wide, |d| d.flex_none())
                .child(body)
                .rounded(px(10.))
                .border_1()
                .border_color(p.line)
                .bg(mix(p.panel, CLEAR, 0.86))
                .px(px(10.))
                .py(px(10.))
        };
        div()
            .debug_selector(|| "inbox-view".to_string())
            .capture_any_mouse_down(cx.listener(|view, _, _, cx| view.press_draft(false, cx)))
            .flex()
            .flex_1()
            .min_h(px(0.))
            .gap(px(10.))
            .p(px(10.))
            // A draft of the open thread's task has the right half, and the thread the left.
            .when(beside, |view| view.pr(gpui::relative(1. - self.split)))
            .when(!beside, |view| {
                view.child(
                    panel(
                        div()
                            .h_full()
                            .flex_none()
                            .w(px(400.))
                            .child(gpui::base::ScrollBounce::new(
                                "inbox-list-bounce",
                                &self.inbox_rows_scroll,
                                div()
                                    .id("inbox-list")
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.inbox_rows_scroll)
                                    .when(list.is_empty(), |l| {
                                        l.child(div().text_color(p.ink_faint).child("no threads"))
                                    })
                                    .child(div().flex().flex_col().gap(px(2.)).children(list)),
                            ))
                            .into_any_element(),
                        false,
                    )
                    .vertical_scrollbar(&self.inbox_rows_scroll),
                )
            })
            .child(panel(pane.into_any_element(), true))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebody_elses_open_pr_opens_its_thread_with_the_request_for_a_review() {
        let pr = |theirs: bool, state: &str| crate::model::Ref {
            label: "o/r#9".into(),
            title: Some("fix it".into()),
            author: Some("ana".into()),
            state: Some(state.into()),
            theirs,
            ..Default::default()
        };
        let asked = review_asked(&Task { prs: vec![pr(true, "open")], ..Task::default() }).unwrap();
        assert_eq!(
            (who(&asked.from).as_str(), asked.text.as_str()),
            ("ana asks for your review", "Review requested for o/r#9: fix it")
        );
        assert!(
            review_asked(&Task { prs: vec![pr(false, "open")], ..Task::default() }).is_none(),
            "a PR of yours has none"
        );
        assert!(review_asked(&Task { prs: vec![pr(true, "merged")], ..Task::default() }).is_none());
    }

    #[test]
    fn a_summary_is_the_newest_message_and_who_it_is_from() {
        let body = "## 2026-12-09T05:00:00.000Z\n\nRebased onto main.\nAll green.\n\n\
                    ## 2026-12-09T06:00:00.000Z\n\nMessage from somebody at a command line:\n\nKeep it small.\n";
        let summary = Summary::of(&Task { body: body.into(), ..Task::default() });
        assert_eq!(summary.snippet, "you: Keep it small.");
        assert_eq!(summary.last_at.as_deref(), Some("2026-12-09T06:00:00.000Z"));
        // What you wrote yourself does not make a thread unread.
        assert_eq!(summary.heard_at.as_deref(), Some("2026-12-09T05:00:00.000Z"));
        let bare = Task { note: Some("waiting on CI".into()), ..Task::default() };
        assert_eq!(Summary::of(&bare).snippet, "waiting on CI");
        assert_eq!(seen_from("{\"t-1\":\"x\"}").get("t-1").map(String::as_str), Some("x"));
    }

    #[test]
    fn a_review_reads_without_what_only_a_machine_reads() {
        let body = "**1 should open**\n\n<sub>Round 1 of 5</sub>\n\n<!-- fabrik:batch=6b1b -->\n\nfile.ts:3";
        assert_eq!(readable(body), "**1 should open**\n\nRound 1 of 5\n\nfile.ts:3");
        let finding = "libs/a/cache-pins.ts\n**Nit** see https://x.dev/a.b\n\n<details><summary>Evidence</summary>\n\n- one\n\n</details>";
        assert_eq!(
            readable(finding),
            "### `libs/a/cache-pins.ts`\n**Nit** see https://x.dev/a.b\n\n**Evidence**\n\n- one"
        );
        assert_eq!(readable("cut short <!-- never closed"), "cut short");
        let feedback = crate::model::Feedback {
            kind: "review".into(),
            author: "ana".into(),
            at: Some("2026-12-11T04:03:25Z".into()),
            body: "Looks wrong.".into(),
            ..Default::default()
        };
        let task = Task { feedback: vec![feedback], ..Task::default() };
        // A review nobody has dealt with is the newest thing in the thread, and unread.
        let summary = Summary::of(&task);
        assert_eq!(summary.snippet, "ana reviewed: Looks wrong.");
        assert_eq!(summary.heard_at.as_deref(), Some("2026-12-11T04:03:25Z"));
    }
}

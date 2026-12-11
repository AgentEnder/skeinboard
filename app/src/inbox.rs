//! The inbox: every task as a thread of messages, ordered by what waits on
//! you. The list is on the left, and the open thread on the right with what
//! its agent noted, what other agents and you said, and what it asked.

use std::collections::HashMap;

use gpui::{AnyElement, Context, FontWeight, HighlightStyle, SharedString, div, prelude::*, px};
use skbd_ops::thread::{self, Entry, From};
use skbd_ops::timeline::{self, Event};

use crate::card::MONO;
use crate::model::{COLUMNS, Task};
use crate::textbox::{self, Typed};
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

fn who(from: &From) -> String {
    match from {
        From::Agent => "agent's note".to_string(),
        From::Reply => "agent".to_string(),
        From::Peer(task) => format!("agent on {task}"),
        From::You => "you".to_string(),
        From::Asked => "the agent asked".to_string(),
        From::Showed => "the agent showed a draft".to_string(),
        From::Record => "record".to_string(),
    }
}

impl Summary {
    pub fn of(t: &Task) -> Self {
        let entries = thread::of(&t.body);
        let heard = entries.iter().filter(|e| e.from != From::You).filter_map(|e| e.at.clone()).max();
        let snippet = match entries.iter().rev().find(|e| e.at.is_some()).or(entries.last()) {
            Some(entry) => format!("{}: {}", who(&entry.from), entry.text.lines().next().unwrap_or_default()),
            None => t.note.clone().or_else(|| t.reasons.first().cloned()).unwrap_or_default(),
        };
        Summary { last_at: thread::last_at(&entries).map(str::to_string), heard_at: heard, snippet }
    }
}

/// One row of the list: a task, where it ranks, and when it last moved.
struct Row<'a> {
    task: &'a Task,
    rank: u8,
    at: String,
    unread: bool,
    asking: bool,
    showing: bool,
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
        let tasks = COLUMNS.iter().chain(&["done"]).flat_map(|lane| self.board.lane(lane));
        self.threads = tasks.map(|t| (t.id.clone(), Summary::of(t))).collect();
        if self.inbox_seen.is_none() {
            let heard = self.threads.iter().filter_map(|(id, s)| Some((id.clone(), s.heard_at.clone()?)));
            self.inbox_seen = Some(heard.collect());
            self.save_seen();
        }
        if let Some(id) = self.inbox_at.clone().filter(|_| self.inbox) {
            let events = timeline::of(&cli::store_dir(), &id);
            // Something new at the end of the open thread is scrolled into view.
            let newest = self.threads.get(&id).and_then(|s| s.last_at.clone());
            if events.len() != self.inbox_events.len() || newest != self.inbox_newest {
                self.inbox_jump = true;
            }
            self.inbox_newest = newest;
            self.inbox_events = events;
            self.load_said(&id, cx);
        }
    }

    /// Read what was said in the sessions of a task's agents. A session file
    /// runs to megabytes, so it is read off the main thread.
    fn load_said(&mut self, id: &str, cx: &mut Context<Self>) {
        if cfg!(test) && std::env::var_os("SKBD_CLAUDE_PROJECTS").is_none() {
            return;
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let task = id.clone();
            let read = move || skbd_ops::said::of(&skbd_ops::Store::at(cli::store_dir()), &task);
            let said = cx.background_executor().spawn(async move { read() }).await;
            let entries: Vec<Entry> = said
                .into_iter()
                .map(|said| Entry {
                    at: Some(said.at),
                    from: if said.agent { From::Reply } else { From::You },
                    text: said.text,
                })
                .collect();
            this.update(cx, |view, cx| {
                if view.inbox_at.as_deref() == Some(&id) && view.inbox_said != (id.clone(), entries.clone()) {
                    // More to read at the end keeps the thread at its end.
                    view.inbox_jump = true;
                    view.inbox_said = (id, entries);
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
    fn inbox_rows(&self) -> Vec<Row<'_>> {
        let done = self.drawer.then_some("done");
        let lanes = COLUMNS.iter().copied().chain(done);
        let mut rows: Vec<Row> = lanes
            .flat_map(
                |lane| if lane == "done" { self.board.lane(lane).iter().collect() } else { self.visible_tasks(lane) },
            )
            .map(|task| {
                let asking = self.asking_on(&task.id).is_some();
                let showing = self.drafts.iter().any(|d| d.preview.task.as_deref() == Some(&task.id));
                let unread = self.unread(&task.id);
                let last = self.threads.get(&task.id).and_then(|s| s.last_at.clone());
                let at = last.max(task.updated.clone()).unwrap_or_default();
                Row { task, rank: thread::rank(&task.lane, asking, showing, unread), at, unread, asking, showing }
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
        self.inbox_newest = self.threads.get(id).and_then(|s| s.last_at.clone());
        self.load_said(id, cx);
        self.selected = Some(id.to_string());
        self.inbox_jump = true;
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
        self.inbox_jump = true;
        self.act(format!("told {id}'s agent from its thread"), cx, move || {
            cli::run(|ops| skbd_ops::agents::tell(ops, &skbd_ops::agents::Tell { to: id, text, from: None }))
        });
    }

    /// Keys for the message box while it has the keyboard.
    pub fn inbox_typing_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        match textbox::key(&mut self.inbox_say, event, cx) {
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
        let badge = match (row.asking, row.showing, t.lane.as_str()) {
            (true, ..) => Some(("asks you", p.mine)),
            (_, true, _) => Some(("draft to read", p.accent_lt)),
            (_, _, "mine") => Some(("your move", p.mine)),
            _ => None,
        };
        let snippet = self.threads.get(&t.id).map(|s| s.snippet.clone()).unwrap_or_default();
        let name = t.id.clone();
        div()
            .id(SharedString::from(format!("thread-{}", t.id)))
            .debug_selector(move || format!("thread-{name}"))
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(2.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .border_1()
            .border_color(if open { p.accent } else { CLEAR })
            .when(open, |r| r.bg(mix(p.accent, CLEAR, 0.12)))
            .cursor_pointer()
            .hover(move |r| r.bg(mix(p.accent, CLEAR, 0.08)))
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
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.inbox_typing = false;
                view.audio.play("press");
                view.open_thread(&id, cx);
            }))
            .into_any_element()
    }

    /// How long ago something was. Hovering it shows the time itself.
    fn when(&self, key: String, at: &str, now: i64) -> gpui::Stateful<gpui::Div> {
        let p = self.palette;
        div()
            .id(SharedString::from(key))
            .flex_none()
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child(SharedString::from(derive::rel(Some(at), now)))
            .tooltip(crate::overlay::tip(derive::local(at), &p))
    }

    /// A message's text, drawn block by block as the markdown it is.
    fn written(&self, n: usize, text: &str, color: gpui::Rgba, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::markdown::{Kind, Mark, blocks};
        let p = self.palette;
        let draw = |b: usize, block: &crate::markdown::Block, cx: &mut Context<Self>| {
            let styles: Vec<_> = block
                .marks
                .iter()
                .map(|(range, mark)| {
                    let style = match mark {
                        Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
                        Mark::Code => HighlightStyle {
                            color: Some(p.accent_lt.into()),
                            background_color: Some(mix(p.accent, CLEAR, 0.12).into()),
                            ..Default::default()
                        },
                        Mark::Link => HighlightStyle { color: Some(p.accent_lt.into()), ..Default::default() },
                    };
                    (range.clone(), style)
                })
                .collect();
            self.selectable_styled(format!("message-{n}-{b}"), block.text.clone(), &styles, cx)
        };
        blocks(text)
            .iter()
            .enumerate()
            .map(|(b, block)| {
                let text = draw(b, block, cx);
                match &block.kind {
                    Kind::Heading => div().pt(px(3.)).text_size(px(13.)).font_weight(FontWeight::BOLD).child(text),
                    Kind::Para => div().child(text),
                    Kind::Item(depth, mark) => div()
                        .flex()
                        .gap(px(7.))
                        .pl(px(4. + 14. * *depth as f32))
                        .child(div().flex_none().text_color(color).child(SharedString::from(mark.clone())))
                        .child(div().flex_1().min_w(px(0.)).child(text)),
                    Kind::Code => div()
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .bg(gpui::Rgba { a: 0.3, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(11.))
                        .overflow_hidden()
                        .child(text),
                    Kind::Quote => div().pl(px(9.)).border_l_2().border_color(p.line).text_color(p.ink_dim).child(text),
                }
                .into_any_element()
            })
            .collect()
    }

    /// One message. `lead` is the first of a run from one sender, and only it names the sender.
    fn message(&self, n: usize, entry: &Entry, lead: bool, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (color, yours) = match &entry.from {
            From::Agent | From::Reply => (p.active, false),
            From::Peer(_) => (p.review, false),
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
            .flex()
            .flex_col()
            .gap(px(5.))
            .children(self.written(n, &entry.text, color, cx));
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .when(lead, |body| {
                body.child(div().text_size(px(10.)).text_color(color).child(SharedString::from(who(&entry.from))))
            })
            .child(div().flex().items_start().gap(px(10.)).child(text).children(when));
        // What you said is a tinted block on the right, as in any chat. The rest
        // runs down the left with a bar in the sender's colour.
        let margin = div().flex_none().w(gpui::relative(0.12));
        let row = div().debug_selector(move || format!("message-{n}")).flex().flex_none().w_full();
        let row = if lead { row.mt(px(10.)) } else { row };
        if yours {
            let block = body.px(px(11.)).py(px(6.)).rounded(px(8.)).bg(mix(color, CLEAR, 0.14));
            row.when(!lead, |row| row.mt(px(3.))).child(margin).child(block).into_any_element()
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
            .mt(px(10.))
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

    fn thread_pane(&self, t: &Task, now: i64, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let mut entries = thread::of(&t.body);
        // What was said in the agents' sessions joins what the record holds.
        if self.inbox_said.0 == t.id {
            entries.extend(self.inbox_said.1.iter().cloned());
        }
        // Messages and what happened between them, in the order of their times.
        // A message with no date is from before any of them.
        let mut parts: Vec<(&str, Result<(usize, &Entry), (usize, &Event)>)> = Vec::new();
        parts.extend(entries.iter().enumerate().map(|part| (part.1.at.as_deref().unwrap_or(""), Ok(part))));
        parts.extend(self.inbox_events.iter().enumerate().map(|part| (part.1.at.as_str(), Err(part))));
        parts.sort_by(|a, b| a.0.cmp(b.0));
        // A run of messages from one sender names the sender once. Something happening ends the run.
        let mut last: Option<&From> = None;
        let mut messages: Vec<AnyElement> = Vec::new();
        for (_, part) in parts {
            match part {
                Ok((n, entry)) => {
                    messages.push(self.message(n, entry, last != Some(&entry.from), now, cx));
                    last = Some(&entry.from);
                }
                Err((n, event)) => {
                    messages.push(self.happening(n, event, now, cx));
                    last = None;
                }
            }
        }
        let asked = self.ask_form(&t.id, cx);
        let draft = self.drafts.iter().find(|d| d.preview.task.as_deref() == Some(&t.id)).map(|d| {
            let (id, title) = (d.preview.id.clone(), d.preview.title.clone());
            div().flex().flex_none().items_center().gap(px(8.)).child(
                self.gold("thread-draft", format!("\u{270e} read the draft: {title}"))
                    .debug_selector(|| "thread-draft".to_string())
                    .on_click(cx.listener(move |view, _, _, cx| view.open_draft(&id, cx))),
            )
        });
        // Where the task stands now, as the board's own line at the end of the thread.
        let stands = (!t.reasons.is_empty()).then(|| {
            div()
                .debug_selector(|| "thread-stands".to_string())
                .flex_none()
                .mt(px(10.))
                .text_size(px(11.))
                .text_color(if t.lane == "mine" { p.mine } else { p.ink_faint })
                .child(SharedString::from(format!("now: {}", t.reasons.join(" \u{b7} "))))
        });
        let (details, terminal) = (t.id.clone(), t.id.clone());
        let term = self.needing(t, cx);
        let live = t.herdr().is_some_and(|h| h.status.is_some());
        let lines = if self.inbox_typing {
            self.textbox("thread-say", &self.inbox_say, |view| Some(&mut view.inbox_say), cx)
        } else if self.inbox_say.chars.is_empty() {
            let hint =
                if live { "message its agent  (r)" } else { "message its agent, which starts or resumes one  (r)" };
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
                            )),
                    )
                    .children(term.map(|term| {
                        self.button("thread-terminal", "terminal")
                            .on_click(cx.listener(move |view, _, _, cx| view.open_terminal(&terminal, &term, cx)))
                    }))
                    .child(
                        self.button("thread-details", "details")
                            .on_click(cx.listener(move |view, _, _, cx| view.open_detail(&details, cx))),
                    ),
            )
            .child(
                div()
                    .id("thread-scroll")
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .pr(px(4.))
                    .overflow_y_scroll()
                    .track_scroll(&self.inbox_scroll)
                    .when(messages.is_empty(), |list| {
                        list.child(div().text_color(p.ink_faint).child("nothing has been written on this task yet"))
                    })
                    .children(messages)
                    .children(stands),
            )
            .children(asked)
            .children(draft)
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
                        self.gold("thread-send", "send  \u{2318}\u{21b5}")
                            .debug_selector(|| "thread-send".to_string())
                            .on_click(cx.listener(|view, _, _, cx| view.send_thread(cx))),
                    ),
            )
    }

    /// The inbox, in place of the columns.
    pub fn inbox_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if std::mem::take(&mut self.inbox_jump) {
            self.inbox_scroll.scroll_to_bottom();
        }
        let p = self.palette;
        let now = derive::now();
        let rows = self.inbox_rows();
        let list: Vec<AnyElement> = rows.iter().map(|row| self.thread_row(row, now, cx)).collect();
        let open = self.inbox_at.as_deref().and_then(|id| self.shown_task(id));
        let pane = match open {
            Some(t) => self.thread_pane(t, now, cx),
            None => {
                div().flex().flex_1().items_center().justify_center().text_color(p.ink_faint).child("pick a thread")
            }
        };
        let panel = |body: AnyElement, wide: bool| {
            div()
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
            .flex()
            .flex_1()
            .min_h(px(0.))
            .gap(px(10.))
            .p(px(10.))
            .child(panel(
                div()
                    .id("inbox-list")
                    .h_full()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(400.))
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .when(list.is_empty(), |l| l.child(div().text_color(p.ink_faint).child("no threads")))
                    .children(list)
                    .into_any_element(),
                false,
            ))
            .child(panel(pane.into_any_element(), true))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

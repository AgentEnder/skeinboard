//! The terminals of the built-in multiplexer, shown inside the board.
//!
//! The daemon owns each terminal's process, so closing a view or the board
//! leaves it running. `Hub` follows the daemon's list and keeps one attached
//! `Session` for each terminal. A `Surface` draws one session and sends back
//! what is typed. A task's details host a surface for its agents' tabs, and
//! `Pane` hosts one for the terminals no task owns.

mod keys;
mod pane;
mod session;
mod surface;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::*;
use gpui::{Context, EventEmitter, SharedString, div, px};
use skbd_daemon_client::daemon::{Client, Event, OpenTerm, Request, TermInfo};

use crate::theme::{CLEAR, Palette, mix};
pub use pane::Pane;
pub use session::Session;
pub use surface::Surface;

/// What the watcher thread tells the hub.
enum Heard {
    Terms(Vec<TermInfo>),
    Focus(String),
    /// Something new to draw.
    Woke,
}

/// What the hub tells its subscribers. A change to the list of terminals is
/// a notification instead, so only a surface redraws for output.
pub enum News {
    /// Somebody asked for this terminal to be shown.
    Focus(String),
    /// A terminal has something new to draw.
    Woke,
}

/// The daemon's terminals, and the session attached to each one shown so far.
pub struct Hub {
    store: PathBuf,
    terms: Vec<TermInfo>,
    sessions: HashMap<String, Arc<Session>>,
    heard: UnboundedSender<Heard>,
    trouble: Option<SharedString>,
}

impl EventEmitter<News> for Hub {}

/// What the agent in a terminal is doing, in a word. `told` is what the
/// board last read of an agent that does not report to the daemon.
pub fn state_of(t: &TermInfo, told: Option<&str>) -> &'static str {
    if t.exited.is_some() {
        return "ended";
    }
    match t.state.as_deref().or(told) {
        Some("blocked") => "asking",
        Some("working") => "working",
        Some("idle") => "idle",
        _ => "running",
    }
}

/// The part of a terminal that a tab or a count shows.
fn shown_of(t: &TermInfo) -> (&str, &str, Option<&str>, Option<i32>) {
    (&t.term, &t.name, t.state.as_deref(), t.exited)
}

/// A button in a strip of tabs.
pub fn tab_button(id: impl Into<SharedString>, label: impl Into<crate::kit::Label>) -> gpui::base::Button {
    tab_row(id).child(label.into().draw())
}

/// What hovering a terminal's tab is told to its children by.
pub const TAB: &str = "term-tab";

fn tab_row(id: impl Into<SharedString>) -> gpui::base::Button {
    let id: SharedString = id.into();
    let name = id.to_string();
    crate::kit::button(id)
        .debug_selector(move || name)
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(9.))
        .h(px(24.))
        .rounded(px(5.))
        .text_size(px(11.))
        .cursor_pointer()
}

/// A terminal's tab: a dot for its state, its name, and the state in a word at the far end.
/// The ground of a tab. Only the open one has a fill, in the accent that marks a settings section.
pub fn tab_fill(shown: bool, p: &Palette) -> gpui::Rgba {
    if shown { mix(p.accent, CLEAR, 0.16) } else { CLEAR }
}

pub fn term_tab(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    state: &'static str,
    shown: bool,
    p: &Palette,
) -> gpui::base::Button {
    let dot = match state {
        "asking" => p.bad,
        "working" | "running" => p.good,
        _ => p.ink_faint,
    };
    tab_row(id)
        .group(TAB)
        .relative()
        .bg(tab_fill(shown, p))
        .text_color(if shown { p.ink } else { p.ink_dim })
        .child(div().flex_none().size(px(7.)).rounded_full().bg(dot))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
        .child(div().flex_none().text_color(p.ink_faint).child(state))
}

impl Hub {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (heard, mut hearing) = unbounded();
        cx.spawn(async move |this, cx| {
            while let Some(first) = hearing.next().await {
                // Output arrives in bursts. One redraw covers all of a burst.
                let mut batch = vec![first];
                while let Ok(more) = hearing.try_recv() {
                    batch.push(more);
                }
                let alive = this.update(cx, |hub, cx| {
                    let mut woke = false;
                    for item in batch {
                        match item {
                            Heard::Terms(terms) => {
                                hub.sessions.retain(|id, _| terms.iter().any(|t| t.term == *id));
                                // An agent reports its state at every step. Only a change is news.
                                let changed = !terms.iter().map(shown_of).eq(hub.terms.iter().map(shown_of));
                                hub.terms = terms;
                                if changed {
                                    cx.notify();
                                }
                            }
                            Heard::Focus(term) => cx.emit(News::Focus(term)),
                            Heard::Woke => woke = true,
                        }
                    }
                    if woke {
                        cx.emit(News::Woke);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let hub = Hub {
            store: skbd_config::config::store_dir(),
            terms: Vec::new(),
            sessions: HashMap::new(),
            heard,
            trouble: None,
        };
        // A test, or a board told to start nothing, has no daemon to watch.
        if !cfg!(test) && std::env::var_os("SKBD_NO_DAEMON").is_none() {
            hub.watch();
        }
        hub
    }

    /// Follow the daemon's terminals on a thread of its own, reconnecting
    /// when the daemon is replaced.
    fn watch(&self) {
        let store = self.store.clone();
        let heard = self.heard.clone();
        let _ = std::thread::Builder::new().name("terminals".into()).spawn(move || {
            loop {
                if let Ok(mut client) = Client::connect_or_start(&store)
                    && let Ok(reply) = client.request(&Request::Watch)
                {
                    let terms = reply.field::<Vec<TermInfo>>("terms").unwrap_or_default();
                    if heard.unbounded_send(Heard::Terms(terms)).is_err() {
                        return;
                    }
                    while let Ok(Some(event)) = client.next_event() {
                        let item = match event {
                            Event::Terms { terms } => Heard::Terms(terms),
                            Event::Focus { term } => Heard::Focus(term),
                            _ => continue,
                        };
                        if heard.unbounded_send(item).is_err() {
                            return;
                        }
                    }
                }
                if heard.is_closed() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    /// A terminal with no daemon behind it, already showing `shown`.
    #[cfg(any(test, feature = "pictures"))]
    pub fn seed(&mut self, name: &str, state: Option<&str>, shown: &[u8], cx: &mut Context<Self>) -> Arc<Session> {
        let term = format!("term-{name}");
        let session = Session::new(&term, 80, 24);
        session.feed(shown);
        let state = state.map(str::to_string);
        self.terms.push(TermInfo { term: term.clone(), name: name.to_string(), state, ..TermInfo::default() });
        self.sessions.insert(term, Arc::clone(&session));
        cx.notify();
        session
    }

    /// Drop a seeded terminal, as the daemon does once it forgets one.
    #[cfg(any(test, feature = "pictures"))]
    pub fn forget(&mut self, term: &str, cx: &mut Context<Self>) {
        self.terms.retain(|t| t.term != term);
        self.sessions.remove(term);
        cx.notify();
    }

    /// Every terminal the daemon hosts, the ended ones it still lists included.
    pub fn terms(&self) -> &[TermInfo] {
        &self.terms
    }

    pub fn info(&self, term: &str) -> Option<&TermInfo> {
        self.terms.iter().find(|t| t.term == term)
    }

    /// How many terminals are running.
    pub fn live(&self) -> usize {
        self.terms.iter().filter(|t| t.exited.is_none()).count()
    }

    /// How many terminals have an agent waiting on a person.
    pub fn asking(&self) -> usize {
        self.terms.iter().filter(|t| t.exited.is_none() && t.state.as_deref() == Some("blocked")).count()
    }

    /// Why the last thing asked of the daemon failed.
    pub fn trouble(&self) -> Option<SharedString> {
        self.trouble.clone()
    }

    /// The session for a terminal, attached the first time it is shown.
    pub fn session(&mut self, term: &str) -> Arc<Session> {
        if let Some(session) = self.sessions.get(term) {
            return Arc::clone(session);
        }
        let session = Session::new(term, 120, 40);
        let (woke, mut waking) = unbounded::<()>();
        let heard = self.heard.clone();
        // The reader's wake-ups join the hub's one stream of news.
        let _ = std::thread::Builder::new().name("term wake".into()).spawn(move || {
            while futures::executor::block_on(waking.next()).is_some() {
                if heard.unbounded_send(Heard::Woke).is_err() {
                    break;
                }
            }
        });
        match session.attach(&self.store, woke) {
            Ok(()) => self.trouble = None,
            Err(err) => self.trouble = Some(format!("{err:#}").into()),
        }
        self.sessions.insert(term.to_string(), Arc::clone(&session));
        session
    }

    /// Start a login shell in a new terminal, and name it.
    pub fn open_shell(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let home = skbd_config::config::home_dir().to_string_lossy().into_owned();
        let open = OpenTerm { name: "shell".into(), cwd: Some(home), ..OpenTerm::default() };
        let opened = Client::connect_or_start(&self.store)
            .and_then(|mut client| client.request(&Request::Open(open)))
            .and_then(|reply| reply.field::<TermInfo>("term"));
        cx.notify();
        match opened {
            Ok(info) => {
                let term = info.term.clone();
                self.terms.push(info);
                Some(term)
            }
            Err(err) => {
                self.trouble = Some(format!("{err:#}").into());
                None
            }
        }
    }

    /// Forget a terminal. A running one has its program ended first.
    pub fn end(&mut self, term: &str, cx: &mut Context<Self>) {
        let asked =
            Client::connect(&self.store).and_then(|mut c| c.request(&Request::Close { term: term.to_string() }));
        if let Err(err) = asked {
            self.trouble = Some(format!("{err:#}").into());
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_says_what_its_agent_is_doing() {
        let mut t = TermInfo::default();
        assert_eq!(state_of(&t, None), "running");
        assert_eq!(state_of(&t, Some("idle")), "idle", "the board's reading stands in for an agent that says nothing");
        t.state = Some("blocked".into());
        assert_eq!(state_of(&t, Some("idle")), "asking", "what the agent told the daemon comes first");
        t.exited = Some(0);
        assert_eq!(state_of(&t, None), "ended");
    }
}

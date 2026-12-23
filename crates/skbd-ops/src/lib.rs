//! What can be done to a task, an agent or a setting.
//!
//! The command line and the app both call these. Each takes [`Ops`] and its
//! own arguments, and returns what it did or an [`Error`] a caller can match on.
//! Nothing here prints or ends the process.

/// End an operation with a sentence for the person who asked.
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err($crate::Error::Other(anyhow::anyhow!($($arg)*)))
    };
}

pub mod agents;
pub mod changes;
pub mod comments;
pub mod edit;
pub mod github;
pub mod link;
pub mod plugins;
pub mod posting;
pub mod preview;
pub mod push;
pub use skbd_board::asks;
pub use skbd_board::said;
pub use skbd_board::thread;
pub use skbd_store::reconcile::FOLD_NOTE;
pub use skbd_store::timeline;
pub mod scan;
pub mod view;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use skbd_agents::mux::{self, Registry};
use skbd_board::jobs;
use skbd_config::config;
use skbd_store::model::{Agent, AutoReview, Front, Loop, MuxBlock, Ref, Request, Review};
use skbd_store::reading::{Reading, reading_of};
use skbd_store::refs;
pub use skbd_store::store::Store;
use skbd_store::store::{self, Record, Stack, Written};
use skbd_worktrees::worktrees;

/// Why an operation did not happen.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Worktrees(#[from] worktrees::Error),
    #[error(transparent)]
    Mux(#[from] mux::Error),
    #[error(transparent)]
    Config(#[from] config::Error),
    #[error("no task {0}")]
    NoTask(String),
    #[error("{id} has unreadable frontmatter. Fix {} by hand", .file.display())]
    Unreadable { id: String, file: PathBuf },
    #[error("not a task id: {0}")]
    NotATaskId(String),
    #[error("no task holds {0}")]
    NoHolder(String),
    /// The worktree a job on the task runs in could not be made.
    #[error("{id} has no worktree to work in: {source}")]
    NoWorktree { id: String, source: worktrees::Error },
    /// A repo named for a new task has no worktree to give it.
    #[error("{repo}: {source}")]
    Repo { repo: String, source: worktrees::Error },
    /// The task's agent has asked something, and a new job would answer it.
    #[error(
        "{id}'s agent is waiting on you in {at}. Answer it first (`skbd focus {id}`), or pass --force for a new agent"
    )]
    AgentWaiting { id: String, at: String },
    #[error(transparent)]
    Changes(#[from] skbd_worktrees::changes::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Error {
    /// A library error that travelled as `anyhow` comes back as its own kind.
    /// One with context laid over it stays whole, so no words are lost.
    fn from(err: anyhow::Error) -> Self {
        fn bare<T: std::error::Error + Send + Sync + 'static>(err: &anyhow::Error) -> bool {
            err.downcast_ref::<T>().is_some_and(|typed| typed.to_string() == err.to_string())
        }
        if bare::<worktrees::Error>(&err) {
            return err.downcast().map_or_else(Error::Other, Error::Worktrees);
        }
        if bare::<mux::Error>(&err) {
            return err.downcast().map_or_else(Error::Other, Error::Mux);
        }
        if bare::<config::Error>(&err) {
            return err.downcast().map_or_else(Error::Other, Error::Config);
        }
        Error::Other(err)
    }
}

impl Error {
    /// The repo that has no checkout, when that is what stopped the operation.
    pub fn missing_checkout(&self) -> Option<&str> {
        fn slug(err: &worktrees::Error) -> Option<&str> {
            match err {
                worktrees::Error::NoCheckout { slug, .. } => Some(slug),
                _ => None,
            }
        }
        match self {
            Error::Worktrees(source) | Error::NoWorktree { source, .. } | Error::Repo { source, .. } => slug(source),
            Error::Other(err) => err.chain().find_map(|cause| cause.downcast_ref::<worktrees::Error>()).and_then(slug),
            _ => None,
        }
    }
}

/// What every operation returns.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Something an operation did on the way to its outcome. A caller that
/// reports progress shows these whether the operation ended well or not.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Did(String),
    Warned(String),
}

/// A record whose frontmatter reads, ready to be changed and written back.
#[derive(Clone, Debug)]
pub struct Task {
    pub id: String,
    pub front: Front,
    pub body: String,
    pub file: PathBuf,
    pub archived: bool,
}

impl Task {
    pub fn record(&self) -> Record {
        Record {
            id: self.id.clone(),
            front: Some(self.front.clone()),
            body: self.body.clone(),
            file: self.file.clone(),
            archived: self.archived,
            stack_depth: 0,
        }
    }
}

/// One PR a task's own PR is stacked on or under, and the task that holds it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub task: String,
    pub r#ref: String,
}

/// One record as the JSON views show it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub lane: &'static str,
    /// Where it is on the review board, when it is there.
    pub reading: Option<Reading>,
    pub reasons: Vec<String>,
    pub stacked_on: Vec<Link>,
    pub stacked_under: Vec<Link>,
    pub confidence: Option<String>,
    pub refs: Vec<Ref>,
    /// Links no provider knows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub session: Option<String>,
    pub session_url: Option<String>,
    pub agents: Vec<Agent>,
    pub note: Option<String>,
    pub request: Option<Request>,
    pub r#loop: Option<Loop>,
    pub auto_review: Option<AutoReview>,
    pub reviews: BTreeMap<String, Review>,
    pub started_at: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub archived: bool,
    pub file: PathBuf,
    pub broken: bool,
}

static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+$").unwrap());
pub(crate) static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$").unwrap());

/// What every operation works through: one store and the multiplexers around it.
pub struct Ops {
    pub store: Store,
    pub mux: Registry,
    stack: RefCell<Option<Rc<Stack>>>,
    notes: RefCell<Vec<Note>>,
}

/// The ref a link addresses, with its kind. A link to something a plugin
/// reports is read by the patterns its manifest gives.
pub(crate) fn ref_of_url(url: &str) -> Option<Ref> {
    refs::ref_of_url(url).or_else(|| Links::load().named(url))
}

/// The patterns the plugins give for their links and ids, read once.
pub struct Links(Vec<skbd_plugin_api::Manifest>);

impl Links {
    pub fn load() -> Self {
        Links(config::manifests())
    }

    /// The ref that a link or an id names when a provider's pattern takes all of it.
    pub fn named(&self, typed: &str) -> Option<Ref> {
        refs::ref_of_url(typed).or_else(|| {
            let (named, kind) = skbd_scan::scan::links::written(typed, &self.0)?;
            Some(Ref::new(named, kind, Some(typed)))
        })
    }
}

impl Ops {
    /// The store the settings name, read now.
    pub fn open() -> Self {
        Ops::at(Store::open())
    }

    /// One store, wherever the settings point.
    pub fn at(store: Store) -> Self {
        let mux = Registry::at(store.clone());
        Ops::with(store, mux)
    }

    /// One store and the multiplexers to reach its agents through.
    pub fn with(store: Store, mux: Registry) -> Self {
        Ops { store, mux, stack: RefCell::new(None), notes: RefCell::new(Vec::new()) }
    }

    pub(crate) fn did(&self, what: String) {
        self.notes.borrow_mut().push(Note::Did(what));
    }

    pub(crate) fn warned(&self, what: String) {
        self.notes.borrow_mut().push(Note::Warned(what));
    }

    /// What the operations run so far did on the way, oldest first. Taking them empties the list.
    pub fn take_notes(&self) -> Vec<Note> {
        std::mem::take(&mut *self.notes.borrow_mut())
    }

    /// The stack index, built once per context.
    ///
    /// Whether a task is yours depends on PRs in other tasks, so one record
    /// cannot answer alone. `restack` drops it for callers that loop.
    pub fn stack(&self) -> Rc<Stack> {
        let mut kept = self.stack.borrow_mut();
        Rc::clone(kept.get_or_insert_with(|| Rc::new(store::stack_index(&self.store.list(true)))))
    }

    pub fn restack(&self) {
        *self.stack.borrow_mut() = None;
    }

    /// Accept whatever the caller already has.
    ///
    /// A worker knows its issue number and not the task id the store assigned,
    /// so every operation takes a task id, a URL, an `owner/repo#N` ref, a bare
    /// issue number, a Linear key, or an id a plugin says is its own, and
    /// resolves it the same way.
    pub fn resolve_id(&self, token: Option<&str>) -> Result<String> {
        let Some(token) = token.filter(|t| !t.is_empty()) else {
            bail!("need a task id, issue number, ref or URL");
        };
        if token.starts_with("t-") && self.store.find_file(token).is_some() {
            return Ok(token.to_string());
        }

        let named = if let Some(from_url) = ref_of_url(token) {
            Some(from_url.r#ref)
        } else if NUMBER.is_match(token) {
            Some(numbered(token)?)
        } else {
            Some(ref_named(token)).filter(|named| named != token)
        };

        if let Some(named) = named {
            let hits = self.store.find_by_refs(std::slice::from_ref(&named));
            return match hits.as_slice() {
                [one] => Ok(one.id.clone()),
                [] => Err(Error::NoHolder(named)),
                many => {
                    let ids: Vec<&str> = many.iter().map(|h| h.id.as_str()).collect();
                    bail!("{named} is held by {} tasks: {}", many.len(), ids.join(", "))
                }
            };
        }
        if self.store.find_file(token).is_some() {
            return Ok(token.to_string());
        }
        bail!("cannot resolve {token} to a task")
    }

    pub(crate) fn task_of(&self, id: &str) -> Result<Task> {
        let Some(rec) = self.store.read(id) else { return Err(Error::NoTask(id.to_string())) };
        let Some(front) = rec.front else {
            return Err(Error::Unreadable { id: id.to_string(), file: rec.file });
        };
        Ok(Task { id: rec.id, front, body: rec.body, file: rec.file, archived: rec.archived })
    }

    /// The task a token names, by any of the names `resolve_id` takes.
    pub fn must_read(&self, token: Option<&str>) -> Result<Task> {
        self.task_of(&self.resolve_id(token)?)
    }

    /// Read a record by task id and by nothing else.
    ///
    /// `spawn` is reachable from the board, and its id lands in a prompt, a
    /// tab label and an agent name. The permissive resolution above would
    /// take a URL or a bare number, so spawning uses this.
    pub fn must_read_task_id(&self, token: Option<&str>) -> Result<Task> {
        let Some(token) = token.filter(|t| jobs::is_task_id(t)) else {
            return Err(Error::NotATaskId(token.unwrap_or("(none)").to_string()));
        };
        self.task_of(token)
    }

    /// Write a task back, stamped as changed now.
    pub(crate) fn save(&self, task: &mut Task) -> Result<Written> {
        task.front.updated = Some(store::now());
        // An agent given a terminal again is back on the task.
        for agent in task.front.agents.iter_mut().filter(|agent| agent.mux.is_some()) {
            agent.detached = false;
        }
        // A finished task that is live again was put back by whoever is saving it.
        if store::is_terminal(&task.front.status) {
            task.front.reopened = None;
        } else if task.archived {
            task.front.reopened = Some(store::now());
        }
        Ok(self.store.write(&task.id, &task.front, &task.body)?)
    }

    /// The live status of one agent, from a listing of its own.
    pub fn status_of(&self, block: Option<&MuxBlock>) -> Option<String> {
        self.mux.status_of(block, &self.mux.live()).filter(|s| !s.is_empty())
    }

    /// The live status of each of a task's agents, in list order.
    pub fn statuses(&self, front: &Front) -> Vec<Option<String>> {
        self.mux.statuses(front, &self.mux.live())
    }

    /// One record as the JSON views show it.
    pub fn summary(&self, r: &Record) -> Summary {
        let stack = self.stack();
        let front = r.front_or_default();
        let links = |all: &HashMap<String, Vec<store::StackLink>>| -> Vec<Link> {
            all.get(&r.id)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|l| Link { task: l.task.clone(), r#ref: l.r#ref.clone() })
                .collect()
        };
        Summary {
            id: r.id.clone(),
            title: front.title,
            status: (!front.status.is_empty()).then_some(front.status),
            lane: store::lane_of(r.front.as_ref(), &stack),
            reading: r.front.as_ref().and_then(reading_of),
            reasons: store::reasons_of(r.front.as_ref(), &stack, false),
            stacked_on: links(&stack.parents_of),
            stacked_under: links(&stack.children_of),
            confidence: front.confidence,
            refs: front.refs,
            links: front.links,
            branch: front.branch,
            worktree: front.worktree,
            session: front.session,
            session_url: front.session_url,
            agents: front.agents,
            note: front.note,
            request: front.request,
            r#loop: front.r#loop,
            auto_review: front.auto_review,
            reviews: front.reviews,
            started_at: front.started_at,
            created: front.created,
            updated: front.updated,
            archived: r.archived,
            file: r.file.clone(),
            broken: r.front.is_none(),
        }
    }
}

/// A ref as it is shown, which for GitHub's is without the prefix.
pub(crate) fn strip_github(r: &str) -> &str {
    r.strip_prefix("github:").unwrap_or(r)
}

/// The ref a person means by an id they typed, written the way some plugin
/// says its ids are. An id is often typed in lowercase. What no plugin knows
/// is given back as it was typed.
pub(crate) fn ref_named(typed: &str) -> String {
    let known = config::manifests();
    let found = skbd_scan::scan::links::named(typed, &known);
    found.or_else(|| skbd_scan::scan::links::named(&typed.to_uppercase(), &known)).unwrap_or_else(|| typed.to_string())
}

/// The ref a bare number stands for: that number in the usual repo of the
/// one provider that has one set, as `<provider>.defaultRepo`.
fn numbered(number: &str) -> Result<String> {
    let known = config::manifests();
    let prefixes = known.iter().filter_map(|manifest| manifest.ids.as_ref()).map(|ids| ids.prefix.as_str());
    let usual = |prefix: &str| config::text(&format!("{prefix}.defaultRepo")).filter(|repo| !repo.is_empty());
    let named = prefixes.filter_map(|prefix| Some(format!("{prefix}:{}#{number}", usual(prefix)?))).next();
    let Some(named) = named else {
        bail!("{number} names no repo. Use owner/repo#{number}, or `skbd config set github.defaultRepo owner/repo`");
    };
    Ok(named)
}

/// The first `max` characters of a text.
pub(crate) fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

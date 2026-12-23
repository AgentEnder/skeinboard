//! The on-disk task store.
//!
//! One markdown file per task. Frontmatter holds the refs and the lifecycle.
//! The body holds the selection rationale and then whatever an agent reported.
//! A record stays readable with `cat` and editable by hand, which is the point
//! of files over a database. The skills write it, the board reads it, and
//! neither owns it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{Addressing, Extra, Front, Hold, Ref};
use crate::reading::reading_of;
use crate::refs::{locale_cmp, same_ref, task_id_of};
use skbd_config::config;
pub use skbd_plugin_api::item::FeedbackItem;

/// Live means it can still want something from you.
pub const LIVE: &[&str] = &["triaged", "queued", "running", "needs-input", "reproduced", "pr-open", "failed"];
pub const TERMINAL: &[&str] = &["not-reproducible", "done", "dismissed"];

/// Every status, live ones first.
pub fn statuses() -> Vec<&'static str> {
    LIVE.iter().chain(TERMINAL).copied().collect()
}

pub fn is_terminal(status: &str) -> bool {
    TERMINAL.contains(&status)
}

/// The main board's columns, left to right, then the lanes that are not columns
/// of it. `reading` holds the tasks that are only on the review board.
///
/// A lane is computed from the refs, never stored, so a card cannot be dragged
/// from one to another. The column is a readout of PR and agent state. Moving a
/// card means changing that state, which the per-card actions do.
pub const LANES: &[&str] = &["todo", "community", "active", "mine", "review", "ready", "reading", "done", "broken"];

/// The time now, as records write it.
pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A timestamp in milliseconds, or 0 when it is not one.
pub fn time(text: Option<&str>) -> i64 {
    text.and_then(|t| DateTime::parse_from_rfc3339(t.trim()).ok()).map_or(0, |d| d.timestamp_millis())
}

/// A timestamp in milliseconds as records write it.
pub fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// One task as read from disk.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub id: String,
    /// `None` when the frontmatter does not parse.
    pub front: Option<Front>,
    pub body: String,
    pub file: PathBuf,
    pub archived: bool,
    /// How far up a stack of PRs the task sits within its column.
    pub stack_depth: usize,
}

impl Record {
    /// The frontmatter, empty when the record is unreadable.
    pub fn front_or_default(&self) -> Front {
        self.front.clone().unwrap_or_default()
    }
}

/// A record's text split into frontmatter and body.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub front: Option<Front>,
    pub body: String,
    pub broken: bool,
}

static FRONTMATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^---\n(.*?)\n---\n?(.*)$").expect("a valid pattern"));

/// Split a record's text. A hand-edit that breaks the YAML must not take the
/// whole board down, so the record reads as unparseable and not as absent.
pub fn parse(raw: &str) -> Parsed {
    let Some(m) = FRONTMATTER.captures(raw) else {
        return Parsed { front: Some(Front::default()), body: raw.to_string(), broken: false };
    };
    let body = m[2].to_string();
    match serde_yaml::from_str::<Option<Front>>(&m[1]) {
        Ok(front) => Parsed { front: Some(front.unwrap_or_default()), body, broken: false },
        Err(_) => Parsed { front: None, body, broken: true },
    }
}

/// A record's text from its frontmatter and body.
pub fn render(front: &Front, body: &str) -> String {
    let yaml = serde_yaml::to_string(front).unwrap_or_default();
    format!("---\n{}\n---\n\n{}", yaml.trim_end(), body.trim_start())
}

/// What a write did.
#[derive(Clone, Debug)]
pub struct Written {
    pub changed: bool,
    pub file: PathBuf,
    pub archived: bool,
}

/// What other people said on one PR, issue or ticket.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Feedback {
    /// The ref's `updatedAt` when it was read, so a later scan can skip a ref
    /// that has not moved.
    #[serde(default)]
    pub stamp: Option<String>,
    #[serde(default)]
    pub items: Vec<FeedbackItem>,
}

/// A ticket's saved comments and when they were read.
#[derive(Clone, Debug, PartialEq)]
pub struct TicketComments {
    pub text: String,
    pub at: String,
}

static TICKET_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+)*$").expect("a valid pattern"));

/// The directory records, notes and the journal live in.
#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    /// The store the settings name.
    pub fn open() -> Self {
        Store { dir: config::store_dir() }
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Store { dir: dir.into() }
    }

    pub fn tasks(&self) -> PathBuf {
        self.dir.join("tasks")
    }

    pub fn done(&self) -> PathBuf {
        self.tasks().join(".done")
    }

    pub fn events(&self) -> PathBuf {
        self.dir.join("events.jsonl")
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(self.done())?;
        Ok(())
    }

    pub fn file_path(&self, id: &str, archived: bool) -> PathBuf {
        (if archived { self.done() } else { self.tasks() }).join(format!("{id}.md"))
    }

    /// A task's file and whether it is archived.
    pub fn find_file(&self, id: &str) -> Option<(PathBuf, bool)> {
        [false, true].into_iter().map(|archived| (self.file_path(id, archived), archived)).find(|(p, _)| p.exists())
    }

    /// Append to the journal. A record write must never fail because the
    /// journal is unwritable, so this reports nothing.
    pub fn journal(&self, entry: Value) {
        let mut line = serde_json::Map::new();
        line.insert("at".into(), json!(now()));
        if let Value::Object(fields) = entry {
            line.extend(fields);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(self.events()) {
            let _ = writeln!(file, "{}", Value::Object(line));
        }
    }

    pub fn read(&self, id: &str) -> Option<Record> {
        let (file, archived) = self.find_file(id)?;
        let parsed = parse(&std::fs::read_to_string(&file).ok()?);
        Some(Record { id: id.to_string(), front: parsed.front, body: parsed.body, file, archived, stack_depth: 0 })
    }

    /// Write a record, moving it between live and archived to match its status.
    ///
    /// Writes only when the rendered bytes actually change. An unconditional
    /// write would wake the board's file watcher on every scan, which turns a
    /// no-op sweep into a full re-render.
    pub fn write(&self, id: &str, front: &Front, body: &str) -> Result<Written> {
        self.ensure_dirs()?;
        let archived = is_terminal(&front.status);
        let target = self.file_path(id, archived);
        let stale = self.file_path(id, !archived);
        let next = render(front, body);

        let in_place = std::fs::read_to_string(&target).ok();
        let changed = in_place.as_deref() != Some(next.as_str());
        // A record moving between live and archived was last written where it is leaving.
        let had = in_place.or_else(|| std::fs::read_to_string(&stale).ok());
        if changed {
            std::fs::write(&target, &next)?;
            // What this write changed goes on the task's timeline.
            let was = had.as_deref().and_then(|had| parse(had).front);
            crate::timeline::note(&self.dir, id, &now(), &crate::timeline::changes(was.as_ref(), front));
        }
        if stale.exists() {
            std::fs::remove_file(&stale)?;
        }
        if changed {
            self.journal(json!({ "task": id, "status": front.status, "refs": front.ref_keys() }));
        }
        Ok(Written { changed, file: target, archived })
    }

    /// Every record, newest change first.
    /// One line in the board's log. A log that cannot be written costs nothing else.
    pub fn log(&self, what: &str, line: &str) {
        use std::io::Write;
        let stamp = chrono::Utc::now().format("%Y-%m-%d %H:%M:%SZ");
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("board.log")) {
            let _ = writeln!(file, "{stamp}  {what:<9} {line}");
        }
    }

    pub fn list(&self, include_done: bool) -> Vec<Record> {
        let _ = self.ensure_dirs();
        let mut out = Vec::new();
        let dirs = if include_done { vec![self.tasks(), self.done()] } else { vec![self.tasks()] };
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(id) = name.strip_suffix(".md") else { continue };
                if let Some(rec) = self.read(id) {
                    out.push(rec);
                }
            }
        }
        let updated = |r: &Record| r.front.as_ref().and_then(|f| f.updated.clone()).unwrap_or_default();
        out.sort_by(|a, b| updated(b).cmp(&updated(a)).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// The tasks already holding any of these refs, so a rescan updates in place.
    pub fn find_by_refs(&self, refs: &[String]) -> Vec<Record> {
        find_by_refs(refs, &self.list(true))
    }

    fn apart_file(&self) -> PathBuf {
        self.dir.join("apart.json")
    }

    fn apart_pairs(&self) -> Vec<(String, String)> {
        std::fs::read_to_string(self.apart_file())
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<(String, String)>>(&text).ok())
            .unwrap_or_default()
    }

    /// The links you told the board not to follow, as `a b` keys in both orders.
    /// Two refs kept apart stay on separate tasks whatever GitHub or Linear links.
    pub fn apart(&self) -> HashSet<String> {
        let mut keys = HashSet::new();
        for (a, b) in self.apart_pairs() {
            keys.insert(format!("{} {}", a.to_lowercase(), b.to_lowercase()));
            keys.insert(format!("{} {}", b.to_lowercase(), a.to_lowercase()));
        }
        keys
    }

    /// Add pairs of refs to keep apart.
    pub fn keep_apart(&self, pairs: &[(String, String)]) -> Result<()> {
        let mut had = self.apart_pairs();
        let keys = self.apart();
        had.extend(pairs.iter().filter(|(a, b)| !kept_apart(&keys, a, b)).cloned());
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.apart_file(), format!("{}\n", serde_json::to_string_pretty(&had)?))?;
        Ok(())
    }

    /// Follow the links between these refs again, whichever of them were kept apart.
    pub fn rejoin(&self, refs: &[String]) -> Result<()> {
        let had = self.apart_pairs();
        let among = |r: &str| refs.iter().any(|one| same_ref(one, r));
        let left: Vec<_> = had.iter().filter(|(a, b)| !(among(a) && among(b))).collect();
        if left.len() < had.len() {
            std::fs::write(self.apart_file(), format!("{}\n", serde_json::to_string_pretty(&left)?))?;
        }
        Ok(())
    }

    fn feedback_file(&self, r: &str) -> PathBuf {
        let mut slug = String::new();
        let mut gap = false;
        for c in r.to_lowercase().chars() {
            if c.is_ascii_alphanumeric() || ['_', '.', '-'].contains(&c) {
                slug.push(c);
                gap = false;
            } else if !gap {
                slug.push('-');
                gap = true;
            }
        }
        self.dir.join("feedback").join(format!("{slug}.json"))
    }

    /// Save what other people said on one PR, issue or ticket.
    pub fn write_feedback(&self, r: &str, stamp: Option<&str>, items: &[FeedbackItem]) -> Result<()> {
        let file = self.feedback_file(r);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let saved = Feedback { stamp: stamp.map(str::to_string), items: items.to_vec() };
        std::fs::write(file, serde_json::to_string_pretty(&saved)?)?;
        Ok(())
    }

    /// What a scan last saved for a ref, or `None` when none has read it.
    pub fn read_feedback(&self, r: &str) -> Option<Feedback> {
        serde_json::from_str(&std::fs::read_to_string(self.feedback_file(r)).ok()?).ok()
    }

    /// The comments waiting on a task, read from this store.
    pub fn feedback_of(&self, front: &Front) -> Vec<FeedbackItem> {
        let ignored: Vec<String> = config::get("feedback.ignore")
            .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
            .unwrap_or_default();
        feedback_of(front, &ignored, |r| self.read_feedback(r))
    }

    fn ticket_file(&self, key: &str, suffix: &str) -> Option<PathBuf> {
        TICKET_KEY.is_match(key).then(|| self.dir.join("tickets").join(format!("{key}{suffix}.md")))
    }

    /// Save a ticket's text as the scan last saw it, under its [`text_key`](crate::refs::text_key).
    pub fn write_ticket_text(&self, key: &str, text: &str) -> Result<()> {
        let Some(file) = self.ticket_file(key, "") else { return Ok(()) };
        let next = clip(text, 40000);
        if std::fs::read_to_string(&file).is_ok_and(|had| had == next) {
            return Ok(());
        }
        std::fs::create_dir_all(self.dir.join("tickets"))?;
        std::fs::write(file, next)?;
        Ok(())
    }

    /// A ticket's saved text, or `None` when no scan has captured it.
    pub fn read_ticket_text(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.ticket_file(key, "")?).ok()
    }

    /// Save a ticket's comments as the last refetch saw them. Empty means none.
    pub fn write_ticket_comments(&self, key: &str, text: &str) -> Result<()> {
        let Some(file) = self.ticket_file(key, ".comments") else { return Ok(()) };
        std::fs::create_dir_all(self.dir.join("tickets"))?;
        std::fs::write(file, clip(text, 60000))?;
        Ok(())
    }

    /// A ticket's saved comments and when they were read, or `None` when no
    /// refetch has read them.
    pub fn read_ticket_comments(&self, key: &str) -> Option<TicketComments> {
        let file = self.ticket_file(key, ".comments")?;
        let text = std::fs::read_to_string(&file).ok()?;
        let modified: DateTime<Utc> = std::fs::metadata(&file).ok()?.modified().ok()?.into();
        Some(TicketComments { text, at: modified.to_rfc3339_opts(SecondsFormat::Millis, true) })
    }
}

/// The first `max` characters of a text.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The records already holding any of these refs.
pub fn find_by_refs(refs: &[String], records: &[Record]) -> Vec<Record> {
    records
        .iter()
        .filter(|rec| {
            rec.front.as_ref().is_some_and(|f| f.refs.iter().any(|m| refs.iter().any(|r| same_ref(r, &m.r#ref))))
        })
        .cloned()
        .collect()
}

/// A new task for these refs. `None` when no ref can name it.
pub fn blank_task(refs: Vec<Ref>, title: &str, status: Option<&str>) -> Option<Front> {
    let id = task_id_of(&refs)?;
    Some(Front {
        id,
        title: title.to_string(),
        status: status.unwrap_or("triaged").to_string(),
        created: Some(now()),
        updated: Some(now()),
        refs,
        ..Front::default()
    })
}

// ---------------------------------------------------------------------------
// Derived state. Pure functions of a record, so the board's columns are
// testable without a window and the CLI and the app cannot disagree.
// ---------------------------------------------------------------------------

/// An issue or ticket nobody will work again.
///
/// GitHub says `closed`. A provider whose teams name their own states, as
/// Linear's do, gives a state type, and then that is what counts: completed,
/// canceled, or marked a duplicate.
pub fn finished_issue(r: &Ref) -> bool {
    match r.state_type.as_deref() {
        Some(kind) => ["completed", "canceled", "duplicate"].contains(&kind),
        None if r.is_linear() => false,
        None => r.state_is("closed"),
    }
}

/// A task that is nothing but duplicate tickets is not work at all.
pub fn only_duplicates(front: &Front) -> bool {
    !front.refs.is_empty() && front.refs.iter().all(|r| r.state_type.as_deref() == Some("duplicate"))
}

/// Changes requested that the author still has to answer. `openThreads` counts
/// the threads a reviewer spoke in since the last commit, so a reply after a
/// push keeps it the author's. With none, a push or resolving every thread
/// hands it back to the reviewer.
pub fn asked(r: &Ref) -> bool {
    r.review_decision.as_deref() == Some("CHANGES_REQUESTED")
        && (r.open_threads > 0 || (!r.pushed_since_review && !r.threads_resolved))
}

fn conflicting(r: &Ref) -> bool {
    r.mergeable.as_deref() == Some("CONFLICTING") || r.merge_state_status.as_deref() == Some("DIRTY")
}

fn behind(r: &Ref) -> bool {
    r.merge_state_status.as_deref() == Some("BEHIND")
}

/// A problem on somebody else's PR is theirs to fix first. It is shown on the
/// card, and the rebase is still one click away, but it does not put the task
/// in your column the way your own red check does.
fn blocked_pr(r: &Ref) -> bool {
    !r.theirs && (conflicting(r) || behind(r) || r.ci_is("failing") || asked(r))
}

/// The refs whose comments can be feedback on a task's own open PRs: those
/// PRs, and every issue and ticket the task holds. A task with no open PR of
/// yours has none.
pub fn feedback_sources(front: &Front) -> Vec<&Ref> {
    let own = |r: &Ref| r.is_pr() && r.is_open_pr() && !r.theirs;
    if !front.refs.iter().any(own) {
        return Vec::new();
    }
    front.refs.iter().filter(|r| own(r) || !r.is_pr()).collect()
}

/// The comments waiting on a task, oldest first. A comment waits when somebody
/// else wrote it after the PR's last commit and after the task's feedback was
/// last dismissed. A comment on an issue or ticket is measured against the
/// newest commit on any of the task's open PRs. An author named in `ignored`
/// never counts.
pub fn feedback_of(front: &Front, ignored: &[String], read: impl Fn(&str) -> Option<Feedback>) -> Vec<FeedbackItem> {
    let sources = feedback_sources(front);
    let dismissed = time(front.feedback_dismissed_at.as_deref());
    let pushed =
        sources.iter().filter(|r| r.is_pr()).map(|r| time(r.last_commit_at.as_deref())).max().unwrap_or(0).max(0);
    let ignored: HashSet<String> = ignored.iter().map(|n| n.to_lowercase()).collect();
    let mut out = Vec::new();
    for r in sources {
        let since = dismissed.max(if r.is_pr() { time(r.last_commit_at.as_deref()) } else { pushed });
        for item in read(&r.r#ref).map(|f| f.items).unwrap_or_default() {
            let author = item.author.clone().unwrap_or_default().to_lowercase();
            if time(item.at.as_deref()) > since && !ignored.contains(&author) {
                out.push(FeedbackItem { r#ref: Some(r.r#ref.clone()), ..item });
            }
        }
    }
    out.sort_by_key(|item| time(item.at.as_deref()));
    out
}

/// Why one PR ref needs a rebase, or `None`. One definition, so the sweep, the
/// scan and a spawned rebase agent cannot disagree about which PRs are stale.
pub fn stale_reason(r: &Ref) -> Option<&'static str> {
    if !r.is_open_pr() {
        return None;
    }
    if conflicting(r) {
        return Some("conflicting");
    }
    behind(r).then_some("behind")
}

/// Your draft whose checks passed. Nobody reviews a draft, so it waits on you
/// to mark it ready. One stacked on a draft waits on that draft first, because
/// a reviewer reads a stack from the bottom.
fn green_draft(r: &Ref, stack: &Stack) -> bool {
    r.state_is("draft") && !r.theirs && r.ci_is("passing") && !stack.on_draft.contains(&r.r#ref)
}

/// Your PR that a review found wanting, with nothing pushed since. While a
/// review loop runs its agent answers the review, so this is only yours once
/// no loop is on the task.
fn found_wanting(front: &Front, r: &Ref) -> bool {
    let Some(review) = front.reviews.get(&r.r#ref) else { return false };
    front.r#loop.is_none() && !r.theirs && review.verdict == "changes-needed" && review.commit == r.last_commit_at
}

/// A PR whose workflow runs are held until a maintainer approves them.
fn awaits_approval(r: &Ref) -> bool {
    r.ci_is("approval")
}

/// Somebody else's PR that has come back to you: you asked for changes and
/// they have pushed since. Their turn ended with that push.
pub(crate) fn rereview_pr(r: &Ref) -> bool {
    r.theirs
        && r.review_decision.as_deref() == Some("CHANGES_REQUESTED")
        && r.pushed_since_review
        && r.changes_requested_by_me
}

/// One PR in a stack, and the task that holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct StackLink {
    pub task: String,
    pub title: String,
    pub r#ref: String,
    /// The PR that sits on this one, when this is a parent.
    pub of: Option<String>,
}

/// Which PRs sit on top of which.
///
/// A PR is stacked when its base branch is the head branch of another open PR
/// in the same repo. It cannot land until the one under it does, whatever its
/// own reviews say, so the lanes need to know.
#[derive(Clone, Debug, Default)]
pub struct Stack {
    /// A stacked PR's ref to the ref of the PR under it.
    pub base_of: HashMap<String, String>,
    /// The stacked PRs whose base is still a draft.
    pub on_draft: HashSet<String>,
    /// A task to the tasks its PRs sit on.
    pub parents_of: HashMap<String, Vec<StackLink>>,
    /// A task to the tasks stacked on it.
    pub children_of: HashMap<String, Vec<StackLink>>,
    /// An issue or ticket to the unfinished tasks with an open PR for it.
    pub carried_by: HashMap<String, Vec<String>>,
}

/// Build the stack in one pass over every record, because the parent usually
/// lives in a different task.
pub fn stack_index(records: &[Record]) -> Stack {
    struct Open<'a> {
        task: &'a str,
        title: &'a str,
        r: &'a Ref,
    }
    let repo = |r: &Ref| r.r#ref.split('#').next().unwrap_or_default().to_string();
    let mut open: Vec<Open> = Vec::new();
    let mut by_head: HashMap<String, usize> = HashMap::new();
    for rec in records {
        let Some(front) = &rec.front else { continue };
        for r in front.open_prs() {
            open.push(Open { task: &rec.id, title: &front.title, r });
            if let Some(head) = r.head_ref_name.as_deref().filter(|h| !h.is_empty()) {
                by_head.insert(format!("{}|{head}", repo(r)), open.len() - 1);
            }
        }
    }

    let mut stack = Stack::default();
    for child in &open {
        let base = child.r.base_ref_name.as_deref().unwrap_or_default();
        let Some(parent) = by_head.get(&format!("{}|{base}", repo(child.r))).map(|at| &open[*at]) else { continue };
        if parent.r.r#ref == child.r.r#ref {
            continue;
        }
        stack.base_of.insert(child.r.r#ref.clone(), parent.r.r#ref.clone());
        if parent.r.state_is("draft") {
            stack.on_draft.insert(child.r.r#ref.clone());
        }
        if parent.task == child.task {
            continue;
        }
        stack.parents_of.entry(child.task.to_string()).or_default().push(StackLink {
            task: parent.task.to_string(),
            title: parent.title.to_string(),
            r#ref: parent.r.r#ref.clone(),
            of: Some(child.r.r#ref.clone()),
        });
        stack.children_of.entry(parent.task.to_string()).or_default().push(StackLink {
            task: child.task.to_string(),
            title: child.title.to_string(),
            r#ref: child.r.r#ref.clone(),
            of: None,
        });
    }
    // Which unfinished tasks have an open PR for each issue or ticket.
    for rec in records {
        let Some(front) = &rec.front else { continue };
        if is_terminal(&front.status) || front.open_prs().next().is_none() {
            continue;
        }
        for r in front.issues() {
            stack.carried_by.entry(r.r#ref.to_lowercase()).or_default().push(rec.id.clone());
        }
    }
    stack
}

fn yours(r: &Ref) -> bool {
    !r.beyond && !r.unresolved && r.handed_to.is_none()
}

/// Whether work on an issue has begun, where its provider says. A GitHub
/// issue has no such state, so an open one counts.
fn started(r: &Ref) -> bool {
    match r.state_type.as_deref() {
        Some(kind) => kind == "started",
        None => !r.is_linear(),
    }
}

/// Tickets and issues still in progress on a task whose PRs of yours have all
/// merged. The work landed, so what is left is a decision: close the ticket,
/// or say what it still needs. One that was never started is plain backlog.
pub fn left_open(front: &Front) -> Vec<&Ref> {
    if front.open_prs().next().is_some() || !front.prs().any(|r| r.state_is("merged") && !r.theirs) {
        return Vec::new();
    }
    front.issues().filter(|r| yours(r) && !finished_issue(r) && started(r)).collect()
}

/// Whether a task's part is over while its ticket goes on in another task.
///
/// A ticket can take several PRs, each a task of its own. Once this task's PR
/// has merged, the ticket is still open only because of the others, and it is
/// their cards that say so. Without an open PR elsewhere the ticket is back to
/// needing work, and this task says that.
fn passed_on(front: &Front, stack: &Stack) -> bool {
    if front.open_prs().next().is_some() || !front.prs().any(|r| r.state_is("merged")) {
        return false;
    }
    let left: Vec<&Ref> = front.issues().filter(|r| yours(r) && !finished_issue(r)).collect();
    let elsewhere = |r: &&Ref| {
        stack.carried_by.get(&r.r#ref.to_lowercase()).is_some_and(|ids| ids.iter().any(|id| *id != front.id))
    };
    !left.is_empty() && left.iter().all(elsewhere)
}

/// A PR that cannot be merged as it stands.
fn broken_pr(r: &Ref) -> bool {
    conflicting(r) || r.ci_is("failing")
}

fn approved(r: &Ref) -> bool {
    r.review_decision.as_deref() == Some("APPROVED")
}

/// Approved, clean, and with nothing under it still waiting to merge.
///
/// Approval alone is not enough. An approved PR with conflicts or a red check
/// cannot be merged, and on somebody else's PR that is not yours to fix, so
/// calling it landable would put a card in your column with nothing to do.
fn landable(r: &Ref, stack: &Stack) -> bool {
    approved(r) && !broken_pr(r) && !r.ci_is("pending") && !stack.base_of.contains_key(&r.r#ref)
}

/// Somebody else's approved PR with nothing under it. The review is over, so
/// what is left is CI and the merge, and both are a maintainer's to see through.
/// A branch that takes no push from you is the exception once it needs fixing,
/// because only its author can fix it.
fn approved_theirs(r: &Ref, stack: &Stack) -> bool {
    r.theirs && approved(r) && !stack.base_of.contains_key(&r.r#ref)
}

/// Whether a manual hold still stands.
///
/// A hold says "I looked, this is waiting on somebody else", a judgement the
/// refs cannot make. It records each open PR's last commit when it is placed
/// and lapses the moment one of them moves, so a held card comes back on its
/// own when the other person acts. It is over once the PR it waited on has
/// merged, or nothing is left open on a task that nobody put back.
pub fn hold_of(front: &Front) -> Option<&Hold> {
    let hold = front.hold.as_ref()?;
    let moved = front.open_prs().any(|r| hold.commits.get(&r.r#ref).cloned().flatten() != r.last_commit_at);
    let over = hold_landed(front) || (settled(front) && front.reopened.is_none());
    (!moved && !over).then_some(hold)
}

/// Whether a PR that was open when the hold was placed has merged, with no PR left open.
fn hold_landed(front: &Front) -> bool {
    let waited = |r: &Ref| front.hold.as_ref().is_some_and(|hold| hold.commits.contains_key(&r.r#ref));
    front.open_prs().next().is_none() && front.prs().any(|r| r.state_is("merged") && waited(r))
}

/// Whether a link between two refs is one the board was told not to follow.
pub fn kept_apart(keys: &HashSet<String>, a: &str, b: &str) -> bool {
    keys.contains(&format!("{} {}", a.to_lowercase(), b.to_lowercase()))
}

/// The snapshot a new hold is measured against.
pub fn hold_for(front: &Front, note: Option<&str>) -> Hold {
    let commits: BTreeMap<String, Option<String>> =
        front.open_prs().map(|r| (r.r#ref.clone(), r.last_commit_at.clone())).collect();
    Hold { on: "community".into(), at: Some(now()), commits, note: note.map(str::to_string), extra: Extra::new() }
}

/// A PR GitHub would merge right now.
///
/// Stricter than `landable`: the checks have to have actually passed, not merely
/// not failed, and GitHub has to report the branch mergeable and up to date. A
/// draft never qualifies, and neither does a PR stacked on an unmerged one.
pub fn merge_ready(r: &Ref, stack: &Stack) -> bool {
    r.state_is("open")
        && approved(r)
        && r.ci_is("passing")
        && r.mergeable.as_deref() == Some("MERGEABLE")
        && !["BEHIND", "DIRTY", "BLOCKED"].contains(&r.merge_state_status.as_deref().unwrap_or_default())
        && !stack.base_of.contains_key(&r.r#ref)
}

/// Open issues of yours on a task that was found not reproducible.
///
/// The finding ends the work, not the issue. Somebody still has to close it or
/// tell the reporter, so the task is yours until the issue is closed.
pub fn unclosed(front: &Front) -> Vec<&Ref> {
    if front.status != "not-reproducible" {
        return Vec::new();
    }
    front.issues().filter(|r| r.state_is("open") && yours(r)).collect()
}

/// Somebody else's open PRs with a review verdict you have not delivered, each
/// with its verdict. A verdict is owed while it is for the PR's current commit
/// and you have not reviewed the PR on GitHub since it was recorded.
pub fn verdicts_owed(front: &Front) -> Vec<(&Ref, &str)> {
    front
        .open_prs()
        .filter_map(|r| {
            let v = front.reviews.get(&r.r#ref)?;
            if !r.theirs || v.commit != r.last_commit_at {
                return None;
            }
            let reviewed_since = time(r.my_review_at.as_deref()) > time(v.at.as_deref());
            (!reviewed_since).then_some((r, v.verdict.as_str()))
        })
        .collect()
}

/// A PR's head commit, as a key that changes when a push lands.
pub fn commit_of(r: &Ref) -> String {
    format!("{}@{}", r.r#ref, r.last_commit_at.as_deref().unwrap_or_default())
}

/// True while feedback on a PR is being addressed: an agent was sent to do it
/// and no commit has followed. A push ends it, and so does the agent's report.
fn addressing(front: &Front, r: &Ref) -> bool {
    front.addressing.as_ref().is_some_and(|a| a.commits.contains(&commit_of(r)))
}

/// Record that an agent was sent to address feedback on the task's open PRs of yours.
pub fn note_addressing(front: &mut Front, at: &str) {
    let commits: Vec<String> = front.open_prs().filter(|r| !r.theirs).map(commit_of).collect();
    if !commits.is_empty() {
        front.addressing = Some(Addressing { commits, at: Some(at.to_string()) });
    }
}

/// True while a review loop owes the task its next step. Work and a fix are
/// each followed by a review, and a review that asked for changes by a fix.
/// A loop waiting on its reviewer's verdict owes nothing.
pub(crate) fn loop_owes(front: &Front) -> bool {
    let Some(active) = front.r#loop.as_ref() else { return false };
    let from = ["pr-open", "triaged"].contains(&front.status.as_str());
    let pr = front.open_prs().find(|r| !r.theirs).or_else(|| front.open_prs().find(|r| !r.read_only));
    let (true, None, Some(pr)) = (from, &front.request, pr) else { return false };
    if active.last.as_deref() != Some("review") {
        return true;
    }
    let (sent, review) = (time(active.sent_at.as_deref()), front.reviews.get(&pr.r#ref));
    review.is_some_and(|v| v.verdict == "changes-needed" && sent != 0 && time(v.at.as_deref()) >= sent)
}

/// True when a review loop sent a review and the reviewer stopped without a
/// verdict. A review in progress keeps its task `running`, so a task that is
/// back to waiting with no verdict since the review was sent has lost it.
pub fn review_lost(front: &Front) -> bool {
    let Some(active) = front.r#loop.as_ref() else { return false };
    let waiting = ["pr-open", "triaged"].contains(&front.status.as_str()) && front.request.is_none();
    if !waiting || active.last.as_deref() != Some("review") {
        return false;
    }
    let sent = time(active.sent_at.as_deref());
    let answered = |r: &Ref| front.reviews.get(&r.r#ref).is_some_and(|v| time(v.at.as_deref()) >= sent);
    sent != 0 && !front.open_prs().any(answered)
}

/// An open PR that changes were requested on and that was pushed since, on a
/// task with auto review where nothing else is going on. The request is a
/// review's verdict or your own on GitHub. `sent` picks the PRs whose last
/// commit was, or was not, already sent to a reviewer.
fn auto_review_of(front: &Front, sent: bool) -> Option<&Ref> {
    let auto = front.auto_review.as_ref()?;
    let idle = ["pr-open", "triaged"].contains(&front.status.as_str());
    if !idle || front.request.is_some() || front.r#loop.is_some() {
        return None;
    }
    front.open_prs().find(|r| {
        let Some(last) = r.last_commit_at.as_ref() else { return false };
        let verdict = front.reviews.get(&r.r#ref);
        let commit = verdict.and_then(|v| v.commit.as_ref());
        let refused = verdict.is_some_and(|v| v.verdict == "changes-needed") && commit.is_some();
        (auto.sent.get(&r.r#ref) == Some(last)) == sent
            && commit != Some(last)
            && r.review_decision.as_deref() != Some("APPROVED")
            && (refused || rereview_pr(r))
    })
}

/// The PR that auto review owes a review: pushed after changes were requested.
pub fn auto_review_owed(front: &Front) -> Option<&Ref> {
    auto_review_of(front, false)
}

/// The PR whose auto review ended with no verdict. Your own review of the push answers it.
pub(crate) fn auto_review_lost(front: &Front) -> Option<&Ref> {
    auto_review_of(front, true).filter(|r| time(r.my_review_at.as_deref()) <= time(r.last_commit_at.as_deref()))
}

/// Record that the last commit of `pr` was sent to a reviewer, so auto review sends it once.
pub fn note_review_sent(front: &mut Front, pr: &Ref) {
    if let (Some(auto), Some(last)) = (front.auto_review.as_mut(), &pr.last_commit_at) {
        auto.sent.insert(pr.r#ref.clone(), last.clone());
    }
}

/// Which column a task belongs in.
///
/// `mine` is the only lane that is a to-do list. The split matters because a PR
/// sitting on a red check and a PR sitting on a reviewer look identical in a flat
/// table and need opposite things from you.
pub fn lane_of(front: Option<&Front>, stack: &Stack) -> &'static str {
    let Some(front) = front else { return "broken" };
    if !unclosed(front).is_empty() {
        return "mine";
    }
    if is_terminal(&front.status) {
        return "done";
    }
    // A failure on a task with nothing left open is over with the work.
    let stopped = front.status == "needs-input" || (front.status == "failed" && !settled(front));
    // An agent that stopped to ask outranks a hold. Nothing else does.
    if !stopped && hold_of(front).is_some() {
        return "community";
    }
    // Somebody else's PR is on the review board alone while its review is yours to do.
    if reading_of(front).is_some_and(|reading| reading.alone) {
        return "reading";
    }
    let open: Vec<&Ref> = front.open_prs().collect();

    if stopped {
        return "mine";
    }
    // An agent on the task outranks the task's problems. A rebase is started
    // because the PR is stale, so checking staleness first would pin the card in
    // `mine` for exactly as long as the work to fix it is running.
    // `reproduced` is a worker's midpoint: it has seen the bug and is on the fix.
    if ["running", "queued", "reproduced"].contains(&front.status.as_str()) {
        return "active";
    }
    // A review or a fix the board is about to send is work in motion too,
    // before its agent has started.
    if loop_owes(front) || auto_review_owed(front).is_some() {
        return "active";
    }
    if review_lost(front) || auto_review_lost(front).is_some() {
        return "mine";
    }
    if !verdicts_owed(front).is_empty() {
        return "mine";
    }
    if open.iter().any(|r| blocked_pr(r) || rereview_pr(r) || awaits_approval(r)) {
        return "mine";
    }

    if open.iter().any(|r| (!r.theirs || approved_theirs(r, stack)) && r.ci_is("pending")) {
        return "active";
    }

    // Nothing left but the merge button: approved, green and mergeable. It gets
    // a column of its own so it cannot be lost among cards that still need work.
    // A PR whose feedback is being addressed has work left, however green it is.
    if open.iter().any(|r| merge_ready(r, stack) && !addressing(front, r)) {
        return "ready";
    }
    // Approved beats unreviewed. An approved PR is yours to land, and a sibling
    // still waiting on a reviewer must not hide that from you. An approved PR
    // stacked on an unmerged one is not landable, so it does not count.
    if open.iter().any(|r| landable(r, stack) || (approved_theirs(r, stack) && !r.read_only)) {
        return "mine";
    }
    if open.iter().any(|r| green_draft(r, stack) || found_wanting(front, r)) {
        return "mine";
    }
    // Only other people's PRs, and none of them waiting on you: the work is in
    // progress in somebody else's hands. One PR of your own makes it `review`.
    if !open.is_empty() {
        return if open.iter().all(|r| r.theirs) { "community" } else { "review" };
    }

    if settled(front) || passed_on(front, stack) {
        // Somebody put it back, so only they can say it is over.
        return if front.reopened.is_some() { "mine" } else { "done" };
    }
    if left_open(front).is_empty() { "todo" } else { "mine" }
}

/// Unfinished tickets of yours that were filed after every PR on the task had
/// merged. Those PRs are background the ticket cites, not the work it asks for.
fn filed_since(front: &Front) -> Vec<&Ref> {
    let merged: Vec<&Ref> = front.prs().filter(|r| r.state_is("merged")).collect();
    if merged.is_empty() || merged.iter().any(|r| r.merged_at.is_none()) {
        return Vec::new();
    }
    let last = merged.iter().map(|r| time(r.merged_at.as_deref())).max().unwrap_or(0);
    front
        .issues()
        .filter(|r| yours(r) && !finished_issue(r) && r.created_at.is_some() && time(r.created_at.as_deref()) > last)
        .collect()
}

/// Whether nothing open is left on a task: every PR is merged or closed and
/// every issue or ticket is finished. An issue closed with no PR at all counts
/// too. An issue that is not yours does not hold your task open, and neither
/// does anything once somebody else's PR on the task has merged.
pub fn settled(front: &Front) -> bool {
    let prs: Vec<&Ref> = front.prs().collect();
    let any_open = prs.iter().any(|r| r.is_open_pr());
    // Somebody else's PR that merged was yours only to review or to wait for.
    // A ticket about it that nobody closed does not keep the task open.
    if !prs.is_empty()
        && prs.iter().all(|r| r.theirs)
        && !any_open
        && prs.iter().any(|r| r.state_is("merged"))
        && filed_since(front).is_empty()
    {
        return true;
    }
    let issues: Vec<&Ref> = front.issues().filter(|r| yours(r)).collect();
    !any_open && (!prs.is_empty() || !issues.is_empty()) && issues.iter().all(|r| finished_issue(r))
}

/// Who a task's ticket went to, when that leaves nothing of yours on the task.
///
/// An issue or ticket assigned to somebody else is their work now. The task
/// goes with it unless something of yours is still open there: a PR you wrote
/// or asked for changes on, or another issue or ticket that is still yours.
pub fn handed_off(front: &Front) -> Option<&str> {
    let handed = front.issues().find_map(|r| r.handed_to.as_deref())?;
    if front.open_prs().any(|r| !r.theirs || r.changes_requested_by_me) {
        return None;
    }
    front.issues().filter(|r| yours(r)).all(finished_issue).then_some(handed)
}

/// Position inside `mine`: the cheapest move that unblocks the most, first.
///
/// An idling agent outranks everything because it is burning a session waiting
/// for an answer. An approved PR outranks a conflict because landing it takes
/// one command and releases whoever is waiting on it.
pub fn urgency_of(front: Option<&Front>, stack: &Stack) -> u8 {
    let Some(front) = front else { return 9 };
    if front.status == "needs-input" {
        return 0;
    }
    if front.status == "failed" {
        return 1;
    }
    let open: Vec<&Ref> = front.open_prs().collect();
    if open.iter().any(|r| landable(r, stack)) {
        return 2;
    }
    if open.iter().any(|r| rereview_pr(r) || awaits_approval(r) || green_draft(r, stack)) {
        return 3;
    }
    if open.iter().any(|r| !r.theirs && asked(r)) {
        return 3;
    }
    if open.iter().any(|r| (!r.theirs || (approved_theirs(r, stack) && !r.read_only)) && r.ci_is("failing")) {
        return 4;
    }
    if open.iter().any(|r| conflicting(r)) {
        return 5;
    }
    if open.iter().any(|r| behind(r)) {
        return 6;
    }
    7
}

fn confidence_of(front: Option<&Front>) -> u8 {
    match front.and_then(|f| f.confidence.as_deref()) {
        Some("high") => 0,
        Some("medium") => 1,
        Some("low") => 2,
        _ => 3,
    }
}

fn stamp_of(rec: &Record) -> i64 {
    let front = rec.front.as_ref();
    let text = front.and_then(|f| f.updated.as_deref().or(f.created.as_deref()));
    time(text)
}

/// Order one column's cards.
///
/// Each column answers a different question, so each takes a different key.
/// `review` deliberately sorts oldest-first: a record the scan has not changed
/// in nine days is a PR where nothing has happened, and that is the one needing
/// a nudge. Newest-first would bury it.
pub fn sort_lane(lane: &str, mut rows: Vec<Record>, stack: &Stack) -> Vec<Record> {
    match lane {
        "mine" => rows.sort_by(|a, b| {
            urgency_of(a.front.as_ref(), stack)
                .cmp(&urgency_of(b.front.as_ref(), stack))
                .then_with(|| stamp_of(b).cmp(&stamp_of(a)))
        }),
        "review" | "community" => rows.sort_by_key(stamp_of),
        "todo" => rows.sort_by(|a, b| {
            confidence_of(a.front.as_ref())
                .cmp(&confidence_of(b.front.as_ref()))
                .then_with(|| stamp_of(b).cmp(&stamp_of(a)))
        }),
        _ => rows.sort_by_key(|row| std::cmp::Reverse(stamp_of(row))),
    }
    rows
}

/// Every task grouped into its lane, each column already in reading order.
pub fn lanes(rows: Vec<Record>, stack: &Stack) -> BTreeMap<&'static str, Vec<Record>> {
    let mut out: BTreeMap<&'static str, Vec<Record>> = LANES.iter().map(|l| (*l, Vec::new())).collect();
    for rec in rows {
        if rec.front.as_ref().is_some_and(only_duplicates) {
            continue;
        }
        out.entry(lane_of(rec.front.as_ref(), stack)).or_default().push(rec);
    }
    for lane in LANES {
        let rows = out.remove(lane).unwrap_or_default();
        out.insert(lane, nest_stacks(sort_lane(lane, rows, stack), stack));
    }
    out
}

/// Pull each stacked task up beneath the task it sits on, when both are in the
/// same column, and record how deep it is.
///
/// A stack reads bottom-up: the card at depth 0 is the one to deal with first.
/// A child whose parent is in another column stays where the sort put it.
fn nest_stacks(rows: Vec<Record>, stack: &Stack) -> Vec<Record> {
    let here: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let parent_here = |id: &str| {
        stack.parents_of.get(id).is_some_and(|parents| parents.iter().any(|p| here.contains(p.task.as_str())))
    };

    let mut order: Vec<(String, usize)> = Vec::new();
    let mut placed: HashSet<String> = HashSet::new();
    fn place(
        id: &str,
        depth: usize,
        stack: &Stack,
        here: &HashSet<&str>,
        placed: &mut HashSet<String>,
        order: &mut Vec<(String, usize)>,
    ) {
        if !placed.insert(id.to_string()) {
            return;
        }
        order.push((id.to_string(), depth));
        for child in stack.children_of.get(id).map(Vec::as_slice).unwrap_or_default() {
            if here.contains(child.task.as_str()) {
                place(&child.task, depth + 1, stack, here, placed, order);
            }
        }
    }
    for rec in &rows {
        if !parent_here(&rec.id) {
            place(&rec.id, 0, stack, &here, &mut placed, &mut order);
        }
    }
    // A cycle cannot happen on GitHub, but a hand-edited record could fake one.
    for rec in &rows {
        place(&rec.id, 0, stack, &here, &mut placed, &mut order);
    }

    let mut by_id: HashMap<String, Record> = rows.into_iter().map(|r| (r.id.clone(), r)).collect();
    order
        .into_iter()
        .filter_map(|(id, depth)| by_id.remove(&id).map(|rec| Record { stack_depth: depth, ..rec }))
        .collect()
}

pub const PRIORITY_NAMES: &[&str] = &["urgent", "high", "medium", "low"];
static PRIORITY_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^priority:\s*(critical|urgent|high|medium|low)$").expect("a valid pattern"));

/// The most pressing priority any of a task's refs carries.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Priority {
    pub rank: i64,
    pub name: &'static str,
}

/// What a task's refs say about it as a whole.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rollup {
    pub priority: Option<Priority>,
    pub projects: Vec<String>,
    pub labels: Vec<String>,
}

/// What a task's refs say about it as a whole.
///
/// Priority is the most pressing one any ref carries: Linear's own field, or a
/// GitHub `priority:` label. Labels are everything else, from both, once each.
/// Projects are Linear's.
pub fn rollup(front: &Front) -> Rollup {
    let mut rank = 0i64;
    let mut seen: HashSet<String> = HashSet::new();
    let mut labels: Vec<String> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    let mut press = |at: i64| rank = if rank == 0 { at } else { rank.min(at) };
    for r in &front.refs {
        // What somebody else's issue is labelled says nothing about this task.
        if r.beyond || r.unresolved {
            continue;
        }
        if let Some(p) = r.priority.filter(|p| (1..=4).contains(p)) {
            press(p);
        }
        if let Some(project) = r.project.as_ref().filter(|p| !p.is_empty() && !projects.contains(p)) {
            projects.push(project.clone());
        }
        for name in &r.labels {
            if let Some(p) = PRIORITY_LABEL.captures(name) {
                let word = p[1].to_lowercase();
                let word = if word == "critical" { "urgent" } else { word.as_str() };
                press(PRIORITY_NAMES.iter().position(|n| *n == word).map_or(0, |at| at as i64 + 1));
            } else if seen.insert(name.to_lowercase()) {
                labels.push(name.clone());
            }
        }
    }
    projects.sort();
    labels.sort_by(|a, b| locale_cmp(a, b));
    Rollup {
        priority: (rank > 0).then(|| Priority { rank, name: PRIORITY_NAMES[rank as usize - 1] }),
        projects,
        labels,
    }
}

fn strip_adapter(r: &str) -> &str {
    r.strip_prefix("github:").or_else(|| r.strip_prefix("linear:")).unwrap_or(r)
}

fn strip_github(r: &str) -> &str {
    r.strip_prefix("github:").unwrap_or(r)
}

/// Why a task is where it is, as short lines.
///
/// The terminal wants all of them. The board does not: each PR row there already
/// shows that PR's CI, review and merge state as chips, so repeating them as
/// badges says everything twice. `beyond_rows` keeps only what a row cannot show.
pub fn reasons_of(front: Option<&Front>, stack: &Stack, beyond_rows: bool) -> Vec<String> {
    let Some(front) = front else { return vec!["unparseable record".to_string()] };
    let mut out = Vec::new();
    if let Some(hold) = hold_of(front) {
        let note = hold.note.as_deref().filter(|n| !n.is_empty()).map(|n| format!(" ({n})")).unwrap_or_default();
        out.push(format!("held: waiting on the community{note}"));
    } else if hold_landed(front) {
        out.push("the hold lapsed: the PR merged".to_string());
    } else if front.hold.is_some() && front.open_prs().next().is_some() {
        out.push("the hold lapsed: the branch moved".to_string());
    }
    if review_lost(front) {
        out.push("its review stopped without a verdict: review it again or stop the loop".to_string());
    }
    if let Some(r) = auto_review_lost(front) {
        out.push(format!(
            "{} was pushed, and its auto review gave no verdict: review it again",
            strip_github(&r.r#ref)
        ));
    }
    if front.reopened.is_some() && !is_terminal(&front.status) && (settled(front) || passed_on(front, stack)) {
        out.push("put back on the board with nothing left open: mark it done when you are finished".to_string());
    }
    for (r, verdict) in verdicts_owed(front) {
        let found = if verdict == "passed" { "passed" } else { "found changes needed" };
        out.push(format!("{} review {found}: post it or approve on GitHub", strip_github(&r.r#ref)));
    }
    for r in unclosed(front) {
        out.push(format!("not reproducible, {} is still open: close it or reply", strip_github(&r.r#ref)));
    }
    if lane_of(Some(front), stack) == "mine" {
        for r in left_open(front) {
            let state = r.state.as_deref().unwrap_or("open");
            out.push(format!(
                "every PR merged, {} is still {state}: close it or say what is left",
                strip_adapter(&r.r#ref)
            ));
        }
    }
    if front.status == "needs-input" {
        out.push("agent is waiting on you".to_string());
    }
    if front.status == "failed" {
        let note = front.note.as_deref().filter(|n| !n.is_empty()).map(|n| format!(" ({n})")).unwrap_or_default();
        out.push(format!("agent failed{note}"));
    }
    for r in front.open_prs() {
        let by = match (&r.author, r.theirs) {
            (Some(author), true) if !author.is_empty() => format!(" (@{author})"),
            _ => String::new(),
        };
        let at = format!("{}{by}", strip_github(&r.r#ref));
        if beyond_rows {
            // A row shows "changes · pushed" but not whose review it was. That it
            // was yours is the whole reason the card came back to you.
            if rereview_pr(r) {
                out.push(format!("{at} pushed since your review, so look again"));
            }
            continue;
        }
        let under = stack.base_of.get(&r.r#ref).map(|u| strip_github(u));
        if conflicting(r) {
            // GitHub flags a stacked PR that conflicts with the default branch too.
            let with = under.map_or("its base".to_string(), |u| format!("{u} or the branch under it"));
            out.push(format!("{at} conflicts with {with}"));
        } else if behind(r) {
            out.push(match under {
                Some(u) => format!("{at} needs restacking on {u}"),
                None => format!("{at} is behind its base"),
            });
        }
        if r.read_only && (broken_pr(r) || behind(r)) {
            out.push(format!("{at} takes no maintainer pushes, so the fix is its author's"));
        }
        if r.ci_is("failing") {
            out.push(format!("{at} CI failed"));
        }
        if r.ci_optional > 0 {
            let s = if r.ci_optional == 1 { "" } else { "s" };
            out.push(format!("{at} {} optional check{s} failed", r.ci_optional));
        }
        if r.ci_is("pending") && r.ci_failed > 0 {
            out.push(format!("{at} CI still running, {} failed so far", r.ci_failed));
        }
        if awaits_approval(r) {
            out.push(format!("{at} needs its workflow runs approved"));
        }
        if found_wanting(front, r) {
            let note = front.reviews[&r.r#ref].note.as_deref().filter(|n| !n.is_empty());
            out.push(format!("{at} review found changes needed{}", note.map(|n| format!(": {n}")).unwrap_or_default()));
        }
        if green_draft(r, stack) {
            out.push(format!("{at} is a draft with green CI: mark it ready for review"));
        } else if let Some(u) = under.filter(|_| stack.on_draft.contains(&r.r#ref) && !r.theirs && r.ci_is("passing")) {
            out.push(format!("{at} is a draft with green CI, waiting on {u} under it to be marked ready"));
        }
        if r.review_decision.as_deref() == Some("CHANGES_REQUESTED") {
            // Before a push the request is the author's to answer. After one it
            // is the reviewer's to look again, and the card should say which.
            out.push(if asked(r) {
                if r.pushed_since_review {
                    let s = if r.open_threads == 1 { "" } else { "s" };
                    format!("{at} has changes requested, {} thread{s} answered since the push", r.open_threads)
                } else {
                    format!("{at} has changes requested")
                }
            } else if !r.pushed_since_review {
                if r.theirs {
                    format!("{at} review threads resolved, waiting on the reviewer")
                } else {
                    format!("{at} review threads resolved, waiting on a re-review")
                }
            } else if !r.theirs {
                format!("{at} changes pushed, waiting on a re-review")
            } else if r.changes_requested_by_me {
                format!("{at} pushed since your review, so look again")
            } else {
                format!("{at} pushed since review, waiting on the reviewer")
            });
        }
        if approved(r) {
            out.push(match under {
                Some(u) => format!("{at} is approved, waiting on {u} under it"),
                None if broken_pr(r) => format!("{at} is approved but cannot land yet"),
                None if r.ci_is("pending") => format!("{at} is approved, waiting on CI"),
                None => format!("{at} is approved and can land"),
            });
            if addressing(front, r) {
                out.push(format!("{at} feedback is being addressed, and no commit has followed yet"));
            }
        }
    }
    out
}

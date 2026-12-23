//! The board as `skbd board --json --full` reports it.

use serde::Deserialize;
use std::collections::HashMap;

/// The main board's columns.
pub const COLUMNS: [&str; 6] = ["todo", "community", "active", "mine", "review", "ready"];

/// Every group with an open task in it. `reading` holds the tasks only the review board shows.
pub const OPEN: [&str; 7] = ["todo", "community", "active", "mine", "review", "ready", "reading"];

/// The review board's columns. Its tasks are copies, so they are in no loop over the tasks.
pub const READING: [&str; 3] = [QUEUED, IN_AGENT, FOR_YOU];
const QUEUED: &str = "reading:queued";
const IN_AGENT: &str = "reading:agent";
/// The review board's column of what waits for the person to read it.
pub const FOR_YOU: &str = "reading:human";

/// The main board's column that a column looks and sounds like. Themes know only the main board's.
pub fn like(lane: &str) -> &str {
    match lane {
        QUEUED => "todo",
        IN_AGENT => "active",
        FOR_YOU => "mine",
        "reading" => "review",
        _ => lane,
    }
}

pub fn heading(lane: &str) -> &'static str {
    match lane {
        "todo" => "to start",
        "active" => "in motion",
        "mine" => "your move",
        "review" => "in review",
        "community" => "with others",
        "ready" => "ready to merge",
        "reading" => "to review",
        QUEUED => "queued for review",
        IN_AGENT => "in agent review",
        FOR_YOU => "ready for human review",
        _ => "",
    }
}

pub fn empty_text(lane: &str) -> &'static str {
    match lane {
        "todo" => "nothing to start",
        "active" => "nothing running",
        "mine" => "nothing needs you",
        "review" => "nothing in review",
        "community" => "nothing handed off",
        "ready" => "nothing ready",
        QUEUED => "nothing queued",
        IN_AGENT => "nothing under review",
        FOR_YOU => "nothing to read",
        _ => "",
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Board {
    pub groups: HashMap<String, Vec<Task>>,
    /// Whether agents can be opened, whichever multiplexer hosts them.
    #[serde(rename = "mux")]
    pub herdr: HerdrState,
    /// GitHub's API allowance as the last scan read it.
    pub rate: Option<Rate>,
    /// What is left of each coding plan, one chip apiece.
    pub usage: Vec<Usage>,
    /// Repos with a checkout here, which a new task can have a worktree in.
    #[serde(default)]
    pub repos: Vec<String>,
    #[serde(default, rename = "defaultRepo")]
    pub default_repo: Option<String>,
    /// The ways the installed plugins slice their items, for the filter menu.
    #[serde(default)]
    pub facets: Vec<FacetSpec>,
    /// What is said in each task's review pane.
    #[serde(skip)]
    pub talks: HashMap<String, Talk>,
}

/// The comments on one task's changes, as the board needs them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Talk {
    pub threads: Vec<ThreadLine>,
    /// Something waits to be sent to an agent, and the agent is on.
    pub waits: bool,
}

impl Talk {
    pub fn needs_you(&self) -> bool {
        self.threads.iter().any(|thread| thread.needs_you)
    }

    pub fn unread(&self) -> bool {
        self.threads.iter().any(|thread| thread.unread)
    }
}

/// One comment's thread in one line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadLine {
    pub id: String,
    pub at: String,
    pub place: String,
    pub text: String,
    pub replies: usize,
    pub needs_you: bool,
    pub unread: bool,
}

/// Where a task is on the review board.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Reading {
    pub column: String,
    /// What its agent is at, or why it waits for the person.
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FacetSpec {
    pub key: String,
    pub title: String,
    /// The key of the facet whose values these sit under.
    pub under: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// The plan, such as `codex` or `copilot`.
    pub id: String,
    pub label: String,
    pub about: String,
    /// `ok`, `low` or `out`.
    pub level: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Rate {
    pub label: String,
    pub about: String,
    /// `ok`, `low` or `out`.
    pub level: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HerdrState {
    pub available: bool,
    /// The multiplexer new agents are opened in, and the ones on offer.
    pub driver: String,
    pub drivers: Vec<String>,
    /// The one somebody picked. Without it, where the board was started decides.
    pub saved: Option<String>,
}

impl Board {
    /// Put a copy of each task that waits for a review in its column of the review board.
    pub fn fill_reading(&mut self) {
        let mut columns: HashMap<String, Vec<Task>> = HashMap::new();
        for task in OPEN.iter().flat_map(|lane| self.lane(lane)) {
            let Some(reading) = &task.reading else { continue };
            columns.entry(format!("reading:{}", reading.column)).or_default().push(task.clone());
        }
        self.groups.retain(|lane, _| !READING.contains(&lane.as_str()));
        self.groups.extend(columns);
    }

    pub fn lane(&self, lane: &str) -> &[Task] {
        self.groups.get(lane).map(Vec::as_slice).unwrap_or(&[])
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub reasons: Vec<String>,
    pub priority: Option<Priority>,
    pub projects: Vec<String>,
    pub labels: Vec<String>,
    pub issues: Vec<Ref>,
    pub prs: Vec<Ref>,
    /// Links no provider knows.
    pub links: Vec<String>,
    pub updated: Option<String>,
    pub started_at: Option<String>,
    pub confidence: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    /// The one-line note a status change left.
    pub note: Option<String>,
    /// The notes written on the record.
    pub body: String,
    pub session_url: Option<String>,
    pub request: Option<Request>,
    /// Its agents, the lead first.
    pub agents: Vec<Herdr>,
    pub stack: Option<Stack>,
    pub held: bool,
    pub job: String,
    /// What other people said after the PR's last commit, oldest first.
    pub feedback: Vec<Feedback>,
    /// What a review of its PR found.
    pub review: Option<Review>,
    /// Its PR is reviewed again when it is pushed after changes were requested.
    pub auto_review: bool,
    /// The review loop "start work" started on the task.
    #[serde(rename = "loop")]
    pub review_loop: Option<Loop>,
    /// The step the board owes the task: a loop's `review` or `fix`, an auto `review`, or `ci`
    /// for failing checks on a PR of yours.
    pub next: Option<String>,
    pub lane: String,
    pub reading: Option<Reading>,
    /// The record's file, shown when it will not parse.
    pub file: String,
}

/// How far a task's review loop has run: reviews started, of those allowed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Loop {
    pub round: u32,
    pub max: u32,
    /// The other agent giving a second opinion, once the first review has passed.
    pub second: Option<String>,
    /// The step the loop sent last: `work`, `review`, `fix` or `passed`.
    pub last: Option<String>,
    /// The reviewer stopped without a verdict, so the loop cannot go on.
    pub lost: bool,
}

impl Loop {
    /// No review has been sent yet, because the agent is still on the work the loop will review.
    pub fn waits(&self) -> bool {
        self.last.as_deref() == Some("work")
    }

    /// What the card's chip says: the step the loop is on, and the round once reviews have begun.
    pub fn label(&self) -> String {
        let rounds = format!("{}/{}", self.round.max(1), self.max);
        match (self.last.as_deref(), self.second.as_deref()) {
            (_, Some(agent)) if self.lost => format!("{agent} review gave no verdict"),
            (_, None) if self.lost => "review gave no verdict".to_string(),
            (Some("work"), _) => "review loop next".to_string(),
            (Some("passed"), Some(agent)) => format!("{agent} review next"),
            (Some("fix"), Some(agent)) => format!("fixing {agent} review {rounds}"),
            (Some("fix"), None) => format!("fixing review {rounds}"),
            (_, Some(agent)) => format!("{agent} reviewing {rounds}"),
            (_, None) => format!("reviewing {rounds}"),
        }
    }

    /// The chip's tooltip.
    pub fn about(&self) -> String {
        let max = self.max;
        let round = self.round.max(1);
        match self.last.as_deref() {
            _ if self.lost => "the reviewer stopped without a verdict".to_string(),
            Some("work") => format!("up to {max} rounds of review start when the agent finishes"),
            Some("passed") => "the first review passed; a second reviewer is next".to_string(),
            Some("fix") => format!("the agent is fixing what review {round} of up to {max} found"),
            _ => format!("review {round} of up to {max} is running"),
        }
    }
}

/// A review's verdict on a task's PR. `stale` means the PR has a commit the review did not see.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Review {
    pub verdict: String,
    pub note: Option<String>,
    pub at: Option<String>,
    pub stale: bool,
}

impl Review {
    pub fn passed(&self) -> bool {
        self.verdict == "passed"
    }

    pub fn label(&self) -> &'static str {
        match (self.passed(), self.stale) {
            (true, false) => "review passed",
            (false, false) => "changes needed",
            (true, true) => "passed, pushed since",
            (false, true) => "changes needed, pushed since",
        }
    }
}

/// One comment or review waiting on a task.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Feedback {
    /// The PR, issue or ticket it was written on, as `github:owner/repo#N` or `linear:KEY-N`.
    #[serde(rename = "ref")]
    pub on: String,
    pub kind: String,
    pub author: String,
    pub at: Option<String>,
    pub url: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Request {
    pub action: String,
    pub at: Option<String>,
    pub order: Option<i64>,
}

impl Task {
    /// The agent the card shows as the task's own: the first whose tab
    /// answers, else the first with a tab on record.
    pub fn herdr(&self) -> Option<&Herdr> {
        self.agents.iter().find(|a| a.status.is_some()).or_else(|| self.agents.iter().find(|a| !a.bare))
    }

    /// Every other agent with a tab on record, in list order.
    pub fn extras(&self) -> impl Iterator<Item = &Herdr> {
        let shown = self.herdr().map(std::ptr::from_ref);
        self.agents.iter().filter(move |a| !a.bare && Some(std::ptr::from_ref(*a)) != shown)
    }

    /// Whether an agent of it is gone and has a session to come back in.
    pub fn resumable(&self) -> bool {
        self.agents.iter().any(|a| a.resumable)
    }
}

/// One agent of a task. `status` is live, and `None` means the pane is gone.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(from = "AgentView")]
pub struct Herdr {
    pub name: Option<String>,
    pub action: Option<String>,
    /// Which agent it is: `claude` or `codex`.
    pub kind: Option<String>,
    /// The multiplexer its terminal is in.
    pub driver: Option<String>,
    /// Its terminal's id, when the daemon hosts it.
    pub term: Option<String>,
    pub started_at: Option<String>,
    pub status: Option<String>,
    /// Gone, with a session to come back in.
    pub resumable: bool,
    /// No tab is on record for it, only a name or a session.
    pub bare: bool,
}

impl Herdr {
    /// What a tab or a row calls it: its job and its kind, else its name.
    pub fn label(&self) -> String {
        let parts: Vec<&str> = [&self.action, &self.kind].into_iter().flatten().map(String::as_str).collect();
        match (parts.is_empty(), &self.name) {
            (false, _) => parts.join(" \u{b7} "),
            (true, Some(name)) => name.clone(),
            (true, None) => "agent".into(),
        }
    }

    /// Its terminal's id, when the built-in multiplexer runs it.
    pub fn builtin_term(&self) -> Option<&str> {
        self.term.as_deref().filter(|_| self.driver.as_deref() == Some("builtin"))
    }
}

/// An agent as the board reports it, with its tab under `mux`.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AgentView {
    name: Option<String>,
    mux: Option<Tab>,
    status: Option<String>,
    resumable: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Tab {
    action: Option<String>,
    kind: Option<String>,
    driver: Option<String>,
    term: Option<String>,
    started_at: Option<String>,
}

impl From<AgentView> for Herdr {
    fn from(view: AgentView) -> Self {
        let bare = view.mux.is_none();
        let tab = view.mux.unwrap_or_default();
        Herdr {
            name: view.name,
            action: tab.action,
            kind: tab.kind,
            driver: tab.driver,
            term: tab.term,
            started_at: tab.started_at,
            status: view.status,
            resumable: view.resumable,
            bare,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Stack {
    pub on: Vec<StackLink>,
    pub under: Vec<StackLink>,
    pub depth: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StackLink {
    pub id: String,
    pub title: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Priority {
    pub rank: u8,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ref {
    /// Its name in the store, as in `github:owner/repo#12`.
    pub r#ref: String,
    /// The open PR this one is stacked on, by its name in the store.
    pub under: Option<String>,
    pub kind: String,
    pub provider: String,
    pub label: String,
    /// Its value in each facet its provider declares, by the facet's key.
    pub facets: std::collections::BTreeMap<String, String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub state: Option<String>,
    pub ci: Option<String>,
    pub theirs: bool,
    /// A fork branch whose author did not allow maintainer edits.
    pub read_only: bool,
    pub author: Option<String>,
    pub mergeable: Option<String>,
    pub merge_state_status: Option<String>,
    pub review_decision: Option<String>,
    pub pushed_since_review: Option<bool>,
    /// Every review thread on the PR is resolved, so a change request is the reviewer's again.
    pub threads_resolved: bool,
    /// Review threads nobody has resolved. Any of them keeps a change request yours.
    pub open_threads: u32,
    pub unresolved: bool,
    /// Approved, green and clean, with nothing under it still to merge.
    pub merge_ready: bool,
    /// An open issue of yours on a task found not reproducible.
    pub closable: bool,
    pub updated_at: Option<String>,
    pub last_commit_at: Option<String>,
}

impl Ref {
    pub fn is_open(&self) -> bool {
        matches!(self.state.as_deref(), Some("open" | "draft"))
    }

    /// The part after `#`, which is how a card names its own refs.
    pub fn number(&self) -> &str {
        self.label.rsplit('#').next().unwrap_or(&self.label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_review_loop_says_which_step_it_is_on() {
        let on = |round, last: &str, second: Option<&str>| {
            Loop { round, max: 5, last: Some(last.into()), second: second.map(str::to_string), lost: false }.label()
        };
        // Until the first review is sent there is no round to show.
        assert_eq!(on(0, "work", None), "review loop next");
        assert!(Loop { last: Some("work".into()), ..Loop::default() }.waits());
        assert_eq!(on(1, "review", None), "reviewing 1/5");
        assert_eq!(on(2, "fix", None), "fixing review 2/5");
        assert_eq!(on(2, "passed", Some("codex")), "codex review next");
        assert_eq!(on(1, "review", Some("codex")), "codex reviewing 1/5");
        assert_eq!(on(1, "fix", Some("codex")), "fixing codex review 1/5");
        let lost = Loop { round: 1, max: 5, last: Some("review".into()), second: Some("codex".into()), lost: true };
        assert_eq!(lost.label(), "codex review gave no verdict");
    }

    #[test]
    fn a_board_parses_and_ignores_fields_it_does_not_use() {
        let json = r#"{
            "generatedAt": "x",
            "groups": { "mine": [{
                "id": "t-1", "title": "A", "status": "pr-open", "reasons": ["r"],
                "priority": { "rank": 2, "name": "high" }, "projects": [], "labels": ["bug"],
                "issues": [], "held": false,
                "prs": [{ "ref": "github:o/r#1", "kind": "pr", "provider": "github",
                          "label": "o/r#1", "state": "open", "ci": "approval", "theirs": true }]
            }] }
        }"#;
        let board: Board = serde_json::from_str(json).unwrap();
        let task = &board.lane("mine")[0];
        assert_eq!(task.priority.as_ref().unwrap().name, "high");
        assert_eq!(task.prs[0].ci.as_deref(), Some("approval"));
        assert!(task.prs[0].theirs);
        assert!(board.lane("todo").is_empty());
    }

    #[test]
    fn a_task_reads_its_list_of_agents() {
        let json = r#"{ "id": "t-1", "agents": [
            { "name": "t-1", "session": { "id": "s" }, "status": null, "resumable": true },
            { "mux": { "driver": "herdr", "action": "work", "startedAt": "x" }, "status": null, "resumable": false },
            { "mux": { "driver": "herdr", "action": "review" }, "status": "blocked", "resumable": false }
        ] }"#;
        let task: Task = serde_json::from_str(json).unwrap();
        assert!(task.resumable());
        let shown = task.herdr().unwrap();
        assert_eq!((shown.action.as_deref(), shown.status.as_deref()), (Some("review"), Some("blocked")));
        let extras: Vec<Option<&str>> = task.extras().map(|a| a.action.as_deref()).collect();
        assert_eq!(extras, [Some("work")], "an agent with no tab on record is not listed");
        assert!(Task::default().herdr().is_none());
    }

    #[test]
    fn an_agent_is_called_by_its_job_and_kind_and_knows_its_built_in_terminal() {
        let json = r#"{ "id": "t-1", "agents": [
            { "name": "t-1", "mux": { "driver": "builtin", "term": "term-1", "action": "review", "kind": "claude" } },
            { "name": "second look", "mux": { "driver": "herdr", "term": "term-2" } },
            { "mux": { "driver": "builtin", "kind": "codex" } }
        ] }"#;
        let task: Task = serde_json::from_str(json).unwrap();
        let labels: Vec<String> = task.agents.iter().map(Herdr::label).collect();
        assert_eq!(labels, ["review \u{b7} claude", "second look", "codex"]);
        let terms: Vec<Option<&str>> = task.agents.iter().map(Herdr::builtin_term).collect();
        assert_eq!(terms, [Some("term-1"), None, None], "only the built-in multiplexer's terminals count");
        assert_eq!(Herdr::default().label(), "agent");
    }
}

//! The board's view model.
//!
//! The app reads this as JSON, so the shape it renders can be built and
//! tested without a window.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::comments;
use crate::jobs;
use skbd_agents::mux::{self, Live, Registry};
use skbd_config::config;
use skbd_store::model::{Agent, Front, MuxBlock, Ref};
use skbd_store::rate;
use skbd_store::reading;
use skbd_store::store::{self, Record, Stack, StackLink, Store};
use skbd_store::usage;
use skbd_worktrees::changes::only_unpushed;
use skbd_worktrees::worktrees;

/// Repos a new task can have a worktree in: each one named in `checkouts`, the
/// default repo and every repo with work on the board, when its checkout is
/// here. The default repo comes first.
fn launchable(records: &[Record]) -> Vec<String> {
    let usual = config::text("github.defaultRepo");
    let named: Vec<String> = match config::get("checkouts") {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let mut held: Vec<String> = records
        .iter()
        .filter_map(|rec| rec.front.as_ref())
        .flat_map(|front| front.refs.iter())
        .filter_map(|r| r.r#ref.strip_prefix("github:"))
        .map(|id| id.split('#').next().unwrap_or_default().to_string())
        .collect();
    held.sort();
    let mut seen = HashSet::new();
    usual
        .into_iter()
        .chain(named)
        .chain(held)
        .filter(|slug| !slug.is_empty())
        .filter(|slug| seen.insert(slug.to_lowercase()) && worktrees::checkout_for(Some(slug)).dir.is_some())
        .collect()
}

/// One way the filter menu slices a provider's items, with its pattern ready.
struct Sliced {
    prefix: String,
    key: String,
    title: String,
    under: Option<String>,
    find: regex::Regex,
    value: String,
}

/// Every facet the installed plugins declare, in the order they are listed.
fn sliced() -> Vec<Sliced> {
    let known = config::manifests();
    let ids = known.into_iter().filter_map(|manifest| manifest.ids);
    let each = ids.flat_map(|ids| {
        let prefix = ids.prefix;
        ids.facets.into_iter().filter_map(move |facet| {
            let find = regex::Regex::new(&facet.find).ok()?;
            let value = if facet.value.is_empty() { "$1".to_string() } else { facet.value };
            Some(Sliced { prefix: prefix.clone(), key: facet.key, title: facet.title, under: facet.under, find, value })
        })
    });
    each.collect()
}

/// The facets as the app lists them: one for each key, the first to name it.
fn facets_view(sliced: &[Sliced]) -> Value {
    let mut seen = HashSet::new();
    let first = sliced.iter().filter(|facet| seen.insert(facet.key.as_str()));
    first.map(|facet| json!({ "key": facet.key, "title": facet.title, "under": facet.under })).collect()
}

/// `sliced`, read again once it is two seconds old. A board is drawn from
/// hundreds of refs, and a plugin installed or turned off still shows at once.
fn sliced_lately() -> std::sync::Arc<Vec<Sliced>> {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    static KEPT: Mutex<Option<(Instant, Arc<Vec<Sliced>>)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, sliced)) = kept.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(2)) {
        return sliced.clone();
    }
    let fresh = Arc::new(sliced());
    *kept = Some((Instant::now(), fresh.clone()));
    fresh
}

/// A ref's value in each facet its provider declares.
fn facets_of(sliced: &[Sliced], provider: &str, id: &str) -> Value {
    let mut values = serde_json::Map::new();
    for facet in sliced.iter().filter(|facet| facet.prefix == provider) {
        if let Some(found) = facet.find.captures(id) {
            let mut value = String::new();
            found.expand(&facet.value, &mut value);
            values.insert(facet.key.clone(), json!(value));
        }
    }
    Value::Object(values)
}

/// One ref as a card's row shows it.
pub fn ref_view(r: &Ref) -> Value {
    // The provider is the prefix its plugin gives its ids.
    let (provider, bare) = r.r#ref.split_once(':').unwrap_or(("github", &r.r#ref));
    json!({
        "ref": r.r#ref,
        "facets": facets_of(&sliced_lately(), provider, bare),
        "kind": if r.kind.is_empty() { "issue" } else { r.kind.as_str() },
        "provider": provider,
        "label": bare,
        "url": r.url,
        "title": r.title,
        "state": r.state,
        "ci": r.ci,
        "mergeable": r.mergeable,
        "mergeStateStatus": r.merge_state_status,
        "reviewDecision": r.review_decision,
        "headRefName": r.head_ref_name,
        "baseRefName": r.base_ref_name,
        "readOnly": r.read_only,
        "pushedSinceReview": r.pushed_since_review.then_some(true),
        "threadsResolved": r.threads_resolved,
        "openThreads": r.open_threads,
        "lastCommitAt": r.last_commit_at,
        "updatedAt": r.updated_at,
        "author": r.author,
        "theirs": r.theirs,
        "unresolved": r.unresolved,
    })
}

/// The frontmatter the lanes should judge, and why a claim in it was not believed.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub front: Option<Front>,
    pub stale: Option<&'static str>,
}

fn open_own(r: &Ref) -> bool {
    !r.theirs && r.is_open_pr()
}

/// What to ask of a task's worktree to learn whether it holds unpushed work.
fn worktree_ask(front: &Front) -> worktrees::Ask {
    let prs: Vec<&Ref> = front.prs().collect();
    let read = |r: &&&Ref| r.last_commit_at.as_deref().is_some_and(|at| !at.is_empty());
    let on_pr = prs.iter().filter(read).filter_map(|r| r.last_commit_at.clone()).collect();
    // A PR of yours that no sweep has read yet cannot say what it holds. A
    // branch pushed by another tool leaves no remote ref here either, so the
    // commits are not judged until the PR has been read.
    let unread = prs.iter().any(|r| open_own(r) && !read(&r));
    // A merged or closed PR leaves nothing to push. A squash merge puts the
    // commits on no remote branch, so they would read as unpushed for good.
    let pushes = !unread && (prs.is_empty() || prs.iter().any(|r| open_own(r)));
    let head = |r: &&Ref| {
        let (branch, last) = (r.head_ref_name.clone()?, r.last_commit_at.clone()?);
        r.is_open_pr().then(|| worktrees::Head { pr: r.r#ref.clone(), branch, last_commit_at: last })
    };
    let heads = prs.iter().filter_map(head).collect();
    worktrees::Ask { dir: front.worktree.clone().unwrap_or_default(), pushes, on_pr, heads }
}

/// Whether everything unpushed in the task's worktree is commits made for comments on it.
fn only_for_comments(store: &Store, front: &Front) -> bool {
    let made = comments::read(&store.dir, &front.id).map(|book| book.commits).unwrap_or_default();
    let tree = front.worktree.as_deref().unwrap_or_default();
    !made.is_empty() && only_unpushed(std::path::Path::new(tree), &made)
}

/// What a card says of a worktree that lacks commits its PR holds.
fn behind_reason(pr: &str) -> String {
    let pr = pr.split_once(':').map_or(pr, |(_, name)| name);
    format!("its worktree lacks the newest commits on {pr}")
}

/// The open tasks whose worktree has fallen behind its PR: the task, the PR,
/// and the time of the PR commit the worktree lacks.
pub fn behind(store: &Store) -> Vec<(Record, String, String)> {
    let open =
        |front: &Front| front.worktree.as_deref().is_some_and(|w| !w.is_empty()) && !store::is_terminal(&front.status);
    let listed: Vec<Record> =
        store.list(false).into_iter().filter(|rec| rec.front.as_ref().is_some_and(open)).collect();
    let asks: Vec<worktrees::Ask> = listed.iter().filter_map(|rec| rec.front.as_ref()).map(worktree_ask).collect();
    let seen = worktrees::seen_of(store, &asks);
    let lacks = |rec: &Record| seen.get(rec.front.as_ref()?.worktree.as_deref()?)?.behind.clone();
    listed.into_iter().filter_map(|rec| lacks(&rec).map(|(pr, at)| (rec, pr, at))).collect()
}

/// The frontmatter the lanes should judge.
///
/// `running` is a claim an agent made, and a claim outlives a tab that was
/// closed or crashed. When the multiplexer says every agent is gone or idle,
/// the claim is stale, and honouring it would park the card in the active
/// column forever with its real problems hidden.
///
/// One rule covers however many agents a task has. Any agent working means
/// the task is running. Else any agent blocked makes the task yours. Else
/// every agent has stopped, and the PR decides.
/// How long an agent has to start on a job before an idle reading counts.
const PICKUP_MS: i64 = 60_000;

/// Whether the task's agent was given its job within the last minute.
fn just_told(front: &Front) -> bool {
    let told = store::time(front.lead_block().and_then(|block| block.started_at.as_deref()));
    let now = store::time(Some(&store::now()));
    told != 0 && (0..PICKUP_MS).contains(&(now - told))
}

pub fn effective_front(mux: &Registry, rec: &Record, live: Option<&Live>) -> Judged {
    let Some(front) = rec.front.as_ref() else { return Judged { front: None, stale: None } };
    let moved = |status: &str, stale: Option<&'static str>| Judged {
        front: Some(Front { status: status.to_string(), ..front.clone() }),
        stale,
    };
    let same = || Judged { front: Some(front.clone()), stale: None };
    let terminal = store::is_terminal(&front.status);
    let recorded = front.blocks().next().is_some();

    // A running claim with no agent recorded cannot be checked against a pane.
    // Once the task has an open PR of yours the work is on GitHub, so the PR
    // decides the column. Unpushed work in its worktree still keeps it moving.
    if front.status == "running" && !recorded && front.prs().any(open_own) {
        return moved("pr-open", Some("marked running, but no agent is attached"));
    }
    let Some(live) = live.filter(|_| recorded) else { return same() };
    let claimed = front.status == "running" || front.status == "queued";
    let statuses = mux.statuses(front, live);
    let agents = mux::overall(&statuses);
    // An agent that is working is work in motion, whatever the record says.
    // Somebody typed into its pane, and nothing told the store. A finding of
    // not reproducible is the agent's own, so its work afterwards outranks it.
    // `done` and `dismissed` are a person's word and stand.
    let unfound = front.status == "not-reproducible";
    if agents == Some("working") && !claimed && (!terminal || unfound) {
        return moved("running", None);
    }
    // A blocked agent has stopped to ask, so the next move is yours whatever the
    // record claims. A failure already recorded says more and is left alone.
    if agents == Some("blocked") && front.status != "failed" && !terminal {
        return moved("needs-input", None);
    }
    // Idle agents have stopped, finished or not, so the claim to be running is
    // over. A PR that is open or merged decides the column. With neither, the
    // agents have nothing on GitHub to show, so the next move is yours.
    if front.status == "running" && agents == Some("idle") {
        // An agent told its job a moment ago has not started on it yet.
        if just_told(front) {
            return same();
        }
        let shown = front.prs().any(|r| r.is_open_pr() || r.state_is("merged"));
        return if shown {
            moved("pr-open", Some("its agent has stopped"))
        } else {
            moved("needs-input", Some("its agent has stopped with no PR open"))
        };
    }
    if !claimed || agents.is_some() {
        return same();
    }
    let status = if front.prs().next().is_some() { "pr-open" } else { "triaged" };
    moved(status, Some(GONE))
}

/// Why a claim is not believed when nothing answers for its agent. A
/// multiplexer that could not be asked reads the same way, so this one is
/// shown and never written down.
const GONE: &str = "its agent's tab is gone";

/// One record whose status was brought in line with what the board shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Settled {
    pub id: String,
    pub from: String,
    pub to: String,
    pub why: &'static str,
}

/// Write down each claim the board no longer believes, so the record on disk
/// says what the card shows. A claim is dropped only on evidence: the record
/// names no agent, or the agent itself reports that it has stopped.
pub fn settle(store: &Store, mux: &Registry, live: Option<&Live>) -> Vec<Settled> {
    let mut settled = Vec::new();
    for rec in store.list(false) {
        let judged = effective_front(mux, &rec, live);
        let (Some(was), Some(front), Some(why)) = (rec.front.as_ref(), judged.front, judged.stale) else { continue };
        if why == GONE || front.status == was.status {
            continue;
        }
        // An extra agent still in its terminal on a review is the task's work in
        // motion, however quiet it and the lead are. The claim stands until it is done.
        let reviews = |block: &&MuxBlock| block.action.as_deref() == Some("review");
        let mut reviewers = was.agents.iter().skip(1).filter_map(Agent::terminal).filter(reviews);
        if live.is_some_and(|live| reviewers.any(|block| mux.status_of(Some(block), live).is_some())) {
            continue;
        }
        let next = Front { updated: Some(store::now()), ..front };
        if store.write(&rec.id, &next, &rec.body).is_err() {
            continue;
        }
        store.journal(json!({ "task": rec.id, "status": next.status, "was": was.status, "why": why }));
        settled.push(Settled { id: rec.id.clone(), from: was.status.clone(), to: next.status, why });
    }
    settled
}

/// The status unpushed work in a task's worktree moves it to, or `None` when
/// the status stands.
fn local_work_status(front: &Front, unpushed: Option<&str>, agent: Option<Option<&str>>) -> Option<&'static str> {
    if unpushed.is_none_or(str::is_empty) || ["needs-input", "failed"].contains(&front.status.as_str()) {
        return None;
    }
    let moving = matches!(agent, None | Some(Some("working")));
    Some(if moving { "running" } else { "needs-input" })
}

/// What unpushed work in a task's worktree makes of its status. `agent` is
/// what the task's agents amount to, as [`mux::overall`] says it. That is
/// `Some(None)` when none is alive, and `None` when agents cannot be seen at all.
///
/// With an agent working the task is in motion. With none, the work is
/// stranded on this machine and only you can move it. An agent that stopped
/// to ask, or failed, already says so.
pub fn with_local_work(front: &Front, unpushed: Option<&str>, agent: Option<Option<&str>>) -> Front {
    match local_work_status(front, unpushed, agent) {
        Some(status) => Front { status: status.to_string(), ..front.clone() },
        None => front.clone(),
    }
}

/// What the board worked out about a record beside its frontmatter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// Why a claim to be running was not believed.
    pub stale_claim: Option<String>,
    /// The unpushed work in the task's worktree.
    pub local_work: Option<String>,
    /// The work is local and no agent is there to be waited on.
    pub stranded: bool,
    /// The task's worktree lacks commits its PR holds.
    pub outdated: Option<String>,
    /// The question the task's agent waits on an answer to.
    pub asking: Option<String>,
}

fn or_null(text: &str) -> Value {
    if text.is_empty() { Value::Null } else { json!(text) }
}

/// One task as a card shows it.
pub fn task_view(
    store: &Store,
    mux: &Registry,
    rec: &Record,
    marks: &Marks,
    live: Option<&Live>,
    stack: &Stack,
) -> Value {
    let front = rec.front_or_default();
    // Approved, green and clean, with nothing under it: the board can offer the merge.
    let to_close: HashSet<&str> = store::unclosed(&front).iter().map(|r| r.r#ref.as_str()).collect();
    let refs: Vec<Value> = front
        .refs
        .iter()
        .map(|r| {
            let mut view = ref_view(r);
            view["mergeReady"] = json!(r.is_pr() && store::merge_ready(r, stack));
            // The open PR this one is stacked on.
            if let Some(under) = stack.base_of.get(&r.r#ref) {
                view["under"] = json!(under);
            }
            // An issue the task's finding says to close, which the board can offer.
            view["closable"] = json!(to_close.contains(r.r#ref.as_str()));
            view
        })
        .collect();
    let of_kind = |kind: &str| -> Vec<Value> { refs.iter().filter(|r| r["kind"] == kind).cloned().collect() };

    let mut reasons: Vec<String> = Vec::new();
    reasons.extend(marks.asking.as_ref().map(|question| format!("{}{}", crate::asks::REASON, question.trim())));
    reasons.extend(marks.stale_claim.clone());
    reasons.extend(marks.local_work.clone());
    reasons.extend(marks.outdated.clone());
    reasons.extend(
        store::reasons_of(rec.front.as_ref(), stack, true)
            .into_iter()
            .filter(|why| !(marks.stranded && why == "agent is waiting on you")),
    );

    let statuses = live.map_or_else(|| vec![None; front.agents.len()], |live| mux.statuses(&front, live));

    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_string(), value);
    };
    put("id", json!(rec.id));
    put("title", json!(if front.title.is_empty() { &rec.id } else { &front.title }));
    put("status", or_null(&front.status));
    // A question from its agent is yours to answer, whatever else the task waits on.
    let lane = store::lane_of(rec.front.as_ref(), stack);
    put("lane", json!(if marks.asking.is_some() && !["done", "reading"].contains(&lane) { "mine" } else { lane }));
    put("reading", json!(rec.front.as_ref().and_then(reading::reading_of)));
    put("urgency", json!(store::urgency_of(rec.front.as_ref(), stack)));
    put("reasons", json!(reasons));
    put("stack", stack_view(rec, stack));
    if let Ok(Value::Object(rollup)) = serde_json::to_value(store::rollup(&front)) {
        for (key, value) in rollup {
            put(&key, value);
        }
    }
    put("confidence", json!(front.confidence));
    put("note", json!(front.note));
    put("branch", json!(front.branch));
    put("worktree", json!(front.worktree));
    put("session", json!(front.session));
    put("sessionUrl", json!(front.session_url));
    put("request", json!(front.request));
    put("held", json!(rec.front.as_ref().is_some_and(|f| store::hold_of(f).is_some())));
    put("job", json!(jobs::job_for(&front)));
    put("feedback", json!(store.feedback_of(&front)));
    put("review", json!(jobs::verdict_of(&front)));
    put("autoReview", json!(front.auto_review.is_some()));
    // The review loop "start work" started, and the step the board owes it.
    put(
        "loop",
        front.r#loop.as_ref().map_or(Value::Null, |l| json!({ "round": l.round, "max": l.max, "second": l.second, "last": l.last, "lost": store::review_lost(&front) })),
    );
    let second = || marks.stranded.then(|| jobs::stranded_step(&front)).flatten();
    let again = || store::auto_review_owed(&front).map(|_| "review");
    put("next", json!(jobs::loop_step(&front).or_else(second).or_else(again).or_else(|| jobs::ci_step(&front))));
    put("agents", agents_view(&front, &statuses));
    put("startedAt", json!(front.started_at));
    put("created", json!(front.created));
    put("updated", json!(front.updated));
    put("issues", json!(of_kind("issue")));
    put("prs", json!(of_kind("pr")));
    put("links", json!(front.links));
    put("body", json!(rec.body.trim()));
    put("broken", json!(rec.front.is_none()));
    put("file", json!(rec.file));
    Value::Object(out)
}

/// A task's agents in list order, each with its status read live and not
/// from the record.
///
/// A stored status would be wrong within seconds, and `null` is meaningful on
/// its own. The pane is gone, so whatever that agent was doing stopped. Such
/// an agent is `resumable` when it has a session to come back in.
fn agents_view(front: &Front, statuses: &[Option<String>]) -> Value {
    let view = |(agent, status): (&Agent, &Option<String>)| {
        let mut view = serde_json::to_value(agent).unwrap_or_else(|_| json!({}));
        view["status"] = json!(status);
        view["resumable"] = json!(agent.has_session() && status.is_none());
        view
    };
    Value::Array(front.agents.iter().zip(statuses).map(view).collect())
}

/// What this task sits on, what sits on it, and how deep it is in its column.
fn stack_view(rec: &Record, stack: &Stack) -> Value {
    let links = |all: &HashMap<String, Vec<StackLink>>| -> Vec<Value> {
        all.get(&rec.id)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|l| json!({ "id": l.task, "title": l.title, "label": l.r#ref.strip_prefix("github:").unwrap_or(&l.r#ref) }))
            .collect()
    };
    let (on, under) = (links(&stack.parents_of), links(&stack.children_of));
    if on.is_empty() && under.is_empty() {
        return Value::Null;
    }
    json!({ "on": on, "under": under, "depth": rec.stack_depth })
}

/// What the caller adds to the board's view.
#[derive(Clone, Debug, Default)]
pub struct Options<'a> {
    /// The state of the sweep, when the caller runs one.
    pub scan: Option<Value>,
    /// The actions a card can start an agent on.
    pub actions: &'a [&'a str],
    /// Whether agents can be opened and seen.
    pub agents_up: bool,
    /// Write down the claims the board no longer believes before showing it.
    pub settle: bool,
}

/// The whole board, as the app renders it.
pub fn board(store: &Store, mux: &Registry, opts: &Options) -> Value {
    // One listing per driver for the whole board, where one per task would be slow.
    let seen = opts.agents_up.then(|| mux.live());
    let live = seen.as_ref();
    if opts.settle {
        settle(store, mux, live);
    }
    // Every record is judged before grouping, so the column a card lands in
    // and the lane its own view reports cannot disagree.
    let listed = store.list(true);
    let open =
        |front: &Front| front.worktree.as_deref().is_some_and(|w| !w.is_empty()) && !store::is_terminal(&front.status);
    // Work that exists only on this machine keeps its task in motion while an agent is on it.
    let asks: Vec<worktrees::Ask> =
        listed.iter().filter_map(|rec| rec.front.as_ref().filter(|f| open(f))).map(worktree_ask).collect();
    let local = worktrees::seen_of(store, &asks);

    let asked = crate::asks::waiting(&store.dir);
    let mut marks: HashMap<String, Marks> = HashMap::new();
    let records: Vec<Record> = listed
        .iter()
        .map(|rec| {
            let judged = effective_front(mux, rec, live);
            let unpushed = rec
                .front
                .as_ref()
                .filter(|f| open(f))
                .and_then(|f| local.get(f.worktree.as_deref().unwrap_or_default()))
                .and_then(|seen| seen.why.clone())
                .filter(|why| !why.is_empty());
            let outdated = rec
                .front
                .as_ref()
                .filter(|f| open(f))
                .and_then(|f| local.get(f.worktree.as_deref().unwrap_or_default()))
                .and_then(|seen| seen.behind.as_ref())
                .map(|(pr, _)| behind_reason(pr));
            let statuses = live.zip(rec.front.as_ref()).map(|(live, front)| mux.statuses(front, live));
            let agent = statuses.as_deref().map(mux::overall);
            // Commits made for your comments wait for your push, so they strand nothing.
            let for_comments = unpushed.is_some() && rec.front.as_ref().is_some_and(|f| only_for_comments(store, f));
            let strands = unpushed.as_deref().filter(|_| !for_comments);
            let moved = judged.front.as_ref().and_then(|f| local_work_status(f, strands, agent));
            // Stranded: the work is local and no agent is there to be waited on.
            let stranded = moved == Some("needs-input");
            let local_work = match (&unpushed, stranded) {
                (Some(why), true) if agent == Some(None) => Some(format!("{why}, with no agent on it")),
                (Some(why), true) => Some(format!("{why}, and its agent has stopped")),
                (Some(_), _) if for_comments => Some("commits made for your comments wait for a push".to_string()),
                _ => unpushed.clone(),
            };
            let stale_claim = if strands.is_some() { None } else { judged.stale.map(str::to_string) };
            let asking = asked.iter().find(|ask| ask.task == rec.id).map(|ask| ask.questions[0].question.clone());
            marks.insert(rec.id.clone(), Marks { stale_claim, local_work, stranded, outdated, asking });
            let front = match (judged.front, moved) {
                (Some(front), Some(status)) => Some(Front { status: status.to_string(), ..front }),
                (front, _) => front,
            };
            Record { front, ..rec.clone() }
        })
        .collect();

    let stack = store::stack_index(&records);
    let grouped = store::lanes(records, &stack);
    let none = Marks::default();
    let mut groups = Map::new();
    let mut counts = Map::new();
    for lane in store::LANES {
        let cards: Vec<Value> = grouped
            .get(lane)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|rec| task_view(store, mux, rec, marks.get(&rec.id).unwrap_or(&none), live, &stack))
            .collect();
        counts.insert(lane.to_string(), json!(cards.len()));
        groups.insert(lane.to_string(), Value::Array(cards));
    }
    let now = chrono::Utc::now().timestamp_millis();
    json!({
        "generatedAt": store::now(),
        // Repos a new task can be given a worktree in: the ones with a checkout here.
        "repos": launchable(&listed),
        "defaultRepo": config::get("github.defaultRepo"),
        "facets": facets_view(&sliced()),
        "dir": store.tasks(),
        "lanes": store::LANES,
        "statuses": store::statuses(),
        "actions": opts.actions,
        "scan": opts.scan,
        "rate": rate::view(rate::read(store).as_ref(), now),
        "usage": usage::view(store, now),
        "mux": {
            "available": opts.agents_up,
            "driver": mux.chosen(),
            "drivers": mux.names(),
            "saved": mux::saved(),
            "detected": mux::detected(),
        },
        "counts": counts,
        "groups": groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn herdr_block() -> MuxBlock {
        let mut block = MuxBlock { driver: Some("herdr".into()), agent: Some("t-a".into()), ..MuxBlock::default() };
        block.set_field("tabId", "w1:t1");
        block.set_field("paneId", "w1:p1");
        block
    }

    fn seen(agent_status: &str) -> Live<'static> {
        let row = json!({ "pane_id": "w1:p1", "tab_id": "w1:t1", "name": "t-a", "agent_status": agent_status });
        Live::known(HashMap::from([("herdr".to_string(), vec![row])]))
    }

    fn on(blocks: &[MuxBlock]) -> Vec<Agent> {
        blocks.iter().cloned().map(Agent::in_terminal).collect()
    }

    fn registry() -> (tempfile::TempDir, Registry) {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::at(Store::at(dir.path()));
        (dir, registry)
    }

    fn record(status: &str, refs: Vec<Ref>) -> Record {
        let front =
            Front { id: "t-a".into(), status: status.into(), agents: on(&[herdr_block()]), refs, ..Front::default() };
        Record { id: "t-a".into(), front: Some(front), ..Record::default() }
    }

    fn judge(status: &str, agent_status: &str) -> String {
        let (_dir, mux) = registry();
        effective_front(&mux, &record(status, Vec::new()), Some(&seen(agent_status))).front.unwrap().status
    }

    fn idle(refs: Vec<Ref>) -> Front {
        let (_dir, mux) = registry();
        effective_front(&mux, &record("running", refs), Some(&seen("idle"))).front.unwrap()
    }

    #[test]
    fn an_agent_just_told_its_job_is_not_yet_idle() {
        let (_dir, mux) = registry();
        let told = |at: String| {
            let block = MuxBlock { started_at: Some(at), ..herdr_block() };
            let front = Front {
                id: "t-a".into(),
                status: "running".into(),
                agents: on(&[block]),
                refs: vec![pr_of("open")],
                ..Front::default()
            };
            let rec = Record { id: "t-a".into(), front: Some(front), ..Record::default() };
            effective_front(&mux, &rec, Some(&seen("idle"))).front.unwrap().status
        };
        let now = store::time(Some(&store::now()));
        assert_eq!(told(store::stamp(now - 5_000)), "running");
        assert_eq!(told(store::stamp(now - 5 * 60_000)), "pr-open");
    }

    fn pr_of(state: &str) -> Ref {
        Ref { state: Some(state.into()), ..Ref::new("github:nrwl/nx#1", "pr", None) }
    }

    #[test]
    fn a_claim_the_board_does_not_believe_is_written_down() {
        let (dir, mux) = registry();
        let store = Store::at(dir.path());
        let save = |id: &str, status: &str, refs: Vec<Ref>, block: Option<MuxBlock>| {
            let agents = block.map(Agent::in_terminal).into_iter().collect();
            let front = Front { id: id.into(), status: status.into(), agents, refs, ..Front::default() };
            store.write(id, &front, "notes\n").unwrap();
        };
        let elsewhere = || {
            let mut block = herdr_block();
            block.set_field("paneId", "w9:p9");
            block
        };
        save("t-stopped", "running", vec![pr_of("open")], Some(herdr_block()));
        save("t-gone", "running", vec![pr_of("open")], Some(elsewhere()));
        save("t-bare", "running", vec![pr_of("open")], None);
        save("t-fine", "pr-open", vec![pr_of("open")], Some(herdr_block()));
        // Its own agent waits while a second reviewer, quiet just now, reads the PR.
        let reviewed = Front {
            id: "t-reviewed".into(),
            status: "running".into(),
            agents: on(&[herdr_block(), MuxBlock { action: Some("review".into()), ..herdr_block() }]),
            refs: vec![pr_of("open")],
            ..Front::default()
        };
        store.write("t-reviewed", &reviewed, "").unwrap();

        let settled = settle(&store, &mux, Some(&seen("idle")));
        let mut moved: Vec<(&str, &str, &str)> =
            settled.iter().map(|s| (s.id.as_str(), s.to.as_str(), s.why)).collect();
        moved.sort();
        assert_eq!(
            moved,
            [
                ("t-bare", "pr-open", "marked running, but no agent is attached"),
                ("t-stopped", "pr-open", "its agent has stopped"),
            ]
        );
        let on_disk = |id: &str| store.read(id).unwrap();
        assert_eq!(on_disk("t-stopped").front.unwrap().status, "pr-open");
        assert_eq!(on_disk("t-stopped").body.trim(), "notes", "the notes are kept");
        // A tab that cannot be found may only be a multiplexer that did not answer.
        assert_eq!(on_disk("t-gone").front.unwrap().status, "running");
        assert_eq!(on_disk("t-reviewed").front.unwrap().status, "running", "a review in progress keeps the claim");
        // Once written down there is nothing left to disbelieve.
        assert!(settle(&store, &mux, Some(&seen("idle"))).is_empty());
        assert_eq!(effective_front(&mux, &on_disk("t-stopped"), Some(&seen("idle"))).stale, None);
    }

    #[test]
    fn a_task_with_several_agents_is_judged_by_the_busiest_of_them() {
        let (_dir, mux) = registry();
        let pane = |n: u8| {
            let mut block = herdr_block();
            block.set_field("paneId", format!("w1:p{n}"));
            block
        };
        let row = |n: u8, state: &str| json!({ "pane_id": format!("w1:p{n}"), "tab_id": "w1:t1", "name": "t-a", "agent_status": state });
        let judge = |status: &str, states: [&str; 3]| {
            let agents = on(&[pane(1), pane(2), pane(3)]);
            let front = Front { id: "t-a".into(), status: status.into(), agents, ..Front::default() };
            let rec = Record { id: "t-a".into(), front: Some(front), ..Record::default() };
            let rows = states.iter().zip(1..).filter(|(s, _)| !s.is_empty()).map(|(s, n)| row(n, s)).collect();
            let live = Live::known(HashMap::from([("herdr".to_string(), rows)]));
            effective_front(&mux, &rec, Some(&live)).front.unwrap().status
        };
        // the lead idle, one working and one blocked is a task in motion
        assert_eq!(judge("pr-open", ["idle", "working", "blocked"]), "running");
        assert_eq!(judge("running", ["idle", "working", "blocked"]), "running");
        // once nothing is working, the blocked one makes it yours
        assert_eq!(judge("pr-open", ["idle", "idle", "blocked"]), "needs-input");
        assert_eq!(judge("running", ["idle", "", "blocked"]), "needs-input");
        // with every agent stopped the claim is over
        assert_eq!(judge("running", ["idle", "idle", "idle"]), "needs-input");
        assert_eq!(judge("pr-open", ["idle", "idle", "idle"]), "pr-open");
        // an extra agent still alive answers for a lead whose terminal is gone
        assert_eq!(judge("pr-open", ["", "working", ""]), "running");
    }

    #[test]
    fn a_card_lists_each_agent_with_its_live_status() {
        let session = skbd_store::model::AgentSession { id: Some("s-1".into()), ..Default::default() };
        let lead = Agent { name: Some("t-a".into()), session: Some(session), ..Agent::in_terminal(herdr_block()) };
        let front = Front { agents: vec![lead.clone(), Agent { mux: None, ..lead }], ..Front::default() };
        let view = agents_view(&front, &[Some("idle".into()), None]);
        assert_eq!(view[0]["status"], "idle");
        assert_eq!((&view[0]["name"], &view[0]["mux"]["paneId"]), (&json!("t-a"), &json!("w1:p1")));
        assert_eq!(view[0]["resumable"], false, "a live agent has nothing to resume");
        assert_eq!(
            (&view[1]["status"], &view[1]["resumable"], &view[1]["mux"]),
            (&Value::Null, &json!(true), &Value::Null)
        );
    }

    #[test]
    fn unpushed_work_moves_a_task_by_what_its_agent_is_doing() {
        let open = Front { status: "pr-open".into(), ..Front::default() };
        let why = Some("2 unpushed commit(s) in its worktree");
        // unpushed work with an agent working is in motion
        assert_eq!(with_local_work(&open, why, Some(Some("working"))).status, "running");
        // with no agent alive it is yours to move
        assert_eq!(with_local_work(&open, why, Some(None)).status, "needs-input");
        // and with an agent that has stopped
        assert_eq!(with_local_work(&open, why, Some(Some("idle"))).status, "needs-input");
        // when agents cannot be seen it stays in motion
        assert_eq!(with_local_work(&open, why, None).status, "running");
        // a failure already recorded is left alone
        let failed = Front { status: "failed".into(), ..Front::default() };
        assert_eq!(with_local_work(&failed, why, Some(Some("working"))).status, "failed");
        // with nothing unpushed the status stands
        assert_eq!(with_local_work(&open, None, Some(None)).status, "pr-open");
    }

    #[test]
    fn a_pr_nothing_has_read_yet_does_not_make_its_commits_unpushed() {
        let pr = |last: Option<&str>| Ref {
            state: Some("open".into()),
            last_commit_at: last.map(str::to_string),
            ..Ref::new("github:o/r#2", "pr", None)
        };
        let ask = |refs: Vec<Ref>| worktree_ask(&Front { refs, ..Front::default() });
        // an agent just attached it, and no sweep has read it
        assert!(!ask(vec![pr(None)]).pushes);
        // once read, its last commit is what the worktree is held against
        let read = ask(vec![pr(Some("2026-12-11T00:34:04Z"))]);
        assert!(read.pushes && read.on_pr == ["2026-12-11T00:34:04Z"]);
        // an open PR with a branch is one the worktree can fall behind
        assert!(read.heads.is_empty(), "this one names no branch");
        let named = Ref { head_ref_name: Some("fix/b".into()), ..pr(Some("2026-12-11T00:34:04Z")) };
        assert_eq!(ask(vec![named]).heads[0].branch, "fix/b");
        // with no PR at all the commits are still yours to push
        assert!(ask(Vec::new()).pushes);
    }

    #[test]
    fn a_blocked_agent_makes_a_live_task_wait_on_you() {
        assert_eq!(judge("running", "blocked"), "needs-input");
        assert_eq!(judge("pr-open", "blocked"), "needs-input");
        // a blocked agent leaves a recorded failure alone
        assert_eq!(judge("failed", "blocked"), "failed");
        // a blocked agent leaves a finished task alone
        assert_eq!(judge("done", "blocked"), "done");
        // a blocked task lands in your move
        let blocked = Front { status: judge("running", "blocked"), ..Front::default() };
        assert_eq!(store::lane_of(Some(&blocked), &Stack::default()), "mine");
    }

    #[test]
    fn an_idle_agent_hands_a_running_task_to_its_pr_or_to_you() {
        // an idle agent changes nothing
        assert_eq!(judge("pr-open", "idle"), "pr-open");
        // an idle agent with no PR leaves the task waiting on you
        assert_eq!(judge("running", "idle"), "needs-input");
        // which lands in your move
        assert_eq!(store::lane_of(Some(&idle(Vec::new())), &Stack::default()), "mine");
        // a closed PR is not one to show either
        assert_eq!(idle(vec![pr_of("closed")]).status, "needs-input");
        // an idle agent with an open PR hands the task to the PR
        assert_eq!(idle(vec![pr_of("open")]).status, "pr-open");
        // and with a merged one too
        assert_eq!(idle(vec![pr_of("merged")]).status, "pr-open");
        // a working agent still is
        assert_eq!(judge("running", "working"), "running");
        // an agent that carries on after finding nothing is working again
        assert_eq!(judge("not-reproducible", "working"), "running");
        assert_eq!(judge("not-reproducible", "idle"), "not-reproducible");
        // a task a person closed stays closed
        assert_eq!(judge("done", "working"), "done");
        assert_eq!(judge("dismissed", "working"), "dismissed");
    }

    #[test]
    fn a_ref_view_has_every_key_the_app_reads() {
        let view = ref_view(&Ref::new("linear:NXC-1", "", None));
        assert_eq!(view["kind"], "issue");
        assert_eq!(view["provider"], "linear");
        assert_eq!(view["label"], "NXC-1");
        assert_eq!(view["pushedSinceReview"], Value::Null);
        assert_eq!(view["openThreads"], 0);
        assert_eq!(view["facets"], json!({ "team": "NXC" }));
        let pr = ref_view(&Ref::new("github:nrwl/nx#7", "pr", None));
        assert_eq!(pr["facets"], json!({ "org": "nrwl", "repo": "nrwl/nx" }));
        assert_eq!(
            ref_view(&Ref::new("tracker:TR-1", "", None))["facets"],
            json!({}),
            "a provider that declares none has none"
        );
        assert_eq!(view.as_object().unwrap().len(), 23);
        let listed = facets_view(&sliced());
        assert_eq!(listed[1], json!({ "key": "repo", "title": "Repository", "under": "org" }));
    }
}

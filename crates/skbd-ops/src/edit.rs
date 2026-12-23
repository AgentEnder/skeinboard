//! The operations that change a record and reach nothing outside the store.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value, json};
use skbd_agents::agents;
use skbd_agents::mux::Swept;
use skbd_board::jobs;
use skbd_config::config;
use skbd_store::model::{AutoReview, Front, Loop, Request, Review};
use skbd_store::reconcile::{FOLD_NOTE, merge_refs};
use skbd_store::refs;
use skbd_store::store;

use crate::view::pending;
use crate::{Ops, Result, SLUG, Summary, Task, clip, ref_named};

/// The fields `set_fields` sets by name.
pub const FIELDS: &[&str] =
    &["title", "confidence", "branch", "worktree", "session", "sessionUrl", "agent", "note", "fixLocation"];

/// The fields a worker records as it claims a task.
pub const RUN_FIELDS: &[&str] = &["agent", "branch", "worktree", "session", "sessionUrl"];

/// The actions that can be queued for whoever is draining.
pub const QUEUED: &[&str] = &["work", "rebase", "review", "address"];

/// A task an operation changed, when its id is all there is to say.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Changed {
    pub id: String,
}

/// Set one of a record's named text fields.
pub(crate) fn set_field(front: &mut Front, key: &str, value: &str) {
    let value = value.to_string();
    match key {
        "title" => front.title = value,
        "confidence" => front.confidence = Some(value),
        "branch" => front.branch = Some(value),
        "worktree" => front.worktree = Some(value),
        "session" => front.session = Some(value),
        "sessionUrl" => front.session_url = Some(value),
        "agent" => front.lead_mut().name = Some(value),
        "note" => front.note = Some(value),
        "fixLocation" => front.fix_location = Some(value),
        _ => {
            front.extra.insert(key.to_string(), Value::String(value));
        }
    }
}

fn check_status(status: &str) -> Result<()> {
    if !store::statuses().contains(&status) {
        bail!("unknown status {status}. Use one of {}", store::statuses().join(", "));
    }
    Ok(())
}

/// A task to make for a link. An empty `title` still counts as given.
#[derive(Clone, Debug, Default)]
pub struct New {
    pub url: String,
    pub title: Option<String>,
    /// The state of the thing linked. Open when none is given.
    pub state: Option<String>,
    pub status: Option<String>,
    pub confidence: Option<String>,
    pub fix_location: Option<String>,
    pub rationale: Option<String>,
}

/// What `new` found or made.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum NewTask {
    /// A task already held the link.
    Held {
        id: String,
        r#ref: String,
    },
    Created {
        id: String,
        r#ref: String,
        file: PathBuf,
    },
}

pub fn new(ops: &Ops, args: &New) -> Result<NewTask> {
    if args.url.is_empty() {
        bail!("new needs the URL of an issue, pull request or ticket");
    }
    let url = &args.url;
    let Some(mut parsed) = crate::ref_of_url(url) else { bail!("not a GitHub issue/PR or Linear URL: {url}") };
    let named = parsed.r#ref.clone();

    if let Some(prior) = ops.store.find_by_refs(std::slice::from_ref(&named)).first() {
        return Ok(NewTask::Held { id: prior.id.clone(), r#ref: named });
    }

    parsed.state = Some(args.state.clone().unwrap_or_else(|| "open".to_string()));
    if let Some(title) = args.title.as_deref().filter(|title| !title.is_empty()) {
        parsed.title = Some(title.to_string());
    }
    let Some(mut front) =
        store::blank_task(vec![parsed], args.title.as_deref().unwrap_or_default(), args.status.as_deref())
    else {
        bail!("{named} cannot name a task");
    };
    for (key, value) in
        [("confidence", &args.confidence), ("fixLocation", &args.fix_location), ("rationale", &args.rationale)]
    {
        if let Some(value) = value {
            set_field(&mut front, key, value);
        }
    }
    let rationale = args.rationale.as_deref().filter(|why| !why.is_empty());
    let body = rationale.map(|why| format!("## Why\n\n{why}\n")).unwrap_or_default();
    let res = ops.store.write(&front.id, &front, &body)?;
    Ok(NewTask::Created { id: front.id, r#ref: named, file: res.file })
}

#[derive(Clone, Debug, Default)]
pub struct SetStatus {
    pub id: String,
    pub status: String,
    pub note: Option<String>,
}

/// A task's new status and what changing it set off.
#[derive(Clone, Debug, Serialize)]
pub struct StatusSet {
    pub id: String,
    pub status: String,
    pub archived: bool,
    /// The review loop ended, because the agent reported it failed.
    pub loop_stopped: bool,
    /// The review loop waits, because the agent stopped to ask. It goes on at the next `pr-open`.
    pub loop_paused: bool,
    /// The agent tabs a finished task gave up.
    pub closed: Vec<Swept>,
}

pub fn set_status(ops: &Ops, args: &SetStatus) -> Result<StatusSet> {
    if args.id.is_empty() || args.status.is_empty() {
        bail!("set needs <id> <status>");
    }
    let status = args.status.as_str();
    check_status(status)?;
    let mut task = ops.must_read(Some(&args.id))?;
    let was_stopped = ["failed", "needs-input"].contains(&task.front.status.as_str());
    task.front.status = status.to_string();
    if let Some(note) = &args.note {
        task.front.note = Some(note.clone());
    } else if was_stopped && status == "pr-open" {
        // What the agent said when it stopped is over once it hands the PR back.
        task.front.note = None;
    }
    // An agent that reports back has finished with the feedback it was sent for.
    if status == "pr-open" {
        task.front.addressing = None;
    }
    // An agent that failed has left its review loop with no next step, so the
    // loop ends here. One that stopped to ask may yet hand the PR back, so its
    // loop is kept and takes no step until the task is `pr-open` again.
    let loop_stopped = status == "failed" && task.front.r#loop.take().is_some();
    let loop_paused = status == "needs-input" && task.front.r#loop.is_some();
    let res = ops.save(&mut task)?;
    // A task marked finished by hand gives up its agent's tab as a scan would.
    let mut closed = Vec::new();
    if store::is_terminal(status) && task.front.lead_block().is_some() {
        closed = ops.mux.sweep(false)?.into_iter().filter(|t| t.closed).collect();
    }
    let (id, status, archived) = (task.id, status.to_string(), res.archived);
    Ok(StatusSet { id, status, archived, loop_stopped, loop_paused, closed })
}

#[derive(Clone, Debug, Default)]
pub struct Verdict {
    pub id: String,
    /// One of [`jobs::VERDICTS`].
    pub verdict: String,
    /// The PR reviewed, as `owner/repo#N`. The task's open PR when none is named.
    pub pr: Option<String>,
    pub note: Option<String>,
    pub draft: Option<String>,
}

/// Where a verdict left the task's review loop.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "loop", rename_all = "camelCase")]
pub enum LoopTurn {
    /// The first reviewer passed it, and another agent reviews it next.
    Second {
        reviewer: String,
        round: i64,
    },
    Passed {
        round: i64,
    },
    /// The last round allowed ended without a pass.
    Stopped {
        rounds: i64,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct VerdictGiven {
    pub id: String,
    pub verdict: String,
    pub r#ref: String,
    /// What became of the review loop, when the verdict moved it.
    pub turn: Option<LoopTurn>,
}

/// Record what a review of a task's PR found. The verdict is kept with the
/// PR's last commit, so the board can say when the PR has moved on since.
pub fn verdict(ops: &Ops, args: &Verdict) -> Result<VerdictGiven> {
    let verdict = args.verdict.as_str();
    if args.id.is_empty() || !jobs::VERDICTS.contains(&verdict) {
        bail!("verdict needs <id> and one of {}", jobs::VERDICTS.join(", "));
    }
    let mut task = ops.must_read(Some(&args.id))?;
    let named = args.pr.as_deref().map(ref_named);
    let pr = match &named {
        Some(named) => task.front.prs().find(|r| r.r#ref == *named),
        None => task.front.prs().find(|r| r.is_open_pr()).or_else(|| task.front.prs().next()),
    };
    let Some(pr) = pr.cloned() else {
        match named {
            Some(named) => bail!("{} holds no pull request {named}", task.id),
            None => bail!("{} has no pull request to give a verdict on", task.id),
        }
    };
    // A push that lands while the reviewer reads is not what the verdict is about.
    let sent = task.front.auto_review.as_ref().and_then(|auto| auto.sent.get(&pr.r#ref)).cloned();
    let commit = sent.filter(|_| task.front.status == "running").or_else(|| pr.last_commit_at.clone());
    let review = Review {
        verdict: verdict.to_string(),
        at: Some(store::now()),
        commit,
        note: args.note.as_deref().map(|note| clip(note, 500)),
        draft: args.draft.as_deref().map(|draft| clip(draft, 500)),
        ..Review::default()
    };
    task.front.reviews.insert(pr.r#ref.clone(), review);
    // The review is over, so the claim its agent made is too.
    if task.front.status == "running" {
        task.front.status = "pr-open".to_string();
    }
    // A pass ends the review loop, and so does the last round it is allowed.
    // The first pass is followed by a second opinion from another agent when
    // one is there. It starts the count again, so what it finds can be fixed
    // and reviewed again as many times as the first reviewer's findings could.
    let mut turn = None;
    if let Some(active) = task.front.r#loop.clone() {
        let second = (verdict == "passed" && active.second.as_deref().is_none_or(str::is_empty))
            .then(|| agents::second_reviewer(&agent_kind(&task.front)))
            .flatten();
        if let Some(second) = second {
            let rounds = config::num("work.reviewRounds").filter(|n| *n != 0.0).map_or(active.max, |n| n as i64);
            turn = Some(LoopTurn::Second { reviewer: second.clone(), round: active.round });
            task.front.r#loop = Some(Loop {
                second: Some(second),
                last: Some("passed".to_string()),
                round: 0,
                max: rounds.max(1),
                ..active
            });
        } else if verdict == "passed" || active.round >= active.max {
            task.front.r#loop = None;
            if verdict == "passed" {
                turn = Some(LoopTurn::Passed { round: active.round });
            } else {
                turn = Some(LoopTurn::Stopped { rounds: active.round });
            }
        }
    }
    ops.save(&mut task)?;
    Ok(VerdictGiven { id: task.id, verdict: verdict.to_string(), r#ref: pr.r#ref, turn })
}

/// Which agent leads a task: the one in the lead's tab, else the one whose
/// session the lead keeps, else the setting.
pub(crate) fn agent_kind(front: &Front) -> String {
    let filled = |kind: Option<&String>| kind.filter(|k| !k.is_empty()).cloned();
    let lead = front.lead();
    filled(lead.and_then(|a| a.mux.as_ref()).and_then(|m| m.kind.as_ref()))
        .or_else(|| filled(lead.and_then(|a| a.session.as_ref()).and_then(|s| s.kind.as_ref())))
        .unwrap_or_else(agents::chosen)
}

/// A task under its new name.
#[derive(Clone, Debug, Serialize)]
pub struct Renamed {
    pub id: String,
    pub title: String,
}

/// Name a task. A scan fills in only an empty title, so the name stays.
/// With no name given, the task takes the title of its issue or PR again.
pub fn rename(ops: &Ops, id: &str, title: &str) -> Result<Renamed> {
    let mut task = ops.must_read(Some(id))?;
    let typed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = if typed.is_empty() { skbd_scan::scan::title_of(&task.front.refs) } else { typed };
    if title.is_empty() {
        bail!("{} has no issue or PR to take a name from", task.id);
    }
    task.front.title = title.clone();
    ops.save(&mut task)?;
    Ok(Renamed { id: task.id, title })
}

/// The fields that were set on a task.
#[derive(Clone, Debug, Serialize)]
pub struct FieldsSet {
    pub id: String,
    pub count: usize,
}

/// Set some of a task's named fields. Only the names in [`FIELDS`] are taken.
pub fn set_fields(ops: &Ops, id: &str, fields: &[(String, String)]) -> Result<FieldsSet> {
    if id.is_empty() {
        bail!("field needs <id>");
    }
    let mut task = ops.must_read(Some(id))?;
    let mut count = 0;
    for (key, value) in fields.iter().filter(|(key, _)| FIELDS.contains(&key.as_str())) {
        set_field(&mut task.front, key, value);
        count += 1;
    }
    if count == 0 {
        bail!("no known field given. Use one of {}", FIELDS.join(", "));
    }
    ops.save(&mut task)?;
    Ok(FieldsSet { id: task.id, count })
}

#[derive(Clone, Debug, Default)]
pub struct Attach {
    pub id: String,
    pub url: String,
    /// Open when none is given.
    pub state: Option<String>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Attached {
    pub id: String,
    pub r#ref: String,
    /// How many refs the task holds now.
    pub refs: usize,
}

/// Attach a ref by URL. This is the door an agent uses to hang the PR it just
/// opened onto the task it was working, which is what keeps one task one row.
pub fn attach(ops: &Ops, args: &Attach) -> Result<Attached> {
    if args.id.is_empty() || args.url.is_empty() {
        bail!("attach needs <id> <url>");
    }
    let url = &args.url;
    let Some(mut incoming) = crate::ref_of_url(url) else { bail!("not a GitHub issue/PR or Linear URL: {url}") };
    let named = incoming.r#ref.clone();

    let mut task = ops.must_read(Some(&args.id))?;
    if let Some(owner) = ops.store.find_by_refs(std::slice::from_ref(&named)).iter().find(|t| t.id != task.id) {
        bail!("{named} already belongs to {}", owner.id);
    }

    incoming.state = Some(args.state.clone().unwrap_or_else(|| "open".to_string()));
    if let Some(title) = &args.title {
        incoming.title = Some(title.clone());
    }
    task.front.refs = merge_refs(&task.front.refs, &[incoming]);
    ops.save(&mut task)?;
    Ok(Attached { refs: task.front.refs.len(), id: task.id, r#ref: named })
}

/// A ref a task let go of.
#[derive(Clone, Debug, Serialize)]
pub struct Detached {
    pub id: String,
    pub r#ref: String,
}

pub fn detach(ops: &Ops, id: &str, named: &str) -> Result<Detached> {
    if id.is_empty() || named.is_empty() {
        bail!("detach needs <id> <ref>");
    }
    let mut task = ops.must_read(Some(id))?;
    if let Some(at) = task.front.links.iter().position(|link| link == named) {
        task.front.links.remove(at);
        ops.save(&mut task)?;
        return Ok(Detached { id: task.id, r#ref: named.to_string() });
    }
    let before = task.front.refs.len();
    task.front.refs.retain(|r| !refs::same_ref(&r.r#ref, named));
    task.front.joined.retain(|r| !refs::same_ref(r, named));
    if task.front.refs.len() == before {
        bail!("{} does not hold {named}", task.id);
    }
    if task.front.refs.is_empty() {
        bail!("refusing to leave {} with no refs. Use `skbd rm {}` instead", task.id, task.id);
    }
    ops.save(&mut task)?;
    Ok(Detached { id: task.id, r#ref: named.to_string() })
}

/// The task made for a ref, and the task that held it before.
#[derive(Clone, Debug, Serialize)]
pub struct SplitOff {
    pub id: String,
    pub r#ref: String,
    pub from: String,
}

/// Give one of a task's refs a task of its own. The links between it and the
/// refs it leaves are remembered, so a sweep does not fold it back.
pub fn split(ops: &Ops, id: &str, named: &str) -> Result<SplitOff> {
    if id.is_empty() || named.is_empty() {
        bail!("split needs <id> <ref>");
    }
    let mut task = ops.must_read(Some(id))?;
    let Some(at) = task.front.refs.iter().position(|r| refs::same_ref(&r.r#ref, named)) else {
        bail!("{} does not hold {named}", task.id);
    };
    if task.front.refs.len() == 1 {
        bail!("{named} is the only ref {} holds", task.id);
    }
    let moved = task.front.refs.remove(at);
    task.front.joined.retain(|r| !refs::same_ref(r, named));
    let pairs: Vec<(String, String)> = task.front.refs.iter().map(|r| (moved.r#ref.clone(), r.r#ref.clone())).collect();
    ops.store.keep_apart(&pairs)?;
    ops.save(&mut task)?;
    let title = moved.title.clone().unwrap_or_default();
    let held = moved.r#ref.clone();
    let Some(front) = store::blank_task(vec![moved], &title, None) else { bail!("{held} cannot name a task") };
    ops.store.write(&front.id, &front, &format!("## Why\n\nSplit off {} by hand.\n", task.id))?;
    Ok(SplitOff { id: front.id, r#ref: held, from: task.id })
}

/// Append a dated note to a task's body.
pub fn note(ops: &Ops, id: &str, text: &str) -> Result<Changed> {
    if id.is_empty() || text.is_empty() {
        bail!("note needs <id> \"text\"");
    }
    let mut task = ops.must_read(Some(id))?;
    task.body = format!("{}\n\n## {}\n\n{text}\n", task.body.trim_end(), store::now());
    ops.save(&mut task)?;
    Ok(Changed { id: task.id })
}

/// The claim a worker makes when it picks a task up: running, stamped, and
/// with no stale request left for a second drainer to find.
///
/// An agent asked something by hand has no finish to report, so `keep_status`
/// leaves the status alone. The board shows it in motion while it is working.
pub(crate) fn claim(front: &mut Front, fields: &[(String, String)], keep_status: bool) {
    if !keep_status {
        front.status = "running".to_string();
    }
    front.started_at = Some(store::now());
    for (key, value) in fields {
        set_field(front, key, value);
    }
    front.request = None;
}

/// Claim a task and record where the work is happening, in one write. Only
/// the names in [`RUN_FIELDS`] are taken.
///
/// A worker's first act is always the same handful of writes, and a
/// half-written claim is what makes the board wrong about who is on what.
pub fn start(ops: &Ops, id: &str, fields: &[(String, String)]) -> Result<Changed> {
    let mut task = ops.must_read(Some(id))?;
    let fields: Vec<(String, String)> =
        fields.iter().filter(|(key, _)| RUN_FIELDS.contains(&key.as_str())).cloned().collect();
    claim(&mut task.front, &fields, false);
    ops.save(&mut task)?;
    Ok(Changed { id: task.id })
}

/// Take over a task a sweep made for a PR that a board-started task opened.
///
/// A sweep can see the new PR before its agent ties it to the task, and gives
/// it a task of its own. That task holds nothing else and nobody is on it, so
/// its refs move here and it is folded away the way a sweep folds a duplicate.
pub(crate) fn absorb(ops: &Ops, task: &mut Task, owner: &store::Record) -> Result<bool> {
    let Some(theirs) = &owner.front else { return Ok(false) };
    if !task.front.adhoc || theirs.blocks().next().is_some() || theirs.adhoc || store::is_terminal(&theirs.status) {
        return Ok(false);
    }
    task.front.refs = merge_refs(&task.front.refs, &theirs.refs);
    fold_away(ops, owner, &task.id)?;
    Ok(true)
}

/// Put away a record whose refs another task took.
pub(crate) fn fold_away(ops: &Ops, rec: &store::Record, into: &str) -> Result<()> {
    let folded = Front {
        refs: Vec::new(),
        joined: Vec::new(),
        status: "dismissed".to_string(),
        note: Some(format!("{FOLD_NOTE}{into}")),
        updated: Some(store::now()),
        ..rec.front_or_default()
    };
    ops.store.write(&rec.id, &folded, &rec.body)?;
    ops.did(format!("{} folded into {into}", rec.id));
    Ok(())
}

/// The tasks to work with this one, each once. Every one must be an issue or a
/// ticket nobody has started, because an agent, a worktree or a PR of its own
/// would be left behind.
pub(crate) fn related(ops: &Ops, task: &Task, ids: &[String]) -> Result<Vec<store::Record>> {
    let mut found: Vec<store::Record> = Vec::new();
    for id in ids.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        let other = ops.must_read_task_id(Some(id))?;
        if other.id == task.id {
            bail!("{id} is the task itself");
        }
        if found.iter().any(|had| had.id == other.id) {
            continue;
        }
        let front = &other.front;
        let started = front.blocks().next().is_some() || front.worktree.is_some() || front.open_prs().next().is_some();
        if started || store::is_terminal(&front.status) || front.issues().next().is_none() {
            bail!("{id} cannot join {}: only an issue or a ticket nobody has started can", task.id);
        }
        found.extend(ops.store.read(&other.id));
    }
    Ok(found)
}

/// Take on what other tasks hold, so one agent works it all in one PR. Nothing
/// is written, and [`fold_related`] puts the others away once the work has a place.
pub(crate) fn join(task: &mut Task, others: &[store::Record]) {
    for rec in others {
        let theirs = rec.front_or_default();
        task.front.joined.extend(theirs.issues().map(|r| r.r#ref.clone()));
        task.front.refs = merge_refs(&task.front.refs, &theirs.refs);
        if !rec.body.trim().is_empty() {
            task.body = format!("{}\n\n## merged {}\n\n{}\n", task.body.trim_end(), rec.id, rec.body.trim());
        }
    }
}

/// Save a task that others were joined to, and put those away.
pub(crate) fn fold_related(ops: &Ops, task: &mut Task, others: &[store::Record]) -> Result<()> {
    if others.is_empty() {
        return Ok(());
    }
    ops.save(task)?;
    others.iter().try_for_each(|rec| fold_away(ops, rec, &task.id))
}

#[derive(Clone, Debug, Default)]
pub struct Finish {
    pub id: String,
    /// The PR the work ended in, as a URL.
    pub pr: Option<String>,
    /// `done` when none is given.
    pub status: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finished {
    pub id: String,
    pub status: String,
    pub archived: bool,
}

/// Hang the PR on the task and leave the in-flight lane.
pub fn finish(ops: &Ops, args: &Finish) -> Result<Finished> {
    let mut task = ops.must_read(Some(&args.id))?;
    if let Some(url) = &args.pr {
        let Some(mut parsed) = crate::ref_of_url(url) else { bail!("no provider knows this URL: {url}") };
        if !parsed.is_pr() {
            bail!("{url} is not a pull request URL");
        }
        let named = parsed.r#ref.clone();
        let owner = ops.store.find_by_refs(std::slice::from_ref(&named)).into_iter().find(|t| t.id != task.id);
        if let Some(owner) = owner
            && !absorb(ops, &mut task, &owner)?
        {
            bail!("{named} already belongs to {}", owner.id);
        }
        parsed.state = Some("open".to_string());
        task.front.refs = merge_refs(&task.front.refs, &[parsed]);
    }
    let status = args.status.as_deref().unwrap_or("done");
    check_status(status)?;
    task.front.status = status.to_string();
    if let Some(note) = &args.note {
        task.front.note = Some(note.clone());
    }
    task.front.request = None;
    let res = ops.save(&mut task)?;
    Ok(Finished { id: task.id, status: status.to_string(), archived: res.archived })
}

/// An action queued on a task.
#[derive(Clone, Debug, Serialize)]
pub struct Requested {
    pub id: String,
    pub action: String,
}

/// Queue an action for whoever is draining the queue. `by` says who asked.
///
/// The board does not run the action itself. A click records the ask here,
/// and a drainer the user started acts on it.
/// Put a finished task back on the board, for work that was just asked of it.
///
/// The board shows no finished task and starts nothing queued on one, and a
/// sweep closes its agent. A task is finished by its status, or by having
/// nothing left open. The next scan sets the status from the task's PRs.
pub(crate) fn reopen(ops: &Ops, task: &mut Task) -> Result<()> {
    if store::lane_of(Some(&task.front), &store::Stack::default()) != "done" {
        return Ok(());
    }
    let was = task.front.status.clone();
    if store::is_terminal(&was) {
        task.front.status = "triaged".to_string();
    }
    task.front.reopened = Some(store::now());
    ops.save(task)?;
    ops.did(format!("{} reopened, was {was}", task.id));
    Ok(())
}

pub fn request(ops: &Ops, id: &str, action: &str, by: &str) -> Result<Requested> {
    if !QUEUED.contains(&action) {
        bail!("request needs an action. Use one of {}", QUEUED.join(", "));
    }
    let mut task = ops.must_read(Some(id))?;
    reopen(ops, &mut task)?;
    task.front.request = Some(Request {
        action: action.to_string(),
        at: Some(store::now()),
        by: Some(by.to_string()),
        ..Request::default()
    });
    ops.save(&mut task)?;
    Ok(Requested { id: task.id, action: action.to_string() })
}

/// Take a queued request back, which is the board's cancel.
pub fn clear_request(ops: &Ops, id: &str) -> Result<Changed> {
    let mut task = ops.must_read(Some(id))?;
    task.front.request = None;
    ops.save(&mut task)?;
    Ok(Changed { id: task.id })
}

/// A request that was claimed, with the task it was on.
#[derive(Clone, Debug, Serialize)]
pub struct Taken {
    #[serde(flatten)]
    pub summary: Summary,
    pub action: String,
}

/// Claim a task's request, or the oldest one when no task is named, clearing
/// it in the same write. `None` when there is nothing to take.
///
/// Clearing on take is what keeps two drainers off one task. The second sees
/// an empty queue and not a request somebody is already working.
pub fn take(ops: &Ops, id: Option<&str>) -> Result<Option<Taken>> {
    let found = match id {
        Some(id) => Some(ops.must_read(Some(id))?),
        None => match pending(ops).first() {
            Some(rec) => Some(ops.must_read(Some(&rec.id))?),
            None => None,
        },
    };
    let asked = found.and_then(|task| {
        let action = task.front.request.as_ref().map(|q| q.action.clone()).filter(|a| !a.is_empty())?;
        Some((task, action))
    });
    let Some((mut task, action)) = asked else { return Ok(None) };
    task.front.request = None;
    ops.save(&mut task)?;
    Ok(Some(Taken { summary: ops.summary(&task.record()), action }))
}

/// What turning a task's review loop on or off did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "loop", rename_all = "camelCase")]
pub enum LoopSet {
    Started {
        id: String,
        max: i64,
    },
    Stopped {
        id: String,
    },
    /// There was no loop to stop.
    Absent {
        id: String,
    },
}

/// Start or stop a task's review loop by hand.
///
/// On puts an open PR of yours through the loop "start work" runs: the board
/// reviews it, sends what a review finds to the task's agent, and reviews
/// again. Off stops it and leaves the agent and the PR as they are.
pub fn review_loop(ops: &Ops, id: &str, on: bool) -> Result<LoopSet> {
    let mut task = ops.must_read(Some(id))?;
    if on {
        let max = config::num("work.reviewRounds").unwrap_or(0.0) as i64;
        if max <= 0 {
            bail!("work.reviewRounds is 0, which turns the review loop off");
        }
        if jobs::loop_pr(&task.front).is_none() {
            bail!("{} has no open pull request you can push to", task.id);
        }
        if !jobs::LOOP_FROM.contains(&task.front.status.as_str()) {
            bail!("{} is {}, and the loop starts once it is pr-open", task.id, task.front.status);
        }
        task.front.r#loop = Some(Loop {
            round: 0,
            max,
            last: Some("work".to_string()),
            sent_at: Some(store::now()),
            ..Loop::default()
        });
        ops.save(&mut task)?;
        return Ok(LoopSet::Started { id: task.id, max });
    }
    if task.front.r#loop.take().is_none() {
        return Ok(LoopSet::Absent { id: task.id });
    }
    ops.save(&mut task)?;
    Ok(LoopSet::Stopped { id: task.id })
}

/// Turn a task's auto review on or off. While it is on, the board reviews a PR
/// again when it is pushed after a review requested changes. False when it was
/// that way already.
pub fn auto_review(ops: &Ops, id: &str, on: bool) -> Result<bool> {
    let mut task = ops.must_read(Some(id))?;
    if task.front.auto_review.is_some() == on {
        return Ok(false);
    }
    if on && task.front.open_prs().next().is_none() {
        bail!("{} has no open pull request to review", task.id);
    }
    task.front.auto_review = on.then(AutoReview::default);
    ops.save(&mut task)?;
    Ok(true)
}

/// Pass over the push an auto review could not start for. The next push is tried again.
pub fn skip_auto_review(ops: &Ops, id: &str) -> Result<()> {
    let mut task = ops.must_read(Some(id))?;
    if let Some(pr) = store::auto_review_owed(&task.front).cloned() {
        store::note_review_sent(&mut task.front, &pr);
        ops.save(&mut task)?;
    }
    Ok(())
}

/// Where a file a `prompts` entry names is. `~` is home, and a bare path
/// sits beside the settings file.
pub fn prompt_file(file: &str) -> PathBuf {
    match config::home_relative(file) {
        Some(rest) => config::home_dir().join(rest),
        None => config::dir().join(Path::new(file)),
    }
}

/// Read a file a `prompts` entry names.
pub fn read_prompt_file(file: &str) -> anyhow::Result<String> {
    let at = prompt_file(file);
    if !at.exists() {
        anyhow::bail!("the prompts setting names {}, which is not there", at.display());
    }
    Ok(std::fs::read_to_string(at)?)
}

/// The file the board keeps a brief's instructions in when no other was
/// named, from the directory that holds the settings file.
pub fn prompt_home(repo: &str, brief: &str) -> String {
    let dir = if repo == "*" { "every-repo".to_string() } else { repo.to_lowercase() };
    format!("prompts/{dir}/{brief}.md")
}

/// The file an entry of the `prompts` setting names.
fn file_of(entry: Option<&Value>) -> Option<String> {
    entry?.get("file")?.as_str().map(str::to_string)
}

/// Your own instructions for each repo's briefs, as the settings hold them.
pub fn prompts() -> Result<Map<String, Value>> {
    Ok(match config::resolve("prompts")?.value {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    })
}

/// What to make of one brief's instructions.
#[derive(Clone, Debug, PartialEq)]
pub enum PromptChange {
    /// Text to keep in the entry's file, or in [`prompt_home`] when it names none.
    Text(String),
    /// A file that is read each time the brief is written.
    File(String),
    Clear,
}

/// The instructions that were changed.
#[derive(Clone, Debug, Serialize)]
pub struct PromptSet {
    pub repo: String,
    pub brief: String,
    pub cleared: bool,
    /// The file the instructions are kept in, as the setting names it.
    pub file: Option<String>,
    /// The entry is used in place of the brief.
    pub replace: bool,
}

/// Change your own instructions for one of a repo's briefs. `repo` is
/// `owner/repo`, or `*` for every repo, and `brief` is one of [`jobs::PROMPT_KEYS`].
///
/// `replace` says whether a repo's entry is used in place of the brief or
/// added to it. Left out, an entry keeps what it had, and a new one is added.
pub fn set_prompt(repo: &str, brief: &str, change: Option<&PromptChange>, replace: Option<bool>) -> Result<PromptSet> {
    let mut all = prompts()?;
    if repo != "*" && !SLUG.is_match(repo) {
        bail!("{repo} is not owner/repo or \"*\"");
    }
    if !jobs::PROMPT_KEYS.contains(&brief) {
        bail!("prompt needs a brief. Use one of {}", jobs::PROMPT_KEYS.join(", "));
    }
    if repo == "*" && replace == Some(true) {
        bail!("an entry for every repo is the brief's template already, so only a repo's entry can replace");
    }
    let mut entry = all.get(repo).and_then(Value::as_object).cloned().unwrap_or_default();
    let home = prompt_home(repo, brief);
    let had = entry.get(brief).and_then(|entry| entry.get("replace")).and_then(Value::as_bool).unwrap_or(false);
    let replace = replace.unwrap_or(had);
    let file = match change {
        Some(PromptChange::Clear) => {
            // A file the board made goes with its entry. One you named is yours to keep.
            if file_of(entry.remove(brief).as_ref()).as_deref() == Some(home.as_str()) {
                let _ = std::fs::remove_file(prompt_file(&home));
            }
            None
        }
        Some(PromptChange::File(file)) => {
            read_prompt_file(file)?;
            Some(file.clone())
        }
        Some(PromptChange::Text(text)) => {
            let file = file_of(entry.get(brief)).unwrap_or(home);
            let at = prompt_file(&file);
            if let Some(dir) = at.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&at, format!("{}\n", text.trim_end()))?;
            Some(file)
        }
        None if had != replace => match file_of(entry.get(brief)) {
            Some(file) => Some(file),
            None => bail!("{repo} has no {brief} entry to change"),
        },
        None => bail!("prompt needs the text, --file <path>, --replace, --extend or --clear"),
    };
    if let Some(file) = &file {
        let named = if replace { json!({ "file": file, "replace": true }) } else { json!({ "file": file }) };
        entry.insert(brief.to_string(), named);
    }
    if entry.is_empty() {
        all.remove(repo);
    } else {
        all.insert(repo.to_string(), Value::Object(entry));
    }
    config::set("prompts", (!all.is_empty()).then_some(Value::Object(all)))?;
    let cleared = change == Some(&PromptChange::Clear);
    Ok(PromptSet { repo: repo.to_string(), brief: brief.to_string(), cleared, replace: replace && !cleared, file })
}

/// Park a task as waiting on somebody else.
///
/// The hold lapses by itself when one of the task's open PRs gets a new
/// commit, so this is a snooze with a trigger and no status to undo.
pub fn hold(ops: &Ops, id: &str, note: Option<&str>) -> Result<Changed> {
    let mut task = ops.must_read(Some(id))?;
    task.front.hold = Some(store::hold_for(&task.front, note));
    ops.save(&mut task)?;
    Ok(Changed { id: task.id })
}

/// Take a held task back.
pub fn release(ops: &Ops, id: &str) -> Result<Changed> {
    let mut task = ops.must_read(Some(id))?;
    if task.front.hold.take().is_none() {
        bail!("{} is not held", task.id);
    }
    ops.save(&mut task)?;
    Ok(Changed { id: task.id })
}

/// Delete a task's record.
pub fn rm(ops: &Ops, id: &str) -> Result<Changed> {
    let id = ops.resolve_id(Some(id))?;
    let Some((file, _)) = ops.store.find_file(&id) else { return Err(crate::Error::NoTask(id)) };
    std::fs::remove_file(file)?;
    ops.store.journal(json!({ "task": id, "removed": true }));
    Ok(Changed { id })
}

/// Archive every finished task still among the live ones, and say how many.
pub fn prune(ops: &Ops) -> Result<usize> {
    let mut moved = 0;
    for r in ops.store.list(false) {
        let Some(front) = r.front.as_ref().filter(|f| store::is_terminal(&f.status)) else { continue };
        ops.store.write(&r.id, front, &r.body)?;
        moved += 1;
    }
    Ok(moved)
}

/// The names of the records in a directory, in order.
fn records_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect();
    names.sort();
    names
}

/// The record files on disk, live and archived.
#[derive(Clone, Debug, Serialize)]
pub struct Files {
    pub live: Vec<String>,
    pub archived: Vec<String>,
}

pub fn files(ops: &Ops) -> Files {
    Files { live: records_in(&ops.store.tasks()), archived: records_in(&ops.store.done()) }
}

/// Move each record to the directory its status belongs in, and say how many moved.
///
/// Every record is rendered again, so a status hand-edited in place lands in
/// the right directory. The status decides where the file lives.
pub fn recover(ops: &Ops) -> Result<usize> {
    let Files { live, archived } = files(ops);
    let mut fixed = 0;
    for name in live.iter().chain(&archived) {
        let id = name.strip_suffix(".md").unwrap_or(name);
        let Some(rec) = ops.store.read(id) else { continue };
        let Some(front) = &rec.front else { continue };
        if store::is_terminal(&front.status) != rec.archived {
            ops.store.write(id, front, &rec.body)?;
            fixed += 1;
        }
    }
    Ok(fixed)
}

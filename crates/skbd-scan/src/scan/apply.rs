//! Folding what a scan read into the records the store holds.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

use super::Env;
use super::feedback::refresh_feedback;
use super::gh::first_line;
use skbd_plugin_api::{Failure, Scanned};
use skbd_store::model::{Front, Ref};
use skbd_store::reconcile::{HANDED_NOTE, merge_refs_naming};
use skbd_store::refs::same_ref;
use skbd_store::store::{self, handed_off, kept_apart, settled, stale_reason};

const WORKING: &[&str] = &["running", "queued", "needs-input", "failed"];

/// The fields a scanned pull request always names, by their names in a record.
const PR_FIELDS: &[&str] = &[
    "title",
    "state",
    "updatedAt",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
    "headRefName",
    "baseRefName",
    "readOnly",
    "ciFailed",
    "ciOptional",
    "ci",
    "threadsResolved",
    "openThreads",
    "changesRequestedAt",
    "changesRequestedByMe",
    "lastCommitAt",
    "pushedSinceReview",
    "myReviewAt",
    "author",
    "theirs",
];
/// The fields a scanned GitHub issue always names.
const ISSUE_FIELDS: &[&str] = &["title", "state", "updatedAt", "labels"];
/// The fields a scanned ticket with a state type always names, as Linear's do. Its `related` list is
/// written out even when it is empty, so it needs no naming.
const TICKET_FIELDS: &[&str] = &["title", "state", "stateType", "updatedAt"];

/// The fields a scanned ref names even when they are empty.
///
/// A ref a link named and nothing fetched says only what it is called, so it
/// names none and every stored value stands.
pub fn named(r: &Ref) -> &'static [&'static str] {
    if r.unresolved {
        &[]
    } else if r.is_linear() || r.state_type.is_some() {
        TICKET_FIELDS
    } else if r.is_pr() {
        PR_FIELDS
    } else {
        ISSUE_FIELDS
    }
}

/// The ref list a task carries after a scan, with emptied fields cleared.
pub fn merge_scanned(stored: &[Ref], scanned: &[Ref]) -> Vec<Ref> {
    merge_refs_naming(stored, scanned, named)
}

/// Move the working state of a task being folded away onto the one that stays.
///
/// Agents, a worktree and a hold belong to the work, whichever record
/// happened to hold them. Without this, folding a task an agent is on leaves
/// the agent running with no card pointing at it. The keeper's own values
/// win, and its own agents come first.
pub fn carry_claim(keep: &mut Front, loser: &Front) {
    fn carry<T: Clone>(keep: &mut Option<T>, loser: &Option<T>) {
        if keep.is_none() {
            keep.clone_from(loser);
        }
    }
    keep.agents.extend(loser.agents.iter().cloned());
    carry(&mut keep.started_at, &loser.started_at);
    carry(&mut keep.worktree, &loser.worktree);
    carry(&mut keep.branch, &loser.branch);
    carry(&mut keep.session, &loser.session);
    carry(&mut keep.session_url, &loser.session_url);
    carry(&mut keep.hold, &loser.hold);
    if WORKING.contains(&loser.status.as_str()) && !WORKING.contains(&keep.status.as_str()) {
        keep.status.clone_from(&loser.status);
    }
}

/// A task's frontmatter with each ref a ticket used to go by renamed to the
/// ref it goes by now, or `None` when the task holds none of them.
///
/// Linear renames a ticket that moves teams, and answers to the old name with
/// the new ticket. Without this the old ref is never seen again, so its task
/// sits beside the one made for the new name.
pub fn follow_moves(front: &Front, items: &[Ref]) -> Option<Front> {
    let mut now: HashMap<String, &str> = HashMap::new();
    for item in items {
        let was = item.extra.get("was").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for old in was.iter().filter_map(Value::as_str) {
            now.insert(old.to_lowercase(), &item.r#ref);
        }
    }
    if !front.refs.iter().any(|r| now.contains_key(&r.r#ref.to_lowercase())) {
        return None;
    }
    let mut kept: Vec<Ref> = Vec::new();
    for r in &front.refs {
        let renamed = match now.get(&r.r#ref.to_lowercase()) {
            Some(name) => Ref { r#ref: name.to_string(), ..r.clone() },
            None => r.clone(),
        };
        // A task that already holds the new name keeps one entry for it.
        if !kept.iter().any(|had| same_ref(&had.r#ref, &renamed.r#ref)) {
            kept.push(renamed);
        }
    }
    let joined = front.joined.iter().map(|r| now.get(&r.to_lowercase()).map_or_else(|| r.clone(), |to| to.to_string()));
    Some(Front { refs: kept, joined: joined.collect(), ..front.clone() })
}

/// An issue or ticket a scan saw without a new owner is yours, perhaps again.
pub fn reclaim(mut refs: Vec<Ref>, scanned: &[Ref]) -> Vec<Ref> {
    for r in &mut refs {
        let seen = scanned.iter().find(|s| same_ref(&s.r#ref, &r.r#ref));
        if seen.is_some_and(|s| s.handed_to.as_deref().is_none_or(str::is_empty) && !s.unresolved) {
            r.handed_to = None;
        }
    }
    refs
}

/// Take a task off the board when its issue or ticket went to somebody else.
///
/// Only a task no agent or person has moved is let go. `triaged` and `pr-open`
/// are the two statuses a scan sets by itself. A task somebody started without
/// an issue stays theirs, whatever was linked to it since.
pub fn let_go(front: &mut Front) {
    if front.adhoc || !["triaged", "pr-open"].contains(&front.status.as_str()) {
        return;
    }
    let Some(owner) = handed_off(front).map(str::to_string) else { return };
    front.status = "dismissed".to_string();
    front.note = Some(format!("{HANDED_NOTE}{owner}"));
}

/// The status the refs imply, for a record no agent has claimed.
///
/// `triaged` means nobody has picked the task up, so advancing it is not
/// overwriting anyone's lifecycle. Leaving it there while one of the task's PRs
/// is open is what makes the board's status column disagree with its own refs.
pub fn implied_status(before: Option<&Front>, refs: &[Ref]) -> String {
    let open = refs.iter().any(|r| r.is_pr() && r.is_open_pr());
    // `pr-open` set by a sweep is only true while a PR is open. When the last one
    // closes without merging, the task is back to being untouched, and leaving
    // it at `pr-open` would label a card in the first column as having a PR.
    let merged = refs.iter().any(|r| r.is_pr() && r.state_is("merged"));
    if before.is_some_and(|b| b.status == "pr-open") && !open && !merged {
        return "triaged".to_string();
    }
    if let Some(before) = before
        && before.status != "triaged"
        && !agent_outlived(before, refs)
    {
        return before.status.clone();
    }
    if open { "pr-open" } else { "triaged" }.to_string()
}

/// Whether a task still reads as running after its work is over.
///
/// An agent is meant to set the status when it finishes, and one that closes
/// the PR or the issue instead often does not. Once nothing on the task is open
/// there is nothing for it to be running on.
pub fn agent_outlived(before: &Front, refs: &[Ref]) -> bool {
    if before.status != "running" && before.status != "reproduced" {
        return false;
    }
    // A task somebody put back is running for as long as they say.
    rebase_landed(before, refs)
        || (before.reopened.is_none() && settled(&Front { refs: refs.to_vec(), ..before.clone() }))
}

/// Whether a rebase job has nothing left to do.
///
/// A rebase agent is started with a bare slash command and never reports back,
/// so its task would read as running for good. The PRs say when it is over:
/// none is behind or conflicting any more. GitHub answers `UNKNOWN` while it
/// recomputes after a push, and that is not taken as finished.
pub fn rebase_landed(before: &Front, refs: &[Ref]) -> bool {
    if !before.blocks().any(|block| block.action.as_deref() == Some("rebase")) {
        return false;
    }
    !refs.iter().filter(|r| r.is_pr()).any(|r| stale_reason(r).is_some() || r.mergeable.as_deref() == Some("UNKNOWN"))
}

/// What of a ref a reader would notice.
fn noticed(r: &Ref) -> Value {
    let related = r.extra.get("related").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let related: Vec<&str> = related.iter().filter_map(Value::as_str).collect();
    json!([
        r.r#ref,
        r.kind,
        r.state,
        r.ci,
        r.ci_failed,
        r.ci_optional,
        related.join("|"),
        r.mergeable,
        r.merge_state_status,
        r.read_only,
        r.review_decision,
        r.title,
        r.author,
        r.pushed_since_review,
        r.last_commit_at,
        r.merged_at,
        r.created_at,
        r.threads_resolved,
        r.open_threads,
        r.changes_requested_by_me,
        r.my_review_at,
        r.state_type,
        r.handed_to,
        r.priority,
        r.project,
        r.labels.join("|"),
        r.url,
        r.beyond,
        r.unresolved,
    ])
}

/// Whether a scan actually moved anything a reader would notice.
pub fn changed_front(before: &Front, after: &Front) -> bool {
    if before.title != after.title || before.status != after.status {
        return true;
    }
    before.refs.len() != after.refs.len() || before.refs.iter().zip(&after.refs).any(|(a, b)| noticed(a) != noticed(b))
}

/// The title a task takes from its refs. Its issue's title comes first, then any ref's.
pub fn title_of(refs: &[Ref]) -> String {
    let titled = |r: &&Ref| r.title.as_deref().is_some_and(|t| !t.is_empty());
    let issue = refs.iter().find(|r| r.is_issue() && titled(r));
    issue.or_else(|| refs.iter().find(titled)).and_then(|r| r.title.clone()).unwrap_or_default()
}

/// A headline with each note under it.
fn told(head: String, notes: &[String]) -> String {
    std::iter::once(head).chain(notes.iter().map(|n| format!("  ! {n}"))).collect::<Vec<_>>().join("\n")
}

/// What every provider holds for one task, with a note for each that could not say.
fn for_task(env: &Env, refs: &[Ref], skip: &dyn Fn(&str) -> bool, notes: &mut Vec<String>) -> Result<Scanned> {
    let mut all = Scanned::default();
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let name = plugin.manifest().name.clone();
        if skip(&name) {
            notes.push(format!("{name} skipped (--no-{name})"));
            continue;
        }
        match super::asking(env, plugin.as_mut(), "refetch", |p| p.for_task(refs)) {
            Ok(mut found) => {
                let said: Vec<String> = std::mem::take(&mut found.notes);
                if !said.is_empty() {
                    notes.push(format!("{name} {}", said.join(", ")));
                }
                all.absorb(found);
            }
            Err(err) if err.is::<Failure>() => return Err(err),
            // One provider's outage should not cost the others' half of the refetch.
            Err(err) => notes.push(format!("{name} skipped: {}", first_line(&format!("{err:#}")))),
        }
    }
    Ok(all)
}

/// These refs, each from the provider that owns it.
fn fetch_more(env: &Env, refs: &[String], skip: &dyn Fn(&str) -> bool, notes: &mut Vec<String>) -> Result<Vec<Ref>> {
    let mut found = Vec::new();
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let name = plugin.manifest().name.clone();
        let Some(prefix) = plugin.manifest().ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase())) else {
            continue;
        };
        let own: Vec<String> = refs.iter().filter(|r| r.starts_with(&prefix)).cloned().collect();
        if own.is_empty() || skip(&name) {
            continue;
        }
        match super::asking(env, plugin.as_mut(), "refetch", |p| p.fetch(&own)) {
            Ok(fetched) => found.extend(fetched.items),
            Err(err) if err.is::<Failure>() => return Err(err),
            Err(err) => notes.push(format!("{name} skipped: {}", first_line(&format!("{err:#}")))),
        }
    }
    Ok(found)
}

/// Bring one task up to date from GitHub and Linear.
///
/// It refreshes the refs the task holds, picks up PRs GitHub now links to its
/// issues, and follows Linear attachments both ways. It reads what the task's
/// tickets link to, and the tickets that link to the task's issues and PRs. A ref another
/// task holds stays there. Folding two tasks together is the full sweep's job.
pub fn refetch_task(env: &Env, id: &str, skip: &dyn Fn(&str) -> bool) -> Result<String> {
    let rec = env.store.read(id);
    let Some((rec, before)) = rec.as_ref().and_then(|rec| Some((rec, rec.front.as_ref()?))) else {
        return Err(anyhow!("no task {id}"));
    };
    let refs = &before.refs;
    let mut held: Vec<String> = Vec::new();
    for r in refs {
        let key = r.r#ref.to_lowercase();
        if !held.contains(&key) {
            held.push(key);
        }
    }

    let mut notes: Vec<String> = Vec::new();
    let lin = for_task(env, refs, skip, &mut notes)?;
    // An issue found through a link joins only while it is mine.
    // Nor does one you split off this task by hand.
    let split = env.store.apart();
    let cut = |t: &Ref| held.iter().any(|r| kept_apart(&split, &t.r#ref, r));
    let handed = |t: &Ref| t.handed_to.as_deref().is_some_and(|to| !to.is_empty());
    let tickets: Vec<Ref> = lin
        .items
        .iter()
        .filter(|t| !t.is_pr())
        .filter(|t| held.contains(&t.r#ref.to_lowercase()) || (!handed(t) && !cut(t)))
        .cloned()
        .collect();
    let mine: HashSet<String> = tickets.iter().map(|t| t.r#ref.to_lowercase()).collect();
    let attached: Vec<String> = lin
        .edges
        .iter()
        .filter(|(from, _)| mine.contains(&from.to_lowercase()))
        .map(|(_, to)| to.to_lowercase())
        .collect();

    // What an issue links to is read too, when the first asking did not bring it.
    let mut items: Vec<Ref> = lin.items.iter().filter(|i| i.is_pr()).cloned().collect();
    let read: HashSet<String> = lin.items.iter().map(|i| i.r#ref.to_lowercase()).collect();
    let mut more: Vec<String> = Vec::new();
    for key in &attached {
        if !read.contains(key) && !more.contains(key) {
            more.push(key.clone());
        }
    }
    items.extend(fetch_more(env, &more, skip, &mut notes)?);
    let mut found: Vec<Ref> = items.into_iter().chain(tickets.iter().cloned()).collect();
    super::detail_all(env, &mut found, &mut notes)?;
    if found.is_empty() {
        return Ok(told(format!("{id} holds nothing to refetch"), &notes));
    }

    let found_refs: Vec<String> = found.iter().map(|i| i.r#ref.clone()).collect();
    let elsewhere: HashSet<String> = env
        .store
        .find_by_refs(&found_refs)
        .iter()
        .filter(|t| t.id != id)
        .filter_map(|t| t.front.as_ref())
        .flat_map(|f| f.refs.iter().map(|r| r.r#ref.to_lowercase()))
        .collect();
    let take: Vec<Ref> = found
        .iter()
        .filter(|i| {
            let key = i.r#ref.to_lowercase();
            held.contains(&key)
                || (!elsewhere.contains(&key) && (i.is_pr() || attached.contains(&key) || mine.contains(&key)))
        })
        .cloned()
        .collect();

    let mut front = Front { refs: reclaim(merge_scanned(refs, &take), &take), ..before.clone() };
    // A task made from a bare link has no title until its refs are read.
    if front.title.is_empty() {
        front.title = title_of(&front.refs);
    }
    front.status = implied_status(Some(before), &front.refs);
    let_go(&mut front);
    for t in &tickets {
        let Some(key) = skbd_store::refs::text_key(&t.r#ref) else { continue };
        if let Some(text) = lin.texts.get(&t.r#ref).filter(|text| !text.is_empty()) {
            env.store.write_ticket_text(&key, text)?;
        }
        if let Some(comments) = lin.comments.get(&t.r#ref) {
            env.store.write_ticket_comments(&key, comments)?;
        }
    }
    let seen: HashMap<String, Option<String>> =
        found.iter().map(|i| (i.r#ref.to_lowercase(), i.updated_at.clone())).collect();
    notes.extend(refresh_feedback(env, &[&front], &seen, skip));
    if !changed_front(before, &front) {
        return Ok(told(format!("{id} is already current"), &notes));
    }
    front.updated = Some(store::now());
    env.store.write(id, &front, &rec.body)?;
    notes.extend((env.hooks.sweep_agents)(&env.store));
    Ok(told(format!("{id} refetched"), &notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use skbd_store::model::{Agent, MuxBlock};
    use skbd_store::reconcile::plan;
    use skbd_store::store::Record;

    fn with(r: &str, kind: &str, state: Option<&str>) -> Ref {
        Ref { state: state.map(str::to_string), ..Ref::new(r, kind, None) }
    }

    fn open_pr() -> Ref {
        with("github:o/r#1", "pr", Some("open"))
    }

    fn status(status: &str) -> Front {
        Front { status: status.into(), ..Front::default() }
    }

    fn job(action: &str) -> Front {
        let block = MuxBlock { action: Some(action.into()), ..MuxBlock::default() };
        Front { agents: vec![Agent::in_terminal(block)], ..status("running") }
    }

    #[test]
    fn what_counts_as_a_change() {
        let ticket = Ref { state: Some("Todo".into()), ..Ref::new("linear:A-1", "issue", None) };
        let base =
            Front { title: "t".into(), status: "triaged".into(), refs: vec![ticket.clone()], ..Front::default() };
        let with_field = |change: fn(&mut Ref)| {
            let mut r = ticket.clone();
            change(&mut r);
            Front { refs: vec![r], ..base.clone() }
        };
        assert!(!changed_front(&base, &with_field(|_| {})), "nothing new is no change");
        assert!(changed_front(&base, &with_field(|r| r.priority = Some(2))), "a new priority is written");
        assert!(changed_front(&base, &with_field(|r| r.project = Some("P".into()))), "a new project is written");
        assert!(changed_front(&base, &with_field(|r| r.labels = vec!["x".into()])), "new labels are written");
        assert!(
            changed_front(
                &base,
                &with_field(|r| {
                    r.extra.insert("related".into(), json!(["github:o/r#4"]));
                })
            ),
            "a new citation is written"
        );
    }

    #[test]
    fn changed_front_sees_what_a_reader_would() {
        let a = Ref { ci: Some("passing".into()), ..open_pr() };
        let titled = |refs: Vec<Ref>| Front { title: "x".into(), refs, ..Front::default() };
        assert!(
            !changed_front(&titled(vec![a.clone()]), &titled(vec![a.clone()])),
            "an identical sweep is not a change"
        );
        let failing = Ref { ci: Some("failing".into()), ..a.clone() };
        assert!(changed_front(&titled(vec![a.clone()]), &titled(vec![failing])), "a ci flip is a change");
        let more = vec![a.clone(), Ref::new("linear:A-1", "issue", None)];
        assert!(changed_front(&titled(vec![a]), &titled(more)), "a new ref is a change");
        let arrived = Front { title: "now known".into(), ..Front::default() };
        assert!(changed_front(&Front::default(), &arrived), "a title arriving is a change");
        let sure = Front { confidence: Some("high".into()), ..titled(vec![]) };
        assert!(!changed_front(&sure, &sure.clone()), "an unrelated field is not");
        let moved = |status: &str| Front { status: status.into(), ..titled(vec![]) };
        assert!(
            changed_front(&moved("triaged"), &moved("pr-open")),
            "a status move is a change, or the record never gets written"
        );
    }

    #[test]
    fn folding_two_tasks_together() {
        let pane = |id: &str| {
            let mut block = MuxBlock::default();
            block.set_field("paneId", id);
            vec![Agent::in_terminal(block)]
        };
        let loser = Front { agents: pane("p1"), worktree: Some("/w".into()), ..status("running") };
        let mut kept = status("pr-open");
        carry_claim(&mut kept, &loser);
        assert_eq!(kept.agents, pane("p1"), "the agent follows the work onto the task that stays");
        assert_eq!(kept.worktree.as_deref(), Some("/w"), "and so does its worktree");
        assert_eq!(kept.status, "running", "a task being worked stays being worked");
        let mut own = Front { agents: pane("p2"), ..status("running") };
        carry_claim(&mut own, &loser);
        assert_eq!(own.agents, [pane("p2"), pane("p1")].concat(), "the keeper's own agent stays the lead");
    }

    #[test]
    fn implied_status_follows_the_refs_of_an_unclaimed_task() {
        let issue = with("github:o/r#2", "issue", Some("open"));
        assert_eq!(implied_status(None, &[open_pr()]), "pr-open", "a new task with an open pr is pr-open, not triaged");
        assert_eq!(implied_status(None, &[issue]), "triaged", "a new task with only an issue stays triaged");
        assert_eq!(
            implied_status(Some(&status("triaged")), &[open_pr()]),
            "pr-open",
            "an unclaimed record advances when a pr shows up"
        );
        assert_eq!(
            implied_status(Some(&status("running")), &[open_pr()]),
            "running",
            "a lifecycle an agent owns is never overwritten"
        );
        assert_eq!(implied_status(Some(&status("dismissed")), &[open_pr()]), "dismissed", "nor is a terminal one");
        let closed = with("github:o/r#1", "pr", Some("closed"));
        assert_eq!(
            implied_status(Some(&status("pr-open")), &[closed]),
            "triaged",
            "a task whose only pr closed unmerged is untouched again"
        );
        let merged = with("github:o/r#1", "pr", Some("merged"));
        assert_eq!(
            implied_status(Some(&status("pr-open")), std::slice::from_ref(&merged)),
            "pr-open",
            "a merged pr keeps pr-open and does not send the task back to the start"
        );
        assert_eq!(
            implied_status(Some(&status("triaged")), &[merged]),
            "triaged",
            "a merged pr does not imply anything, because closing is a human call"
        );
    }

    #[test]
    fn a_job_is_released_once_its_work_is_over() {
        let rebasing = job("rebase");
        let current =
            Ref { mergeable: Some("MERGEABLE".into()), merge_state_status: Some("BLOCKED".into()), ..open_pr() };
        assert_eq!(
            implied_status(Some(&rebasing), &[current]),
            "pr-open",
            "a rebase job is released once its pr is current"
        );
        let behind = Ref { merge_state_status: Some("BEHIND".into()), ..open_pr() };
        assert_eq!(implied_status(Some(&rebasing), &[behind]), "running", "but not while the pr is still behind");
        let unknown = Ref { mergeable: Some("UNKNOWN".into()), ..open_pr() };
        assert_eq!(
            implied_status(Some(&rebasing), &[unknown]),
            "running",
            "nor while github is still working out whether it merges"
        );

        let working = job("work");
        let closed_pr = with("github:o/r#1", "pr", Some("closed"));
        let closed_issue = with("github:o/r#2", "issue", Some("closed"));
        assert_eq!(
            implied_status(Some(&working), &[closed_issue, closed_pr.clone()]),
            "triaged",
            "a work job is released once everything on the task is closed"
        );
        let open_issue = with("github:o/r#2", "issue", Some("open"));
        assert_eq!(
            implied_status(Some(&working), &[open_issue, closed_pr]),
            "running",
            "but not while its issue is open"
        );
        let mergeable = Ref { mergeable: Some("MERGEABLE".into()), ..open_pr() };
        assert_eq!(
            implied_status(Some(&working), &[mergeable]),
            "running",
            "and a work job on a current pr keeps running"
        );
        assert!(rebase_landed(&rebasing, &[]) && !rebase_landed(&working, &[]));
        assert!(!agent_outlived(&status("triaged"), &[]));
    }

    #[test]
    fn somebody_elses_pr_that_merged_lets_go_of_a_review_agent_that_never_reported_back() {
        let theirs = Ref { theirs: true, ..with("github:o/r#5", "pr", Some("merged")) };
        assert_eq!(implied_status(Some(&status("running")), &[theirs]), "triaged");
    }

    #[test]
    fn a_task_leaves_with_an_issue_given_to_somebody_else() {
        let issue = Ref { handed_to: Some("nobody".into()), ..with("github:o/r#1", "issue", Some("open")) };
        let pr = |theirs: bool, by_me: bool| Ref {
            theirs,
            changes_requested_by_me: by_me,
            ..with("github:o/r#2", "pr", Some("open"))
        };
        let after = |state: &str, refs: Vec<Ref>| {
            let mut front = Front { refs, ..status(state) };
            let_go(&mut front);
            (front.status, front.note)
        };
        assert_eq!(
            after("pr-open", vec![issue.clone(), pr(true, false)]),
            ("dismissed".to_string(), Some("handed to nobody".to_string())),
            "the task leaves with it, somebody else's open pr or not"
        );
        assert_eq!(
            after("pr-open", vec![issue.clone(), pr(false, false)]),
            ("pr-open".to_string(), None),
            "a pr of yours keeps it"
        );
        assert_eq!(
            after("pr-open", vec![issue.clone(), pr(true, true)]),
            ("pr-open".to_string(), None),
            "so does a pr you asked for changes on"
        );
        assert_eq!(
            after("running", vec![issue.clone()]),
            ("running".to_string(), None),
            "and so does an agent on the task"
        );
        let seen = Ref::new("github:o/r#1", "issue", None);
        assert_eq!(
            reclaim(vec![issue.clone()], &[seen])[0].handed_to,
            None,
            "an issue seen as yours again forgets its other owner"
        );
        let unresolved = Ref { unresolved: true, ..Ref::new("github:o/r#1", "issue", None) };
        assert_eq!(reclaim(vec![issue], &[unresolved])[0].handed_to.as_deref(), Some("nobody"));
    }

    #[test]
    fn a_linear_ticket_that_moved_teams() {
        let mut moved = Ref { state: Some("Todo".into()), ..Ref::new("linear:NXC-5495", "issue", None) };
        moved.extra.insert("was".into(), json!(["linear:CLOUD-6718"]));
        let moved = [moved];
        let pr = Ref::new("github:o/r#7", "pr", None);
        let old =
            Front { refs: vec![with("linear:CLOUD-6718", "issue", Some("Todo")), pr.clone()], ..Front::default() };
        let followed = follow_moves(&old, &moved).unwrap();
        assert_eq!(
            followed.ref_keys(),
            ["linear:NXC-5495", "github:o/r#7"],
            "a task holding the old name takes the new one"
        );
        assert_eq!(followed.refs[0].state.as_deref(), Some("Todo"));
        let both = Front {
            refs: vec![Ref::new("linear:CLOUD-6718", "issue", None), Ref::new("linear:NXC-5495", "issue", None)],
            ..Front::default()
        };
        assert_eq!(follow_moves(&both, &moved).unwrap().refs.len(), 1, "and holds it once");
        let neither = Front { refs: vec![pr.clone()], ..Front::default() };
        assert_eq!(follow_moves(&neither, &moved), None, "a task that holds neither is left alone");

        // The first sweep after the move keeps the one task, under the id it has.
        let component = vec![Ref::new("linear:NXC-5495", "issue", None), pr];
        let task = |id: &str, created: &str, refs: Vec<Ref>| Record {
            id: id.into(),
            front: Some(Front { id: id.into(), created: Some(created.into()), refs, ..status("pr-open") }),
            ..Record::default()
        };
        let components = [component.clone()];
        let before = vec![task("t-cloud-6718", "1", followed.refs.clone())];
        let kept = plan(&components, &before);
        let updated: Vec<&str> = kept.update.iter().map(|u| u.id.as_str()).collect();
        assert_eq!((updated, kept.create.len()), (vec!["t-cloud-6718"], 0), "the task keeps its id through the move");
        // A duplicate an earlier sweep made under the new name takes the old task in.
        let both = vec![before[0].clone(), task("t-nxc-5495", "2", component)];
        let folded = plan(&components, &both);
        let folds: Vec<(&str, &str)> = folded.merge.iter().map(|m| (m.from.as_str(), m.into.as_str())).collect();
        assert_eq!(folds, [("t-cloud-6718", "t-nxc-5495")], "a duplicate made before the move was seen is folded");
    }

    #[test]
    fn a_scanned_pr_clears_what_it_no_longer_says_and_an_unresolved_ref_clears_nothing() {
        let stored = Ref {
            review_decision: Some("CHANGES_REQUESTED".into()),
            open_threads: 2,
            theirs: true,
            read_only: true,
            ci_failed: 3,
            pushed_since_review: true,
            head_ref_oid: Some("abc".into()),
            ..open_pr()
        };
        let scanned = Ref { title: Some("fix".into()), ..open_pr() };
        let merged = merge_scanned(std::slice::from_ref(&stored), &[scanned]);
        assert_eq!(merged[0].review_decision, None, "a dismissed review clears");
        assert_eq!(merged[0].open_threads, 0, "and so does a resolved thread count");
        assert!(!merged[0].theirs && !merged[0].read_only && !merged[0].pushed_since_review);
        assert_eq!(merged[0].ci_failed, 0);
        assert_eq!(merged[0].head_ref_oid.as_deref(), Some("abc"), "a field the scan never reads is kept");

        let unresolved = Ref { unresolved: true, ..Ref::new("github:o/r#1", "pr", None) };
        let kept = merge_scanned(std::slice::from_ref(&stored), &[unresolved]);
        assert_eq!(kept[0].review_decision.as_deref(), Some("CHANGES_REQUESTED"));
        assert_eq!(kept[0].open_threads, 2);
    }

    #[test]
    fn a_scanned_issue_clears_its_labels_and_a_ticket_its_citations() {
        let stored = Ref { labels: vec!["bug".into()], ..with("github:o/r#2", "issue", Some("open")) };
        let scanned = with("github:o/r#2", "issue", Some("open"));
        assert!(merge_scanned(&[stored], &[scanned])[0].labels.is_empty());

        let mut ticket = Ref::new("linear:A-1", "issue", None);
        ticket.extra.insert("related".into(), json!(["github:o/r#4"]));
        let mut seen = Ref::new("linear:A-1", "issue", None);
        seen.extra.insert("related".into(), Value::Null);
        assert_eq!(merge_scanned(&[ticket], &[seen])[0].extra["related"], Value::Null);
    }

    #[test]
    fn a_title_comes_from_the_issue_first() {
        let titled = |r: &str, kind: &str, title: &str| Ref { title: Some(title.into()), ..Ref::new(r, kind, None) };
        let refs = [titled("github:o/r#2", "pr", "the fix"), titled("github:o/r#1", "issue", "the bug")];
        assert_eq!(title_of(&refs), "the bug");
        assert_eq!(title_of(&refs[..1]), "the fix");
        assert_eq!(title_of(&[]), "");
    }
}

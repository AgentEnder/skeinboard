//! Adding a link to a task, and merging the two tasks when another holds it.

use serde::Serialize;
use skbd_board::comments;
use skbd_scan::scan::apply::carry_claim;
use skbd_store::model::{Front, Ref};
use skbd_store::reconcile::merge_refs;
use skbd_store::refs;
use skbd_store::store::{self, Record};
use skbd_worktrees::worktrees;

use crate::edit::fold_away;
use crate::{Ops, Result, Task};

/// What adding a link did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "did", rename_all = "kebab-case")]
pub enum Linked {
    /// No provider knows the link, so the task only keeps it.
    Kept { id: String, link: String },
    /// No other task held the ref.
    Added { id: String, r#ref: String },
    /// Another task held the ref. `id` is the task that stays open.
    Merged { id: String, closed: String, r#ref: String },
}

impl Linked {
    /// The task that holds the link now.
    pub fn id(&self) -> &str {
        match self {
            Linked::Kept { id, .. } | Linked::Added { id, .. } | Linked::Merged { id, .. } => id,
        }
    }
}

/// Add a link to a task. When another task holds what it names, the two become
/// one, and [`standing`] decides which stays open.
pub fn link(ops: &Ops, id: &str, typed: &str) -> Result<Linked> {
    let typed = typed.trim();
    if id.is_empty() || typed.is_empty() {
        bail!("link needs <id> <url>");
    }
    let mut task = ops.must_read(Some(id))?;
    let Some(mut named) = crate::ref_of_url(typed) else {
        let web = typed.starts_with("https://") || typed.starts_with("http://");
        if !web || typed.contains(char::is_whitespace) {
            bail!("{typed} is not a link, or an id a provider knows");
        }
        if !task.front.links.iter().any(|had| had == typed) {
            task.front.links.push(typed.to_string());
            ops.save(&mut task)?;
        }
        return Ok(Linked::Kept { id: task.id, link: typed.to_string() });
    };
    let r#ref = named.r#ref.clone();
    if task.front.refs.iter().any(|r| refs::same_ref(&r.r#ref, &r#ref)) {
        bail!("{} already holds {ref}", task.id);
    }

    let holders = ops.store.find_by_refs(std::slice::from_ref(&r#ref));
    match holders.as_slice() {
        [] => {
            named.state = Some("open".to_string());
            take_refs(&mut task.front, &Front { refs: vec![named], ..Front::default() });
            ops.save(&mut task)?;
            Ok(Linked::Added { id: task.id, r#ref })
        }
        [holder] => {
            let (id, closed) = merge(ops, task, ops.task_of(&holder.id)?)?;
            Ok(Linked::Merged { id, closed, r#ref })
        }
        many => {
            let ids: Vec<&str> = many.iter().map(|rec| rec.id.as_str()).collect();
            bail!("{ref} is on {} tasks: {}. Link the PR of the one to merge with", many.len(), ids.join(", "))
        }
    }
}

/// Whether closing the task would leave somebody at work with no task to report to.
///
/// A task claimed as running with no terminal on record has an agent the board
/// cannot ask about, so the claim is believed.
fn at_work(ops: &Ops, front: &Front) -> bool {
    let unseen = front.status == "running" && front.agents.iter().all(|agent| agent.terminal().is_none());
    unseen || ops.mux.statuses(front, &ops.mux.live()).iter().any(Option::is_some)
}

/// How much there is to lose by closing a task, most telling first. The one
/// with more of it stays open.
fn standing(front: &Front, at_work: bool) -> [bool; 5] {
    [
        at_work,
        !store::is_terminal(&front.status),
        front.blocks().next().is_some(),
        front.worktree.is_some(),
        front.agents.iter().any(|agent| agent.has_session()),
    ]
}

/// Make one task of two. Returns the one that stays and the one that was closed.
/// With nothing to tell them apart, the task the link was added to stays.
fn merge(ops: &Ops, task: Task, holder: Task) -> Result<(String, String)> {
    let busy = (at_work(ops, &task.front), at_work(ops, &holder.front));
    if busy == (true, true) {
        bail!(
            "{} and {} each have an agent at work. Detach or finish one of the two agents, then add the link",
            task.id,
            holder.id
        );
    }
    let stays = standing(&task.front, busy.0) >= standing(&holder.front, busy.1);
    let (mut keep, lost) = if stays { (task, holder) } else { (holder, task) };

    let ahead = keep.front.agents.len();
    take_in(&mut keep.front, &lost.front);
    if !lost.body.trim().is_empty() {
        keep.body = format!("{}\n\n## merged {}\n\n{}\n", keep.body.trim_end(), lost.id, lost.body.trim());
    }
    ops.store.rejoin(&keep.front.ref_keys())?;
    comments::hand_over(&ops.store.dir, &lost.id, &keep.id, ahead)?;
    ops.save(&mut keep)?;
    let record = lost.record();
    // Whatever a closed task still names, a sweep cleans up. All of it is the other task's now.
    let emptied = Front {
        agents: Vec::new(),
        worktree: None,
        worktrees: Vec::new(),
        branch: None,
        session: None,
        session_url: None,
        request: None,
        r#loop: None,
        auto_review: None,
        hold: None,
        links: Vec::new(),
        ..lost.front
    };
    let closed = Record { front: Some(emptied), ..record };
    fold_away(ops, &closed, &keep.id)?;
    Ok((keep.id, closed.id))
}

/// Move the refs and the working state of a task that is being closed onto the one that stays.
fn take_in(keep: &mut Front, lost: &Front) {
    fn fill<T: Clone>(keep: &mut Option<T>, lost: &Option<T>) {
        if keep.is_none() {
            keep.clone_from(lost);
        }
    }
    let mut lost = lost.clone();
    let finished = store::is_terminal(&lost.status);
    if store::is_terminal(&keep.status) && !finished {
        keep.status.clone_from(&lost.status);
    }
    let was = keep.status.clone();
    if keep.worktree.is_some() {
        // The branch goes with the worktree it is checked out in.
        lost.branch = None;
        if lost.worktree.is_some() {
            keep.worktrees = trees(keep).into_iter().chain(trees(&lost)).collect();
        }
    } else {
        keep.worktrees.append(&mut lost.worktrees);
    }
    // A task somebody works on is not waiting on anybody else.
    if !keep.agents.is_empty() {
        lost.hold = None;
    }
    carry_claim(keep, &lost);
    // Only a task nobody has moved takes its status from the other.
    if was != "triaged" {
        keep.status = was;
    }
    if keep.title.is_empty() {
        keep.title.clone_from(&lost.title);
    }
    fill(&mut keep.confidence, &lost.confidence);
    fill(&mut keep.fix_location, &lost.fix_location);
    if !finished {
        fill(&mut keep.request, &lost.request);
        fill(&mut keep.r#loop, &lost.r#loop);
        fill(&mut keep.auto_review, &lost.auto_review);
        fill(&mut keep.note, &lost.note);
    }
    for (pr, review) in &lost.reviews {
        keep.reviews.entry(pr.clone()).or_insert_with(|| review.clone());
    }
    for repo in &lost.repos {
        if !keep.repos.contains(repo) {
            keep.repos.push(repo.clone());
        }
    }
    for link in &lost.links {
        if !keep.links.contains(link) {
            keep.links.push(link.clone());
        }
    }
    take_refs(keep, &lost);
}

/// Take on another task's refs. They count as joined by hand, so a sweep keeps
/// them here. A task that had none takes them as its own.
fn take_refs(keep: &mut Front, lost: &Front) {
    let new = |keep: &Front, r: &str| !keep.has_joined(r) && !keep.refs.iter().any(|m| refs::same_ref(&m.r#ref, r));
    let joined: Vec<String> = if keep.refs.is_empty() {
        lost.joined.clone()
    } else {
        lost.refs.iter().map(|r: &Ref| r.r#ref.clone()).filter(|r| new(keep, r)).collect()
    };
    keep.joined.extend(joined);
    keep.refs = merge_refs(&keep.refs, &lost.refs);
}

/// Each worktree of a task with the repo it is in, as a record lists several.
fn trees(front: &Front) -> Vec<serde_json::Value> {
    let own = worktrees::checkout_of(Some(front)).slug;
    let listed = worktrees::trees_of(Some(front)).into_iter();
    listed.map(|tree| serde_json::json!({ "repo": tree.repo.or_else(|| own.clone()), "path": tree.path })).collect()
}

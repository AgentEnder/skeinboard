//! The operations that write to GitHub, each through one narrow `gh` call.

use serde::Serialize;
use serde_json::Value;
use skbd_config::config;
use skbd_plugin_api::{Action, Actor, Capability, Done, Manifest};
use skbd_store::model::Ref;
use skbd_store::refs;
use skbd_store::store;

use crate::{Ops, Result, Task, ref_named};

/// One pull request or issue on GitHub.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pr {
    pub repo: String,
    pub number: String,
}

/// The workflow runs that were approved on a PR's head commit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Approved {
    pub repo: String,
    pub number: String,
    pub runs: usize,
    /// The head commit, shortened.
    pub commit: String,
}

#[derive(Clone, Debug, Default)]
pub struct Merge {
    pub id: String,
    /// The PR to merge, as `owner/repo#N`, when the task has more than one ready.
    pub pr: Option<String>,
    pub dry_run: bool,
}

/// What became of a PR that was to be merged.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Merged {
    /// GitHub had merged it already, and the record now says so.
    Already {
        repo: String,
        number: String,
    },
    /// A dry run: the commit it would be merged at, and the message.
    Would {
        repo: String,
        number: String,
        commit: String,
        subject: String,
        body: String,
    },
    Done {
        repo: String,
        number: String,
        commit: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct CloseIssue {
    pub id: String,
    /// The issue to close, as `owner/repo#N`, when the task has more than one open.
    pub issue: Option<String>,
    /// The reason the reporter is given. It is public and permanent.
    pub comment: String,
    /// `completed` or `not planned`. `completed` when none is given.
    pub reason: Option<String>,
    pub dry_run: bool,
}

/// What became of an issue that was to be closed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Closed {
    Would { repo: String, number: String, reason: String, comment: String },
    Done { repo: String, number: String, reason: String },
}

/// What every plugin says of itself.
fn known() -> Vec<Manifest> {
    config::manifests()
}

/// Whether some plugin answers for this item's ids and can take the action.
fn taken(known: &[Manifest], r: &Ref, needs: Capability) -> bool {
    let key = r.r#ref.to_lowercase();
    known.iter().any(|manifest| {
        manifest.can(needs)
            && manifest.ids.as_ref().is_some_and(|ids| key.starts_with(&format!("{}:", ids.prefix.to_lowercase())))
    })
}

/// A ref as a person writes it, without its provider.
fn bare(r: &str) -> &str {
    r.split_once(':').map_or(r, |(_, id)| id)
}

/// The one ref a command acts on: the one `--pr` or `--issue` names among
/// the candidates, or the only candidate there is.
fn pick(
    candidates: Vec<Ref>,
    want: Option<&str>,
    none: impl Fn(&str) -> String,
    many: impl Fn(usize) -> String,
) -> Result<Ref> {
    let want = want.map(ref_named);
    let mut targets: Vec<Ref> = match &want {
        Some(want) => candidates.into_iter().filter(|r| refs::same_ref(&r.r#ref, want)).collect(),
        None => candidates,
    };
    if targets.is_empty() {
        bail!("{}", none(bare(want.as_deref().unwrap_or_default())));
    }
    if targets.len() > 1 {
        bail!("{}", many(targets.len()));
    }
    Ok(targets.remove(0))
}

/// A stored ref as its repo and its number. A provider with no repos has only the id.
fn repo_and_number(r: &Ref) -> (String, String) {
    let id = bare(&r.r#ref);
    let (repo, number) = id.split_once('#').unwrap_or(("", id));
    (repo.to_string(), number.to_string())
}

/// Have the plugin that answers for an action's target take it.
pub(crate) fn act(action: &Action) -> Result<Done> {
    // The provider's own words are the failure, with nothing put in front of them.
    let setup = config::plugin_setup();
    let plugins = config::plugins_dir();
    let mut actor = skbd_plugins::actor(&plugins, &config::home_dir(), &setup, action.target(), action.needs())
        .map_err(crate::Error::Other)?;
    let done = actor.act(action).map_err(crate::Error::Other)?;
    match &done.refused {
        Some(why) if done.set.is_empty() => bail!("{why}"),
        _ => Ok(done),
    }
}

/// Have the item's provider take an action, and write what it changed onto
/// the task straight away. The next sweep confirms it. An action the provider
/// looked at and refused fails with its reason, after what it changed is kept.
fn take(ops: &Ops, task: &mut Task, target: &Ref, action: &Action) -> Result<Done> {
    let done = act(action)?;
    if !done.set.is_empty() {
        if let Some(held) = task.front.refs.iter_mut().find(|r| r.r#ref == target.r#ref && r.kind == target.kind) {
            done.reflect(held);
        }
        ops.save(task)?;
    }
    if let Some(why) = &done.refused {
        bail!("{why}");
    }
    Ok(done)
}

/// Mark a draft PR ready for review.
///
/// It acts only on a draft PR the task already holds, and only on your own.
/// Marking a PR ready notifies its reviewers and cannot be quietly taken
/// back, which is why the board asks before calling it.
pub fn ready(ops: &Ops, id: &str, pr: Option<&str>) -> Result<Pr> {
    let mut task = ops.must_read(Some(id))?;
    let id = task.id.clone();
    let known = known();
    let drafts: Vec<Ref> = task
        .front
        .prs()
        .filter(|r| r.state_is("draft") && !r.theirs && taken(&known, r, Capability::ChangeActions))
        .cloned()
        .collect();
    if drafts.is_empty() {
        bail!("{id} has no draft pull request of yours");
    }
    let target = pick(
        drafts,
        pr,
        |want| format!("{want} is not a draft of yours on {id}"),
        |n| format!("{id} has {n} drafts, so say which with --pr owner/repo#N"),
    )?;
    take(ops, &mut task, &target, &Action::Ready { r#ref: target.r#ref.clone() })?;
    let (repo, number) = repo_and_number(&target);
    Ok(Pr { repo, number })
}

/// Approve the workflow runs held on somebody else's PR.
///
/// Approving lets the author's workflow code run, so this is only ever called
/// for one named PR.
pub fn approve_ci(ops: &Ops, id: &str, pr: Option<&str>) -> Result<Approved> {
    let mut task = ops.must_read(Some(id))?;
    let id = task.id.clone();
    let known = known();
    let held: Vec<Ref> = task
        .front
        .prs()
        .filter(|r| r.ci_is("approval") && r.is_open_pr() && taken(&known, r, Capability::ChangeActions))
        .cloned()
        .collect();
    if held.is_empty() {
        bail!("{id} has no pull request waiting for its workflow runs to be approved");
    }
    let target = pick(
        held,
        pr,
        |want| format!("{want} is not waiting for approval on {id}"),
        |n| format!("{id} has {n} held PRs, so say which with --pr owner/repo#N"),
    )?;
    let done = take(ops, &mut task, &target, &Action::ApproveCi { r#ref: target.r#ref.clone() })?;
    let (repo, number) = repo_and_number(&target);
    let runs = done.facts.get("runs").and_then(Value::as_u64).unwrap_or(0) as usize;
    Ok(Approved { runs, commit: done.fact("commit"), repo, number })
}

/// Merge one of a task's PRs.
///
/// Only a PR the board calls ready is taken: approved, green, clean and not
/// stacked on an unmerged one. The provider asks again before the merge. A PR
/// it says is already merged counts as done, and the record is brought up to
/// date.
pub fn merge(ops: &Ops, args: &Merge) -> Result<Merged> {
    let mut task = ops.must_read(Some(&args.id))?;
    let id = task.id.clone();
    let stack = ops.stack();
    let known = known();
    let ready: Vec<Ref> = task
        .front
        .prs()
        .filter(|r| store::merge_ready(r, &stack) && taken(&known, r, Capability::ChangeActions))
        .cloned()
        .collect();
    if ready.is_empty() {
        bail!("{id} has no pull request that is approved, green and free of conflicts");
    }
    let target = pick(
        ready,
        args.pr.as_deref(),
        |want| format!("{want} is not ready to merge on {id}"),
        |n| format!("{id} has {n} PRs ready, so say which with --pr owner/repo#N"),
    )?;
    let action = Action::Merge { r#ref: target.r#ref.clone(), dry_run: args.dry_run };
    let done = take(ops, &mut task, &target, &action)?;
    let (repo, number) = repo_and_number(&target);
    if done.facts.get("already").and_then(Value::as_bool) == Some(true) {
        return Ok(Merged::Already { repo, number });
    }
    let commit = done.fact("commit");
    if args.dry_run {
        return Ok(Merged::Would { repo, number, commit, subject: done.fact("subject"), body: done.fact("body") });
    }
    Ok(Merged::Done { repo, number, commit })
}

/// Close an issue a task was found not reproducible for, with a comment
/// saying why.
///
/// A close with no explanation reads as a brush-off, so the comment is
/// required. It is public and permanent, and the caller is expected to have
/// shown it to a person first.
pub fn close_issue(ops: &Ops, args: &CloseIssue) -> Result<Closed> {
    let mut task = ops.must_read(Some(&args.id))?;
    let id = task.id.clone();
    let known = known();
    let open: Vec<Ref> = store::unclosed(&task.front)
        .into_iter()
        .filter(|r| taken(&known, r, Capability::IssueActions))
        .cloned()
        .collect();
    if open.is_empty() {
        bail!("{id} has no open issue of yours that was found not reproducible");
    }
    let target = pick(
        open,
        args.issue.as_deref(),
        |want| format!("{want} is not an open issue to close on {id}"),
        |n| format!("{id} has {n} open issues, so say which with --issue owner/repo#N"),
    )?;

    let comment = args.comment.trim();
    if comment.is_empty() {
        bail!("close-issue needs --comment=<text>: the reporter is owed the reason");
    }
    let reason = args.reason.as_deref().unwrap_or("completed");
    if !["completed", "not planned"].contains(&reason) {
        bail!("--reason is \"completed\" or \"not planned\"");
    }

    let (repo, number) = repo_and_number(&target);
    let reason = reason.to_string();
    if args.dry_run {
        return Ok(Closed::Would { repo, number, reason, comment: comment.to_string() });
    }
    let action = Action::Close { r#ref: target.r#ref.clone(), reason: reason.clone(), comment: comment.to_string() };
    take(ops, &mut task, &target, &action)?;
    Ok(Closed::Done { repo, number, reason })
}

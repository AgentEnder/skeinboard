//! Which changes a task has to read, and what is done to them by hand.
//!
//! A task's subject is one pull request, or one worktree with no pull request
//! yet. Most tasks have one.

use std::path::{Path, PathBuf};

use skbd_plugin_api::Action;
use skbd_plugin_api::review::Discussion;
use skbd_store::model::{Front, Ref};
use skbd_worktrees::changes::{Changed, Place, Pull, Span};
pub use skbd_worktrees::changes::{Hit, MOST_HITS, Standing, Version, any_case};
use skbd_worktrees::worktrees;

use crate::agents::{self, TaskTree};
use crate::{Ops, Result};

/// One set of changes to read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subject {
    pub task: String,
    /// The repository, as `owner/repo`.
    pub repo: String,
    /// Its open pull request. A worktree with none has only local changes.
    pub pr: Option<Ref>,
    pub place: Place,
}

impl Subject {
    /// Its key among a task's subjects.
    pub fn key(&self) -> String {
        self.pr.as_ref().map_or_else(|| self.repo.clone(), |pr| pr.r#ref.clone())
    }

    /// What a person calls it, as in `nx#123`.
    pub fn name(&self) -> String {
        let repo = self.repo.split('/').next_back().unwrap_or_default();
        self.place.pull.as_ref().map_or_else(|| repo.to_string(), |pull| format!("{repo}#{}", pull.number))
    }

    /// Whether somebody else opened it.
    pub fn theirs(&self) -> bool {
        self.pr.as_ref().is_some_and(|pr| pr.theirs)
    }

    /// Whether its branch takes a push from the person.
    pub fn takes_a_push(&self) -> bool {
        self.pr.as_ref().is_none_or(|pr| !pr.read_only)
    }

    /// The version a review opens on: the local one when it holds something
    /// the pull request does not.
    pub fn opens_on(&self, standing: &Standing) -> Version {
        match (&self.pr, &self.place.worktree) {
            (None, _) => Version::Local,
            (Some(_), Some(_)) if standing.ahead() => Version::Local,
            _ => Version::Pushed,
        }
    }

    /// Fetch the pull request when what is here is not what the board knows it to be at.
    pub fn fetch_if_stale(&self) -> Result<()> {
        let Some(pr) = &self.pr else { return Ok(()) };
        let here = self.place.pushed();
        let stale = match (&here, pr.head_ref_oid.as_deref().filter(|oid| !oid.is_empty())) {
            (None, _) => true,
            (Some(here), Some(known)) => here != known,
            (Some(_), None) => false,
        };
        if stale { self.fetch() } else { Ok(()) }
    }

    pub fn fetch(&self) -> Result<()> {
        self.place.fetch().map_err(crate::Error::from)
    }

    /// The version an agent or a comment is about when nothing says: what is pushed, else what is local.
    pub fn read_version(&self) -> Version {
        if self.pr.is_some() { Version::Pushed } else { Version::Local }
    }

    pub fn span(&self, version: Version) -> Result<Span> {
        Ok(self.place.span(version)?)
    }
}

/// `owner/repo` and the number of a GitHub ref.
fn repo_and_number(r: &Ref) -> Option<(&str, u64)> {
    let (repo, number) = r.r#ref.strip_prefix("github:")?.split_once('#')?;
    Some((repo, number.parse().ok()?))
}

/// Every subject a task has. Nothing is made or fetched.
///
/// A repository with no checkout on this machine has nothing to read, and the
/// error says how to name one when that leaves a task with no subject at all.
pub fn subjects(front: &Front, task: &str) -> Result<Vec<Subject>> {
    let mut found: Vec<Subject> = Vec::new();
    let mut problem = None;
    for pr in front.open_prs() {
        let Some((repo, number)) = repo_and_number(pr) else { continue };
        let checkout = match worktrees::checkout_for(Some(repo)).found() {
            Ok(checkout) => checkout,
            Err(why) => {
                problem = problem.or(Some(why));
                continue;
            }
        };
        let base = pr.base_ref_name.clone().filter(|base| !base.is_empty());
        let cut_from = worktrees::base_of(&checkout, repo);
        let base = base.unwrap_or_else(|| cut_from.strip_prefix("origin/").unwrap_or(&cut_from).to_string());
        found.push(Subject {
            task: task.to_string(),
            repo: repo.to_string(),
            pr: Some(pr.clone()),
            place: Place {
                worktree: agents::standing_tree(front, pr.url.as_deref()),
                checkout,
                pull: Some(Pull { number, base }),
                cut_from,
            },
        });
    }
    let own = worktrees::checkout_of(Some(front)).slug;
    for tree in worktrees::trees_of(Some(front)) {
        let dir = PathBuf::from(&tree.path);
        let Some(repo) = tree.repo.or_else(|| own.clone()).filter(|_| dir.is_dir()) else { continue };
        if found.iter().any(|had| had.repo.eq_ignore_ascii_case(&repo)) {
            continue;
        }
        let cut_from = worktrees::base_of(&dir, &repo);
        let place = Place { checkout: dir.clone(), worktree: Some(dir), pull: None, cut_from };
        found.push(Subject { task: task.to_string(), repo, pr: None, place });
    }
    match (found.is_empty(), problem) {
        (true, Some(why)) => Err(why.into()),
        _ => Ok(found),
    }
}

/// Whether a task has changes to open a review on: an open pull request or a worktree.
pub fn readable(front: &Front) -> bool {
    front.open_prs().any(|pr| pr.is_github())
        || worktrees::trees_of(Some(front)).iter().any(|tree| Path::new(&tree.path).is_dir())
}

/// The subject a name picks out: its pull request, its repository, or the task's first one.
pub fn subject(ops: &Ops, task: &str, named: Option<&str>) -> Result<Subject> {
    let task = ops.must_read(Some(task))?;
    let all = subjects(&task.front, &task.id)?;
    let picked = match named {
        Some(named) => {
            let wanted = crate::ref_named(named);
            let is = |subject: &&Subject| subject.key().eq_ignore_ascii_case(&wanted) || subject.repo == named;
            all.iter().find(is).cloned()
        }
        None => all.first().cloned(),
    };
    match picked {
        Some(subject) => Ok(subject),
        None if named.is_some() => bail!("{} has no changes at {}", task.id, named.unwrap_or_default()),
        None => bail!("{} has no open pull request and no worktree to read", task.id),
    }
}

/// The task's worktree for a subject, made when there is none.
pub fn worktree_for(ops: &Ops, subject: &Subject) -> Result<PathBuf> {
    if let Some(tree) = &subject.place.worktree {
        return Ok(tree.clone());
    }
    let url = subject.pr.as_ref().and_then(|pr| pr.url.as_deref());
    match agents::worktree_at(ops, &subject.task, url)? {
        TaskTree::Ready { dir } => Ok(PathBuf::from(dir)),
        TaskTree::Would { .. } => bail!("{} has no worktree", subject.task),
    }
}

/// Read a pull request's threads, and where its branch is.
pub fn discussion(subject: &Subject) -> Result<Discussion> {
    let Some(pr) = &subject.pr else { return Ok(Discussion::default()) };
    let done = crate::github::act(&Action::Discuss { r#ref: pr.r#ref.clone() })?;
    let found = done.facts.get("discussion").cloned().unwrap_or_default();
    Ok(serde_json::from_value(found)?)
}

/// Send the worktree's commits to the pull request's branch, or to a branch of
/// the worktree's own name when there is no pull request.
pub fn push(ops: &Ops, subject: &Subject) -> Result<()> {
    if !subject.takes_a_push() {
        bail!("{} takes no push from you", subject.name());
    }
    let Some(tree) = &subject.place.worktree else { bail!("{} has no worktree to push from", subject.task) };
    match &subject.pr {
        None => {
            let Some(branch) = worktrees::branch_in(tree) else { bail!("{} is on no branch", tree.display()) };
            subject.place.push("origin", &branch)?;
        }
        Some(_) => {
            let at = discussion(subject)?;
            if at.head_repo.is_empty() || at.head_branch.is_empty() {
                bail!("GitHub does not say where the branch of {} is", subject.name());
            }
            let own = at.head_repo.eq_ignore_ascii_case(&subject.repo);
            let remote = if own { "origin".to_string() } else { subject.place.address_of(&at.head_repo)? };
            subject.place.push(&remote, &at.head_branch)?;
        }
    }
    worktrees::forget(&ops.store.dir, &tree.to_string_lossy());
    Ok(())
}

/// The files of a subject at one version, for a caller that needs no more than their names.
pub fn files(subject: &Subject, version: Version) -> Result<Vec<Changed>> {
    Ok(subject.span(version)?.files()?)
}

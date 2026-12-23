//! Where a task's work happens on disk, and tidying it away afterwards.
//!
//! Every job that runs in a repo runs in the task's git worktree there. A
//! task has one per repo, and every agent on the task shares it. The plan for
//! it is decided apart from the git calls that carry it out. The worktree is
//! worth keeping while the PR is open, for review feedback and rebases, and
//! is removed once the task is done.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::anyhow;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use skbd_config::config;
use skbd_config::paths;
use skbd_store::model::{Front, Ref};
use skbd_store::refs;
use skbd_store::store::{self, Record, Stack, Store};

/// The `node_modules` directories a worktree borrows from its checkout.
const LINKED: &[&str] = &["node_modules", "packages/nx/node_modules"];

/// One repo's entry in `checkouts`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Named {
    /// Its main checkout.
    pub path: PathBuf,
    /// The ref its new work is cut from, when the repo pins one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

/// The settings that say where repos are checked out.
#[derive(Clone, Debug, Default)]
pub struct Repos {
    /// `owner/repo` to its checkout.
    pub checkouts: BTreeMap<String, Named>,
    /// Why `checkouts` could not be read, when it could not.
    pub checkouts_problem: Option<String>,
    pub repos_dir: Option<PathBuf>,
    pub default_repo: Option<String>,
}

impl Repos {
    /// The repos the settings name.
    pub fn from_config() -> Self {
        let read = config::resolve("checkouts").map_err(|err| err.to_string()).and_then(|found| {
            let shape = r#"each repo in checkouts takes {"path": "<dir>", "baseRef": "<ref>"}"#;
            serde_json::from_value(found.value.unwrap_or_else(|| Value::Object(Map::new())))
                .map_err(|err| format!("{shape}: {err}"))
        });
        let (checkouts, checkouts_problem) = match read {
            Ok(all) => (all, None),
            Err(problem) => (BTreeMap::new(), Some(problem)),
        };
        let text = |key: &str| config::text(key).filter(|t| !t.is_empty());
        Repos {
            checkouts,
            checkouts_problem,
            repos_dir: text("reposDir").map(PathBuf::from),
            default_repo: text("github.defaultRepo"),
        }
    }

    /// A repo's entry, whatever case its name is written in.
    pub fn named(&self, slug: &str) -> Option<&Named> {
        self.checkouts.iter().find(|(repo, _)| repo.eq_ignore_ascii_case(slug)).map(|(_, named)| named)
    }

    /// The ref a repo's new work is cut from, when the repo pins one.
    pub fn base_ref(&self, slug: &str) -> Option<&str> {
        self.named(slug)?.base_ref.as_deref().filter(|pinned| !pinned.is_empty())
    }
}

/// What can go wrong finding a checkout or making a worktree.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The repo has no checkout on this machine. `looked_at` is the directory
    /// the settings point at, when they point at one.
    #[error("{}", no_checkout(.slug, .looked_at.as_deref()))]
    NoCheckout { slug: String, looked_at: Option<PathBuf> },
    /// The task names no repo and the settings name no default.
    #[error("this task names no repo. Set github.defaultRepo with `skbd config set`")]
    NoRepo,
    /// The `checkouts` setting cannot be read.
    #[error("{0}")]
    Checkouts(String),
    #[error("git fetch failed: {0}")]
    Fetch(String),
    #[error("git worktree add failed: {0}")]
    WorktreeAdd(String),
    /// A directory that is not the task's worktree stands where it would go.
    #[error("{} exists and is not a worktree of this task", .0.display())]
    InTheWay(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

/// What this module's functions return.
pub type Result<T, E = Error> = std::result::Result<T, E>;

fn no_checkout(slug: &str, looked_at: Option<&Path>) -> String {
    let fix = format!("Choose it on the board, or run `skbd config checkout {slug} <dir>`");
    match looked_at {
        Some(dir) => format!("no checkout of {slug} at {}. {fix}", dir.display()),
        None => format!("no checkout is configured for {slug}. {fix}"),
    }
}

/// The main checkout of a repo. `dir` is `None`, with the reason in `problem`,
/// when there is none.
#[derive(Debug)]
pub struct Checkout {
    pub slug: Option<String>,
    pub dir: Option<PathBuf>,
    pub problem: Option<Error>,
}

impl Checkout {
    /// The checkout's directory, or why there is none.
    pub fn found(self) -> Result<PathBuf> {
        match (self.dir, self.problem) {
            (Some(dir), _) => Ok(dir),
            (None, Some(problem)) => Err(problem),
            (None, None) => Err(Error::NoRepo),
        }
    }
}

/// The main checkout of a task's repo: its entry in `checkouts`, else
/// `<reposDir>/<repo>`.
pub fn checkout_of(front: Option<&Front>) -> Checkout {
    checkout_of_in(&Repos::from_config(), front)
}

/// `checkout_of` against the given settings.
pub fn checkout_of_in(repos: &Repos, front: Option<&Front>) -> Checkout {
    fn slug_in<'a>(mut refs: impl Iterator<Item = &'a Ref>) -> Option<&'a str> {
        refs.find_map(|r| r.r#ref.strip_prefix("github:"))?.split('#').next()
    }
    // A task started from the board names its repos before it has a ref in one.
    let slug = front
        .and_then(|f| slug_in(f.own_refs()).or(f.repos.first().map(String::as_str)).or_else(|| slug_in(f.refs.iter())))
        .or(repos.default_repo.as_deref());
    checkout_for_in(repos, slug)
}

/// The main checkout of one owner/repo.
pub fn checkout_for(slug: Option<&str>) -> Checkout {
    checkout_for_in(&Repos::from_config(), slug)
}

/// `checkout_for` against the given settings.
pub fn checkout_for_in(repos: &Repos, slug: Option<&str>) -> Checkout {
    let none = |slug: Option<&str>, problem: Error| Checkout {
        slug: slug.map(str::to_string),
        dir: None,
        problem: Some(problem),
    };
    let Some(slug) = slug.filter(|s| !s.is_empty()) else {
        return none(None, Error::NoRepo);
    };
    if let Some(problem) = &repos.checkouts_problem {
        return none(Some(slug), Error::Checkouts(problem.clone()));
    }
    let configured = repos.named(slug).map(|named| named.path.clone());
    let beside = || repos.repos_dir.as_ref().map(|dir| dir.join(slug.split('/').nth(1).unwrap_or_default()));
    let Some(dir) = configured.or_else(beside) else {
        return none(Some(slug), Error::NoCheckout { slug: slug.to_string(), looked_at: None });
    };
    if !dir.join(".git").exists() {
        return none(Some(slug), Error::NoCheckout { slug: slug.to_string(), looked_at: Some(dir) });
    }
    Checkout { slug: Some(slug.to_string()), dir: Some(dir), problem: None }
}

/// Run git and return its trimmed output, or what it said went wrong.
fn try_git(cwd: &Path, args: &[&str]) -> std::result::Result<String, String> {
    let ran = skbd_config::command("git").args(args).current_dir(cwd).stdin(Stdio::null()).output();
    match ran {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(err) => Err(err.to_string()),
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    Ok(try_git(cwd, args).map_err(|said| anyhow!("Command failed: git {}\n{said}", args.join(" ")))?)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Make `link` stand for the directory `donor`.
#[cfg(unix)]
fn link_dir(donor: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(donor, link)
}

/// Make `link` stand for the directory `donor`. A junction needs no privilege.
#[cfg(windows)]
fn link_dir(donor: &Path, link: &Path) -> std::io::Result<()> {
    junction::create(donor, link)
}

/// Whether `link` is one `link_dir` made.
#[cfg(unix)]
fn is_link(link: &Path) -> bool {
    link.is_symlink()
}

#[cfg(windows)]
fn is_link(link: &Path) -> bool {
    junction::exists(link).unwrap_or(false)
}

/// Remove a link `link_dir` made, and nothing of what it stands for.
#[cfg(unix)]
fn unlink_dir(link: &Path) -> std::io::Result<()> {
    std::fs::remove_file(link)
}

#[cfg(windows)]
fn unlink_dir(link: &Path) -> std::io::Result<()> {
    std::fs::remove_dir(link)
}

/// The worktree `ensure` left ready, and whether it was already there.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Provision {
    pub worktree: PathBuf,
    pub reused: bool,
}

/// What a task's worktree holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Target {
    /// A branch of the task's own, cut from the base when it is new.
    Cut { branch: String },
    /// Your open PR's branch, tracking `origin`.
    Track { branch: String },
    /// A PR whose branch takes no push from you, detached at its head.
    Pull { number: u64 },
}

impl Target {
    /// The branch the worktree is on. A detached one has none.
    pub fn branch(&self) -> Option<&str> {
        match self {
            Target::Cut { branch } | Target::Track { branch } => Some(branch),
            Target::Pull { .. } => None,
        }
    }

    /// The worktree's directory name under `<worktreeRoot>/<repo>`.
    pub fn dir_name(&self) -> String {
        match self {
            Target::Cut { branch } | Target::Track { branch } => branch.replace('/', "-"),
            Target::Pull { number } => format!("pr-{number}"),
        }
    }
}

/// True for a branch name that is safe to hand to git as an argument.
fn is_branch(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'))
}

/// A GitHub ref's `owner/repo` and number.
fn repo_and_number(r: &Ref) -> Option<(&str, u64)> {
    let (slug, number) = r.r#ref.strip_prefix("github:")?.split_once('#')?;
    Some((slug, number.parse().ok()?))
}

/// What a task works on in one repo, or `None` when it names nothing there.
///
/// An open PR decides it. The PR a link names comes first, then an open PR of
/// yours, then any open PR. Your PR is worked on its own branch. A PR whose
/// branch takes no push from you is read at its head. With no open PR the task
/// works on the branch it records, or on `fix/issue-<N>` for its lowest issue.
pub fn target_of(front: &Front, slug: &str, url: Option<&str>) -> Option<Target> {
    let number_here = |r: &Ref| repo_and_number(r).filter(|(repo, _)| repo.eq_ignore_ascii_case(slug)).map(|(_, n)| n);
    let yours = |r: &Ref| !r.theirs && !r.read_only && r.head_ref_name.as_deref().is_some_and(is_branch);
    let asked = url.and_then(refs::ref_of_url).filter(|r| r.is_pr() && number_here(r).is_some());
    let named = asked.as_ref().map(|asked| front.refs.iter().find(|r| r.r#ref == asked.r#ref).unwrap_or(asked));
    let open = || front.open_prs().filter(|r| number_here(r).is_some());
    if let Some(pr) = named.or_else(|| open().find(|r| yours(r))).or_else(|| open().next()) {
        return Some(match pr.head_ref_name.as_deref().filter(|_| yours(pr)) {
            Some(branch) => Target::Track { branch: branch.to_string() },
            None => Target::Pull { number: number_here(pr)? },
        });
    }
    if let Some(branch) = front.branch.as_deref().filter(|b| is_branch(b)) {
        return Some(Target::Cut { branch: branch.to_string() });
    }
    let issue = front.own_refs().filter(|r| r.is_issue()).filter_map(number_here).min()?;
    Some(Target::Cut { branch: format!("fix/issue-{issue}") })
}

/// One worktree git lists for a checkout, the main one included.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub path: PathBuf,
    /// The branch checked out in it. A detached one has none.
    pub branch: Option<String>,
}

/// Every worktree git knows about for a checkout. The main one is first.
pub fn standing(checkout: &Path) -> Result<Vec<Standing>> {
    let listed = git(checkout, &["worktree", "list", "--porcelain"])?;
    Ok(listed
        .split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| block.lines().find_map(|line| line.strip_prefix(name)).filter(|v| !v.is_empty());
            let path = field("worktree ")?;
            Some(Standing {
                // Git keeps listing a worktree whose directory was deleted by hand
                // until it is pruned. There is nothing to resolve for one of those.
                path: paths::real(path),
                branch: field("branch refs/heads/").map(str::to_string),
            })
        })
        .collect())
}

/// How a plan comes by its directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum How {
    /// The task records a worktree that is still there.
    Recorded,
    /// The task records a worktree that is on another branch than the one it
    /// is to work on, and no worktree has that branch checked out.
    Astray,
    /// A worktree of the repo already has the branch checked out.
    Adopted,
    /// There is none, so one is made.
    Make,
}

/// Where a task works in one checkout.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    /// The repo, as `owner/repo`.
    pub slug: String,
    pub checkout: PathBuf,
    pub target: Target,
    pub path: PathBuf,
    pub how: How,
}

/// Decide where a task works in a checkout. Nothing is made.
///
/// A worktree that has the branch checked out wins, which may be the main
/// checkout, because git refuses a second checkout of a branch and moving it
/// would pull it out from under somebody. A task whose PR is stacked on its
/// own branch has one worktree for each, and this is how a job on the PR
/// finds the PR's. Next comes a worktree the task records while its directory
/// exists, so every job on a task shares one. Otherwise the plan is a new
/// worktree under `root`, named for the branch or the PR.
pub fn plan(front: &Front, slug: &str, checkout: &Path, root: &Path, target: Target, standing: &[Standing]) -> Plan {
    let planned = root.join(target.dir_name());
    let recorded: Vec<PathBuf> = trees_of(Some(front))
        .into_iter()
        .filter(|tree| tree.repo.as_deref().is_none_or(|repo| repo.eq_ignore_ascii_case(slug)))
        .map(|tree| PathBuf::from(tree.path))
        .filter(|path| path.is_dir())
        .collect();
    let stands_at = |path: &Path| standing.iter().find(|s| s.path == paths::real(path));
    let on_branch = target
        .branch()
        .and_then(|branch| standing.iter().find(|s| s.branch.as_deref() == Some(branch) && s.path.is_dir()));
    let (path, how) = match (on_branch, recorded.first()) {
        (Some(there), _) => match recorded.iter().find(|path| paths::real(path) == there.path) {
            Some(path) => (path.clone(), How::Recorded),
            None => (there.path.clone(), How::Adopted),
        },
        (None, Some(path)) => {
            let on = stands_at(path).and_then(|s| s.branch.as_deref());
            let astray = target.branch().is_some() && on.is_some_and(|on| Some(on) != target.branch());
            (path.clone(), if astray { How::Astray } else { How::Recorded })
        }
        // A detached worktree is known by where it is.
        (None, None) => match paths::canonical(&planned) {
            Ok(real) if standing.iter().skip(1).any(|s| s.path == real) => (planned.clone(), How::Adopted),
            _ => (planned.clone(), How::Make),
        },
    };
    Plan { slug: slug.to_string(), checkout: checkout.to_path_buf(), target, path, how }
}

impl Plan {
    /// Whether a job of this action runs in the plan's worktree.
    ///
    /// Every job that changes code does, and the worktree is made when it is
    /// not there. A review and a question change nothing, so they use a
    /// worktree that exists and never make one. With none they run in the
    /// repo's main checkout. So does a review whose worktree is on another
    /// branch, because the code there is not the PR's.
    pub fn serves(&self, action: &str) -> bool {
        match self.how {
            How::Make => !matches!(action, "review" | "ask"),
            How::Astray => action != "review",
            How::Recorded | How::Adopted => true,
        }
    }

    /// What `ensure` does with this plan, in a line.
    pub fn says(&self) -> String {
        self.says_pinned(Repos::from_config().base_ref(&self.slug))
    }

    /// `says` with the repo's pinned base ref passed in.
    pub fn says_pinned(&self, pinned: Option<&str>) -> String {
        let at = self.path.display();
        match (self.how, &self.target) {
            (How::Recorded, _) => format!("uses the task's worktree at {at}"),
            (How::Astray, _) => format!("uses the task's worktree at {at}, which is on another branch"),
            (How::Adopted, Target::Pull { .. }) => format!("uses the worktree at {at}"),
            (How::Adopted, Target::Cut { branch } | Target::Track { branch }) => {
                format!("uses {at}, which has {branch} checked out")
            }
            (How::Make, Target::Cut { branch }) => {
                format!("would make worktree {at} on {branch}, cut from {}", base_of_pinned(&self.checkout, pinned))
            }
            (How::Make, Target::Track { branch }) => {
                format!("would make worktree {at} on {branch}, tracking the remote that has it")
            }
            (How::Make, Target::Pull { number }) => {
                format!("would make worktree {at}, detached at the head of pull request #{number}")
            }
        }
    }
}

/// Give a branch with no upstream the branch of its own name on `origin`. That
/// branch need not exist yet: the first `git push` makes it, and until then
/// git reports the upstream as gone.
fn track_own(checkout: &Path, branch: &str) {
    if try_git(checkout, &["config", "--get", &format!("branch.{branch}.merge")]).is_ok() {
        return;
    }
    let _ = try_git(checkout, &["config", &format!("branch.{branch}.remote"), "origin"]);
    let _ = try_git(checkout, &["config", &format!("branch.{branch}.merge"), &format!("refs/heads/{branch}")]);
}

/// Fetch what a new worktree needs and return the arguments of the
/// `git worktree add` that makes it, or the problem.
///
/// A new branch is cut from the remote base and never from local HEAD, which
/// would carry whatever the checkout happens to be on into the PR. A branch
/// that already exists here is checked out as it is.
fn add_args(plan: &Plan, pinned: Option<&str>) -> Result<Vec<String>> {
    let checkout = &plan.checkout;
    let fetch = |what: &str| try_git(checkout, &["fetch", "origin", what]).map(drop).map_err(Error::Fetch);
    let exists = |branch: &str| {
        try_git(checkout, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok()
    };
    let at = text(&plan.path);
    let words = |args: &[&str]| args.iter().map(|arg| arg.to_string()).collect();
    Ok(match &plan.target {
        Target::Cut { branch } if exists(branch) => words(&[&at, branch]),
        Target::Cut { branch } => {
            let base = base_of_pinned(checkout, pinned);
            fetch(base.strip_prefix("origin/").unwrap_or(&base))?;
            // A branch cut from the default branch is not that branch's. Tracking it would
            // read every commit as unpushed, and send a bare `git push` to the default branch.
            // [`track_own`] names its upstream once it is made.
            words(&["--no-track", "-b", branch, &at, &base])
        }
        Target::Track { branch } => {
            let remote = fetch_branch(checkout, branch)?;
            if exists(branch) {
                words(&[&at, branch])
            } else {
                words(&["--track", "-b", branch, &at, &format!("{remote}/{branch}")])
            }
        }
        Target::Pull { number } => {
            fetch(&format!("pull/{number}/head"))?;
            words(&["--detach", &at, "FETCH_HEAD"])
        }
    })
}

/// Fetch a branch from the remote that has it, and name that remote. `origin`
/// is asked first. A pull request opened from a fork has its branch on the
/// fork, which the checkout knows as another remote.
fn fetch_branch(checkout: &Path, branch: &str) -> Result<String> {
    let listed = try_git(checkout, &["remote"]).unwrap_or_default();
    let mut remotes: Vec<&str> = listed.lines().map(str::trim).filter(|name| !name.is_empty()).collect();
    remotes.sort_by_key(|name| *name != "origin");
    let mut first = None;
    for remote in remotes {
        let what = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
        match try_git(checkout, &["fetch", remote, &what]) {
            Ok(_) => return Ok(remote.to_string()),
            Err(err) => first = first.or(Some(err)),
        }
    }
    Err(Error::Fetch(first.unwrap_or_else(|| format!("no remote has {branch}"))))
}

/// Carry a plan out: make the worktree when there is none, ready to work in.
///
/// A fetch that fails is the error, and nothing is made.
pub fn ensure(plan: &Plan) -> Result<Provision> {
    ensure_pinned(plan, Repos::from_config().base_ref(&plan.slug))
}

/// `ensure` with the repo's pinned base ref passed in.
pub fn ensure_pinned(plan: &Plan, pinned: Option<&str>) -> Result<Provision> {
    let (checkout, worktree) = (&plan.checkout, &plan.path);
    if plan.how != How::Make {
        return Ok(Provision { worktree: worktree.clone(), reused: true });
    }
    if worktree.exists() {
        return Err(Error::InTheWay(worktree.clone()));
    }
    let args = add_args(plan, pinned)?;
    if let Some(parent) = worktree.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A worktree deleted by hand still holds its branch until git forgets it.
    let _ = try_git(checkout, &["worktree", "prune"]);
    let mut add = vec!["worktree", "add"];
    add.extend(args.iter().map(String::as_str));
    try_git(checkout, &add).map_err(Error::WorktreeAdd)?;
    if let Target::Cut { branch } = &plan.target {
        track_own(checkout, branch);
    }

    // A fresh worktree has no node_modules, so nothing in it can run. The
    // checkout's are linked in, which saves installing a second copy. A
    // stranger's PR gets none, so nothing it runs can write into the checkout's.
    for rel in LINKED.iter().filter(|_| plan.target.branch().is_some()) {
        let donor = checkout.join(rel);
        let link = worktree.join(rel);
        if !donor.exists() || link.exists() {
            continue;
        }
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent)?;
        }
        link_dir(&donor, &link)?;
    }
    Ok(Provision { worktree: worktree.clone(), reused: false })
}

/// Note on a task where it works in a repo, and the branch it is on.
///
/// A worktree the task already records is left as it is. A path whose
/// directory is gone gives way to the new one.
pub fn record(front: &mut Front, slug: &str, plan: &Plan) {
    if matches!(plan.how, How::Recorded | How::Astray) {
        return;
    }
    let path = text(&plan.path);
    let gone = |path: &str| !Path::new(path).is_dir();
    if !front.worktrees.is_empty() {
        let here =
            |tree: &Value| tree.get("repo").and_then(Value::as_str).is_some_and(|repo| repo.eq_ignore_ascii_case(slug));
        front.worktrees.retain(|tree| !(here(tree) && path_of(tree).is_none_or(gone)));
        front.worktrees.push(serde_json::json!({ "repo": slug, "path": path }));
    }
    if front.worktree.as_deref().is_none_or(gone) {
        front.worktree = Some(path);
    }
    if let Some(branch) = plan.target.branch() {
        front.branch = Some(branch.to_string());
    }
}

/// Make a directory the worktree a task records in a repo, in place of the one
/// it had there. `own` says that it is the repo the task's refs name.
pub fn repoint(front: &mut Front, slug: &str, path: &Path, own: bool) {
    let path = text(path);
    let here =
        |tree: &Value| tree.get("repo").and_then(Value::as_str).is_some_and(|repo| repo.eq_ignore_ascii_case(slug));
    let had: Vec<String> = front.worktrees.iter().filter(|t| here(t)).filter_map(path_of).map(str::to_string).collect();
    let entry = serde_json::json!({ "repo": slug, "path": path });
    if let Some(at) = front.worktrees.iter().position(here) {
        front.worktrees[at] = entry;
        let mut first = true;
        front.worktrees.retain(|tree| !here(tree) || std::mem::take(&mut first));
    } else if !own || !front.worktrees.is_empty() {
        front.worktrees.push(entry);
    }
    if front.worktree.as_ref().is_none_or(|now| had.contains(now) || (own && had.is_empty())) {
        front.worktree = Some(path);
    }
}

/// The branch checked out in a directory. `None` when it is detached or is no worktree.
pub fn branch_in(dir: &Path) -> Option<String> {
    try_git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).ok().filter(|branch| !branch.is_empty())
}

/// The branch a repo's PRs target. See [`base_of_pinned`] for how it is found.
pub fn base_of(checkout: &Path, slug: &str) -> String {
    base_of_pinned(checkout, Repos::from_config().base_ref(slug))
}

/// The ref new work is cut from: the one the repo pins, else what the remote calls
/// its HEAD, else whichever of `main` and `master` the remote has, else
/// whichever the checkout has. Nothing here asks the network.
pub fn base_of_pinned(checkout: &Path, pinned: Option<&str>) -> String {
    if let Some(pinned) = pinned.filter(|p| !p.is_empty()) {
        return pinned.to_string();
    }
    if let Ok(head) = try_git(checkout, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        return head;
    }
    // A clone made by hand often has no remote HEAD recorded.
    let has = |name: &str| try_git(checkout, &["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")]).is_ok();
    ["origin/main", "origin/master", "main", "master"]
        .into_iter()
        .find(|name| has(name))
        .unwrap_or("origin/master")
        .to_string()
}

/// The linked worktrees git knows about for a checkout, never the main one.
pub fn linked_worktrees(checkout: &Path) -> Result<Vec<PathBuf>> {
    Ok(standing(checkout)?.into_iter().skip(1).map(|tree| tree.path).collect())
}

/// Tasks that are finished and still have a worktree recorded.
pub fn finished(records: &[Record]) -> Vec<&Record> {
    let stack = Stack::default();
    records
        .iter()
        .filter(|rec| !trees_of(rec.front.as_ref()).is_empty() && store::lane_of(rec.front.as_ref(), &stack) == "done")
        .collect()
}

/// One worktree of a task, with the repo it belongs to when the record says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    pub path: String,
    pub repo: Option<String>,
}

fn path_of(tree: &Value) -> Option<&str> {
    tree.get("path").and_then(Value::as_str).filter(|p| !p.is_empty())
}

/// Every worktree a task has, each with the repo it belongs to. A task started
/// from the board can have one per repo. Any other task has the one, in the
/// repo its refs name.
pub fn trees_of(front: Option<&Front>) -> Vec<Tree> {
    let Some(front) = front else { return Vec::new() };
    let listed = front.worktrees.iter().filter_map(|t| {
        let repo = t.get("repo").and_then(Value::as_str).filter(|r| !r.is_empty());
        path_of(t).map(|path| Tree { path: path.to_string(), repo: repo.map(str::to_string) })
    });
    let alone = front
        .worktree
        .as_deref()
        .filter(|own| !own.is_empty() && !front.worktrees.iter().any(|t| path_of(t) == Some(own)))
        .map(|own| Tree { path: own.to_string(), repo: None });
    alone.into_iter().chain(listed).collect()
}

/// What cleaning up one worktree did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Cleaned {
    pub id: String,
    pub worktree: Option<String>,
    pub removed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// `deleted` or `kept`, when the task names a branch and the worktree went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<&'static str>,
    /// The record should stop naming this worktree.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub forget: bool,
    /// A dry run that would have removed it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub would: bool,
}

/// Remove one finished task's worktree, and its branch when that is safe.
///
/// Nothing here is forced. A worktree with uncommitted or untracked work is
/// left alone and reported, because the only copy of that work is in it. The
/// path has to be one git itself lists as a linked worktree of the task's
/// checkout, so a hand-edited record cannot point this at an arbitrary
/// directory. The main checkout is never removed. A task that worked there
/// only stops naming it.
pub fn cleanup(rec: &Record, dry_run: bool, tree: Option<&Tree>) -> Result<Cleaned> {
    cleanup_in(&Repos::from_config(), rec, dry_run, tree)
}

/// `cleanup` against the given settings.
pub fn cleanup_in(repos: &Repos, rec: &Record, dry_run: bool, tree: Option<&Tree>) -> Result<Cleaned> {
    let front = rec.front.as_ref().ok_or_else(|| anyhow!("{} is an unparseable record", rec.id))?;
    let wt = tree.map(|t| t.path.clone()).or_else(|| front.worktree.clone());
    let said = |removed: bool, why: String| Cleaned {
        id: rec.id.clone(),
        worktree: wt.clone(),
        removed,
        why: Some(why),
        ..Cleaned::default()
    };
    let found = match tree.and_then(|t| t.repo.as_deref()) {
        Some(repo) => checkout_for_in(repos, Some(repo)),
        None => checkout_of_in(repos, Some(front)),
    };
    let checkout = match found.found() {
        Ok(checkout) => checkout,
        Err(problem) => return Ok(said(false, problem.to_string())),
    };

    let Some(dir) = wt.as_deref().map(Path::new).filter(|dir| dir.exists()) else {
        if !dry_run {
            let _ = try_git(&checkout, &["worktree", "prune"]);
        }
        return Ok(Cleaned { forget: true, ..said(true, "already gone".to_string()) });
    };

    let real = paths::canonical(dir)?;
    let listed = standing(&checkout)?;
    // A task that worked in the main checkout only borrowed it.
    let main = listed.first().is_some_and(|main| main.path == real);
    if main || paths::canonical(&checkout).is_ok_and(|primary| primary == real) {
        return Ok(Cleaned { forget: true, ..said(false, "it is the repo's main checkout".to_string()) });
    }
    if !listed.iter().skip(1).any(|tree| tree.path == real) {
        return Ok(said(false, "not a linked worktree of its checkout".to_string()));
    }

    // The driver links node_modules in from the main checkout. They are not the
    // worker's files, and they would make the tree look unclean.
    let links: Vec<&str> =
        LINKED.iter().copied().filter(|rel| real.join(rel).exists() && is_link(&real.join(rel))).collect();

    let status = git(&real, &["status", "--porcelain"])?;
    let named = |line: &str| line.chars().skip(3).collect::<String>();
    let dirty = status
        .split('\n')
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let name = named(line);
            !links.contains(&name.strip_suffix('/').unwrap_or(&name))
        })
        .count();
    if dirty > 0 {
        return Ok(said(false, format!("{dirty} uncommitted change(s) left in it")));
    }
    if dry_run {
        return Ok(Cleaned { would: true, ..said(false, "would remove".to_string()) });
    }

    for rel in &links {
        unlink_dir(&real.join(rel))?;
    }
    if let Err(why) = try_git(&checkout, &["worktree", "remove", &text(&real)]) {
        return Ok(said(false, why));
    }

    // `-d` only deletes a branch git can see is merged. A squash merge is not
    // visible that way, so a branch whose PR GitHub reports merged is deleted
    // outright. Anything else that `-d` refuses is kept.
    let branch = front.branch.as_deref().filter(|b| is_branch(b)).map(|branch| {
        let merged = front.prs().any(|r| r.state_is("merged"));
        let deleted = try_git(&checkout, &["branch", "-d", branch]).is_ok()
            || (merged && try_git(&checkout, &["branch", "-D", branch]).is_ok());
        if deleted { "deleted" } else { "kept" }
    });
    Ok(Cleaned { id: rec.id.clone(), worktree: wt, removed: true, why: None, branch, forget: true, would: false })
}

/// Clean every finished task's worktrees, and drop each from the record that lost it.
pub fn sweep(store: &Store, dry_run: bool) -> Result<Vec<Cleaned>> {
    sweep_in(&Repos::from_config(), store, dry_run)
}

/// `sweep` against the given settings.
pub fn sweep_in(repos: &Repos, store: &Store, dry_run: bool) -> Result<Vec<Cleaned>> {
    let mut results = Vec::new();
    let records = store.list(true);
    let done = finished(&records);
    // A worktree an unfinished task also works in stays for that task.
    let in_use: HashMap<String, &str> = records
        .iter()
        .filter(|rec| !done.iter().any(|d| d.id == rec.id))
        .flat_map(|rec| trees_of(rec.front.as_ref()).into_iter().map(|tree| (tree.path, rec.id.as_str())))
        .collect();
    for rec in done {
        let Some(had) = rec.front.as_ref() else { continue };
        let mut gone: HashSet<String> = HashSet::new();
        for tree in trees_of(Some(had)) {
            let kept = |why: String, forget: bool| Cleaned {
                id: rec.id.clone(),
                worktree: Some(tree.path.clone()),
                removed: false,
                why: Some(why),
                forget,
                ..Cleaned::default()
            };
            let result = match in_use.get(&tree.path) {
                Some(other) => kept(format!("{other} still works in it"), true),
                // One worktree that cannot be cleaned up must not stop the rest.
                None => cleanup_in(repos, rec, dry_run, Some(&tree)).unwrap_or_else(|err| kept(err.to_string(), false)),
            };
            if result.forget {
                gone.insert(tree.path.clone());
            }
            results.push(result);
        }
        if gone.is_empty() || dry_run {
            continue;
        }
        let mut front = had.clone();
        front.worktrees.retain(|t| !t.get("path").and_then(Value::as_str).is_some_and(|p| gone.contains(p)));
        // The record's own worktree is the first one still standing.
        if front.worktree.as_ref().is_some_and(|own| gone.contains(own)) {
            front.worktree =
                front.worktrees.first().and_then(|t| t.get("path")).and_then(Value::as_str).map(str::to_string);
        }
        front.updated = Some(store::now());
        store.write(&rec.id, &front, &rec.body)?;
    }
    Ok(results)
}

/// A timestamp in milliseconds, or `None` when it is not one.
fn instant(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(text.trim()).ok().map(|d| d.timestamp_millis())
}

/// What a worktree holds that GitHub does not: uncommitted changes, or commits
/// that were never pushed. `None` when it is clean and pushed, or is not there.
///
/// `pushes` says whether the branch is one you push. Somebody else's PR checked
/// out from a fork has no remote ref here, and its commits are not yours to push.
///
/// `on_pr` holds the times of the last commit GitHub reports for the task's PRs.
/// A branch pushed by another tool leaves no remote ref here, so a head commit
/// made at one of those times is taken as pushed.
pub fn local_work(dir: &Path, pushes: bool, on_pr: &[String]) -> Option<String> {
    if dir.as_os_str().is_empty() || !dir.exists() {
        return None;
    }
    let status = try_git(dir, &["status", "--porcelain=v2", "--branch"]).ok()?;
    let changed = status
        .split('\n')
        .filter(|l| {
            let mut chars = l.chars();
            matches!(chars.next(), Some('1' | '2' | 'u' | '?')) && chars.next() == Some(' ')
        })
        .count();
    if changed > 0 {
        return Some(format!("{changed} uncommitted change(s) in its worktree"));
    }
    if !pushes {
        return None;
    }
    let ahead = status.split('\n').find(|l| l.starts_with("# branch.ab ")).map(ahead_of);
    if ahead == Some(0) {
        return None;
    }
    // A worktree cut from the default branch tracks that branch, and is ahead of
    // it for as long as it lives. So the commit is pushed when any remote branch holds it.
    let held = try_git(dir, &["branch", "-r", "--contains", "HEAD"]);
    if !held.is_ok_and(|out| out.is_empty()) {
        return None;
    }
    // The remote refs here go stale when another tool pushes, so the PR has the last word.
    let at = try_git(dir, &["log", "-1", "--format=%cI"]).ok().and_then(|head| instant(&head));
    if at.is_some() && on_pr.iter().any(|when| instant(when) == at) {
        return None;
    }
    Some(match ahead {
        Some(n) => format!("{n} unpushed commit(s) in its worktree"),
        None => "commits in its worktree that are on no remote".to_string(),
    })
}

/// The count after the `+` in a `# branch.ab` line, or 0 when there is none.
fn ahead_of(line: &str) -> u64 {
    let Some((_, rest)) = line.split_once('+') else { return 0 };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}

const STATE_TTL_MS: i64 = 60_000;

/// One worktree to look at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    pub dir: String,
    pub pushes: bool,
    pub on_pr: Vec<String>,
    /// Each open PR of the task: its ref, its branch and the time of its last commit.
    pub heads: Vec<Head>,
}

/// An open PR a worktree may be checked out on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub pr: String,
    pub branch: String,
    pub last_commit_at: String,
}

/// What one look at a worktree found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    at: i64,
    /// The work in it that is on no remote.
    pub why: Option<String>,
    /// The PR whose newest commit it lacks, and the time of that commit.
    pub behind: Option<(String, String)>,
}

/// The PR in `heads` that `dir` is checked out on and has fallen behind.
///
/// GitHub gives the time of the PR's last commit. A worktree whose branch has
/// no commit made then lacks that commit, unless its own head is on no remote:
/// then the branch was rewritten here and waits to be pushed. A head made
/// after that commit is the newer one, and the record is what lags: a rebase
/// pushed from here reads so until the next refetch.
pub fn behind(dir: &Path, heads: &[Head]) -> Option<(String, String)> {
    if heads.is_empty() || dir.as_os_str().is_empty() || !dir.exists() {
        return None;
    }
    let branch = try_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    let head = heads.iter().find(|head| head.branch == branch.trim())?;
    let newest = instant(&head.last_commit_at)?;
    let made = try_git(dir, &["log", "-n", "500", "--format=%cI"]).ok()?;
    let head_made = made.lines().next().and_then(instant)?;
    if head_made > newest || made.lines().any(|at| instant(at) == Some(newest)) {
        return None;
    }
    let pushed = try_git(dir, &["branch", "-r", "--contains", "HEAD"]).is_ok_and(|out| !out.trim().is_empty());
    pushed.then(|| (head.pr.clone(), head.last_commit_at.clone()))
}

/// `local_work` for many worktrees, remembered for a minute. The board is drawn
/// every few seconds and each look costs a `git status` in a large checkout.
pub fn local_work_of(store: &Store, asks: &[Ask]) -> HashMap<String, Option<String>> {
    local_work_of_at(store, asks, chrono::Utc::now().timestamp_millis())
}

/// Forget what was remembered of a worktree, so the next look reads it again.
pub fn forget(store_dir: &Path, dir: &str) {
    let file = store_dir.join("cache").join("worktrees.json");
    let Some(mut cache) =
        std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
    else {
        return;
    };
    let before = cache.len();
    cache.retain(|key, _| key.split('|').next() != Some(dir));
    if cache.len() != before {
        let _ = std::fs::write(&file, Value::Object(cache).to_string());
    }
}

/// `local_work_of` with the time passed in.
pub fn local_work_of_at(store: &Store, asks: &[Ask], now: i64) -> HashMap<String, Option<String>> {
    seen_of_at(store, asks, now).into_iter().map(|(dir, seen)| (dir, seen.why)).collect()
}

/// What each worktree holds that is on no remote, and what its PR holds that
/// it lacks. Remembered for a minute, as `local_work_of` is.
pub fn seen_of(store: &Store, asks: &[Ask]) -> HashMap<String, Seen> {
    seen_of_at(store, asks, chrono::Utc::now().timestamp_millis())
}

fn seen_of_at(store: &Store, asks: &[Ask], now: i64) -> HashMap<String, Seen> {
    let file = store.dir.join("cache").join("worktrees.json");
    let cache: HashMap<String, Seen> =
        std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let mut out = HashMap::new();
    let mut next: Map<String, Value> = Map::new();
    let mut wrote = false;
    for ask in asks {
        let heads: Vec<String> = ask.heads.iter().map(|h| format!("{}@{}", h.branch, h.last_commit_at)).collect();
        let key = format!("{}|{}|{}|{}", ask.dir, u8::from(ask.pushes), ask.on_pr.join(","), heads.join(","));
        let seen = match cache.get(&key).filter(|hit| now - hit.at < STATE_TTL_MS) {
            Some(hit) => hit.clone(),
            None => {
                wrote = true;
                let dir = Path::new(&ask.dir);
                Seen { at: now, why: local_work(dir, ask.pushes, &ask.on_pr), behind: behind(dir, &ask.heads) }
            }
        };
        next.insert(key, serde_json::to_value(&seen).unwrap_or_default());
        out.insert(ask.dir.clone(), seen);
    }
    // A cache that cannot be written only costs the next look.
    if wrote && let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
        let _ = std::fs::write(&file, Value::Object(next).to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_and_a_question_use_a_worktree_that_exists_and_never_make_one() {
        let plan = |how: How| Plan {
            slug: "o/repo".into(),
            checkout: PathBuf::from("/repo"),
            target: Target::Pull { number: 7 },
            path: PathBuf::from("/wt/pr-7"),
            how,
        };
        for action in ["review", "ask"] {
            assert!(!plan(How::Make).serves(action), "{action} makes no worktree");
            assert!(plan(How::Recorded).serves(action), "{action} runs in the one the task records");
            assert!(plan(How::Adopted).serves(action), "{action} runs in one that has the branch checked out");
        }
        for action in ["work", "fix", "address", "rebase", "start"] {
            assert!(plan(How::Make).serves(action), "{action} has its worktree made");
        }
    }
    use skbd_store::model::Ref;

    #[test]
    fn a_linked_directory_is_removed_without_what_it_stands_for() {
        let dir = tempfile::tempdir().unwrap();
        let (donor, link) = (dir.path().join("donor"), dir.path().join("link"));
        std::fs::create_dir(&donor).unwrap();
        std::fs::write(donor.join("kept.txt"), "kept").unwrap();
        assert!(!is_link(&donor) && !is_link(&link));

        link_dir(&donor, &link).unwrap();
        assert!(is_link(&link));
        assert_eq!(std::fs::read_to_string(link.join("kept.txt")).unwrap(), "kept");
        assert_eq!(paths::real(&link), paths::real(&donor));

        unlink_dir(&link).unwrap();
        assert!(!link.exists() && !is_link(&link));
        assert!(donor.join("kept.txt").exists());
    }

    /// Run git in a throwaway repo, with nothing read from the machine's settings.
    fn sh(cwd: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    struct Fixture {
        _keep: tempfile::TempDir,
        tmp: PathBuf,
        repo: PathBuf,
        repos: Repos,
    }

    fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        sh(dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join(".gitignore"), "node_modules\n").unwrap();
        sh(dir, &["add", "."]);
        sh(dir, &["commit", "-q", "-m", "init"]);
    }

    fn checkouts(pairs: &[(&str, &Path)]) -> Repos {
        let named = |dir: &Path| Named { path: dir.to_path_buf(), base_ref: None };
        let checkouts = pairs.iter().map(|(slug, dir)| (slug.to_string(), named(dir))).collect();
        Repos { checkouts, ..Repos::default() }
    }

    fn fixture() -> Fixture {
        let keep = tempfile::tempdir().unwrap();
        let tmp = paths::canonical(keep.path()).unwrap();
        let repo = tmp.join("demo");
        init(&repo);
        // Somebody's work in progress in the main checkout, which must survive all of this.
        std::fs::write(repo.join("wip.txt"), "mine").unwrap();
        let repos = checkouts(&[("o/demo", &repo)]);
        Fixture { _keep: keep, tmp, repo, repos }
    }

    impl Fixture {
        fn make(&self, name: &str) -> PathBuf {
            let wt = self.tmp.join(name);
            sh(&self.repo, &["worktree", "add", "-q", "-b", name, &text(&wt), "main"]);
            std::fs::write(wt.join("fix.txt"), "fix").unwrap();
            sh(&wt, &["add", "."]);
            sh(&wt, &["commit", "-q", "-m", "fix"]);
            wt
        }

        fn branches(&self) -> Vec<String> {
            branches(&self.repo)
        }

        fn cleanup(&self, rec: &Record, dry_run: bool) -> Cleaned {
            cleanup_in(&self.repos, rec, dry_run, None).unwrap()
        }
    }

    fn branches(repo: &Path) -> Vec<String> {
        sh(repo, &["branch", "--format=%(refname:short)"]).lines().map(str::to_string).collect()
    }

    fn task(name: &str, wt: &Path, pr_state: &str) -> Record {
        let pr = Ref { state: Some(pr_state.to_string()), ..Ref::new("github:o/demo#1", "pr", None) };
        let front = Front {
            id: "t-x".into(),
            status: "pr-open".into(),
            branch: Some(name.to_string()),
            worktree: Some(text(wt)),
            refs: vec![pr],
            ..Front::default()
        };
        Record { id: format!("t-{name}"), front: Some(front), ..Record::default() }
    }

    fn head_at(dir: &Path) -> String {
        let at = DateTime::parse_from_rfc3339(sh(dir, &["log", "-1", "--format=%cI"]).trim()).unwrap();
        at.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    #[test]
    fn a_finished_tasks_worktree_is_removed() {
        let fx = fixture();
        let merged = fx.make("merged-fix");
        std::fs::create_dir(fx.repo.join("node_modules")).unwrap();
        link_dir(&fx.repo.join("node_modules"), &merged.join("node_modules")).unwrap();
        let done = fx.cleanup(&task("merged-fix", &merged, "merged"), false);
        assert!(done.removed, "{done:?}");
        assert!(done.forget);
        assert!(!merged.exists(), "and is gone from disk");
        assert!(
            !fx.branches().contains(&"merged-fix".to_string()),
            "a squash-merged branch is deleted because GitHub says it merged"
        );
        assert_eq!(done.branch, Some("deleted"));

        let again = fx.cleanup(&task("merged-fix", &merged, "merged"), false);
        assert_eq!((again.removed, again.why.as_deref(), again.forget), (true, Some("already gone"), true));
    }

    #[test]
    fn a_worktree_with_work_left_in_it_is_kept() {
        let fx = fixture();
        let dirty = fx.make("dirty-fix");
        std::fs::write(dirty.join("unsaved.txt"), "only copy").unwrap();
        let kept = fx.cleanup(&task("dirty-fix", &dirty, "merged"), false);
        assert!(!kept.removed);
        assert_eq!(kept.why.as_deref(), Some("1 uncommitted change(s) left in it"), "and says why");
        assert!(dirty.join("unsaved.txt").exists(), "with the work still there");
    }

    #[test]
    fn a_closed_prs_worktree_is_removed_too_but_its_unmerged_branch_is_kept() {
        let fx = fixture();
        let closed = fx.make("closed-fix");
        let dropped = fx.cleanup(&task("closed-fix", &closed, "closed"), false);
        assert!(dropped.removed);
        assert_eq!(dropped.branch, Some("kept"));
        assert!(fx.branches().contains(&"closed-fix".to_string()));
    }

    #[test]
    fn cleanup_never_removes_a_main_checkout() {
        let fx = fixture();
        fx.make("some-fix");
        let borrowed = fx.cleanup(&task("main", &fx.repo, "merged"), false);
        assert_eq!(borrowed.why.as_deref(), Some("it is the repo's main checkout"));
        assert!(!borrowed.removed);
        assert!(borrowed.forget, "the task only stops naming it");
        assert_eq!(
            std::fs::read_to_string(fx.repo.join("wip.txt")).unwrap(),
            "mine",
            "and the main checkout's uncommitted work is untouched"
        );
        assert!(fx.branches().contains(&"main".to_string()), "with its branch still there");

        let elsewhere = fx.tmp.join("not-a-worktree");
        std::fs::create_dir(&elsewhere).unwrap();
        let refused = fx.cleanup(&task("evil", &elsewhere, "merged"), false);
        assert_eq!(refused.why.as_deref(), Some("not a linked worktree of its checkout"));
        assert!(!refused.removed && !refused.forget && elsewhere.exists());
    }

    #[test]
    fn a_dry_run_removes_nothing() {
        let fx = fixture();
        let clean = fx.make("clean-fix");
        let would = fx.cleanup(&task("clean-fix", &clean, "merged"), true);
        assert_eq!((would.removed, would.would, would.why.as_deref()), (false, true, Some("would remove")));
        assert!(clean.exists());
        assert!(fx.branches().contains(&"clean-fix".to_string()));
    }

    #[test]
    fn a_task_whose_repo_has_no_checkout_says_why() {
        let fx = fixture();
        let wt = fx.make("lost-fix");
        let nowhere = cleanup_in(&Repos::default(), &task("lost-fix", &wt, "merged"), false, None).unwrap();
        assert!(!nowhere.removed);
        assert_eq!(
            nowhere.why.as_deref(),
            Some(
                "no checkout is configured for o/demo. Choose it on the board, or run `skbd config checkout o/demo <dir>`"
            )
        );
        let beside = Repos { repos_dir: Some(fx.tmp.clone()), ..Repos::default() };
        assert_eq!(checkout_for_in(&beside, Some("o/demo")).dir, Some(fx.repo.clone()));
        assert!(matches!(
            checkout_for_in(&beside, Some("o/absent")).problem,
            Some(Error::NoCheckout { slug, looked_at: Some(_) }) if slug == "o/absent"
        ));
        assert_eq!(
            checkout_for_in(&beside, Some("o/absent")).problem.map(|problem| problem.to_string()),
            Some(format!(
                "no checkout of o/absent at {}. Choose it on the board, or run `skbd config checkout o/absent <dir>`",
                fx.tmp.join("absent").display()
            ))
        );
        assert_eq!(
            checkout_of_in(&beside, Some(&Front::default())).problem.map(|problem| problem.to_string()).as_deref(),
            Some("this task names no repo. Set github.defaultRepo with `skbd config set`")
        );
        let launched = Front { repos: vec!["o/demo".into()], ..Front::default() };
        assert_eq!(checkout_of_in(&beside, Some(&launched)).slug.as_deref(), Some("o/demo"));
    }

    #[test]
    fn a_worktree_that_lacks_its_prs_newest_commit_is_behind() {
        let fx = fixture();
        let wt = fx.make("late-fix");
        let head = |at: String| [Head { pr: "github:o/demo#7".into(), branch: "late-fix".into(), last_commit_at: at }];
        let elsewhere = "2099-01-01T00:00:00Z".to_string();
        assert_eq!(behind(&wt, &head(head_at(&wt))), None, "the PR's last commit is its own");
        assert_eq!(
            behind(&wt, &head(elsewhere.clone())),
            None,
            "a head on no remote was rewritten here, not left behind"
        );

        let remote = fx.tmp.join("late.git");
        sh(&fx.tmp, &["init", "-q", "--bare", &text(&remote)]);
        sh(&wt, &["remote", "add", "spare", &text(&remote)]);
        sh(&wt, &["push", "-q", "-u", "spare", "late-fix"]);
        assert_eq!(behind(&wt, &head(head_at(&wt))), None);
        let lacks = behind(&wt, &head(elsewhere.clone()));
        assert_eq!(lacks, Some(("github:o/demo#7".to_string(), elsewhere.clone())), "pushed, and the PR moved on");
        let other = [Head { branch: "another".into(), ..head(elsewhere)[0].clone() }];
        assert_eq!(behind(&wt, &other), None, "a PR on another branch says nothing of this worktree");
        let before = head("2020-01-01T00:00:00Z".to_string());
        assert_eq!(behind(&wt, &before), None, "a rebase pushed from here is newer than what the record holds");
    }

    #[test]
    fn uncommitted_and_unpushed_work_in_a_worktree_is_local_work() {
        let fx = fixture();
        let dirty = fx.make("dirty-fix");
        std::fs::write(dirty.join("unsaved.txt"), "only copy").unwrap();
        assert_eq!(local_work(&dirty, true, &[]).as_deref(), Some("1 uncommitted change(s) in its worktree"));

        let unpushed = fx.make("unpushed-fix");
        let on_no_remote = Some("commits in its worktree that are on no remote");
        assert_eq!(local_work(&unpushed, true, &[]).as_deref(), on_no_remote, "so is a commit no remote holds");
        assert_eq!(local_work(&unpushed, false, &[]), None, "unless the branch is not yours to push");

        // Pushed by another tool: no remote ref here, but the PR's last commit is this one.
        assert_eq!(local_work(&unpushed, true, &[head_at(&unpushed)]), None, "or its head commit is the one on the PR");
        assert_eq!(
            local_work(&unpushed, true, &["2020-01-01T00:00:00Z".to_string()]).as_deref(),
            on_no_remote,
            "a PR whose last commit is another one does not clear it"
        );

        // A bare remote the branch tracks: clean once pushed, ahead after another commit.
        let remote = fx.tmp.join("remote.git");
        sh(&fx.tmp, &["init", "-q", "--bare", &text(&remote)]);
        sh(&unpushed, &["remote", "add", "spare", &text(&remote)]);
        sh(&unpushed, &["push", "-q", "-u", "spare", "unpushed-fix"]);
        assert_eq!(local_work(&unpushed, true, &[]), None, "a pushed branch has no local work");
        std::fs::write(unpushed.join("more.txt"), "more").unwrap();
        sh(&unpushed, &["add", "."]);
        sh(&unpushed, &["commit", "-q", "-m", "more"]);
        assert_eq!(
            local_work(&unpushed, true, &[]).as_deref(),
            Some("1 unpushed commit(s) in its worktree"),
            "a commit ahead of its upstream is local work"
        );
        assert_eq!(local_work(&unpushed, true, &[head_at(&unpushed)]), None, "unless the PR already has that commit");
        // Pushed to a branch it does not track, as a worktree cut from the default branch is.
        sh(&unpushed, &["push", "-q", "spare", "HEAD:refs/heads/its-pr"]);
        assert_eq!(local_work(&unpushed, true, &[]), None, "a commit some remote branch holds is pushed");
        assert_eq!(local_work(&fx.tmp.join("nowhere"), true, &[]), None, "a worktree that is gone has none");
    }

    #[test]
    fn local_work_is_remembered_for_a_minute() {
        let fx = fixture();
        let wt = fx.make("seen-fix");
        let store = Store::at(fx.tmp.join("store"));
        let asks = [Ask { dir: text(&wt), pushes: true, ..Ask::default() }];
        let first = local_work_of_at(&store, &asks, 1_000);
        assert_eq!(first[&asks[0].dir].as_deref(), Some("commits in its worktree that are on no remote"));
        assert!(store.dir.join("cache").join("worktrees.json").exists());

        std::fs::write(wt.join("unsaved.txt"), "new").unwrap();
        assert_eq!(local_work_of_at(&store, &asks, 1_000 + STATE_TTL_MS - 1), first, "a fresh answer is reused");
        forget(&store.dir, "/nowhere/else");
        assert_eq!(local_work_of_at(&store, &asks, 1_001), first, "forgetting another worktree changes nothing");
        let later = local_work_of_at(&store, &asks, 1_000 + STATE_TTL_MS);
        assert_eq!(later[&asks[0].dir].as_deref(), Some("1 uncommitted change(s) in its worktree"));

        // A worktree that is forgotten is read again at once.
        std::fs::remove_file(wt.join("unsaved.txt")).unwrap();
        forget(&store.dir, &asks[0].dir);
        assert_eq!(local_work_of_at(&store, &asks, 1_001 + STATE_TTL_MS), first);
    }

    #[test]
    fn only_finished_tasks_with_a_worktree_are_candidates() {
        let done = Record {
            id: "t-c".into(),
            front: Some(Front { id: "t-x".into(), status: "done".into(), ..Front::default() }),
            ..Record::default()
        };
        let records = [task("a", Path::new("/x"), "merged"), task("b", Path::new("/y"), "open"), done];
        let ids: Vec<&str> = finished(&records).iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["t-a"]);
    }

    #[test]
    fn a_task_can_have_a_worktree_in_each_of_several_repos() {
        let fx = fixture();
        let other = fx.tmp.join("other-repo");
        init(&other);
        let repos = checkouts(&[("o/demo", &fx.repo), ("o/other", &other)]);
        let trees = [
            Tree { repo: Some("o/demo".into()), path: text(&fx.tmp.join("both-demo")) },
            Tree { repo: Some("o/other".into()), path: text(&fx.tmp.join("both-other")) },
        ];
        sh(&fx.repo, &["worktree", "add", "-q", "-b", "skbd/both", &trees[0].path, "main"]);
        sh(&other, &["worktree", "add", "-q", "-b", "skbd/both", &trees[1].path, "main"]);
        let front = Front {
            id: "t-x".into(),
            status: "done".into(),
            branch: Some("skbd/both".into()),
            worktree: Some(trees[0].path.clone()),
            worktrees: trees.iter().map(|t| serde_json::to_value(t).unwrap()).collect(),
            repos: vec!["o/demo".into(), "o/other".into()],
            ..Front::default()
        };
        let both = Record { id: "t-both".into(), front: Some(front), ..Record::default() };

        assert_eq!(trees_of(both.front.as_ref()), trees, "each of its worktrees is one to clean");
        let single = Front { worktree: Some("/x".into()), ..Front::default() };
        assert_eq!(
            trees_of(Some(&single)),
            [Tree { path: "/x".into(), repo: None }],
            "a task with only the one has just that"
        );

        let cleaned: Vec<bool> =
            trees.iter().map(|tree| cleanup_in(&repos, &both, false, Some(tree)).unwrap().removed).collect();
        assert_eq!(cleaned, [true, true], "both are removed, each from its own repo");
        assert!(trees.iter().all(|t| !Path::new(&t.path).exists()));
        assert!(!fx.branches().contains(&"skbd/both".to_string()), "and the branch goes from both");
        assert!(!branches(&other).contains(&"skbd/both".to_string()));
    }

    #[test]
    fn a_sweep_cleans_finished_tasks_and_forgets_their_worktrees() {
        let fx = fixture();
        let store = Store::at(fx.tmp.join("store"));
        let merged = fx.make("merged-fix");
        let open = fx.make("open-fix");
        let dirty = fx.make("dirty-fix");
        std::fs::write(dirty.join("unsaved.txt"), "only copy").unwrap();
        for (name, wt, state) in
            [("merged-fix", &merged, "merged"), ("open-fix", &open, "open"), ("dirty-fix", &dirty, "merged")]
        {
            let rec = task(name, wt, state);
            store.write(&rec.id, rec.front.as_ref().unwrap(), "notes\n").unwrap();
        }

        let dry = sweep_in(&fx.repos, &store, true).unwrap();
        assert_eq!(dry.iter().filter(|r| r.would).count(), 1);
        assert!(merged.exists());
        assert!(store.read("t-merged-fix").unwrap().front.unwrap().worktree.is_some());

        let mut swept = sweep_in(&fx.repos, &store, false).unwrap();
        swept.sort_by(|a, b| a.id.cmp(&b.id));
        let told: Vec<(&str, bool)> = swept.iter().map(|r| (r.id.as_str(), r.removed)).collect();
        assert_eq!(told, [("t-dirty-fix", false), ("t-merged-fix", true)]);
        assert!(!merged.exists() && open.exists() && dirty.exists());
        let after = store.read("t-merged-fix").unwrap();
        assert_eq!(after.front.unwrap().worktree, None);
        assert_eq!(after.body.trim_start(), "notes\n");
        assert!(store.read("t-dirty-fix").unwrap().front.unwrap().worktree.is_some());
    }

    #[test]
    fn a_worktree_an_unfinished_task_also_works_in_is_kept() {
        let fx = fixture();
        let store = Store::at(fx.tmp.join("store"));
        let shared = fx.make("shared-fix");
        for (id, state) in [("issue", "merged"), ("pr", "open")] {
            let rec = Record { id: format!("t-{id}"), ..task("shared-fix", &shared, state) };
            store.write(&rec.id, rec.front.as_ref().unwrap(), "").unwrap();
        }
        let swept = sweep_in(&fx.repos, &store, false).unwrap();
        assert_eq!(swept.len(), 1);
        assert_eq!((swept[0].removed, swept[0].why.as_deref()), (false, Some("t-pr still works in it")));
        assert!(shared.exists());
        assert_eq!(store.read("t-issue").unwrap().front.unwrap().worktree, None, "the finished task lets go of it");
        assert_eq!(store.read("t-pr").unwrap().front.unwrap().worktree, Some(text(&shared)));
    }

    /// A bare repo standing in for `origin`, holding what the checkout has.
    fn with_origin(fx: &Fixture) -> PathBuf {
        let origin = fx.tmp.join("origin.git");
        sh(&fx.tmp, &["clone", "-q", "--bare", &text(&fx.repo), &text(&origin)]);
        sh(&fx.repo, &["remote", "add", "origin", &text(&origin)]);
        sh(&fx.repo, &["fetch", "-q", "origin"]);
        origin
    }

    /// A commit that only `origin` holds, under the ref given. Returns its id.
    fn pushed(fx: &Fixture, file: &str, to: &str) -> String {
        sh(&fx.repo, &["checkout", "-q", "-b", "scratch", "main"]);
        std::fs::write(fx.repo.join(file), file).unwrap();
        sh(&fx.repo, &["add", file]);
        sh(&fx.repo, &["commit", "-q", "-m", file]);
        let id = sh(&fx.repo, &["rev-parse", "HEAD"]).trim().to_string();
        sh(&fx.repo, &["push", "-q", "origin", &format!("scratch:{to}")]);
        sh(&fx.repo, &["checkout", "-q", "main"]);
        sh(&fx.repo, &["branch", "-q", "-D", "scratch"]);
        id
    }

    fn pr(number: u64, more: Value) -> Value {
        let mut pr = serde_json::json!({
            "ref": format!("github:o/demo#{number}"),
            "kind": "pr",
            "state": "open",
            "url": format!("https://github.com/o/demo/pull/{number}"),
        });
        pr.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        pr
    }

    fn front(value: Value) -> Front {
        serde_json::from_value(value).unwrap()
    }

    fn holding(refs: Value) -> Front {
        front(serde_json::json!({ "refs": refs }))
    }

    impl Fixture {
        fn root(&self) -> PathBuf {
            self.tmp.join("wts").join("demo")
        }

        fn plan(&self, front: &Front, url: Option<&str>) -> Plan {
            let target = target_of(front, "o/demo", url).unwrap();
            plan(front, "o/demo", &self.repo, &self.root(), target, &standing(&self.repo).unwrap())
        }
    }

    fn head(dir: &Path) -> String {
        sh(dir, &["rev-parse", "HEAD"]).trim().to_string()
    }

    #[test]
    fn what_a_task_works_on_is_read_from_its_refs() {
        use serde_json::json;
        let mine = pr(5, json!({ "headRefName": "feat/mine" }));
        let theirs = pr(7, json!({ "headRefName": "patch-1", "theirs": true }));
        let locked = pr(8, json!({ "headRefName": "locked", "readOnly": true }));
        let issue = |n: u64| json!({ "ref": format!("github:o/demo#{n}"), "kind": "issue", "state": "open" });
        let of = |refs: Value, url: Option<&str>| target_of(&holding(refs), "o/demo", url);
        let track = Target::Track { branch: "feat/mine".into() };

        assert_eq!(of(json!([mine]), None), Some(track.clone()), "your open PR is worked on its own branch");
        assert_eq!(of(json!([theirs]), None), Some(Target::Pull { number: 7 }), "somebody else's is read at its head");
        assert_eq!(of(json!([locked]), None), Some(Target::Pull { number: 8 }), "and so is one that takes no push");
        assert_eq!(of(json!([theirs, mine]), None), Some(track), "your PR comes before another's");
        assert_eq!(
            of(json!([mine, theirs]), Some("https://github.com/o/demo/pull/7/files")),
            Some(Target::Pull { number: 7 }),
            "the PR a link names comes before both"
        );
        assert_eq!(
            of(json!([issue(3)]), Some("https://github.com/o/demo/pull/9")),
            Some(Target::Pull { number: 9 }),
            "a PR the task does not hold yet is read at its head"
        );
        let odd = pr(6, json!({ "headRefName": "--upload-pack=x" }));
        assert_eq!(
            of(json!([odd]), None),
            Some(Target::Pull { number: 6 }),
            "a head that is no branch name is never one"
        );

        let closed = pr(5, json!({ "headRefName": "feat/mine", "state": "merged" }));
        assert_eq!(
            of(json!([issue(12), issue(4), closed]), None),
            Some(Target::Cut { branch: "fix/issue-4".into() }),
            "with no open PR an issue job works on fix/issue-<N>, for the lowest issue"
        );
        let launched = front(json!({ "branch": "skbd/tidy", "repos": ["o/demo"] }));
        assert_eq!(
            target_of(&launched, "o/demo", None),
            Some(Target::Cut { branch: "skbd/tidy".into() }),
            "and a task that was given a branch works on it"
        );
        assert_eq!(of(json!([issue(4)]), None).map(|t| t.dir_name()).as_deref(), Some("fix-issue-4"));
        assert_eq!(Target::Pull { number: 7 }.dir_name(), "pr-7");
        assert_eq!(target_of(&holding(json!([issue(4)])), "o/other", None), None, "another repo's refs do not count");
        let ticket = json!({ "ref": "linear:NXC-9", "kind": "issue" });
        assert_eq!(of(json!([ticket]), None), None, "a task with only a ticket names nothing to work on");
    }

    #[test]
    fn a_worktree_that_has_the_branch_checked_out_is_reused() {
        let fx = fixture();
        let wt = fx.make("feat-mine");
        let front = holding(serde_json::json!([pr(5, serde_json::json!({ "headRefName": "feat-mine" }))]));
        let found = fx.plan(&front, None);
        assert_eq!((found.how, &found.path), (How::Adopted, &wt));
        let before = head(&wt);
        // The repo has no origin, so this would fail if it fetched or made anything.
        let used = ensure_pinned(&found, None).unwrap();
        assert_eq!(used, Provision { worktree: wt.clone(), reused: true });
        assert_eq!(head(&wt), before, "the branch is not moved");
        assert!(!fx.root().exists(), "and no second worktree is made");
        assert_eq!(found.says_pinned(None), format!("uses {}, which has feat-mine checked out", wt.display()));
    }

    #[test]
    fn the_main_checkout_is_reused_when_it_has_the_branch_checked_out() {
        let fx = fixture();
        sh(&fx.repo, &["checkout", "-q", "-b", "feat-mine"]);
        let front = holding(serde_json::json!([pr(5, serde_json::json!({ "headRefName": "feat-mine" }))]));
        let found = fx.plan(&front, None);
        assert_eq!((found.how, &found.path), (How::Adopted, &fx.repo));
        assert!(ensure_pinned(&found, None).unwrap().reused);
        assert_eq!(sh(&fx.repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "feat-mine");
        assert_eq!(std::fs::read_to_string(fx.repo.join("wip.txt")).unwrap(), "mine");
        assert_eq!(linked_worktrees(&fx.repo).unwrap(), Vec::<PathBuf>::new(), "nothing is made beside it");
    }

    #[test]
    fn a_worktree_on_the_prs_branch_wins_over_the_one_the_task_records() {
        let fx = fixture();
        let own = fx.make("fix-issue-4");
        let refs = serde_json::json!([pr(5, serde_json::json!({ "headRefName": "feat-mine" }))]);
        let with = |worktree: &Path| front(serde_json::json!({ "refs": refs, "worktree": text(worktree) }));

        // With no worktree on the PR's branch the task's own is used, and is known to be on another.
        let kept = fx.plan(&with(&own), None);
        assert_eq!((kept.how, &kept.path), (How::Astray, &own));
        assert!(ensure_pinned(&kept, None).unwrap().reused);
        assert!(kept.serves("fix") && kept.serves("ask"));
        assert!(!kept.serves("review"), "a review there would read another branch's code");
        let mut noted = with(&own);
        record(&mut noted, "o/demo", &kept);
        assert_eq!(noted, with(&own), "and the record is left as it is");

        // A PR stacked on the task's branch has its own worktree, which is where a job on it runs.
        let head = paths::real(fx.make("feat-mine"));
        let found = fx.plan(&with(&own), None);
        assert_eq!((found.how, &found.path), (How::Adopted, &head));
        assert!(found.serves("review"));
        let both =
            serde_json::json!([{ "repo": "o/demo", "path": text(&own) }, { "repo": "o/demo", "path": text(&head) }]);
        let listed = front(serde_json::json!({ "refs": refs, "worktree": text(&own), "worktrees": both }));
        let again = fx.plan(&listed, None);
        assert_eq!((again.how, &again.path), (How::Recorded, &head), "once recorded it is the task's");

        // A task on its own branch keeps its own worktree.
        let on_own = front(serde_json::json!({ "branch": "fix-issue-4", "worktree": text(&own) }));
        let kept = fx.plan(&on_own, None);
        assert_eq!((kept.how, &kept.path), (How::Recorded, &own));
        assert_eq!(kept.says_pinned(None), format!("uses the task's worktree at {}", own.display()));

        let lost = fx.plan(&with(&fx.tmp.join("deleted")), None);
        assert_eq!(lost.how, How::Adopted, "a recorded worktree whose directory is gone gives way");
    }

    #[test]
    fn your_own_pr_gets_a_worktree_on_its_branch_tracking_origin() {
        let fx = fixture();
        with_origin(&fx);
        let tip = pushed(&fx, "mine.txt", "refs/heads/feat/mine");
        let front = holding(serde_json::json!([pr(5, serde_json::json!({ "headRefName": "feat/mine" }))]));
        let planned = fx.plan(&front, None);
        assert_eq!((planned.how, &planned.path), (How::Make, &fx.root().join("feat-mine")));
        assert_eq!(
            planned.says_pinned(None),
            format!("would make worktree {} on feat/mine, tracking the remote that has it", planned.path.display())
        );
        assert!(!planned.path.exists(), "a plan makes nothing");

        let made = ensure_pinned(&planned, None).unwrap();
        assert_eq!(made, Provision { worktree: planned.path.clone(), reused: false });
        let wt = &planned.path;
        assert_eq!(branch_in(wt).as_deref(), Some("feat/mine"));
        assert_eq!(head(wt), tip, "at the head origin has, which was fetched first");
        assert_eq!(sh(wt, &["rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "origin/feat/mine");
        assert_eq!(sh(&fx.repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "main", "the checkout did not move");

        let again = fx.plan(&front, None);
        assert_eq!((again.how, again.path), (How::Adopted, paths::canonical(wt).unwrap()), "a second job reuses it");
    }

    #[test]
    fn your_own_pr_from_a_fork_tracks_the_fork() {
        let fx = fixture();
        with_origin(&fx);
        let fork = fx.tmp.join("fork.git");
        sh(&fx.tmp, &["clone", "-q", "--bare", &text(&fx.repo), &text(&fork)]);
        sh(&fx.repo, &["remote", "add", "fork", &text(&fork)]);
        // The branch is on the fork alone.
        sh(&fx.repo, &["checkout", "-q", "-b", "scratch", "main"]);
        std::fs::write(fx.repo.join("forked.txt"), "forked").unwrap();
        sh(&fx.repo, &["add", "forked.txt"]);
        sh(&fx.repo, &["commit", "-q", "-m", "forked"]);
        let tip = sh(&fx.repo, &["rev-parse", "HEAD"]).trim().to_string();
        sh(&fx.repo, &["push", "-q", "fork", "scratch:refs/heads/feat/forked"]);
        sh(&fx.repo, &["checkout", "-q", "main"]);
        sh(&fx.repo, &["branch", "-q", "-D", "scratch"]);

        let front = holding(serde_json::json!([pr(6, serde_json::json!({ "headRefName": "feat/forked" }))]));
        let planned = fx.plan(&front, None);
        ensure_pinned(&planned, None).unwrap();
        let wt = &planned.path;
        assert_eq!(head(wt), tip);
        assert_eq!(sh(wt, &["rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "fork/feat/forked");
    }

    #[test]
    fn a_community_pr_gets_a_detached_worktree_at_its_head() {
        let fx = fixture();
        std::fs::create_dir(fx.repo.join("node_modules")).unwrap();
        with_origin(&fx);
        let tip = pushed(&fx, "theirs.txt", "refs/pull/7/head");
        let front =
            holding(serde_json::json!([pr(7, serde_json::json!({ "headRefName": "patch-1", "theirs": true }))]));
        let planned = fx.plan(&front, None);
        assert_eq!((planned.how, &planned.path), (How::Make, &fx.root().join("pr-7")));
        assert_eq!(
            planned.says_pinned(None),
            format!("would make worktree {}, detached at the head of pull request #7", planned.path.display())
        );

        ensure_pinned(&planned, None).unwrap();
        let wt = &planned.path;
        assert_eq!(head(wt), tip, "at the head of the PR");
        assert_eq!(branch_in(wt), None, "on no branch");
        assert!(!fx.branches().iter().any(|b| b == "patch-1"), "and no branch of theirs is made here");
        assert!(!wt.join("node_modules").exists(), "a stranger's code gets none of the checkout's node_modules");

        let mut noted = front.clone();
        record(&mut noted, "o/demo", &planned);
        assert_eq!((noted.worktree.as_deref(), noted.branch.as_deref()), (Some(text(wt).as_str()), None));
        let again = fx.plan(&front, None);
        assert_eq!((again.how, &again.path), (How::Adopted, wt), "a task that lost its record finds it again");
        assert_eq!(fx.plan(&noted, None).how, How::Recorded);

        let done = Record {
            id: "t-theirs".into(),
            front: Some(Front { status: "dismissed".into(), ..noted }),
            ..Record::default()
        };
        let cleaned = fx.cleanup(&done, false);
        assert!(cleaned.removed && cleaned.branch.is_none(), "{cleaned:?}");
        assert!(!wt.exists(), "and it is removed when the task is done");
    }

    #[test]
    fn an_issue_job_branches_from_the_base_and_never_from_head() {
        let fx = fixture();
        std::fs::create_dir(fx.repo.join("node_modules")).unwrap();
        sh(&fx.repo, &["checkout", "-q", "-b", "somebody-elses-branch"]);
        std::fs::write(fx.repo.join("b.txt"), "not for the pr").unwrap();
        sh(&fx.repo, &["add", "b.txt"]);
        sh(&fx.repo, &["commit", "-q", "-m", "local only"]);
        with_origin(&fx);

        let issue = serde_json::json!({ "ref": "github:o/demo#7", "kind": "issue", "state": "open" });
        let mut front = holding(serde_json::json!([issue]));
        let planned = fx.plan(&front, None);
        let issue_wt = fx.root().join("fix-issue-7");
        assert_eq!((planned.how, &planned.path), (How::Make, &issue_wt));
        assert_eq!(
            planned.says_pinned(Some("origin/main")),
            format!("would make worktree {} on fix/issue-7, cut from origin/main", issue_wt.display())
        );
        let made = ensure_pinned(&planned, Some("origin/main")).unwrap();
        assert!(issue_wt.exists() && !made.reused, "a worktree is made for the issue");
        assert_eq!(branch_in(&issue_wt).as_deref(), Some("fix/issue-7"), "on its own branch");
        let tracked = try_git(&issue_wt, &["config", "--get", "branch.fix/issue-7.merge"]).unwrap();
        assert_eq!(tracked.trim(), "refs/heads/fix/issue-7", "which tracks its own branch on origin, not its base");
        assert_eq!(local_work(&issue_wt, true, &[]), None, "and holds no local work before its first commit");
        assert!(!issue_wt.join("b.txt").exists(), "cut from the base, not from whatever the checkout is on");
        assert!(is_link(&issue_wt.join("node_modules")), "with node_modules linked in");
        assert_eq!(
            sh(&fx.repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "somebody-elses-branch",
            "the checkout itself did not move"
        );
        assert_eq!(std::fs::read_to_string(fx.repo.join("wip.txt")).unwrap(), "mine");

        record(&mut front, "o/demo", &planned);
        assert_eq!(
            (front.worktree.as_deref(), front.branch.as_deref()),
            (Some(text(&issue_wt).as_str()), Some("fix/issue-7")),
            "the task records where it works"
        );
        let again = fx.plan(&front, None);
        assert_eq!(again.how, How::Recorded, "a second launch reuses the worktree");
        assert!(ensure_pinned(&again, Some("origin/main")).unwrap().reused);

        // A directory in the way is never taken over.
        let other = holding(serde_json::json!([{ "ref": "github:o/demo#8", "kind": "issue", "state": "open" }]));
        let blocked = fx.plan(&other, None);
        std::fs::create_dir_all(&blocked.path).unwrap();
        let in_the_way = ensure_pinned(&blocked, Some("origin/main")).unwrap_err();
        assert!(matches!(&in_the_way, Error::InTheWay(dir) if *dir == blocked.path));
        assert_eq!(
            in_the_way.to_string(),
            format!("{} exists and is not a worktree of this task", blocked.path.display())
        );

        // A branch left by a worktree that was deleted by hand is checked out again as it is.
        std::fs::write(issue_wt.join("fix.txt"), "fix").unwrap();
        sh(&issue_wt, &["add", "fix.txt"]);
        sh(&issue_wt, &["commit", "-q", "-m", "fix"]);
        std::fs::remove_dir_all(&issue_wt).unwrap();
        let remade = fx.plan(&holding(serde_json::json!([issue])), None);
        assert_eq!(remade.how, How::Make);
        ensure_pinned(&remade, Some("origin/main")).unwrap();
        assert!(issue_wt.join("fix.txt").exists(), "with the commits it had");

        // With no remote HEAD recorded, the remote's main is found before its master.
        // A git that records it at each fetch has by now, and one that does not has nothing to forget.
        let _ = try_git(&fx.repo, &["symbolic-ref", "-d", "refs/remotes/origin/HEAD"]);
        assert_eq!(base_of_pinned(&fx.repo, None), "origin/main");
        sh(&fx.repo, &["update-ref", "refs/remotes/origin/master", "HEAD"]);
        assert_eq!(base_of_pinned(&fx.repo, None), "origin/main");
        sh(&fx.repo, &["update-ref", "-d", "refs/remotes/origin/main"]);
        assert_eq!(base_of_pinned(&fx.repo, None), "origin/master");
        sh(&fx.repo, &["update-ref", "-d", "refs/remotes/origin/master"]);
        assert_eq!(base_of_pinned(&fx.repo, None), "main", "a checkout with no remote branch uses its own");
        // What the remote calls its HEAD wins over both names.
        sh(&fx.repo, &["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
        sh(&fx.repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        assert_eq!(base_of_pinned(&fx.repo, None), "origin/trunk");
        assert_eq!(base_of_pinned(&fx.repo, Some("origin/next")), "origin/next");
        assert_eq!(linked_worktrees(&fx.repo).unwrap(), [paths::canonical(&issue_wt).unwrap()]);
    }

    #[test]
    fn each_repo_is_cut_from_its_own_pinned_ref_and_one_with_none_is_detected() {
        let fx = fixture();
        with_origin(&fx);
        let pins = serde_json::json!({
            "o/one": { "path": "/one", "baseRef": "origin/next" },
            "o/two": { "path": "/two", "baseRef": "origin/release" },
            "o/blank": { "path": "/blank", "baseRef": "" },
            "o/four": { "path": "/four" },
        });
        let repos = Repos { checkouts: serde_json::from_value(pins).unwrap(), ..Repos::default() };
        assert_eq!(repos.named("O/Four").map(|named| named.path.as_path()), Some(Path::new("/four")));
        assert_eq!(repos.base_ref("o/four"), None);
        let base = |slug: &str| base_of_pinned(&fx.repo, repos.base_ref(slug));
        assert_eq!(base("o/one"), "origin/next");
        assert_eq!(base("O/Two"), "origin/release", "a repo is found whatever case it is written in");
        let detected = base_of_pinned(&fx.repo, None);
        assert_eq!(repos.base_ref("o/three"), None);
        assert_eq!(base("o/three"), detected, "a repo with no entry uses what its remote has");
        assert_eq!(base("o/blank"), detected, "an empty entry pins nothing");
    }

    #[test]
    fn a_fetch_that_fails_is_the_error_and_nothing_is_made() {
        let fx = fixture();
        let theirs = holding(serde_json::json!([pr(7, serde_json::json!({ "theirs": true }))]));
        let offline = ensure_pinned(&fx.plan(&theirs, None), None).unwrap_err();
        assert!(matches!(offline, Error::Fetch(_)));
        let said = offline.to_string();
        assert!(said.starts_with("git fetch failed: "), "a repo with no origin says so: {said}");

        with_origin(&fx);
        let planned = fx.plan(&theirs, None);
        let missing = ensure_pinned(&planned, None).unwrap_err();
        assert!(matches!(missing, Error::Fetch(_)), "and so does a PR origin does not have");
        let mine = holding(serde_json::json!([pr(5, serde_json::json!({ "headRefName": "never-pushed" }))]));
        let unpushed = ensure_pinned(&fx.plan(&mine, None), None).unwrap_err();
        assert!(matches!(unpushed, Error::Fetch(_)), "or a branch it does not have");
        assert!(!fx.root().exists(), "no worktree is made in either case");
        assert_eq!(linked_worktrees(&fx.repo).unwrap(), Vec::<PathBuf>::new());
        assert!(!fx.branches().iter().any(|b| b == "never-pushed"));
    }

    #[test]
    fn a_new_worktree_joins_the_others_of_a_task_that_spans_repos() {
        let fx = fixture();
        let old = fx.tmp.join("deleted");
        let mut front = front(serde_json::json!({
            "branch": "skbd/both",
            "worktree": text(&old),
            "worktrees": [{ "repo": "o/demo", "path": text(&old) }, { "repo": "o/other", "path": "/elsewhere" }],
        }));
        let made = Plan {
            slug: "o/demo".into(),
            checkout: fx.repo.clone(),
            target: Target::Cut { branch: "skbd/both".into() },
            path: fx.tmp.join("wts").join("skbd-both"),
            how: How::Make,
        };
        record(&mut front, "o/demo", &made);
        let trees: Vec<(Option<String>, String)> =
            trees_of(Some(&front)).into_iter().map(|t| (t.repo, t.path)).collect();
        assert_eq!(
            trees,
            [(Some("o/other".to_string()), "/elsewhere".to_string()), (Some("o/demo".to_string()), text(&made.path))],
            "the path that is gone gives way in its own repo only"
        );
        assert_eq!(front.worktree, Some(text(&made.path)));
    }
}

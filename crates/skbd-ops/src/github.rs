//! The operations that write to GitHub, each through one narrow `gh` call.

use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use skbd_config::config;
use skbd_config::paths;
use skbd_store::model::Ref;
use skbd_store::refs;
use skbd_store::store;

use crate::{GITHUB_REF, Ops, Result, Task, clip, github_ref, strip_github};

static SHA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").unwrap());
static RUN_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+$").unwrap());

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

/// What one run of a program said and how it ended.
struct Done {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Run `gh`, or whatever the `github.bin` setting names. A program that
/// cannot be started reads as a run that failed and said nothing.
fn gh(args: &[&str]) -> Done {
    let bin = config::text("github.bin").unwrap_or_else(|| "gh".to_string());
    let ran = Command::new(paths::program(&bin)).args(args).env_remove("LINEAR_TOKEN").stdin(Stdio::null()).output();
    match ran {
        Ok(out) => Done {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Err(_) => Done { ok: false, stdout: String::new(), stderr: String::new() },
    }
}

/// What a failed command said. secreq's own progress lines come first on
/// stderr and say nothing about the failure, so they are left out.
fn why_failed(done: &Done, fallback: &str) -> String {
    let said = |text: &str| {
        text.split('\n').filter(|line| !line.starts_with("[secreq ")).collect::<Vec<_>>().join("\n").trim().to_string()
    };
    [said(&done.stderr), said(&done.stdout)]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// Run `gh` and return what it printed, or fail saying which step it was.
fn gh_step(what: &str, args: &[&str]) -> Result<String> {
    let done = gh(args);
    if !done.ok {
        bail!("{what}: {}", why_failed(&done, "gh failed"));
    }
    Ok(done.stdout.trim().to_string())
}

/// The one ref a command acts on: the one `--pr` or `--issue` names among
/// the candidates, or the only candidate there is.
fn pick(
    candidates: Vec<Ref>,
    want: Option<&str>,
    none: impl Fn(&str) -> String,
    many: impl Fn(usize) -> String,
) -> Result<Ref> {
    let want = want.map(github_ref);
    let mut targets: Vec<Ref> = match &want {
        Some(want) => candidates.into_iter().filter(|r| refs::same_ref(&r.r#ref, want)).collect(),
        None => candidates,
    };
    if targets.is_empty() {
        bail!("{}", none(strip_github(want.as_deref().unwrap_or_default())));
    }
    if targets.len() > 1 {
        bail!("{}", many(targets.len()));
    }
    Ok(targets.remove(0))
}

/// A stored GitHub ref as its repo and its number.
fn repo_and_number(r: &Ref) -> (String, String) {
    let (repo, number) = strip_github(&r.r#ref).split_once('#').unwrap_or_default();
    (repo.to_string(), number.to_string())
}

/// Change one of a task's refs and write the task back.
fn reflect(ops: &Ops, task: &mut Task, target: &Ref, change: impl Fn(&mut Ref)) -> Result<()> {
    if let Some(held) = task.front.refs.iter_mut().find(|r| r.r#ref == target.r#ref && r.kind == target.kind) {
        change(held);
    }
    ops.save(task)?;
    Ok(())
}

/// Mark a draft PR ready for review on GitHub.
///
/// It acts only on a draft PR the task already holds, only on your own, and
/// passes `gh` the repo and number from the stored ref after checking their
/// shape. Marking a PR ready notifies its reviewers and cannot be quietly
/// taken back, which is why the board asks before calling it.
pub fn ready(ops: &Ops, id: &str, pr: Option<&str>) -> Result<Pr> {
    let mut task = ops.must_read(Some(id))?;
    let id = task.id.clone();
    let drafts: Vec<Ref> = task
        .front
        .prs()
        .filter(|r| r.state_is("draft") && !r.theirs && GITHUB_REF.is_match(&r.r#ref))
        .cloned()
        .collect();
    if drafts.is_empty() {
        bail!("{id} has no draft pull request of yours");
    }
    let target = pick(
        drafts,
        pr,
        |want| format!("{want} is not a draft of yours on {id}"),
        |n| format!("{id} has {n} drafts — say which with --pr owner/repo#N"),
    )?;

    let (repo, number) = repo_and_number(&target);
    let done = gh(&["pr", "ready", &number, "--repo", &repo]);
    if !done.ok {
        bail!("{}", why_failed(&done, "gh pr ready failed"));
    }

    // Reflect it straight away. The next sweep confirms it against GitHub.
    reflect(ops, &mut task, &target, |r| r.state = Some("open".to_string()))?;
    Ok(Pr { repo, number })
}

/// Approve the workflow runs GitHub is holding on somebody else's PR.
///
/// Approving lets the author's workflow code run, so this is only ever called
/// for one named PR, and only for the runs on the commit GitHub shows as its
/// head right now.
pub fn approve_ci(ops: &Ops, id: &str, pr: Option<&str>) -> Result<Approved> {
    let mut task = ops.must_read(Some(id))?;
    let id = task.id.clone();
    let held: Vec<Ref> = task
        .front
        .prs()
        .filter(|r| r.ci_is("approval") && r.is_open_pr() && GITHUB_REF.is_match(&r.r#ref))
        .cloned()
        .collect();
    if held.is_empty() {
        bail!("{id} has no pull request waiting for its workflow runs to be approved");
    }
    let target = pick(
        held,
        pr,
        |want| format!("{want} is not waiting for approval on {id}"),
        |n| format!("{id} has {n} held PRs — say which with --pr owner/repo#N"),
    )?;

    let (repo, number) = repo_and_number(&target);
    let (owner, name) = repo.split_once('/').unwrap_or_default();
    // The check suites name every held run. The REST run list leaves some out.
    let query = format!(
        "{{ repository(owner: \"{owner}\", name: \"{name}\") {{ pullRequest(number: {number}) {{\n    headRefOid commits(last: 1) {{ nodes {{ commit {{ checkSuites(first: 50) {{ nodes {{ conclusion app {{ slug }} workflowRun {{ databaseId }} }} }} }} }} }} }} }} }}"
    );
    let answer = gh_step(
        "reading the held runs",
        &[
            "api",
            "graphql",
            "-f",
            &format!("query={query}"),
            "--jq",
            ".data.repository.pullRequest | .headRefOid, (.commits.nodes[0].commit.checkSuites.nodes[] | select(.conclusion == \"ACTION_REQUIRED\" and .app.slug == \"github-actions\") | .workflowRun.databaseId)",
        ],
    )?;
    let mut lines = answer.split('\n').filter(|line| !line.is_empty());
    let sha = lines.next().unwrap_or_default();
    let runs: Vec<&str> = lines.collect();
    if !SHA.is_match(sha) {
        bail!("{repo}#{number} has no head commit to approve runs for");
    }
    if !runs.iter().all(|run| RUN_ID.is_match(run)) {
        bail!("{repo}#{number}: could not read its held runs");
    }
    let short = clip(sha, 7);
    if runs.is_empty() {
        // The card was out of date, so stop it asking.
        reflect(ops, &mut task, &target, |r| r.ci = Some("pending".to_string()))?;
        bail!("{repo}#{number} has no workflow run held at {short} any more");
    }
    for run in &runs {
        gh_step(
            &format!("approving run {run}"),
            &["api", "-X", "POST", &format!("repos/{repo}/actions/runs/{run}/approve")],
        )?;
    }

    // Reflect it straight away. The next sweep confirms it against GitHub.
    reflect(ops, &mut task, &target, |r| r.ci = Some("pending".to_string()))?;
    Ok(Approved { runs: runs.len(), commit: short, repo, number })
}

/// Squash-merge one of a task's PRs, with the PR's own title and body as the
/// commit message.
///
/// Only a PR the board calls ready is taken: approved, green, clean and not
/// stacked on an unmerged one. GitHub is asked again before the merge, and the
/// merge is pinned to the head commit that was checked. A PR GitHub says is
/// already merged counts as done, and the record is brought up to date.
pub fn merge(ops: &Ops, args: &Merge) -> Result<Merged> {
    let mut task = ops.must_read(Some(&args.id))?;
    let id = task.id.clone();
    let stack = ops.stack();
    let ready: Vec<Ref> =
        task.front.prs().filter(|r| store::merge_ready(r, &stack) && GITHUB_REF.is_match(&r.r#ref)).cloned().collect();
    if ready.is_empty() {
        bail!("{id} has no pull request that is approved, green and free of conflicts");
    }
    let target = pick(
        ready,
        args.pr.as_deref(),
        |want| format!("{want} is not ready to merge on {id}"),
        |n| format!("{id} has {n} PRs ready — say which with --pr owner/repo#N"),
    )?;

    let (repo, number) = repo_and_number(&target);
    let seen = gh_step(
        "reading the pull request",
        &["pr", "view", &number, "--repo", &repo, "--json", "title,body,state,reviewDecision,mergeable,headRefOid"],
    )?;
    let Ok(pr) = serde_json::from_str::<Value>(&seen) else {
        bail!("{repo}#{number}: gh answered with something that is not JSON");
    };
    let text = |key: &str| pr[key].as_str();
    let dry_run = args.dry_run;
    if text("state") == Some("MERGED") {
        if !dry_run {
            reflect(ops, &mut task, &target, |r| r.state = Some("merged".to_string()))?;
        }
        return Ok(Merged::Already { repo, number });
    }
    if text("state") != Some("OPEN") {
        bail!("{repo}#{number} is {}, not open", text("state").unwrap_or("undefined").to_lowercase());
    }
    if text("reviewDecision") != Some("APPROVED") {
        bail!("{repo}#{number} is no longer approved");
    }
    if text("mergeable") == Some("CONFLICTING") {
        bail!("{repo}#{number} has conflicts now");
    }
    let Some(head) = text("headRefOid").filter(|sha| SHA.is_match(sha)) else {
        bail!("{repo}#{number} has no head commit to merge");
    };
    let short = clip(head, 7);

    let subject = format!("{} (#{number})", text("title").unwrap_or("undefined"));
    let body = text("body").unwrap_or_default();
    if dry_run {
        return Ok(Merged::Would { repo, number, commit: short, subject, body: body.to_string() });
    }
    gh_step(
        "merging",
        &[
            "pr",
            "merge",
            &number,
            "--repo",
            &repo,
            "--squash",
            "--subject",
            &subject,
            "--body",
            body,
            "--match-head-commit",
            head,
        ],
    )?;

    // Reflect it straight away. The next sweep confirms it against GitHub.
    reflect(ops, &mut task, &target, |r| r.state = Some("merged".to_string()))?;
    Ok(Merged::Done { repo, number, commit: short })
}

/// Close a GitHub issue a task was found not reproducible for, with a comment
/// saying why.
///
/// A close with no explanation reads as a brush-off, so the comment is
/// required. It is public and permanent, and the caller is expected to have
/// shown it to a person first.
pub fn close_issue(ops: &Ops, args: &CloseIssue) -> Result<Closed> {
    let mut task = ops.must_read(Some(&args.id))?;
    let id = task.id.clone();
    let open: Vec<Ref> =
        store::unclosed(&task.front).into_iter().filter(|r| GITHUB_REF.is_match(&r.r#ref)).cloned().collect();
    if open.is_empty() {
        bail!("{id} has no open issue of yours that was found not reproducible");
    }
    let target = pick(
        open,
        args.issue.as_deref(),
        |want| format!("{want} is not an open issue to close on {id}"),
        |n| format!("{id} has {n} open issues — say which with --issue owner/repo#N"),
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
    let done = gh(&["issue", "close", &number, "--repo", &repo, "--reason", &reason, "--comment", comment]);
    if !done.ok {
        bail!("{}", why_failed(&done, "gh issue close failed"));
    }

    // Reflect it straight away. The next sweep confirms it against GitHub.
    reflect(ops, &mut task, &target, |r| r.state = Some("closed".to_string()))?;
    Ok(Closed::Done { repo, number, reason })
}

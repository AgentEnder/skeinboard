//! What the plugin does to an item, each through one narrow `gh` call on the
//! repo and number of a ref whose shape was checked.

use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use skbd_plugin_api::{Action, Done};

use crate::gh::Gh;
use crate::review;

static SHA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").expect("a valid pattern"));
static RUN_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+$").expect("a valid pattern"));
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^github:([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)#([0-9]+)$").expect("a valid pattern"));

/// What one run of `gh` said and how it ended.
pub(crate) struct Ran {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Run `gh`. A program that cannot be started reads as a run that failed and said nothing.
fn run(gh: &Gh, args: &[&str]) -> Ran {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    match gh.run(&args) {
        Ok(out) => Ran { ok: true, stdout: out.stdout, stderr: out.stderr },
        Err(err) => Ran { ok: false, stdout: err.output.stdout, stderr: err.output.stderr },
    }
}

/// What a failed command said. secreq's own progress lines come first on
/// stderr and say nothing about the failure, so they are left out.
pub(crate) fn why_failed(done: &Ran, fallback: &str) -> String {
    let said = |text: &str| {
        text.split('\n').filter(|line| !line.starts_with("[secreq ")).collect::<Vec<_>>().join("\n").trim().to_string()
    };
    [said(&done.stderr), said(&done.stdout)]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// Run `gh` and return what it printed, or fail saying which step it was.
pub(crate) fn gh_step(gh: &Gh, what: &str, args: &[&str]) -> Result<String> {
    let done = run(gh, args);
    if !done.ok {
        bail!("{what}: {}", why_failed(&done, "gh failed"));
    }
    Ok(done.stdout.trim().to_string())
}

/// The first `max` characters of a text.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn set(field: &str, to: &str) -> serde_json::Map<String, Value> {
    [(field.to_string(), Value::from(to))].into_iter().collect()
}

pub(crate) fn refused(why: String) -> Done {
    Done { refused: Some(why), ..Done::default() }
}

/// Marking a PR ready notifies its reviewers and cannot be quietly taken back.
fn ready(gh: &Gh, repo: &str, number: &str) -> Result<Done> {
    let ran = run(gh, &["pr", "ready", number, "--repo", repo]);
    if !ran.ok {
        bail!("{}", why_failed(&ran, "gh pr ready failed"));
    }
    Ok(Done { set: set("state", "open"), ..Done::default() })
}

/// Approving lets the author's workflow code run, so only the runs on the
/// commit GitHub shows as the head right now are approved.
fn approve_ci(gh: &Gh, repo: &str, number: &str) -> Result<Done> {
    let (owner, name) = repo.split_once('/').unwrap_or_default();
    // The check suites name every held run. The REST run list leaves some out.
    let query = format!(
        "{{ repository(owner: \"{owner}\", name: \"{name}\") {{ pullRequest(number: {number}) {{ headRefOid commits(last: 1) {{ nodes {{ commit {{ checkSuites(first: 50) {{ nodes {{ conclusion app {{ slug }} workflowRun {{ databaseId }} }} }} }} }} }} }} }} }}"
    );
    let answer = gh_step(
        gh,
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
    let mut lines = answer.lines().filter(|line| !line.is_empty());
    let sha = lines.next().unwrap_or_default();
    let runs: Vec<&str> = lines.collect();
    if !SHA.is_match(sha) {
        return Ok(refused(format!("{repo}#{number} has no head commit to approve runs for")));
    }
    if !runs.iter().all(|run| RUN_ID.is_match(run)) {
        return Ok(refused(format!("{repo}#{number}: could not read its held runs")));
    }
    let short = clip(sha, 7);
    if runs.is_empty() {
        // The card was out of date, so stop it asking.
        let why = format!("{repo}#{number} has no workflow run held at {short} any more");
        return Ok(Done { set: set("ci", "pending"), ..refused(why) });
    }
    for run in &runs {
        gh_step(
            gh,
            &format!("approving run {run}"),
            &["api", "-X", "POST", &format!("repos/{repo}/actions/runs/{run}/approve")],
        )?;
    }
    let facts = [("runs".to_string(), Value::from(runs.len())), ("commit".to_string(), Value::from(short))];
    Ok(Done { set: set("ci", "pending"), facts: facts.into_iter().collect(), ..Done::default() })
}

/// A squash merge with the PR's own title and body as the commit message,
/// pinned to the head commit that was checked. A PR GitHub says is merged
/// already counts as done.
fn merge(gh: &Gh, repo: &str, number: &str, dry_run: bool) -> Result<Done> {
    let seen = gh_step(
        gh,
        "reading the pull request",
        &["pr", "view", number, "--repo", repo, "--json", "title,body,state,reviewDecision,mergeable,headRefOid"],
    )?;
    let Ok(pr) = serde_json::from_str::<Value>(&seen) else {
        bail!("{repo}#{number}: gh answered with something that is not JSON");
    };
    let text = |key: &str| pr[key].as_str();
    let merged = || if dry_run { Default::default() } else { set("state", "merged") };
    if text("state") == Some("MERGED") {
        let facts = [("already".to_string(), Value::from(true))].into_iter().collect();
        return Ok(Done { set: merged(), facts, ..Done::default() });
    }
    if text("state") != Some("OPEN") {
        let state = text("state").unwrap_or("undefined").to_lowercase();
        return Ok(refused(format!("{repo}#{number} is {state}, not open")));
    }
    if text("reviewDecision") != Some("APPROVED") {
        return Ok(refused(format!("{repo}#{number} is no longer approved")));
    }
    if text("mergeable") == Some("CONFLICTING") {
        return Ok(refused(format!("{repo}#{number} has conflicts now")));
    }
    let Some(head) = text("headRefOid").filter(|sha| SHA.is_match(sha)) else {
        return Ok(refused(format!("{repo}#{number} has no head commit to merge")));
    };
    let subject = format!("{} (#{number})", text("title").unwrap_or("undefined"));
    let body = text("body").unwrap_or_default();
    let facts: serde_json::Map<String, Value> = [
        ("commit".to_string(), Value::from(clip(head, 7))),
        ("subject".to_string(), Value::from(subject.clone())),
        ("body".to_string(), Value::from(body)),
    ]
    .into_iter()
    .collect();
    if dry_run {
        return Ok(Done { facts, ..Done::default() });
    }
    gh_step(
        gh,
        "merging",
        &[
            "pr",
            "merge",
            number,
            "--repo",
            repo,
            "--squash",
            "--subject",
            &subject,
            "--body",
            body,
            "--match-head-commit",
            head,
        ],
    )?;
    Ok(Done { set: merged(), facts, ..Done::default() })
}

fn close(gh: &Gh, repo: &str, number: &str, reason: &str, comment: &str) -> Result<Done> {
    let ran = run(gh, &["issue", "close", number, "--repo", repo, "--reason", reason, "--comment", comment]);
    if !ran.ok {
        bail!("{}", why_failed(&ran, "gh issue close failed"));
    }
    Ok(Done { set: set("state", "closed"), ..Done::default() })
}

/// Take one action on the item it names.
pub fn act(gh: &Gh, action: &Action) -> Result<Done> {
    let target = action.target();
    if let Action::Open { head, base, title, body, draft, .. } = action {
        return review::open(gh, target, &review::Opening { head, base, title, body, draft: *draft });
    }
    let Some(named) = TARGET.captures(target) else { bail!("{target} is not a GitHub issue or pull request") };
    let (repo, number) = (&named[1], &named[2]);
    match action {
        Action::Ready { .. } => ready(gh, repo, number),
        Action::ApproveCi { .. } => approve_ci(gh, repo, number),
        Action::Merge { dry_run, .. } => merge(gh, repo, number, *dry_run),
        Action::Close { reason, comment, .. } => close(gh, repo, number, reason, comment),
        Action::Discuss { .. } => review::discuss(gh, repo, number),
        Action::Review { commit, event, body, threads, replies, .. } => {
            review::post(gh, repo, number, &review::Posting { commit, event: *event, body, threads, replies })
        }
        Action::Resolve { thread, .. } => review::resolve(gh, thread),
        Action::Open { .. } => unreachable!("opening is done above"),
    }
}

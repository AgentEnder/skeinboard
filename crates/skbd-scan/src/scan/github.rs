//! What GitHub says is yours, read through `gh`.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::gh::{Gh, evidence, failure, first_line, parse_answer};
use skbd_plugin_api::Scanned;
use skbd_store::model::Ref;
use skbd_store::rate::parse_ms;
use skbd_store::refs::ref_of_url;
use skbd_store::store::Record;

/// The grammar of a GitHub ref, which is checked before one is written into a query.
pub(crate) static GH_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^github:([\w.-]+)/([\w.-]+)#(\d+)$").expect("a valid pattern"));

/// GitHub's rollup states as the board names them.
pub const CI_STATE: &[(&str, &str)] = &[
    ("SUCCESS", "passing"),
    ("FAILURE", "failing"),
    ("ERROR", "failing"),
    ("PENDING", "pending"),
    ("EXPECTED", "pending"),
];

const RUNNING: &[&str] = &["IN_PROGRESS", "QUEUED", "PENDING", "WAITING", "EXPECTED"];
const RED: &[&str] = &["FAILURE", "ERROR", "TIMED_OUT", "STARTUP_FAILURE", "CANCELLED", "ACTION_REQUIRED"];

fn ci_state(state: &str) -> Option<&'static str> {
    CI_STATE.iter().find(|(name, _)| *name == state).map(|(_, ci)| *ci)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn same_login(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What a commit's checks say, and how many are red while others still run.
#[derive(Clone, Debug, PartialEq)]
pub struct Ci {
    pub ci: &'static str,
    pub ci_failed: Option<i64>,
}

/// GitHub's rollup turns FAILURE on the first red check, while the rest still
/// run. A rollup with checks in flight stays `pending` until they settle, and
/// `ci_failed` counts the red ones so the card can say so.
pub fn ci_of(rollup: &Value) -> Ci {
    let ci = rollup["state"].as_str().filter(|s| !s.is_empty()).map_or("none", |s| ci_state(s).unwrap_or("none"));
    if ci != "failing" {
        return Ci { ci, ci_failed: None };
    }
    let contexts = &rollup["contexts"];
    let counts: Vec<(&str, i64)> = list(&contexts["checkRunCountsByState"])
        .iter()
        .chain(list(&contexts["statusContextCountsByState"]))
        .map(|c| (c["state"].as_str().unwrap_or_default(), c["count"].as_i64().unwrap_or(0)))
        .collect();
    if !counts.iter().any(|(state, count)| RUNNING.contains(state) && *count > 0) {
        return Ci { ci, ci_failed: None };
    }
    let failed = counts
        .iter()
        .filter(|(state, _)| ci_state(state) == Some("failing") || ["TIMED_OUT", "STARTUP_FAILURE"].contains(state))
        .map(|(_, count)| count)
        .sum();
    Ci { ci: "pending", ci_failed: Some(failed) }
}

/// Open issues assigned to you, open PRs you wrote and open PRs assigned to you.
/// What each of the sweep's three searches asks of the items it finds.
const SWEEP_PARTS: [(&str, &str); 3] = [
    (
        "issues",
        r#"... on Issue {
        url title state updatedAt
        assignees(first: 10) { nodes { login } }
        repository { nameWithOwner }
        labels(first: 20) { nodes { name } }
        closedByPullRequestsReferences(first: 10, includeClosedPrs: true) {
          nodes { ...Pr }
        }
      }"#,
    ),
    ("prs", OWN_PR),
    ("assigned", OWN_PR),
];

const OWN_PR: &str = r#"... on PullRequest {
        ...Pr
        closingIssuesReferences(first: 20) { nodes { url } }
      }"#;

/// How many items one call of the sweep asks for. GitHub answers a heavier
/// page with a 502 often enough to fail whole sweeps.
const SWEEP_PAGE: i64 = 25;

/// One page of one of the sweep's searches.
fn sweep_query(name: &str, fields: &str) -> String {
    format!(
        r#"
query($q: String!, $n: Int!, $after: String) {{
  viewer {{ login }}
  {name}: search(query: $q, type: ISSUE, first: $n, after: $after) {{
    pageInfo {{ hasNextPage endCursor }}
    nodes {{
      {fields}
    }}
  }}
}}
{PR_FRAGMENT}"#
    )
}

const PR_FRAGMENT: &str = r#"
fragment Pr on PullRequest {
  url title body state isDraft updatedAt mergedAt
  mergeable mergeStateStatus reviewDecision headRefName baseRefName
  isCrossRepository maintainerCanModify
  author { login }
  repository { nameWithOwner }
  reviewThreads(first: 100) { nodes { isResolved } }
  latestReviews(first: 20) {
    nodes { state submittedAt author { login } }
  }
  commits(last: 1) {
    nodes { commit { committedDate statusCheckRollup {
      state
      contexts(first: 1) {
        checkRunCountsByState { state count }
        statusContextCountsByState { state count }
      }
    } } }
  }
}"#;

fn pr_fragment() -> &'static str {
    PR_FRAGMENT
}

/// When changes were asked for, by whom, and whether the branch moved since.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReviewTiming {
    pub changes_requested_at: Option<String>,
    pub changes_requested_by_me: bool,
    pub last_commit_at: Option<String>,
    /// `None` when the scan could not tell.
    pub pushed_since_review: Option<bool>,
}

impl ReviewTiming {
    fn onto(self, r: &mut Ref) {
        r.changes_requested_at = self.changes_requested_at;
        r.changes_requested_by_me = self.changes_requested_by_me;
        r.last_commit_at = self.last_commit_at;
        r.pushed_since_review = self.pushed_since_review.unwrap_or(false);
    }
}

/// Whether the branch moved after changes were requested.
///
/// `CHANGES_REQUESTED` alone cannot say whose turn it is. Before a push it is
/// the author's. After one it is the reviewer's, and GitHub keeps showing the
/// same decision either way. The commit date is the committer's, so a rebase
/// counts as a push, which is right, because the reviewer has something new to
/// look at.
pub fn review_timing(n: &Value, viewer: Option<&str>) -> ReviewTiming {
    let last_commit_at = text(&n["commits"]["nodes"][0]["commit"]["committedDate"]);
    // The last commit is recorded for every PR, because a manual hold lapses
    // when the branch moves and has to be able to see that.
    let none = ReviewTiming { last_commit_at: last_commit_at.clone(), ..ReviewTiming::default() };
    if n["reviewDecision"].as_str() != Some("CHANGES_REQUESTED") {
        return none;
    }
    // `latestReviews` holds each reviewer's newest review of any kind, so a
    // comment after a request hides it. `mark_asks` adds the standing verdicts.
    let mut asks: Vec<(&str, &Value)> = list(&n["latestOpinionatedReviews"]["nodes"])
        .iter()
        .chain(list(&n["latestReviews"]["nodes"]))
        .filter(|r| r["state"].as_str() == Some("CHANGES_REQUESTED"))
        .filter_map(|r| Some((r["submittedAt"].as_str().filter(|at| !at.is_empty())?, r)))
        .collect();
    asks.sort_by(|a, b| b.0.cmp(a.0));
    let (Some((asked_at, _)), Some(commit_at)) = (asks.first(), last_commit_at.as_deref()) else { return none };
    let by_me = asks.iter().any(|(_, r)| {
        viewer.is_some_and(|me| !me.is_empty() && r["author"]["login"].as_str().is_some_and(|by| same_login(by, me)))
    });
    let pushed = matches!((parse_ms(commit_at), parse_ms(asked_at)), (Some(commit), Some(asked)) if commit > asked);
    ReviewTiming {
        changes_requested_at: Some(asked_at.to_string()),
        changes_requested_by_me: by_me,
        last_commit_at,
        pushed_since_review: Some(pushed),
    }
}

/// The PRs of `items` that `wanted` picks, by their place in `items`, in batches.
fn batches(items: &[Ref], size: usize, wanted: impl Fn(&Ref) -> bool) -> Vec<Vec<usize>> {
    let picked: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.kind == "pr" && GH_REF.is_match(&i.r#ref) && wanted(i))
        .map(|(at, _)| at)
        .collect();
    picked.chunks(size).map(<[usize]>::to_vec).collect()
}

/// One aliased lookup of a pull request for each ref, asking for `fields`.
fn pr_lookups(items: &[Ref], batch: &[usize], fields: impl Fn(&str) -> String) -> String {
    let parts: Vec<String> = batch
        .iter()
        .enumerate()
        .filter_map(|(n, at)| {
            let m = GH_REF.captures(&items[*at].r#ref)?;
            let (owner, repo, number) = (&m[1], &m[2], &m[3]);
            Some(format!(
                "r{n}: repository(owner: \"{owner}\", name: \"{repo}\") {{ pullRequest(number: {number}) {{\n        {} }} }}",
                fields(number)
            ))
        })
        .collect();
    parts.join("\n")
}

/// Find the request behind a `CHANGES_REQUESTED` the sweep could not date.
///
/// A reviewer who comments after asking for changes leaves a comment as their
/// latest review, and the request drops out of `latestReviews`. Those few PRs
/// are asked for their standing verdicts, so the push can be measured again.
pub fn mark_asks(gh: &mut Gh, items: &mut [Ref]) -> Result<()> {
    let undated = |i: &Ref| {
        i.review_decision.as_deref() == Some("CHANGES_REQUESTED")
            && i.changes_requested_at.is_none()
            && i.last_commit_at.is_some()
    };
    for batch in batches(items, 20, undated) {
        let parts = pr_lookups(items, &batch, |_| {
            "latestOpinionatedReviews(first: 20) { nodes { state submittedAt author { login } } }".to_string()
        });
        let step = format!("read of standing reviews ({} pr(s) from {})", batch.len(), items[batch[0]].r#ref);
        let answer = gh.query(&step, &format!("{{viewer {{ login }} {parts}}}"))?;
        let viewer = answer["data"]["viewer"]["login"].as_str();
        for (n, at) in batch.iter().enumerate() {
            let it = &mut items[*at];
            let Some(found) = answer["data"][format!("r{n}")]["pullRequest"].as_object() else { continue };
            let mut node = found.clone();
            node.insert("reviewDecision".into(), json!(it.review_decision));
            node.insert("commits".into(), json!({ "nodes": [{ "commit": { "committedDate": it.last_commit_at } }] }));
            review_timing(&Value::Object(node), viewer).onto(it);
        }
    }
    Ok(())
}

/// Count only the threads a reviewer spoke in since the last commit.
///
/// Who spoke last in each thread is asked for the few PRs where it decides
/// whose turn it is. Those have changes requested, a push since, and threads
/// still unresolved.
/// Asking it of every PR in the sweep cost over a thousand points a scan.
pub fn mark_threads(gh: &mut Gh, items: &mut [Ref]) -> Result<()> {
    let unsure = |i: &Ref| {
        i.review_decision.as_deref() == Some("CHANGES_REQUESTED") && i.pushed_since_review && i.open_threads > 0
    };
    for batch in batches(items, 20, unsure) {
        let parts = pr_lookups(items, &batch, |_| {
            "reviewThreads(first: 100) { nodes { isResolved comments(last: 1) { nodes { createdAt author { login } } } } }"
                .to_string()
        });
        let step = format!("read of review threads ({} pr(s) from {})", batch.len(), items[batch[0]].r#ref);
        let answer = gh.query(&step, &format!("{{{parts}}}"))?;
        for (n, at) in batch.iter().enumerate() {
            let it = &mut items[*at];
            let nodes = &answer["data"][format!("r{n}")]["pullRequest"]["reviewThreads"]["nodes"];
            if let Some(nodes) = nodes.as_array() {
                it.open_threads = open_threads(nodes, it.last_commit_at.as_deref(), it.author.as_deref());
            }
        }
    }
    Ok(())
}

/// Whether the PR's workflows are held until a maintainer approves the run.
///
/// GitHub holds Actions on a first-time contributor's PR. The held suites are
/// left out of the status rollup, so the rollup reads as passing on the
/// strength of whatever third-party checks did run.
pub fn awaits_approval(n: &Value) -> bool {
    list(&n["commits"]["nodes"][0]["commit"]["checkSuites"]["nodes"]).iter().any(|s| {
        s["conclusion"].as_str() == Some("ACTION_REQUIRED") && s["app"]["slug"].as_str() == Some("github-actions")
    })
}

/// Mark the PRs whose workflow runs are waiting on approval.
///
/// Only somebody else's PR can be held, and there are few of those, so they get
/// a small query of their own. Asking for every PR's check suites in the sweep
/// made it half again as slow and likelier to hit a gateway error.
pub fn mark_held(gh: &mut Gh, items: &mut [Ref]) -> Result<()> {
    for batch in batches(items, 40, |i| i.theirs && i.is_open_pr()) {
        let parts = pr_lookups(items, &batch, |_| {
            "commits(last: 1) { nodes { commit { checkSuites(first: 30) { nodes { conclusion app { slug } } } } } }"
                .to_string()
        });
        let step = format!("check for held workflow runs ({} pr(s) from {})", batch.len(), items[batch[0]].r#ref);
        let answer = gh.query(&step, &format!("{{{parts}}}"))?;
        for (n, at) in batch.iter().enumerate() {
            if awaits_approval(&answer["data"][format!("r{n}")]["pullRequest"]) {
                items[*at].ci = Some("approval".into());
            }
        }
    }
    Ok(())
}

fn contexts_of(pr: &Value) -> &Value {
    &pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]
}

fn more_pages(contexts: &Value) -> bool {
    contexts["pageInfo"]["hasNextPage"].as_bool().unwrap_or(false)
}

fn required(c: &Value) -> bool {
    c["isRequired"].as_bool().unwrap_or(false)
}

fn is_red(c: &Value) -> bool {
    c["conclusion"].as_str().or(c["state"].as_str()).is_some_and(|state| RED.contains(&state))
}

/// The checks that still stand. A cancelled run is dropped when a later run of
/// the same check in the same workflow was not cancelled. That later run is
/// the one GitHub's merge box goes by.
fn standing(checks: &[Value]) -> Vec<&Value> {
    let name = |c: &Value| c["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
    let key = |c: &Value| {
        let workflow = c["checkSuite"]["workflowRun"]["workflow"]["name"].as_str().unwrap_or_default();
        format!("{workflow}/{}", c["name"].as_str().unwrap_or_default())
    };
    let started = |c: &Value| c["startedAt"].as_str().unwrap_or_default().to_string();
    let cancelled = |c: &Value| c["conclusion"].as_str() == Some("CANCELLED");
    let replaced = |at: usize, c: &Value| {
        cancelled(c)
            && name(c).is_some()
            && checks.iter().enumerate().any(|(other, o)| {
                other != at && name(o).is_some() && key(o) == key(c) && !cancelled(o) && started(o) >= started(c)
            })
    };
    checks.iter().enumerate().filter(|(at, c)| !replaced(*at, c)).map(|(_, c)| c).collect()
}

/// Whether the only red on a commit is runs that a later run replaced.
pub fn only_replaced(pr: &Value) -> bool {
    let contexts = contexts_of(pr);
    let checks = list(&contexts["nodes"]);
    if more_pages(contexts) || checks.is_empty() {
        return false;
    }
    !standing(checks).into_iter().any(is_red)
}

/// How many checks failed, when none of the failed ones is required.
///
/// A branch with no required checks at all answers `None`, because there every
/// failure is the author's to judge. So does a commit with more checks than
/// one page holds.
pub fn optional_failures(pr: &Value) -> Option<i64> {
    let contexts = contexts_of(pr);
    let checks = list(&contexts["nodes"]);
    if more_pages(contexts) || !checks.iter().any(required) {
        return None;
    }
    let red: Vec<&Value> = standing(checks).into_iter().filter(|c| is_red(c)).collect();
    (!red.is_empty() && !red.iter().any(|c| required(c))).then_some(red.len() as i64)
}

/// Whether a failure already counts while other checks still run. It does when
/// a required check failed, or when the branch requires none and so every
/// failure counts.
pub fn failed_already(pr: &Value) -> bool {
    let contexts = contexts_of(pr);
    let checks = list(&contexts["nodes"]);
    if more_pages(contexts) {
        return false;
    }
    let red: Vec<&Value> = standing(checks).into_iter().filter(|c| is_red(c)).collect();
    !red.is_empty() && (red.iter().any(|c| required(c)) || !checks.iter().any(required))
}

/// Read a failing PR as passing when only optional checks failed, or when the
/// only red is a cancelled run that a later run of the same check replaced.
///
/// GitHub's rollup is red when any check is, required or not, while the PR
/// page calls the same PR mergeable. A PR with a red check and others still
/// running is failing as soon as a required one is red, and pending otherwise.
/// Only PRs with a red check are asked about, since naming every check of
/// every PR would make the sweep much heavier.
pub fn mark_optional(gh: &mut Gh, items: &mut [Ref]) -> Result<()> {
    let failing = |i: &Ref| (i.ci_is("failing") || (i.ci_is("pending") && i.ci_failed != 0)) && i.is_open_pr();
    for batch in batches(items, 20, failing) {
        let parts = pr_lookups(items, &batch, |number| {
            format!(
                "commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ contexts(first: 100) {{
          pageInfo {{ hasNextPage }}
          nodes {{
            ... on CheckRun {{ name conclusion startedAt isRequired(pullRequestNumber: {number}) checkSuite {{ workflowRun {{ workflow {{ name }} }} }} }}
            ... on StatusContext {{ state isRequired(pullRequestNumber: {number}) }}
          }} }} }} }} }} }}"
            )
        });
        let step =
            format!("check which failed checks are required ({} pr(s) from {})", batch.len(), items[batch[0]].r#ref);
        let answer = gh.query(&step, &format!("{{{parts}}}"))?;
        for (n, at) in batch.iter().enumerate() {
            let it = &mut items[*at];
            let pr = &answer["data"][format!("r{n}")]["pullRequest"];
            if it.ci_is("pending") {
                if failed_already(pr) {
                    it.ci = Some("failing".into());
                }
                continue;
            }
            if only_replaced(pr) {
                it.ci = Some("passing".into());
            } else if let Some(optional) = optional_failures(pr).filter(|n| *n != 0) {
                it.ci = Some("passing".into());
                it.ci_optional = optional;
            }
        }
    }
    Ok(())
}

/// Who an issue went to, when it is no longer assigned to you.
///
/// The sweep only finds issues that are yours. One that is looked up by name
/// afterwards may have been given to somebody else, or to nobody.
fn handed_to(assignees: &Value, viewer: Option<&str>) -> Option<String> {
    let (Some(assignees), Some(viewer)) = (assignees.as_array(), viewer.filter(|v| !v.is_empty())) else { return None };
    let mut logins = assignees.iter().filter_map(|a| a["login"].as_str()).filter(|l| !l.is_empty()).peekable();
    let first = logins.peek().copied();
    if logins.any(|l| same_login(l, viewer)) {
        return None;
    }
    Some(first.unwrap_or("nobody").to_string())
}

/// Whether every review thread on a PR is resolved. A review with no threads
/// said what it wanted in its body, which nothing can mark resolved.
pub fn threads_resolved(nodes: &[Value]) -> bool {
    !nodes.is_empty() && nodes.iter().all(|t| t["isResolved"].as_bool().unwrap_or(false))
}

/// How many review threads still ask something of the PR's author. A thread
/// asks when it is unresolved and its last word came from somebody else after
/// the last commit. A push answers the threads before it, resolved or not.
pub fn open_threads(nodes: &[Value], pushed_at: Option<&str>, author: Option<&str>) -> i64 {
    let pushed = pushed_at.and_then(parse_ms).unwrap_or(0);
    let author = author.map(str::to_lowercase);
    nodes
        .iter()
        .filter(|t| {
            if t.is_null() || t["isResolved"].as_bool().unwrap_or(false) {
                return false;
            }
            let last = &t["comments"]["nodes"][0];
            if last.is_null() {
                return true;
            }
            let theirs = last["author"]["login"].as_str().map(str::to_lowercase) != author;
            theirs && last["createdAt"].as_str().and_then(parse_ms).is_some_and(|at| at > pushed)
        })
        .count() as i64
}

/// When you last reviewed a PR. GitHub keeps one latest review for each author.
pub fn my_review_at(n: &Value, viewer: Option<&str>) -> Option<String> {
    let me = viewer.filter(|v| !v.is_empty())?;
    list(&n["latestReviews"]["nodes"])
        .iter()
        .find(|r| {
            r["submittedAt"].as_str().is_some_and(|at| !at.is_empty())
                && r["author"]["login"].as_str().is_some_and(|by| same_login(by, me))
        })
        .and_then(|r| text(&r["submittedAt"]))
}

/// One PR node as a ref. `theirs` marks a PR somebody else opened.
pub fn pr_item(n: &Value, viewer: Option<&str>) -> Option<Ref> {
    let mut item = ref_of_url(n["url"].as_str()?)?;
    let rollup = &n["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let author = text(&n["author"]["login"]);
    let state = n["state"].as_str().unwrap_or("OPEN").to_lowercase();
    let draft = n["isDraft"].as_bool().unwrap_or(false);
    let threads = list(&n["reviewThreads"]["nodes"]);
    let ci = ci_of(rollup);

    item.title = text(&n["title"]);
    // GitHub keeps `isDraft` true on a draft PR after it is closed or merged.
    // Only an open one is still a draft.
    item.state = Some(if state == "open" && draft { "draft".to_string() } else { state });
    item.updated_at = text(&n["updatedAt"]);
    item.merged_at = text(&n["mergedAt"]).filter(|at| !at.is_empty());
    item.mergeable = text(&n["mergeable"]);
    // `BEHIND` is the whole rebase signal and it lives only here. `mergeable`
    // reports CONFLICTING but calls a merely stale branch MERGEABLE.
    item.merge_state_status = text(&n["mergeStateStatus"]);
    item.review_decision = text(&n["reviewDecision"]);
    item.head_ref_name = text(&n["headRefName"]);
    item.base_ref_name = text(&n["baseRefName"]);
    // A fork branch whose author did not allow maintainer edits takes no push from you.
    item.read_only =
        n["isCrossRepository"].as_bool().unwrap_or(false) && n["maintainerCanModify"].as_bool() == Some(false);
    item.ci = Some(ci.ci.to_string());
    item.ci_failed = ci.ci_failed.unwrap_or(0);
    item.ci_optional = 0;
    item.threads_resolved = threads_resolved(threads);
    item.open_threads =
        threads.iter().filter(|t| !t.is_null() && !t["isResolved"].as_bool().unwrap_or(false)).count() as i64;
    review_timing(n, viewer).onto(&mut item);
    item.my_review_at = my_review_at(n, viewer);
    item.theirs = match (viewer.filter(|v| !v.is_empty()), author.as_deref().filter(|a| !a.is_empty())) {
        (Some(me), Some(by)) => !same_login(by, me),
        _ => false,
    };
    item.author = author;
    Some(item)
}

/// Turn a GitHub GraphQL response's `data` into items and correlation edges.
pub fn parse_github(data: &Value) -> Scanned {
    let mut items: Vec<Ref> = Vec::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    // What a PR says of itself, where the board looks for another provider's ids.
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    let mut said = |pr: &Ref, node: &Value| {
        if let Some(body) = node["body"].as_str().filter(|body| !body.trim().is_empty()) {
            texts.insert(pr.r#ref.clone(), body.to_string());
        }
    };
    let viewer = data["viewer"]["login"].as_str();
    // A PR seen twice keeps its first place and its last reading.
    let mut prs: Vec<Ref> = Vec::new();
    let mut keep = |pr: Ref| match prs.iter_mut().find(|had| had.r#ref == pr.r#ref) {
        Some(had) => *had = pr,
        None => prs.push(pr),
    };

    for n in list(&data["issues"]["nodes"]) {
        let Some(mut item) = n["url"].as_str().filter(|u| !u.is_empty()).and_then(ref_of_url) else { continue };
        item.title = text(&n["title"]);
        item.state = Some(n["state"].as_str().unwrap_or("OPEN").to_lowercase());
        item.updated_at = text(&n["updatedAt"]);
        item.labels = list(&n["labels"]["nodes"]).iter().filter_map(|l| text(&l["name"])).collect();
        item.handed_to = handed_to(&n["assignees"]["nodes"], viewer);
        // A PR against an assigned issue means the issue is in progress, whoever
        // opened it. Without these the issue reads as untouched while a community
        // PR sits open against it.
        for link in list(&n["closedByPullRequestsReferences"]["nodes"]) {
            let Some(pr) = pr_item(link, viewer) else { continue };
            edges.push((pr.r#ref.clone(), item.r#ref.clone()));
            said(&pr, link);
            keep(pr);
        }
        items.push(item);
    }

    // PRs I opened, then PRs handed to me, which are often somebody else's.
    for n in list(&data["prs"]["nodes"]).iter().chain(list(&data["assigned"]["nodes"])) {
        let Some(pr) = pr_item(n, viewer) else { continue };
        for link in list(&n["closingIssuesReferences"]["nodes"]) {
            if let Some(issue) = link["url"].as_str().and_then(ref_of_url) {
                edges.push((pr.r#ref.clone(), issue.r#ref));
            }
        }
        said(&pr, n);
        keep(pr);
    }
    items.extend(prs);
    Scanned { items, edges, texts, ..Scanned::default() }
}

/// A query for exactly the GitHub refs one task holds.
///
/// Refetching one card should not cost a sweep of the whole queue. Owner, repo
/// and number come from stored refs and are checked against the ref grammar
/// before they are written into the query.
pub fn refetch_query<S: AsRef<str>>(refs: &[S]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for r in refs {
        let Some(m) = GH_REF.captures(r.as_ref()) else { continue };
        parts.push(format!(
            r#"
  r{}: repository(owner: "{}", name: "{}") {{
    issueOrPullRequest(number: {}) {{
      __typename
      ... on Issue {{
        url title state updatedAt
        assignees(first: 10) {{ nodes {{ login }} }}
        labels(first: 20) {{ nodes {{ name }} }}
        closedByPullRequestsReferences(first: 10, includeClosedPrs: true) {{ nodes {{ ...Pr }} }}
      }}
      ... on PullRequest {{
        ...Pr
        closingIssuesReferences(first: 20) {{ nodes {{ url }} }}
      }}
    }}
  }}"#,
            parts.len(),
            &m[1],
            &m[2],
            &m[3]
        ));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("query {{\n  viewer {{ login }}{}\n}}\n{}", parts.join(""), pr_fragment()))
}

/// Fold a refetch response into the shape the sweep's parser takes.
pub fn fold_refetch(data: &Value) -> Value {
    let mut issues: Vec<Value> = Vec::new();
    let mut prs: Vec<Value> = Vec::new();
    for (key, value) in data.as_object().into_iter().flatten() {
        let node = &value["issueOrPullRequest"];
        if key == "viewer" || node.is_null() {
            continue;
        }
        if node["__typename"].as_str() == Some("PullRequest") { &mut prs } else { &mut issues }.push(node.clone());
    }
    let mut out = Map::new();
    out.insert("viewer".into(), data["viewer"].clone());
    out.insert("issues".into(), json!({ "nodes": issues }));
    out.insert("prs".into(), json!({ "nodes": prs }));
    Value::Object(out)
}

/// Open GitHub refs the store still holds that the sweep did not return.
///
/// The sweep asks for open issues assigned to you and open PRs you authored or
/// are assigned. A PR that merges, or an issue that closes or is reassigned,
/// simply stops matching, and the stored copy would say `open` forever.
/// Whatever fell out of the query's scope has to be asked about by name.
pub fn strays<S: AsRef<str>>(records: &[Record], scanned: &[S]) -> Vec<String> {
    let seen: HashSet<String> = scanned.iter().map(|r| r.as_ref().to_lowercase()).collect();
    let mut out: Vec<String> = Vec::new();
    for r in records.iter().filter_map(|rec| rec.front.as_ref()).flat_map(|f| &f.refs) {
        if r.is_open_pr() && r.is_github() && !seen.contains(&r.r#ref.to_lowercase()) && !out.contains(&r.r#ref) {
            out.push(r.r#ref.clone());
        }
    }
    out
}

/// Look the named refs up, forty at a time.
pub fn fetch_refs<S: AsRef<str>>(gh: &mut Gh, what: &str, refs: &[S]) -> Result<Scanned> {
    let mut found = Scanned::default();
    for batch in refs.chunks(40) {
        let Some(query) = refetch_query(batch) else { continue };
        let step = format!("{what} ({} ref(s) from {})", batch.len(), batch[0].as_ref());
        // One ref that is neither an issue nor a PR (a discussion, a deleted
        // item) makes `gh` exit non-zero while still printing the rest.
        let res =
            gh.partial(what, &query).map_err(|err| failure(&step, first_line(&err.message), evidence(&err.output)))?;
        let answer = parse_answer(&step, &res)?;
        let data = &answer["data"];
        if data.is_null() {
            return Err(failure(&step, "gh answered with no data", evidence(&res)).into());
        }
        let part = parse_github(&fold_refetch(data));
        found.items.extend(part.items);
        found.edges.extend(part.edges);
    }
    Ok(found)
}

/// The sweep asks for everything open that is yours: issues assigned to you,
/// PRs you opened and PRs assigned to you. Each is its own search, read a
/// page at a time up to `limit` items, so no single call is heavy.
pub fn scan_github(gh: &mut Gh, org: Option<&str>, limit: i64) -> Result<Scanned> {
    let scope = org.filter(|o| !o.is_empty()).map(|o| format!(" org:{o}")).unwrap_or_default();
    let searches = ["assignee:@me is:issue is:open", "author:@me is:pr is:open", "assignee:@me is:pr is:open"];
    let mut all = Map::new();
    for ((name, fields), search) in SWEEP_PARTS.iter().zip(searches) {
        let query = sweep_query(name, fields);
        let (mut after, mut asked) = (None::<String>, 0);
        while asked < limit {
            let n = SWEEP_PAGE.min(limit - asked);
            let mut args = vec![
                "-f".to_string(),
                format!("query={query}"),
                "-f".to_string(),
                format!("q={search}{scope}"),
                "-F".to_string(),
                format!("n={n}"),
            ];
            if let Some(cursor) = &after {
                args.extend(["-f".to_string(), format!("after={cursor}")]);
            }
            let answer = gh.graphql("github sweep", &args)?;
            keep_page(&mut all, &answer["data"]);
            let page = &answer["data"][*name]["pageInfo"];
            asked += n;
            after = page["endCursor"].as_str().filter(|_| page["hasNextPage"] == true).map(str::to_string);
            if after.is_none() {
                break;
            }
        }
    }
    Ok(parse_github(&Value::Object(all)))
}

/// Add one page's items to what the sweep has read so far.
fn keep_page(all: &mut Map<String, Value>, data: &Value) {
    for (key, value) in data.as_object().into_iter().flatten() {
        if key == "viewer" {
            all.insert(key.clone(), value.clone());
            continue;
        }
        let nodes = list(&value["nodes"]).to_vec();
        match all.get_mut(key).and_then(|had| had["nodes"].as_array_mut()) {
            Some(had) => had.extend(nodes),
            None => {
                all.insert(key.clone(), json!({ "nodes": nodes }));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use skbd_store::model::Front;

    pub(crate) fn gh_fixture() -> Value {
        json!({
            "issues": {
                "nodes": [
                    {
                        "url": "https://github.com/nrwl/nx/issues/36629",
                        "title": "a bug",
                        "state": "OPEN",
                        "labels": { "nodes": [{ "name": "type: bug" }] },
                    },
                    null,
                    { "title": "no url, skipped" },
                ],
            },
            "prs": {
                "nodes": [
                    {
                        "url": "https://github.com/nrwl/nx/pull/37730",
                        "title": "the fix",
                        "state": "OPEN",
                        "isDraft": true,
                        "mergeable": "MERGEABLE",
                        "mergeStateStatus": "BEHIND",
                        "reviewDecision": "REVIEW_REQUIRED",
                        "headRefName": "fix/x",
                        "baseRefName": "master",
                        "closingIssuesReferences": { "nodes": [{ "url": "https://github.com/nrwl/nx/issues/36629" }] },
                        "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] },
                    },
                ],
            },
        })
    }

    fn edge(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn parse_github_reads_issues_prs_and_the_links_between_them() {
        let gh = parse_github(&gh_fixture());
        assert_eq!(gh.items.len(), 2, "skips null and url-less nodes");
        assert_eq!(gh.items[1].state.as_deref(), Some("draft"), "a draft pr reads as draft, not open");
        assert_eq!(gh.items[1].merge_state_status.as_deref(), Some("BEHIND"), "carries mergeStateStatus");
        assert_eq!(gh.items[1].ci.as_deref(), Some("failing"), "maps FAILURE to failing");
        assert_eq!(gh.items[0].labels, ["type: bug"]);
        assert_eq!(
            gh.edges,
            [edge("github:nrwl/nx#37730", "github:nrwl/nx#36629")],
            "a closing reference becomes an edge"
        );
    }

    #[test]
    fn an_empty_github_response_yields_nothing() {
        assert_eq!(parse_github(&json!({})), Scanned::default());
    }

    #[test]
    fn a_pr_with_no_checks_is_none_not_failing() {
        let data =
            json!({ "prs": { "nodes": [{ "url": "https://github.com/o/r/pull/1", "commits": { "nodes": [] } }] } });
        assert_eq!(parse_github(&data).items[0].ci.as_deref(), Some("none"));
    }

    fn timing(review_at: &str, commit_at: &str, by: &str) -> ReviewTiming {
        review_timing(
            &json!({
                "reviewDecision": "CHANGES_REQUESTED",
                "latestReviews": { "nodes": [{ "state": "CHANGES_REQUESTED", "submittedAt": review_at, "author": { "login": by } }] },
                "commits": { "nodes": [{ "commit": { "committedDate": commit_at } }] },
            }),
            Some("me"),
        )
    }

    #[test]
    fn changes_requested_whose_turn() {
        let (first, second) = ("2026-11-01T00:00:00Z", "2026-11-02T00:00:00Z");
        assert_eq!(
            timing(first, second, "me").pushed_since_review,
            Some(true),
            "a commit after the review is a push since"
        );
        assert_eq!(timing(second, first, "me").pushed_since_review, Some(false), "a commit before it is not");
        assert!(timing(first, second, "Me").changes_requested_by_me, "your own review is recognised");
        assert!(!timing(first, second, "other").changes_requested_by_me, "somebody else's is not");
        assert_eq!(
            review_timing(&json!({ "reviewDecision": "APPROVED" }), Some("me")).pushed_since_review,
            None,
            "a pr without changes requested carries no timing"
        );
    }

    #[test]
    fn a_comment_after_the_request_does_not_hide_it_once_the_standing_verdicts_are_read() {
        let node = json!({
            "reviewDecision": "CHANGES_REQUESTED",
            "latestReviews": { "nodes": [{ "state": "COMMENTED", "submittedAt": "2026-11-04T00:00:00Z", "author": { "login": "a" } }] },
            "latestOpinionatedReviews": { "nodes": [{ "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-01T00:00:00Z", "author": { "login": "a" } }] },
            "commits": { "nodes": [{ "commit": { "committedDate": "2026-11-05T00:00:00Z" } }] },
        });
        assert_eq!(review_timing(&node, Some("me")).pushed_since_review, Some(true));
    }

    #[test]
    fn the_newest_request_is_the_one_that_counts() {
        let node = json!({
            "reviewDecision": "CHANGES_REQUESTED",
            "latestReviews": {
                "nodes": [
                    { "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-01T00:00:00Z", "author": { "login": "a" } },
                    { "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-05T00:00:00Z", "author": { "login": "b" } },
                ],
            },
            "commits": { "nodes": [{ "commit": { "committedDate": "2026-11-03T00:00:00Z" } }] },
        });
        let read = review_timing(&node, Some("me"));
        assert_eq!(read.pushed_since_review, Some(false));
        assert_eq!(read.changes_requested_at.as_deref(), Some("2026-11-05T00:00:00Z"));
    }

    #[test]
    fn prs_linked_from_an_assigned_issue() {
        let linked = parse_github(&json!({
            "viewer": { "login": "me" },
            "issues": {
                "nodes": [{
                    "url": "https://github.com/o/r/issues/1",
                    "title": "a bug",
                    "state": "OPEN",
                    "closedByPullRequestsReferences": {
                        "nodes": [
                            { "url": "https://github.com/o/r/pull/9", "title": "fix it", "state": "OPEN", "author": { "login": "contributor" }, "headRefName": "fix", "baseRefName": "main" },
                            { "url": "https://github.com/o/r/pull/5", "title": "mine", "state": "OPEN", "author": { "login": "Me" } },
                        ],
                    },
                }],
            },
            "prs": { "nodes": [{ "url": "https://github.com/o/r/pull/5", "title": "mine", "state": "OPEN", "author": { "login": "me" } }] },
        }));
        let by = |r: &str| linked.items.iter().find(|i| i.r#ref == r);
        let community = by("github:o/r#9").expect("a community pr against the issue is picked up");
        assert!(community.theirs, "and marked as somebody else's");
        assert_eq!(community.author.as_deref(), Some("contributor"), "with its author");
        assert!(!by("github:o/r#5").unwrap().theirs, "your own pr is not, whatever the login's case");
        assert_eq!(
            linked.items.iter().filter(|i| i.r#ref == "github:o/r#5").count(),
            1,
            "a pr seen from both sides appears once"
        );
        assert!(
            linked.edges.contains(&edge("github:o/r#9", "github:o/r#1")),
            "and the pr is tied to the issue it closes"
        );
    }

    #[test]
    fn prs_assigned_to_me() {
        let handed = parse_github(&json!({
            "viewer": { "login": "me" },
            "issues": { "nodes": [] },
            "prs": { "nodes": [{ "url": "https://github.com/o/r/pull/5", "state": "OPEN", "author": { "login": "me" } }] },
            "assigned": {
                "nodes": [
                    { "url": "https://github.com/o/r/pull/5", "state": "OPEN", "author": { "login": "me" } },
                    { "url": "https://github.com/o/r/pull/7", "state": "OPEN", "author": { "login": "contributor" }, "closingIssuesReferences": { "nodes": [{ "url": "https://github.com/o/r/issues/2" }] } },
                ],
            },
        }));
        let theirs = handed.items.iter().find(|i| i.r#ref == "github:o/r#7").unwrap();
        assert!(theirs.theirs, "a pr somebody else opened and assigned to me is picked up as theirs");
        assert_eq!(theirs.author.as_deref(), Some("contributor"));
        assert!(handed.edges.contains(&edge("github:o/r#7", "github:o/r#2")), "with the issue it closes");
        assert_eq!(
            handed.items.iter().filter(|i| i.r#ref == "github:o/r#5").count(),
            1,
            "my own pr that is also assigned to me appears once"
        );
    }

    #[test]
    fn a_draft_that_was_closed() {
        let one = |state: &str, draft: bool| {
            let node = json!({ "url": "https://github.com/o/r/pull/3", "state": state, "isDraft": draft, "author": { "login": "me" } });
            let data = json!({ "viewer": { "login": "me" }, "issues": { "nodes": [] }, "prs": { "nodes": [node] } });
            parse_github(&data).items[0].state.clone().unwrap()
        };
        assert_eq!(one("OPEN", true), "draft", "an open draft is a draft");
        assert_eq!(one("CLOSED", true), "closed", "a closed draft is closed, not still a draft");
        assert_eq!(one("MERGED", true), "merged", "a merged draft is merged");
        assert_eq!(one("OPEN", false), "open", "an open pr that is not a draft is open");
    }

    fn held(refs: Vec<Ref>) -> Record {
        Record { front: Some(Front { refs, ..Front::default() }), ..Record::default() }
    }

    fn stored(r: &str, kind: &str, state: &str) -> Ref {
        Ref { state: Some(state.into()), ..Ref::new(r, kind, None) }
    }

    #[test]
    fn refs_that_left_the_sweep() {
        let records = [
            held(vec![stored("github:o/r#1", "pr", "open"), stored("github:o/r#2", "issue", "open")]),
            held(vec![stored("github:o/r#3", "pr", "merged"), stored("linear:A-1", "issue", "open")]),
        ];
        assert_eq!(
            strays(&records, &["github:o/r#2"]),
            ["github:o/r#1"],
            "an open pr the sweep no longer returns is asked about by name"
        );
        assert!(strays(&records, &["github:O/R#1", "github:o/r#2"]).is_empty(), "a ref the sweep did return is not");
        let none: [&str; 0] = [];
        assert!(
            !strays(&records, &none).contains(&"github:o/r#3".to_string()),
            "an already-merged pr is not rechecked forever"
        );
        assert!(
            !strays(&records, &none).contains(&"linear:A-1".to_string()),
            "linear refs are not GitHub's to answer for"
        );
    }

    #[test]
    fn the_refetch_query_takes_only_well_formed_github_refs() {
        let query = refetch_query(&["github:o/r#7", "linear:A-1", "github:o\"/x#1"]).unwrap();
        assert_eq!(query.matches("issueOrPullRequest").count(), 1);
        assert!(query.contains("r0: repository(owner: \"o\", name: \"r\")"));
        assert!(query.contains("fragment Pr on PullRequest"));
        assert_eq!(refetch_query(&["linear:A-1"]), None, "and is null when there is nothing to ask");
        assert!(
            refetch_query(&["github:o/r#1"]).unwrap().contains("assignees(first: 10)"),
            "the lookup by name asks who holds the issue"
        );
    }

    #[test]
    fn a_refetch_response_folds_into_the_sweeps_shape() {
        let folded = fold_refetch(&json!({
            "viewer": { "login": "me" },
            "r0": { "issueOrPullRequest": { "__typename": "PullRequest", "url": "u" } },
            "r1": { "issueOrPullRequest": { "__typename": "Issue", "url": "v" } },
            "r2": { "issueOrPullRequest": null },
        }));
        let keys: Vec<&String> = folded.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["viewer", "issues", "prs"]);
        assert_eq!(folded["prs"]["nodes"][0]["url"], "u");
        assert_eq!(folded["issues"]["nodes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn resolved_threads_are_all_of_them() {
        let thread = |resolved: bool| json!({ "isResolved": resolved });
        assert!(threads_resolved(&[thread(true)]));
        assert!(!threads_resolved(&[thread(true), thread(false)]));
        assert!(!threads_resolved(&[]));
    }

    #[test]
    fn a_thread_asks_only_when_a_reviewer_spoke_after_the_last_commit() {
        let said = |login: &str, created_at: &str, resolved: bool| json!({ "isResolved": resolved, "comments": { "nodes": [{ "createdAt": created_at, "author": { "login": login } }] } });
        let at = Some("2026-11-10T00:00:00Z");
        let count = |thread: Value| open_threads(&[thread], at, Some("me"));
        assert_eq!(count(said("rev", "2026-11-09T00:00:00Z", false)), 0);
        assert_eq!(count(said("rev", "2026-11-11T00:00:00Z", false)), 1);
        assert_eq!(count(said("Me", "2026-11-11T00:00:00Z", false)), 0);
        assert_eq!(count(said("rev", "2026-11-11T00:00:00Z", true)), 0);
        assert_eq!(count(json!({ "isResolved": false })), 1);
    }

    fn checks(nodes: Vec<Value>) -> Value {
        json!({ "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "contexts": { "nodes": nodes } } } }] } })
    }

    fn ok() -> Value {
        json!({ "conclusion": "SUCCESS", "isRequired": true })
    }

    fn check(conclusion: Option<&str>, is_required: bool) -> Value {
        json!({ "conclusion": conclusion, "isRequired": is_required })
    }

    #[test]
    fn a_failed_check_that_is_not_required_leaves_the_pr_passing() {
        assert_eq!(optional_failures(&checks(vec![ok(), check(Some("FAILURE"), false)])), Some(1));
        let required =
            checks(vec![ok(), json!({ "state": "ERROR", "isRequired": true }), check(Some("FAILURE"), false)]);
        assert_eq!(optional_failures(&required), None, "a failed required check does not");
        let none_required = checks(vec![check(Some("SUCCESS"), false), check(Some("FAILURE"), false)]);
        assert_eq!(optional_failures(&none_required), None, "with no required checks every failure counts");
    }

    #[test]
    fn a_cancelled_run_that_a_later_run_replaced_is_not_a_failure() {
        let run = |conclusion: &str, started_at: &str, name: &str| {
            json!({
                "name": name,
                "conclusion": conclusion,
                "startedAt": started_at,
                "isRequired": true,
                "checkSuite": { "workflowRun": { "workflow": { "name": "PR Changelog Check" } } },
            })
        };
        let plan = "Check for Version Plan";
        let (early, late) = ("2026-12-04T17:20:00Z", "2026-12-04T17:25:00Z");
        assert!(only_replaced(&checks(vec![ok(), run("CANCELLED", early, plan), run("SUCCESS", late, plan)])));
        let alone = checks(vec![ok(), run("CANCELLED", early, plan)]);
        assert!(!only_replaced(&alone), "a cancelled required check that nothing replaced still fails");
        assert_eq!(optional_failures(&alone), None);
        assert!(
            !only_replaced(&checks(vec![ok(), run("SUCCESS", early, plan), run("CANCELLED", late, plan)])),
            "a pass from before the cancel does not replace it"
        );
        assert!(
            !only_replaced(&checks(vec![ok(), run("CANCELLED", early, plan), run("SUCCESS", late, "Lint")])),
            "a run of another check does not replace it"
        );
        assert!(
            !only_replaced(&checks(vec![ok(), run("CANCELLED", early, plan), run("FAILURE", late, plan)])),
            "a replacement that failed is the failure"
        );
        let beside = checks(vec![
            ok(),
            run("CANCELLED", early, plan),
            run("SUCCESS", late, plan),
            check(Some("FAILURE"), false),
        ]);
        assert_eq!(
            optional_failures(&beside),
            Some(1),
            "a replaced run beside an optional failure leaves only the optional one"
        );
    }

    #[test]
    fn a_required_check_that_failed_counts_while_others_still_run() {
        let running = || check(None, true);
        assert!(failed_already(&checks(vec![running(), check(Some("FAILURE"), true)])));
        assert!(
            !failed_already(&checks(vec![running(), check(Some("FAILURE"), false)])),
            "an optional failure does not, while a required check runs"
        );
        assert!(
            failed_already(&checks(vec![check(None, false), check(Some("FAILURE"), false)])),
            "with no required checks any failure counts"
        );
        assert!(!failed_already(&checks(vec![running(), ok()])), "nothing red is not a failure");
    }

    #[test]
    fn github_issues_given_to_somebody_else() {
        let owner = |assignees: Option<Value>| {
            let mut issue = json!({ "url": "https://github.com/o/r/issues/1", "title": "bug", "state": "OPEN" });
            if let Some(assignees) = assignees {
                issue["assignees"] = json!({ "nodes": assignees });
            }
            let data = json!({ "viewer": { "login": "Me" }, "issues": { "nodes": [issue] } });
            parse_github(&data).items[0].handed_to.clone()
        };
        assert_eq!(
            owner(Some(json!([{ "login": "me" }, { "login": "sam" }]))),
            None,
            "an issue still assigned to you has no new owner"
        );
        assert_eq!(
            owner(Some(json!([{ "login": "sam" }]))).as_deref(),
            Some("sam"),
            "one given to somebody else names them"
        );
        assert_eq!(owner(Some(json!([]))).as_deref(), Some("nobody"), "one with nobody on it says so");
        assert_eq!(owner(None), None, "an answer that never asked is not read as unassigned");
    }

    #[test]
    fn workflow_runs_held_for_approval() {
        let held = |slug: &str| json!({ "commits": { "nodes": [{ "commit": { "checkSuites": { "nodes": [{ "conclusion": "ACTION_REQUIRED", "app": { "slug": slug } }] } } }] } });
        assert!(awaits_approval(&held("github-actions")), "a held Actions suite counts");
        assert!(!awaits_approval(&held("some-bot")), "another app asking for action does not");
        assert!(!awaits_approval(&Value::Null), "a pr the lookup did not return does not");
    }

    #[test]
    fn a_red_rollup_is_failing_only_once_nothing_is_running() {
        let counts = |runs: &[(&str, i64)], statuses: &[(&str, i64)]| {
            let of = |list: &[(&str, i64)]| -> Vec<Value> {
                list.iter().map(|(state, count)| json!({ "state": state, "count": count })).collect()
            };
            json!({ "state": "FAILURE", "contexts": { "checkRunCountsByState": of(runs), "statusContextCountsByState": of(statuses) } })
        };
        assert_eq!(
            ci_of(&counts(&[("FAILURE", 1), ("SUCCESS", 4)], &[])),
            Ci { ci: "failing", ci_failed: None },
            "a red rollup with nothing running is failing"
        );
        assert_eq!(
            ci_of(&counts(&[("FAILURE", 1), ("IN_PROGRESS", 2)], &[("ERROR", 1)])),
            Ci { ci: "pending", ci_failed: Some(2) },
            "a red rollup with checks in flight is still pending"
        );
        assert_eq!(
            ci_of(&counts(&[("FAILURE", 1)], &[("PENDING", 1)])),
            Ci { ci: "pending", ci_failed: Some(1) },
            "a pending commit status keeps a red rollup pending"
        );
        assert_eq!(
            ci_of(&json!({ "state": "FAILURE" })),
            Ci { ci: "failing", ci_failed: None },
            "a rollup without counts keeps its own state"
        );
        assert_eq!(ci_of(&Value::Null), Ci { ci: "none", ci_failed: None }, "no rollup is no CI");
        assert_eq!(CI_STATE.iter().find(|(state, _)| *state == "EXPECTED").map(|(_, ci)| *ci), Some("pending"));
    }

    #[test]
    fn your_own_latest_review_is_the_one_recorded() {
        let node = json!({ "latestReviews": { "nodes": [
            { "state": "APPROVED", "submittedAt": "2026-12-02T01:00:00Z", "author": { "login": "Me" } },
            { "state": "COMMENTED", "submittedAt": "2026-12-02T02:00:00Z", "author": { "login": "other" } },
        ] } });
        assert_eq!(my_review_at(&node, Some("me")).as_deref(), Some("2026-12-02T01:00:00Z"));
        assert_eq!(my_review_at(&node, Some("nobody")), None);
    }

    #[test]
    fn a_fork_branch_that_refuses_maintainer_edits_is_read_only() {
        let node = |can: bool| json!({ "url": "https://github.com/o/r/pull/3", "isCrossRepository": true, "maintainerCanModify": can });
        assert!(pr_item(&node(false), Some("me")).unwrap().read_only);
        assert!(!pr_item(&node(true), Some("me")).unwrap().read_only);
        assert_eq!(pr_item(&json!({ "url": "https://example.com/x" }), None), None);
    }
}

//! What happened to a task between its messages: CI failing or passing,
//! review feedback arriving, a PR opening or merging. Each write of a record
//! is compared with the one before, and what changed is appended to
//! `<store>/timeline/<task>.jsonl`.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Front, Ref};

/// One thing that happened, in a few words, with the page that shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub at: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("timeline")
}

fn file_of(store_dir: &Path, id: &str) -> PathBuf {
    dir(store_dir).join(format!("{id}.jsonl"))
}

/// `owner/repo#12` or `NXC-12`, without the provider.
fn name(r: &Ref) -> &str {
    r.r#ref.split_once(':').map_or(r.r#ref.as_str(), |(_, rest)| rest)
}

fn pr_changes(was: &Ref, now: &Ref, out: &mut Vec<(String, Option<String>)>) {
    let who = name(now);
    let mut say = |text: String| out.push((text, now.url.clone()));
    if was.state != now.state {
        match (was.state.as_deref(), now.state.as_deref()) {
            (_, Some("merged")) => say(format!("{who} merged")),
            (_, Some("closed")) => say(format!("{who} closed")),
            (Some("draft"), Some("open")) => say(format!("{who} marked ready for review")),
            (Some("open"), Some("draft")) => say(format!("{who} moved back to draft")),
            (Some("closed" | "merged"), Some(_)) => say(format!("{who} reopened")),
            _ => {}
        }
    }
    if was.last_commit_at != now.last_commit_at && was.last_commit_at.is_some() && now.last_commit_at.is_some() {
        say(format!("new commits on {who}"));
    }
    if was.ci != now.ci {
        // Leaving the wait is said too, or the wait would read as the latest word on the PR.
        if was.ci.as_deref() == Some("approval") && now.ci.as_deref() == Some("pending") {
            say(format!("CI on {who} was approved and is running"));
        }
        match now.ci.as_deref() {
            Some("failing") => say(format!("CI failed on {who}")),
            Some("passing") => say(format!("CI passed on {who}")),
            Some("approval") => say(format!("CI on {who} waits for a maintainer's approval")),
            _ => {}
        }
    }
    if was.review_decision != now.review_decision {
        match now.review_decision.as_deref() {
            Some("APPROVED") => say(format!("{who} approved")),
            Some("CHANGES_REQUESTED") => say(format!("changes requested on {who}")),
            _ => {}
        }
    }
    if now.open_threads > was.open_threads {
        let open = now.open_threads;
        say(format!("received review feedback on {who}: {open} open thread{}", if open == 1 { "" } else { "s" }));
    }
    let conflicts = |r: &Ref| r.mergeable.as_deref() == Some("CONFLICTING");
    if conflicts(now) && !conflicts(was) {
        say(format!("{who} has conflicts with its base"));
    }
}

/// What changed between two writes of a task's record. A record's first write
/// says nothing, because everything in it is new then.
pub fn changes(was: Option<&Front>, now: &Front) -> Vec<(String, Option<String>)> {
    let Some(was) = was else { return Vec::new() };
    let mut out = Vec::new();
    for r in &now.refs {
        match was.refs.iter().find(|had| had.r#ref == r.r#ref) {
            Some(had) if r.is_pr() => pr_changes(had, r, &mut out),
            Some(had) => {
                if had.state != r.state && r.state.is_some() && had.state.is_some() {
                    out.push((format!("{} is now {}", name(r), r.state.as_deref().unwrap_or_default()), r.url.clone()));
                }
            }
            None => {
                let what = if r.is_pr() { "pull request" } else { "issue" };
                out.push((format!("{what} {} linked", name(r)), r.url.clone()));
            }
        }
    }
    if was.status != now.status {
        let why =
            now.note.as_deref().filter(|note| !note.is_empty()).map(|note| format!(": {note}")).unwrap_or_default();
        match now.status.as_str() {
            "needs-input" => out.push((format!("the agent stopped to ask{why}"), None)),
            "failed" => out.push((format!("the agent failed{why}"), None)),
            "done" | "dismissed" | "not-reproducible" => out.push((format!("marked {}{why}", now.status), None)),
            _ => {}
        }
    }
    for (key, review) in &now.reviews {
        if was.reviews.get(key).is_none_or(|had| had.at != review.at) {
            let found = if review.verdict == "passed" { "passed it" } else { "found changes needed" };
            let url = now.refs.iter().find(|r| &r.r#ref == key).and_then(|r| r.url.clone());
            let who = key.split_once(':').map_or(key.as_str(), |(_, rest)| rest);
            out.push((format!("a review of {who} {found}"), url));
        }
    }
    out
}

/// Append what happened to a task's timeline. A record write must never fail
/// because the timeline is unwritable, so this reports nothing.
pub fn note(store_dir: &Path, id: &str, at: &str, happened: &[(String, Option<String>)]) {
    if happened.is_empty() || std::fs::create_dir_all(dir(store_dir)).is_err() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(file_of(store_dir, id)) {
        for (text, url) in happened {
            let event = Event { at: at.to_string(), text: text.clone(), url: url.clone() };
            if let Ok(line) = serde_json::to_string(&event) {
                let _ = writeln!(file, "{line}");
            }
        }
    }
}

/// What has happened to a task, oldest first.
pub fn of(store_dir: &Path, id: &str) -> Vec<Event> {
    let Ok(text) = std::fs::read_to_string(file_of(store_dir, id)) else { return Vec::new() };
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn front(pr: Value, more: Value) -> Front {
        let mut pr = pr;
        let base = json!({ "ref": "github:o/r#7", "kind": "pr", "url": "https://github.com/o/r/pull/7" });
        pr.as_object_mut().unwrap().extend(base.as_object().unwrap().clone());
        let mut record = json!({ "id": "t-x", "status": "pr-open", "refs": [pr] });
        record.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(record).unwrap()
    }

    fn said(was: &Front, now: &Front) -> Vec<String> {
        changes(Some(was), now).into_iter().map(|(text, _)| text).collect()
    }

    #[test]
    fn a_write_says_what_changed_since_the_one_before() {
        let draft = front(json!({ "state": "draft", "ci": "pending", "lastCommitAt": "a" }), json!({}));
        assert!(changes(None, &draft).is_empty(), "a new record has no before");
        assert!(said(&draft, &draft).is_empty());

        let red = front(json!({ "state": "draft", "ci": "failing", "lastCommitAt": "a" }), json!({}));
        assert_eq!(said(&draft, &red), ["CI failed on o/r#7"]);
        assert_eq!(changes(Some(&draft), &red)[0].1.as_deref(), Some("https://github.com/o/r/pull/7"));

        // CI that leaves its wait for an approval says so, and one that goes on to an end says the end.
        let held = front(json!({ "state": "draft", "ci": "approval", "lastCommitAt": "a" }), json!({}));
        assert_eq!(said(&draft, &held), ["CI on o/r#7 waits for a maintainer's approval"]);
        assert_eq!(said(&held, &draft), ["CI on o/r#7 was approved and is running"]);
        assert_eq!(said(&held, &red), ["CI failed on o/r#7"]);

        let pushed =
            front(json!({ "state": "open", "ci": "passing", "lastCommitAt": "b", "openThreads": 2 }), json!({}));
        assert_eq!(
            said(&red, &pushed),
            [
                "o/r#7 marked ready for review",
                "new commits on o/r#7",
                "CI passed on o/r#7",
                "received review feedback on o/r#7: 2 open threads"
            ]
        );

        let reviews = json!({ "reviews": { "github:o/r#7": { "verdict": "changes-needed", "at": "t1" } } });
        let merged =
            front(json!({ "state": "merged", "ci": "passing", "lastCommitAt": "b", "openThreads": 2 }), reviews);
        assert_eq!(said(&pushed, &merged), ["o/r#7 merged", "a review of o/r#7 found changes needed"]);

        let asked = Front { status: "needs-input".into(), note: Some("which base?".into()), ..pushed.clone() };
        assert_eq!(said(&pushed, &asked), ["the agent stopped to ask: which base?"]);
    }

    #[test]
    fn what_happened_is_kept_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(of(tmp.path(), "t-x").is_empty());
        note(tmp.path(), "t-x", "2026-01-01T00:00:00Z", &[("CI failed on o/r#7".into(), Some("u".into()))]);
        note(tmp.path(), "t-x", "2026-01-01T00:05:00Z", &[("CI passed on o/r#7".into(), None)]);
        let events = of(tmp.path(), "t-x");
        assert_eq!(events.len(), 2);
        assert_eq!((events[0].text.as_str(), events[0].url.as_deref()), ("CI failed on o/r#7", Some("u")));
        assert_eq!(events[1].at, "2026-01-01T00:05:00Z");
    }
}

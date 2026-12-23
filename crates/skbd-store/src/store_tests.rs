//! The store and refs checks.
//!
//! Each test is one section of the spec, and each assertion carries the
//! sentence the spec gave its check.

use serde_json::{Value, json};

use crate::model::*;
use crate::reading::reading_of;
use crate::refs::*;
use crate::store::*;

fn with(mut base: Value, over: Value) -> Value {
    if let (Some(base), Value::Object(over)) = (base.as_object_mut(), over) {
        base.extend(over);
    }
    base
}

fn pr(r: &str, over: Value) -> Value {
    with(json!({ "ref": r, "kind": "pr", "state": "open" }), over)
}

fn issue(r: &str, over: Value) -> Value {
    with(json!({ "ref": r, "kind": "issue", "state": "open" }), over)
}

/// A record's frontmatter exactly as given.
fn raw(value: Value) -> Front {
    serde_json::from_value(value).unwrap()
}

fn front(over: Value) -> Front {
    raw(with(json!({ "id": "t-x", "status": "pr-open", "refs": [] }), over))
}

fn refs_of(values: Value) -> Vec<Ref> {
    serde_json::from_value(values).unwrap()
}

fn rec(id: &str, front: Front) -> Record {
    Record { id: id.to_string(), front: Some(front), ..Record::default() }
}

fn lane(front: &Front) -> &'static str {
    lane_of(Some(front), &Stack::default())
}

fn reasons(front: &Front) -> Vec<String> {
    reasons_of(Some(front), &Stack::default(), false)
}

fn urgency(front: &Front) -> u8 {
    urgency_of(Some(front), &Stack::default())
}

fn ids(rows: &[Record]) -> String {
    rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>().join(",")
}

#[test]
fn parse_ref_checks() {
    let parsed = parse_ref("github:nrwl/nx#36629").unwrap();
    assert_eq!((parsed.adapter.as_str(), parsed.id.as_str()), ("github", "nrwl/nx#36629"), "splits adapter and id");
    assert_eq!(parse_ref("jira:ABC-1").map(|parsed| parsed.adapter).as_deref(), Some("jira"), "any provider's prefix");
    assert_eq!(parse_ref("Not A Ref:1"), None, "rejects what is not a prefix");
    assert_eq!(parse_ref("nrwl/nx#1"), None, "rejects a bare id");
}

#[test]
fn anchor_ref_and_task_id_of() {
    let anchor = |values: Value| anchor_ref(&refs_of(values));
    assert_eq!(
        anchor(json!([pr("github:nrwl/nx#37730", json!({})), issue("github:nrwl/nx#36629", json!({}))])).as_deref(),
        Some("github:nrwl/nx#36629"),
        "an issue anchors over a pr"
    );
    assert_eq!(
        anchor(json!([issue("linear:NXC-4730", json!({})), issue("github:nrwl/nx#36629", json!({}))])),
        anchor(json!([issue("github:nrwl/nx#36629", json!({})), issue("linear:NXC-4730", json!({}))])),
        "order does not change the anchor"
    );
    assert_eq!(
        anchor(json!([pr("github:nrwl/nx#37730", json!({}))])).as_deref(),
        Some("github:nrwl/nx#37730"),
        "a pr-only task still anchors"
    );
    assert_eq!(
        task_id_of(&refs_of(json!([issue("github:nrwl/nx#36629", json!({}))]))).as_deref(),
        Some("t-nrwl-nx-36629"),
        "task id slugs the anchor"
    );
    assert_eq!(
        task_id_of(&refs_of(json!([issue("linear:NXC-4730", json!({}))]))).as_deref(),
        Some("t-nxc-4730"),
        "linear task id"
    );
}

#[test]
fn group_work_checks() {
    let i = |r: &str| issue(r, json!({}));
    let p = |r: &str| pr(r, json!({}));
    let closed = |r: &str| pr(r, json!({ "state": "closed" }));
    let edges = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    };
    let grouped = |items: Value, pairs: &[(&str, &str)], beyond: Value| {
        group_work(&refs_of(items), &edges(pairs), &refs_of(beyond))
    };
    let keys = |groups: &[Vec<Ref>]| -> Vec<Vec<String>> {
        groups.iter().map(|g| g.iter().map(|r| r.r#ref.clone()).collect()).collect()
    };
    let none = || json!([]);

    assert_eq!(
        keys(&grouped(json!([i("github:o/r#1"), i("github:o/r#2")]), &[], none())),
        [vec!["github:o/r#1"], vec!["github:o/r#2"]],
        "unlinked items are each their own work"
    );
    assert_eq!(
        keys(&grouped(json!([i("github:o/r#1"), p("github:o/r#2")]), &[("github:o/r#2", "github:o/r#1")], none())),
        [vec!["github:o/r#1", "github:o/r#2"]],
        "an issue a pr claims is only a reference on the pr"
    );
    assert_eq!(
        keys(&grouped(
            json!([i("linear:A-1"), p("github:o/r#2"), p("github:o/r#3")]),
            &[("linear:A-1", "github:o/r#2"), ("linear:A-1", "github:o/r#3")],
            none()
        )),
        [vec!["github:o/r#2", "linear:A-1"], vec!["github:o/r#3", "linear:A-1"]],
        "two prs sharing a ticket are never joined; each carries the ticket"
    );
    assert_eq!(
        keys(&grouped(
            json!([i("linear:A-1"), i("github:o/r#1"), p("github:o/r#2")]),
            &[("linear:A-1", "github:o/r#1"), ("github:o/r#2", "github:o/r#1")],
            none()
        )),
        [vec!["github:o/r#1", "github:o/r#2", "linear:A-1"]],
        "a ticket on a claimed issue follows the issue onto the pr"
    );
    assert_eq!(
        keys(&grouped(json!([i("linear:A-1"), i("github:o/r#1")]), &[("linear:A-1", "github:o/r#1")], none())),
        [vec!["github:o/r#1", "linear:A-1"]],
        "an issue and its ticket with no pr are one piece of work"
    );
    assert_eq!(
        keys(&grouped(json!([i("github:o/r#1"), closed("github:o/r#2")]), &[("github:o/r#2", "github:o/r#1")], none())),
        [vec!["github:o/r#1", "github:o/r#2"]],
        "a closed pr claims nothing; it stays as history on its issue"
    );
    assert_eq!(
        keys(&grouped(
            json!([i("github:o/r#1"), closed("github:o/r#2"), p("github:o/r#3")]),
            &[("github:o/r#2", "github:o/r#1"), ("github:o/r#3", "github:o/r#1")],
            none()
        )),
        [vec!["github:o/r#1", "github:o/r#2", "github:o/r#3"]],
        "and never joins an open pr to that issue by itself"
    );

    let unseen = grouped(json!([p("github:o/r#1")]), &[("github:o/r#1", "github:o/r#99")], none());
    assert_eq!(keys(&unseen), [vec!["github:o/r#1", "github:o/r#99"]], "a ref the scan never fetched rides along");
    assert!(unseen[0][1].unresolved, "and is marked unresolved");

    let looked_up = grouped(
        json!([p("github:o/r#1"), p("github:o/r#2")]),
        &[("github:o/r#1", "github:o/r#99"), ("github:o/r#2", "github:o/r#99")],
        json!([i("github:o/r#99")]),
    );
    assert_eq!(
        (looked_up[0][1].kind.as_str(), looked_up[0][1].beyond),
        ("issue", true),
        "a looked-up ref shows as what it is"
    );
    assert_eq!(looked_up.len(), 2, "and is not work by itself, nor a reason to join two prs");
    assert_eq!(
        keys(&grouped(
            json!([p("github:o/r#1"), i("linear:A-1")]),
            &[("linear:A-1", "github:o/r#1"), ("linear:A-1", "github:o/r#50")],
            json!([pr("github:o/r#50", json!({ "state": "merged" }))])
        )),
        [vec!["github:o/r#1", "linear:A-1"]],
        "a looked-up pr is never a reference on another pr"
    );
    assert_eq!(
        grouped(json!([i("linear:NXC-1"), p("github:o/r#5")]), &[("linear:nxc-1", "github:o/r#5")], none()).len(),
        1,
        "case differences do not split work"
    );
}

#[test]
fn lane_of_checks() {
    let one = |over: Value| lane(&front(json!({ "refs": [pr("github:o/r#1", over)] })));
    assert_eq!(one(json!({ "mergeable": "CONFLICTING" })), "mine", "a conflicting pr is yours");
    assert_eq!(one(json!({ "mergeStateStatus": "BEHIND" })), "mine", "a behind pr is yours");
    assert_eq!(one(json!({ "ci": "failing" })), "mine", "a red pr is yours");
    assert_eq!(one(json!({ "reviewDecision": "CHANGES_REQUESTED" })), "mine", "changes requested is yours");
    assert_eq!(one(json!({ "reviewDecision": "APPROVED" })), "mine", "an approved pr is yours to land");
    assert_eq!(lane(&front(json!({ "status": "needs-input" }))), "mine", "needs-input is yours");
    assert_eq!(lane(&front(json!({ "status": "failed" }))), "mine", "a failed agent is yours");
    assert_eq!(one(json!({ "ci": "pending" })), "active", "pending ci is in flight");
    assert_eq!(lane(&front(json!({ "status": "running" }))), "active", "a running agent is in flight");
    assert_eq!(one(json!({ "ci": "passing" })), "review", "a green unreviewed pr waits on a reviewer");
    assert_eq!(lane(&front(json!({ "status": "triaged" }))), "todo", "a triaged task with no pr is a todo");
    assert_eq!(lane(&front(json!({ "status": "done" }))), "done", "a terminal status is done");
    assert_eq!(
        lane(&front(json!({ "refs": [
            pr("github:o/r#1", json!({ "state": "merged" })),
            issue("github:o/r#2", json!({ "state": "closed" })),
        ] }))),
        "done",
        "a merged pr with a closed issue is done"
    );
    assert_eq!(
        lane(&front(json!({ "refs": [
            pr("github:o/r#1", json!({ "ci": "pending" })),
            pr("github:o/r#2", json!({ "ci": "failing" })),
        ] }))),
        "mine",
        "red beats pending, because the worst answer wins"
    );
    assert_eq!(lane_of(None, &Stack::default()), "broken", "a broken record is its own lane");
}

#[test]
fn urgency_of_and_sort_lane() {
    let approved = front(json!({ "refs": [pr("github:o/r#1", json!({ "reviewDecision": "APPROVED" }))] }));
    let conflict = front(json!({ "refs": [pr("github:o/r#2", json!({ "mergeable": "CONFLICTING" }))] }));
    assert!(
        urgency(&front(json!({ "status": "needs-input" }))) < urgency(&approved),
        "an idling agent outranks an approved pr"
    );
    assert!(urgency(&approved) < urgency(&conflict), "an approved pr outranks a conflict");

    let stack = Stack::default();
    let mine = vec![
        rec(
            "stale-conflict",
            front(json!({
                "updated": "2026-11-18T00:00:00Z",
                "refs": [pr("github:o/r#1", json!({ "mergeable": "CONFLICTING" }))],
            })),
        ),
        rec("old-idle", front(json!({ "status": "needs-input", "updated": "2026-01-01T00:00:00Z" }))),
    ];
    assert_eq!(
        ids(&sort_lane("mine", mine, &stack)),
        "old-idle,stale-conflict",
        "mine sorts by urgency, not by recency"
    );

    let review = vec![
        rec("fresh", front(json!({ "updated": "2026-11-18T00:00:00Z" }))),
        rec("ignored", front(json!({ "updated": "2026-10-01T00:00:00Z" }))),
    ];
    assert_eq!(
        ids(&sort_lane("review", review, &stack)),
        "ignored,fresh",
        "review sorts oldest first, so the ignored pr rises"
    );

    let todo =
        vec![rec("low", front(json!({ "confidence": "low" }))), rec("high", front(json!({ "confidence": "high" })))];
    assert_eq!(ids(&sort_lane("todo", todo, &stack)), "high,low", "todo leads with the clearest fix");

    // The JS map lists its lanes in board order. The Rust one is sorted by
    // name, so only the set of lanes is compared here.
    let grouped = lanes(
        vec![rec("a", front(json!({ "status": "triaged" }))), rec("b", front(json!({ "status": "running" })))],
        &stack,
    );
    let mut wanted = LANES.to_vec();
    wanted.sort();
    assert_eq!(
        grouped.keys().copied().collect::<Vec<_>>(),
        wanted,
        "lanes groups every record and keeps every lane present"
    );
    assert_eq!((ids(&grouped["todo"]), ids(&grouped["active"])), ("a".to_string(), "b".to_string()));
}

#[test]
fn an_agent_on_the_task_outranks_its_problems() {
    let with_pr =
        |status: &str, over: Value| lane(&front(json!({ "status": status, "refs": [pr("github:o/r#1", over)] })));
    assert_eq!(
        with_pr("running", json!({ "mergeStateStatus": "BEHIND" })),
        "active",
        "a stale pr being rebased is in flight, not still yours"
    );
    assert_eq!(
        with_pr("queued", json!({ "mergeable": "CONFLICTING" })),
        "active",
        "a conflicting pr with a queued agent is in flight"
    );
    assert_eq!(
        with_pr("needs-input", json!({ "mergeStateStatus": "BEHIND" })),
        "mine",
        "but an agent that stopped to ask is still yours"
    );
}

#[test]
fn stacks() {
    let task = |id: &str, refs: Value| {
        rec(id, front(json!({ "id": id, "title": id, "refs": refs, "updated": "2026-11-01T00:00:00Z" })))
    };
    let bottom = task(
        "t-bottom",
        json!([pr("github:o/r#1", json!({ "headRefName": "a", "baseRefName": "main", "reviewDecision": "APPROVED" }))]),
    );
    let middle = task(
        "t-middle",
        json!([pr("github:o/r#2", json!({ "headRefName": "b", "baseRefName": "a", "reviewDecision": "APPROVED" }))]),
    );
    let top = task("t-top", json!([pr("github:o/r#3", json!({ "headRefName": "c", "baseRefName": "b" }))]));
    let other = task("t-other", json!([pr("github:x/y#2", json!({ "headRefName": "z", "baseRefName": "a" }))]));
    let all = vec![top, other, middle.clone(), bottom.clone()];
    let stack = stack_index(&all);

    assert_eq!(
        stack.base_of.get("github:o/r#2").map(String::as_str),
        Some("github:o/r#1"),
        "a pr based on another open pr is stacked on it"
    );
    assert_eq!(stack.parents_of["t-top"][0].task, "t-middle", "the stack is followed across tasks");
    assert_eq!(stack.children_of["t-bottom"][0].task, "t-middle", "and read from below");
    assert!(!stack.base_of.contains_key("github:x/y#2"), "the same branch name in another repo is not a stack");
    assert!(!stack.parents_of.contains_key("t-bottom"), "the bottom of the stack has no parent");

    assert_eq!(lane_of(bottom.front.as_ref(), &stack), "mine", "an approved pr at the bottom can land, so it is yours");
    assert_eq!(lane_of(middle.front.as_ref(), &stack), "review", "an approved pr above it cannot, so it is not");
    assert_eq!(
        reasons_of(middle.front.as_ref(), &stack, false),
        ["o/r#2 is approved, waiting on o/r#1 under it"],
        "and its badge says what it waits on"
    );
    let stale = front(json!({ "refs": [
        pr("github:o/r#2", json!({ "headRefName": "b", "baseRefName": "a", "mergeStateStatus": "BEHIND" })),
    ] }));
    assert_eq!(
        reasons_of(Some(&stale), &stack, false),
        ["o/r#2 needs restacking on o/r#1"],
        "a stale stacked pr names what to restack on"
    );
    let landed = task(
        "t-bottom",
        json!([pr("github:o/r#1", json!({ "headRefName": "a", "baseRefName": "main", "state": "merged" }))]),
    );
    assert!(
        !stack_index(&[landed, middle]).base_of.contains_key("github:o/r#2"),
        "once the parent merges the child is no longer stacked"
    );

    let grouped = lanes(all, &stack);
    let review: Vec<String> = grouped["review"].iter().map(|r| format!("{}:{}", r.id, r.stack_depth)).collect();
    assert_eq!(review.join(" "), "t-other:0 t-middle:0 t-top:1", "in a column a child sits directly under its parent");
}

#[test]
fn somebody_elses_pr() {
    let theirs = |over: Value| pr("github:o/r#9", with(json!({ "theirs": true, "author": "contributor" }), over));
    let with_issue = |p: Value| {
        front(json!({ "status": "triaged", "refs": [issue("github:o/r#1", json!({ "state": "open" })), p] }))
    };
    let ready = json!({
        "state": "open", "reviewDecision": "APPROVED", "ci": "passing",
        "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
    });

    assert_eq!(
        lane(&with_issue(theirs(json!({ "ci": "passing" })))),
        "community",
        "an assigned issue with a community pr open is not a todo"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "ci": "failing" })))),
        "community",
        "their red ci is theirs to fix, so it is still not your move"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "mergeable": "CONFLICTING" })))),
        "community",
        "nor are their conflicts"
    );
    assert_eq!(
        reasons(&with_issue(theirs(json!({ "ci": "failing" })))),
        ["o/r#9 (@contributor) CI failed"],
        "but the card still says what is wrong, and whose it is"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "reviewDecision": "APPROVED" })))),
        "mine",
        "an approved community pr is yours to land"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "reviewDecision": "APPROVED", "mergeable": "CONFLICTING" })))),
        "mine",
        "an approved community pr that conflicts is still yours to see through"
    );
    let locked = json!({ "reviewDecision": "APPROVED", "mergeable": "CONFLICTING", "readOnly": true });
    assert_eq!(
        lane(&with_issue(theirs(locked.clone()))),
        "community",
        "unless its branch takes no push from you, since only its author can fix it"
    );
    assert_eq!(
        reasons(&with_issue(theirs(locked)))[1],
        "o/r#9 (@contributor) takes no maintainer pushes, so the fix is its author's",
        "and the card says so"
    );
    assert_eq!(
        lane(&with_issue(theirs(with(ready.clone(), json!({ "readOnly": true }))))),
        "ready",
        "a read-only branch that is green is still ready to merge"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "reviewDecision": "APPROVED", "ci": "failing" })))),
        "mine",
        "so is one with a red check"
    );
    assert_eq!(lane(&with_issue(theirs(ready))), "ready", "a green, mergeable one is ready to merge");
    assert_eq!(
        reasons(&with_issue(theirs(json!({ "reviewDecision": "APPROVED", "ci": "failing" })))),
        ["o/r#9 (@contributor) CI failed", "o/r#9 (@contributor) is approved but cannot land yet"],
        "and its badge does not claim it can land"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "reviewDecision": "APPROVED", "ci": "pending" })))),
        "active",
        "an approved community pr whose ci is still running is in progress"
    );
    assert_eq!(
        reasons(&with_issue(theirs(json!({ "reviewDecision": "APPROVED", "ci": "pending" })))),
        ["o/r#9 (@contributor) is approved, waiting on CI"],
        "and says it is waiting on ci rather than that it can land"
    );
    assert_eq!(
        lane(&with_issue(theirs(json!({ "state": "closed" })))),
        "todo",
        "once their pr closes unmerged the issue is a todo again"
    );
    assert_eq!(
        lane(&front(json!({ "refs": [
            theirs(json!({ "ci": "passing" })),
            pr("github:o/r#10", json!({ "ci": "passing" })),
        ] }))),
        "review",
        "your own pr beside theirs keeps the task in review, not with the community"
    );
    assert_eq!(
        lane(&with_issue(pr("github:o/r#9", json!({ "ci": "failing" })))),
        "mine",
        "your own red ci is still your move"
    );
    assert_eq!(
        lane(&front(json!({ "status": "triaged", "refs": [pr("github:o/r#7", json!({ "theirs": true }))] }))),
        "community",
        "and the assigned community pr sits with others"
    );
}

#[test]
fn changes_requested_whose_turn() {
    let cr = |over: Value| pr("github:o/r#4", with(json!({ "reviewDecision": "CHANGES_REQUESTED" }), over));
    let theirs = |over: Value| cr(with(json!({ "theirs": true, "author": "c" }), over));
    let one = |r: Value| front(json!({ "refs": [r] }));

    assert_eq!(
        lane(&one(cr(json!({ "pushedSinceReview": false })))),
        "mine",
        "on your pr with nothing pushed since, it is yours"
    );
    assert_eq!(
        lane(&one(cr(json!({ "pushedSinceReview": true })))),
        "review",
        "once you have pushed, it is the reviewer's"
    );
    assert_eq!(
        reasons(&one(cr(json!({ "pushedSinceReview": true })))),
        ["o/r#4 changes pushed, waiting on a re-review"],
        "and the badge says so"
    );
    assert_eq!(
        lane(&one(theirs(json!({ "pushedSinceReview": false })))),
        "community",
        "on their pr with nothing pushed, it is with them"
    );
    assert_eq!(
        lane(&one(theirs(json!({ "pushedSinceReview": true, "changesRequestedByMe": true })))),
        "reading",
        "they pushed after your review, so it is yours to read again"
    );
    assert_eq!(
        lane(&one(theirs(json!({ "pushedSinceReview": true, "changesRequestedByMe": false })))),
        "community",
        "they pushed after somebody else's review, so it is not"
    );
    assert_eq!(
        lane(&one(cr(json!({ "pushedSinceReview": null })))),
        "mine",
        "a scan that could not tell is treated as not pushed"
    );
}

#[test]
fn review_threads_decide_whose_turn_changes_requested_is() {
    let mine = |over: Value| pr("github:o/r#1", with(json!({ "lastCommitAt": "2026-11-10T00:00:00Z" }), over));
    let one = |r: Value| front(json!({ "refs": [r] }));

    let settled = mine(json!({ "reviewDecision": "CHANGES_REQUESTED", "threadsResolved": true }));
    assert_eq!(
        lane(&one(settled.clone())),
        "review",
        "changes requested with every thread resolved waits on the reviewer"
    );
    assert_eq!(reasons(&one(settled)), ["o/r#1 review threads resolved, waiting on a re-review"], "and says so");

    let pushed = mine(json!({ "reviewDecision": "CHANGES_REQUESTED", "pushedSinceReview": true, "openThreads": 2 }));
    assert_eq!(lane(&one(pushed.clone())), "mine", "a push with threads answered since leaves it yours");
    assert_eq!(
        reasons(&one(pushed)),
        ["o/r#1 has changes requested, 2 threads answered since the push"],
        "and says how many"
    );
    let quiet = mine(json!({ "reviewDecision": "CHANGES_REQUESTED", "pushedSinceReview": true, "openThreads": 0 }));
    assert_eq!(lane(&one(quiet)), "review", "a push with none open is the reviewer's");
}

#[test]
fn feedback_waiting_on_a_task() {
    let mine = |over: Value| pr("github:o/r#1", with(json!({ "lastCommitAt": "2026-11-10T00:00:00Z" }), over));
    let ticket = || json!({ "ref": "linear:NXA-1", "kind": "issue" });
    let issue = || json!({ "ref": "github:o/r#2", "kind": "issue" });
    let said = |author: &str, at: &str| -> FeedbackItem {
        serde_json::from_value(json!({
            "kind": "comment", "author": author, "at": at, "url": null, "body": format!("{author} at {at}"),
        }))
        .unwrap()
    };
    let reader = |r: &str| -> Option<Feedback> {
        let items = match r {
            "github:o/r#1" => vec![said("ada", "2026-11-09T00:00:00Z"), said("ada", "2026-11-12T00:00:00Z")],
            "github:o/r#2" => vec![said("bo", "2026-11-11T00:00:00Z")],
            "linear:NXA-1" => vec![said("Cy", "2026-11-13T00:00:00Z")],
            _ => return None,
        };
        Some(Feedback { stamp: None, items })
    };
    let waiting = |refs: Value, over: Value| -> Vec<String> {
        feedback_of(&front(with(json!({ "refs": refs }), over)), &[], reader)
            .iter()
            .map(|i| format!("{} {}", i.r#ref.as_deref().unwrap_or_default(), i.author.as_deref().unwrap_or_default()))
            .collect()
    };
    let nothing: [&str; 0] = [];

    assert_eq!(
        waiting(json!([mine(json!({})), issue(), ticket()]), json!({})),
        ["github:o/r#2 bo", "github:o/r#1 ada", "linear:NXA-1 Cy"],
        "comments after the last commit wait, oldest first, from the pr, the issue and the ticket"
    );
    assert_eq!(
        waiting(json!([mine(json!({ "lastCommitAt": "2026-11-14T00:00:00Z" })), issue(), ticket()]), json!({})),
        nothing,
        "a commit after them clears them"
    );
    assert_eq!(
        waiting(json!([mine(json!({ "ref": "github:o/r#5", "reviewDecision": "CHANGES_REQUESTED" }))]), json!({})),
        nothing,
        "changes requested with nothing new said is not feedback"
    );
    assert_eq!(
        waiting(json!([mine(json!({})), issue(), ticket()]), json!({ "feedbackDismissedAt": "2026-11-12T12:00:00Z" })),
        ["linear:NXA-1 Cy"],
        "dismissing sets aside what was there"
    );
    assert_eq!(
        waiting(json!([mine(json!({ "theirs": true })), ticket()]), json!({})),
        nothing,
        "a comment on somebody else's pr is not yours to answer"
    );
    assert_eq!(
        waiting(json!([mine(json!({ "state": "merged" })), ticket()]), json!({})),
        nothing,
        "a merged pr has nothing left to address"
    );
    assert_eq!(
        waiting(
            json!([mine(json!({})), pr("github:o/r#3", json!({ "lastCommitAt": "2026-11-11T12:00:00Z" })), issue()]),
            json!({})
        ),
        ["github:o/r#1 ada"],
        "an issue comment is measured against the newest commit"
    );

    let ignored = ["ADA".to_string()];
    let kept = feedback_of(&front(json!({ "refs": [mine(json!({})), issue(), ticket()] })), &ignored, reader);
    assert_eq!(kept.len(), 2, "an ignored author never counts, whatever the case");
}

#[test]
fn a_ticket_filed_after_somebody_elses_pr_merged() {
    let theirs = |merged_at: Option<&str>| {
        let over = merged_at.map_or(json!({}), |at| json!({ "mergedAt": at }));
        pr("github:o/r#1", with(json!({ "state": "merged", "theirs": true }), over))
    };
    let ticket = |over: Value| with(json!({ "ref": "linear:NXA-1", "kind": "issue", "stateType": "unstarted" }), over);
    let lane = |refs: Value| lane(&front(json!({ "status": "triaged", "refs": refs })));

    assert_eq!(
        lane(json!([ticket(json!({ "createdAt": "2026-11-25T00:00:00Z" })), theirs(Some("2026-06-01T00:00:00Z"))])),
        "todo",
        "a ticket filed after somebody's pr merged is still to do"
    );
    assert_eq!(
        lane(json!([ticket(json!({ "createdAt": "2026-05-01T00:00:00Z" })), theirs(Some("2026-06-01T00:00:00Z"))])),
        "done",
        "a ticket their pr answered is done with"
    );
    assert_eq!(
        lane(json!([ticket(json!({})), theirs(None)])),
        "done",
        "with no dates to compare, the merged pr settles it"
    );
}

#[test]
fn rolling_refs_up_onto_the_task() {
    let roll = rollup(&raw(json!({ "refs": [
        { "ref": "github:o/r#1", "kind": "issue", "labels": ["type: bug", "scope: core", "priority: medium"] },
        { "ref": "linear:A-1", "kind": "issue", "priority": 2, "project": "Caching", "labels": ["Scope: Core", "customer"] },
        { "ref": "github:o/r#9", "kind": "issue", "beyond": true, "labels": ["priority: critical", "not-mine"] },
    ] })));
    assert_eq!(
        roll.priority,
        Some(Priority { rank: 2, name: "high" }),
        "priority is the most pressing any ref carries"
    );
    assert_eq!(roll.labels, ["customer", "scope: core", "type: bug"], "a priority label is not repeated as a label");
    assert_eq!(roll.projects, ["Caching"], "projects come from linear");
    assert_eq!(rollup(&raw(json!({ "refs": [] }))).priority, None, "a task with nothing to say has no priority");
    assert_eq!(
        rollup(&raw(json!({ "refs": [{ "ref": "github:o/r#1", "labels": ["priority: low"] }] }))).priority,
        Some(Priority { rank: 4, name: "low" }),
        "a github priority label counts when linear says nothing"
    );
}

#[test]
fn finished_issues() {
    let gh = |state: &str| json!({ "ref": "github:o/r#9", "kind": "issue", "state": state });
    let lin =
        |state_type: &str| json!({ "ref": "linear:NXC-1", "kind": "issue", "state": "x", "stateType": state_type });
    let of = |refs: Value| lane(&front(json!({ "refs": refs })));

    assert_eq!(of(json!([gh("closed")])), "done", "a closed issue with no pr is done");
    assert_eq!(of(json!([gh("open")])), "todo", "an open one is still to start");
    assert_eq!(of(json!([lin("duplicate")])), "done", "a duplicate ticket is finished");
    assert_eq!(of(json!([lin("backlog")])), "todo", "a backlog ticket is not");
    assert_eq!(
        of(json!([gh("closed"), lin("started")])),
        "todo",
        "a closed issue beside a live ticket keeps the task open"
    );
    let grouped = lanes(vec![rec("t-x", front(json!({ "refs": [lin("duplicate")] })))], &Stack::default());
    assert_eq!(
        grouped.values().map(Vec::len).sum::<usize>(),
        0,
        "a task that is only duplicate tickets is left off the board"
    );
}

#[test]
fn drafts() {
    let draft = |over: Value| pr("github:o/r#1", with(json!({ "state": "draft", "ci": "passing" }), over));
    let of = |r: Value| front(json!({ "refs": [r] }));

    assert_eq!(lane(&of(draft(json!({})))), "mine", "your green draft waits on you to mark it ready");
    assert!(
        reasons(&of(draft(json!({}))))
            .contains(&"o/r#1 is a draft with green CI: mark it ready for review".to_string()),
        "and the card says so"
    );
    assert_eq!(
        lane(&of(draft(json!({ "ci": "pending" })))),
        "active",
        "a draft whose checks are running is in progress"
    );
    assert_eq!(lane(&of(draft(json!({ "ci": "none" })))), "review", "a draft with no checks stays in review");
    assert_eq!(lane(&of(draft(json!({ "state": "open" })))), "review", "the same PR out of draft is in review");
    assert_eq!(
        lane(&of(draft(json!({ "theirs": true, "author": "c" })))),
        "community",
        "somebody else's green draft is theirs to mark ready"
    );
}

#[test]
fn a_green_draft_on_a_draft_waits_for_it() {
    let task = |id: &str, r: Value| rec(id, front(json!({ "id": id, "title": id, "refs": [r] })));
    let base = |state: &str| {
        task("t-base", pr("github:o/r#1", json!({ "state": state, "ci": "passing", "headRefName": "a" })))
    };
    let top = task(
        "t-top",
        pr("github:o/r#2", json!({ "state": "draft", "ci": "passing", "headRefName": "b", "baseRefName": "a" })),
    );

    let stack = stack_index(&[base("draft"), top.clone()]);
    assert_eq!(lane_of(base("draft").front.as_ref(), &stack), "mine", "the draft at the bottom is yours to mark ready");
    assert_eq!(lane_of(top.front.as_ref(), &stack), "review", "the draft on it is not, until that is done");
    assert_eq!(
        reasons_of(top.front.as_ref(), &stack, false),
        ["o/r#2 is a draft with green CI, waiting on o/r#1 under it to be marked ready"],
        "and its badge says what it waits on"
    );

    let stack = stack_index(&[base("open"), top.clone()]);
    assert_eq!(lane_of(top.front.as_ref(), &stack), "mine", "once its base is out of draft it is yours to mark ready");
}

#[test]
fn ready_to_merge() {
    let ready = |over: Value| {
        let base = json!({
            "reviewDecision": "APPROVED", "ci": "passing", "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
        });
        pr("github:o/r#1", with(base, over))
    };
    let of = |r: Value| lane(&front(json!({ "refs": [r] })));

    assert_eq!(of(ready(json!({}))), "ready", "approved, green and mergeable is ready to merge");
    assert_eq!(of(ready(json!({ "ci": "pending" }))), "active", "checks still running is not");

    let mut sent = front(json!({ "refs": [ready(json!({ "lastCommitAt": "2026-01-01T00:00:00Z" }))] }));
    note_addressing(&mut sent, "2026-01-02T00:00:00Z");
    assert_eq!(lane(&sent), "mine", "one whose feedback is being addressed is your move");
    assert!(reasons(&sent).iter().any(|r| r.contains("feedback is being addressed")), "and the card says why");
    sent.refs[0].last_commit_at = Some("2026-01-03T00:00:00Z".to_string());
    assert_eq!(lane(&sent), "ready", "a push since puts it back");
    let mut theirs = front(json!({ "refs": [ready(json!({ "theirs": true, "author": "c" }))] }));
    note_addressing(&mut theirs, "2026-01-02T00:00:00Z");
    assert_eq!(theirs.addressing, None, "nothing is noted for somebody else's pr");

    assert_eq!(of(ready(json!({ "ci": "none" }))), "mine", "no checks at all is not: nothing has passed");
    assert_eq!(of(ready(json!({ "mergeStateStatus": "BEHIND" }))), "mine", "a branch behind its base is not");
    assert_eq!(of(ready(json!({ "mergeStateStatus": "BLOCKED" }))), "mine", "one GitHub will not merge yet is not");
    assert_eq!(of(ready(json!({ "mergeable": "UNKNOWN" }))), "mine", "unknown mergeability is not");
    assert_eq!(of(ready(json!({ "state": "draft" }))), "mine", "a draft is not");
    assert_eq!(of(ready(json!({ "reviewDecision": "REVIEW_REQUIRED" }))), "review", "not yet approved is not");
    assert_eq!(
        of(ready(json!({ "theirs": true, "author": "c" }))),
        "ready",
        "somebody else's pr that is ready is ready too"
    );
    assert_eq!(
        lane(&front(json!({ "refs": [ready(json!({})), pr("github:o/r#2", json!({ "ci": "failing" }))] }))),
        "mine",
        "a ready pr beside one of yours that is failing is still your move"
    );
    assert_eq!(
        lane(&front(json!({ "status": "running", "refs": [ready(json!({}))] }))),
        "active",
        "an agent still working on it keeps it in motion"
    );
}

#[test]
fn badges_the_board_shows() {
    let brief = |f: Front| reasons_of(Some(&f), &Stack::default(), true);
    let nothing: [&str; 0] = [];
    assert_eq!(
        brief(front(json!({ "refs": [pr("github:o/r#1", json!({ "ci": "failing", "reviewDecision": "APPROVED" }))] }))),
        nothing,
        "a pr's ci and review state are left to its row"
    );
    assert_eq!(
        brief(front(json!({ "refs": [pr("github:o/r#1", json!({ "mergeable": "CONFLICTING" }))] }))),
        nothing,
        "so are conflicts"
    );
    assert_eq!(
        brief(front(json!({ "status": "needs-input" }))),
        ["agent is waiting on you"],
        "an agent waiting on you still gets a badge"
    );
    let came_back = pr(
        "github:o/r#1",
        json!({
            "theirs": true, "author": "c", "reviewDecision": "CHANGES_REQUESTED",
            "pushedSinceReview": true, "changesRequestedByMe": true,
        }),
    );
    assert_eq!(
        brief(front(json!({ "refs": [came_back] }))),
        ["o/r#1 (@c) pushed since your review, so look again"],
        "so does a pr that came back after your review"
    );
    assert_eq!(
        reasons(&front(json!({ "refs": [pr("github:o/r#1", json!({ "ci": "failing" }))] }))),
        ["o/r#1 CI failed"],
        "the terminal still gets every line"
    );
    assert_eq!(reasons_of(None, &Stack::default(), false), ["unparseable record"]);
}

#[test]
fn a_manual_hold() {
    let commit = |at: &str| pr("github:o/r#1", json!({ "ci": "failing", "lastCommitAt": at }));
    let mine = front(json!({ "refs": [commit("2026-11-01T00:00:00Z")] }));
    assert_eq!(lane(&mine), "mine", "before a hold it is yours");

    let held = Front { hold: Some(hold_for(&mine, Some("asked for a repro"))), ..mine.clone() };
    assert_eq!(lane(&held), "community", "a held task waits with the community");
    assert_eq!(reasons(&held)[0], "held: waiting on the community (asked for a repro)", "and says why");

    let moved = Front { refs: refs_of(json!([commit("2026-11-09T00:00:00Z")])), ..held.clone() };
    assert_eq!(lane(&moved), "mine", "the hold lapses when the branch moves");
    assert_eq!(reasons(&moved)[0], "the hold lapsed: the branch moved", "and the card says it lapsed");
    assert_eq!(
        lane(&Front { status: "needs-input".into(), ..held.clone() }),
        "mine",
        "an agent that stopped to ask outranks a hold"
    );
    assert_eq!(lane(&Front { status: "done".into(), ..held }), "done", "a finished task is done whatever was held");
}

#[test]
fn a_hold_is_over_once_the_work_lands() {
    let ticket = || json!({ "ref": "linear:NXC-9", "kind": "issue", "stateType": "started" });
    let theirs = |state: &str| pr("github:o/r#1", json!({ "state": state, "theirs": true }));
    let own = |state: &str| pr("github:o/r#2", json!({ "state": state }));
    let held = |before: Value| {
        let task = front(json!({ "status": "pr-open", "refs": before }));
        Front { hold: Some(hold_for(&task, None)), ..task }
    };
    let then = |task: Front, after: Value| Front { refs: refs_of(after), ..task };

    let merged = then(held(json!([theirs("open")])), json!([theirs("merged")]));
    assert_eq!((lane(&merged), hold_of(&merged)), ("done", None), "somebody else's PR that merged leaves the board");
    let closed = then(held(json!([theirs("open")])), json!([theirs("closed")]));
    assert_eq!(lane(&closed), "done", "and so does one that was closed with nothing else open");
    let one = then(held(json!([theirs("open"), own("open")])), json!([theirs("open"), own("merged")]));
    assert_eq!(lane(&one), "community", "a PR that is still open is still waited on");
    let left = then(held(json!([own("open"), ticket()])), json!([own("merged"), ticket()]));
    assert_eq!(lane(&left), "mine", "a ticket that is left open is yours again");
    assert_eq!(reasons(&left)[0], "the hold lapsed: the PR merged");

    let after = held(json!([own("merged"), ticket()]));
    assert_eq!(lane(&after), "community", "a hold placed after the merge waits for something else");
    let back = Front { reopened: Some("2026-12-01T00:00:00Z".into()), ..held(json!([theirs("merged")])) };
    assert_eq!(lane(&back), "community", "and so does one on a task that was put back");
}

#[test]
fn reasons_of_names_the_pr_and_the_problem() {
    let stale = front(json!({ "refs": [
        pr("github:nrwl/nx#37730", json!({ "mergeStateStatus": "BEHIND", "ci": "failing" })),
    ] }));
    assert_eq!(reasons(&stale), ["nrwl/nx#37730 is behind its base", "nrwl/nx#37730 CI failed"]);

    let running = front(json!({ "refs": [pr("github:o/r#1", json!({ "ci": "pending", "ciFailed": 1 }))] }));
    assert_eq!(lane(&running), "active", "a PR with a red check and CI still running is active");
    assert_eq!(reasons(&running), ["o/r#1 CI still running, 1 failed so far"], "its card says how many failed so far");
}

#[test]
fn somebody_elses_pr_that_merged() {
    let ticket = || json!({ "ref": "linear:NXC-9", "kind": "issue", "stateType": "backlog" });
    let pr = |state: &str, theirs: bool| json!({ "ref": format!("github:o/r#{}", if theirs { 5 } else { 6 }), "kind": "pr", "state": state, "theirs": theirs });
    let lane = |status: &str, refs: Value| lane(&front(json!({ "status": status, "refs": refs })));

    assert_eq!(lane("pr-open", json!([ticket(), pr("merged", true)])), "done", "finishes the task, open ticket or not");
    assert_eq!(lane("triaged", json!([ticket(), pr("closed", true)])), "todo", "one that only closed does not");
    assert_eq!(
        lane("triaged", json!([ticket(), pr("merged", false)])),
        "todo",
        "nor does a merged pr of your own while its ticket is open"
    );
    assert_eq!(
        lane("pr-open", json!([ticket(), pr("merged", true), pr("open", false)])),
        "review",
        "nor theirs while one of yours is still open"
    );
}

#[test]
fn linear_tickets_handed_to_somebody_else() {
    let ticket = || json!({ "ref": "linear:NXC-1", "kind": "issue", "stateType": "unstarted", "handedTo": "Sam" });
    let pr = |state: &str| json!({ "ref": "github:o/r#9", "kind": "pr", "state": state });
    let handed = |refs: Value| handed_off(&raw(json!({ "refs": refs }))).map(str::to_string);

    assert_eq!(handed(json!([ticket()])).as_deref(), Some("Sam"), "a task that was only the ticket goes with it");
    assert_eq!(handed(json!([ticket(), pr("open")])), None, "an open PR of yours keeps the task");
    assert_eq!(handed(json!([ticket(), pr("merged")])).as_deref(), Some("Sam"), "a merged one does not");
    assert_eq!(
        handed(json!([ticket(), { "ref": "github:o/r#1", "kind": "issue", "state": "open" }])),
        None,
        "an issue still assigned to you keeps the task"
    );
    assert_eq!(
        handed(json!([{ "ref": "linear:NXC-1", "kind": "issue", "stateType": "unstarted" }])),
        None,
        "a ticket that is still yours is not handed off"
    );
    assert!(
        settled(&raw(json!({ "refs": [ticket(), pr("merged")] }))),
        "a handed ticket does not hold a merged task open"
    );
}

#[test]
fn a_ticket_that_several_prs_share() {
    let shared = || json!({ "ref": "linear:NXA-9", "kind": "issue", "state": "In Progress", "stateType": "started" });
    let task = |id: &str, n: u32, state: &str, status: &str| {
        let pr = json!({ "ref": format!("github:o/r#{n}"), "kind": "pr", "state": state });
        rec(id, raw(json!({ "id": id, "status": status, "refs": [shared(), pr] })))
    };
    let merged = task("t-a", 1, "merged", "pr-open");
    let lane_with = |other: Record| lane_of(merged.front.as_ref(), &stack_index(&[merged.clone(), other]));

    assert_eq!(
        lane_with(task("t-b", 2, "open", "pr-open")),
        "done",
        "a merged task whose ticket has an open PR in another task is done"
    );
    assert_eq!(
        lane_with(task("t-b", 2, "merged", "pr-open")),
        "mine",
        "with only merged PRs on a ticket in progress it is your move"
    );
    assert_eq!(
        lane_with(task("t-b", 2, "open", "dismissed")),
        "mine",
        "a dismissed task with an open PR does not carry the ticket"
    );
    let front = merged.front.clone().unwrap();
    assert!(
        reasons(&front).iter().any(|why| why.contains("every PR merged, NXA-9 is still In Progress")),
        "and the card says what is left"
    );
    let mut backlog = front;
    backlog.refs[0].state = Some("Backlog".to_string());
    backlog.refs[0].state_type = Some("backlog".to_string());
    assert_eq!(lane(&backlog), "todo", "a ticket nobody started is still to start");
}

#[test]
fn a_task_found_not_reproducible() {
    let found = |over: Value| {
        let issue = with(json!({ "ref": "github:o/r#5", "kind": "issue", "state": "open" }), over);
        raw(json!({ "status": "not-reproducible", "refs": [issue] }))
    };
    assert_eq!(lane(&found(json!({}))), "mine", "a task found not reproducible is yours while its issue is open");
    assert_eq!(
        reasons(&found(json!({}))),
        ["not reproducible, o/r#5 is still open: close it or reply"],
        "and says what is left"
    );
    assert_eq!(lane(&found(json!({ "state": "closed" }))), "done", "it is done once the issue is closed");
    assert_eq!(
        lane(&found(json!({ "handedTo": "Sam" }))),
        "done",
        "an issue that went to somebody else does not hold it"
    );
    assert!(reasons(&found(json!({})))[0].is_ascii(), "a card reason carries no character a cut line could split");
}

#[test]
fn workflow_runs_held_for_approval() {
    let waiting =
        front(json!({ "refs": [pr("github:o/r#7", json!({ "ci": "approval", "theirs": true, "author": "c" }))] }));
    assert_eq!(lane(&waiting), "mine", "their pr waiting on your approval is yours");
    assert_eq!(reasons(&waiting), ["o/r#7 (@c) needs its workflow runs approved"], "and the card says why");
}

#[test]
fn a_review_verdict_waiting_to_be_delivered() {
    let theirs = |over: Value| {
        let base = json!({
            "ref": "github:o/r#5", "kind": "pr", "state": "open", "theirs": true,
            "ci": "passing", "lastCommitAt": "2026-12-01T00:00:00Z",
        });
        with(base, over)
    };
    let reviewed = |over: Value, verdict: &str| {
        raw(json!({
            "status": "pr-open",
            "refs": [theirs(over)],
            "reviews": { "github:o/r#5": { "verdict": verdict, "at": "2026-12-02T00:00:00Z", "commit": "2026-12-01T00:00:00Z" } },
        }))
    };

    assert_eq!(
        lane(&raw(json!({ "status": "pr-open", "refs": [theirs(json!({}))] }))),
        "community",
        "a community PR with no verdict is not yours"
    );
    assert_eq!(lane(&reviewed(json!({}), "passed")), "reading", "one with a verdict is yours to read");
    assert_eq!(
        reasons(&reviewed(json!({}), "changes-needed")),
        ["o/r#5 review found changes needed: post it or approve on GitHub"],
        "and says what the review found"
    );
    assert_eq!(
        lane(&reviewed(json!({ "lastCommitAt": "2026-12-03T00:00:00Z" }), "passed")),
        "community",
        "a push since the verdict hands it back"
    );
    assert_eq!(
        lane(&reviewed(json!({ "myReviewAt": "2026-12-02T01:00:00Z" }), "passed")),
        "community",
        "so does reviewing it on GitHub afterwards"
    );
    assert_eq!(
        lane(&reviewed(json!({ "myReviewAt": "2026-11-30T00:00:00Z" }), "passed")),
        "reading",
        "a review of yours from before the verdict does not"
    );
}

#[test]
fn a_worker_that_has_reproduced_the_bug_is_still_in_motion() {
    let reproduced =
        front(json!({ "status": "reproduced", "refs": [{ "ref": "github:o/r#3", "kind": "issue", "state": "open" }] }));
    assert_eq!(lane(&reproduced), "active");
}

#[test]
fn a_split_link_is_kept_apart_in_either_direction_and_any_case() {
    let keys: std::collections::HashSet<String> =
        ["linear:nxc-1 github:o/r#2", "github:o/r#2 linear:nxc-1"].iter().map(|k| k.to_string()).collect();
    assert!(kept_apart(&keys, "github:o/r#2", "linear:NXC-1"));
    assert!(!kept_apart(&keys, "linear:NXC-1", "github:o/r#3"));
}

// The spec has no checks for the files a store keeps. These cover what
// `store.js` does with them.

fn temp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("store"));
    (dir, store)
}

#[test]
fn a_record_is_written_once_and_archived_when_it_ends() {
    let (_dir, store) = temp_store();
    let mut task = front(json!({
        "id": "t-o-r-1", "title": "a bug", "updated": "2026-11-01T00:00:00.000Z",
        "mystery": { "kept": true },
        "refs": [issue("github:o/r#1", json!({}))],
    }));
    let first = store.write("t-o-r-1", &task, "\n\nwhat was found\n").unwrap();
    assert!(first.changed && !first.archived);
    assert_eq!(first.file, store.tasks().join("t-o-r-1.md"));
    let text = std::fs::read_to_string(&first.file).unwrap();
    assert!(text.starts_with("---\nid: t-o-r-1\n") && text.ends_with("\n---\n\nwhat was found\n"), "{text}");

    let read = store.read("t-o-r-1").unwrap();
    assert_eq!(read.front.as_ref(), Some(&task));
    assert_eq!((read.body.as_str(), read.archived), ("\nwhat was found\n", false));
    assert!(!store.write("t-o-r-1", &task, &read.body).unwrap().changed, "the same bytes are not written again");

    task.status = "done".to_string();
    let ended = store.write("t-o-r-1", &task, &read.body).unwrap();
    assert!(ended.changed && ended.archived);
    assert_eq!(ended.file, store.done().join("t-o-r-1.md"));
    assert!(!first.file.exists(), "the live copy is removed");
    assert!(store.read("t-o-r-1").unwrap().archived);
    assert!(store.list(false).is_empty());
    assert_eq!(ids(&store.list(true)), "t-o-r-1");
    assert_eq!(ids(&store.find_by_refs(&["GitHub:O/R#1".to_string()])), "t-o-r-1");
    assert!(store.read("t-absent").is_none());

    let journal = std::fs::read_to_string(store.events()).unwrap();
    let lines: Vec<Value> = journal.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "one line for each write that changed the file");
    assert_eq!(
        (&lines[1]["task"], &lines[1]["status"], &lines[1]["refs"]),
        (&json!("t-o-r-1"), &json!("done"), &json!(["github:o/r#1"]))
    );
    assert!(lines[1]["at"].is_string());
}

#[test]
fn records_list_newest_change_first_and_a_broken_one_still_reads() {
    let (_dir, store) = temp_store();
    store.write("t-old", &front(json!({ "updated": "2026-10-01T00:00:00.000Z" })), "").unwrap();
    store.write("t-new", &front(json!({ "updated": "2026-11-01T00:00:00.000Z" })), "").unwrap();
    std::fs::write(store.tasks().join("t-bad.md"), "---\nrefs: [\n---\nkept\n").unwrap();
    std::fs::write(store.tasks().join("notes.txt"), "not a record").unwrap();

    assert_eq!(ids(&store.list(false)), "t-new,t-old,t-bad");
    let bad = store.read("t-bad").unwrap();
    assert_eq!((bad.front, bad.body.as_str()), (None, "kept\n"));
    assert_eq!(lanes(store.list(false), &Stack::default())["broken"].len(), 1);

    let bare = parse("no frontmatter here");
    assert_eq!((bare.front, bare.body.as_str(), bare.broken), (Some(Front::default()), "no frontmatter here", false));
}

#[test]
fn a_blank_task_is_named_after_its_refs() {
    let task = blank_task(refs_of(json!([issue("linear:NXC-4730", json!({}))])), "a ticket", None).unwrap();
    assert_eq!((task.id.as_str(), task.title.as_str(), task.status.as_str()), ("t-nxc-4730", "a ticket", "triaged"));
    assert!(task.created.is_some() && task.updated.is_some());
    assert_eq!(blank_task(Vec::new(), "", Some("queued")), None);
}

#[test]
fn links_kept_apart_are_remembered() {
    let (_dir, store) = temp_store();
    assert!(store.apart().is_empty());
    let pair = ("github:o/r#2".to_string(), "linear:NXC-1".to_string());
    store.keep_apart(std::slice::from_ref(&pair)).unwrap();
    store.keep_apart(&[("LINEAR:nxc-1".to_string(), "github:o/r#2".to_string())]).unwrap();
    let keys = store.apart();
    assert!(kept_apart(&keys, "linear:nxc-1", "GITHUB:o/r#2") && kept_apart(&keys, "github:o/r#2", "linear:NXC-1"));
    let saved: Vec<(String, String)> =
        serde_json::from_str(&std::fs::read_to_string(store.dir.join("apart.json")).unwrap()).unwrap();
    assert_eq!(saved, [pair], "a pair already kept apart is not added again");
}

#[test]
fn feedback_is_saved_by_ref_and_read_back() {
    let (_dir, store) = temp_store();
    assert_eq!(store.read_feedback("github:o/r#1"), None);
    let item: FeedbackItem = serde_json::from_value(json!({
        "kind": "comment", "author": "ada", "at": "2026-11-12T00:00:00Z", "url": null, "body": "please rename this",
    }))
    .unwrap();
    store.write_feedback("github:O/R#1", Some("2026-11-12T00:00:00Z"), std::slice::from_ref(&item)).unwrap();
    assert!(store.dir.join("feedback").join("github-o-r-1.json").exists());
    let saved = store.read_feedback("github:o/r#1").unwrap();
    assert_eq!(saved.stamp.as_deref(), Some("2026-11-12T00:00:00Z"));
    assert_eq!(saved.items, [item]);
    assert_eq!(saved.items[0].extra["body"], "please rename this");
}

#[test]
fn a_tickets_text_and_comments_are_kept_by_key() {
    let (_dir, store) = temp_store();
    assert_eq!(store.read_ticket_text("NXC-1"), None);
    store.write_ticket_text("NXC-1", "do the thing").unwrap();
    assert_eq!(store.read_ticket_text("NXC-1").as_deref(), Some("do the thing"));
    assert_eq!(std::fs::read_to_string(store.dir.join("tickets").join("NXC-1.md")).unwrap(), "do the thing");

    store.write_ticket_text("../escape", "no").unwrap();
    assert_eq!(store.read_ticket_text("../escape"), None, "a key that is not a ticket's names no file");
    assert_eq!(std::fs::read_dir(store.dir.join("tickets")).unwrap().count(), 1);

    store.write_ticket_text("NXC-2", &"x".repeat(40_010)).unwrap();
    assert_eq!(store.read_ticket_text("NXC-2").unwrap().len(), 40_000, "a long text is cut");

    assert_eq!(store.read_ticket_comments("NXC-1"), None);
    store.write_ticket_comments("NXC-1", "").unwrap();
    let read = store.read_ticket_comments("NXC-1").unwrap();
    assert_eq!(read.text, "", "empty means none");
    assert!(time(Some(&read.at)) > 0);
}

#[test]
fn times_are_read_and_written_as_records_write_them() {
    assert_eq!(time(Some("2026-11-01T00:00:00Z")), 1_793_491_200_000);
    assert_eq!(time(Some("soon")), 0);
    assert_eq!(time(None), 0);
    assert_eq!(stamp(1_793_491_200_000), "2026-11-01T00:00:00.000Z");
    assert!(is_terminal("dismissed") && !is_terminal("pr-open"));
    assert_eq!(statuses().len(), LIVE.len() + TERMINAL.len());
}

#[test]
fn a_review_loop_keeps_its_task_in_motion_between_steps() {
    let own = || pr("github:o/r#5", json!({}));
    let looped = |last: &str, reviews: Value| {
        let sent = "2026-12-01T02:00:00Z";
        front(
            json!({ "refs": [own()], "reviews": reviews, "loop": { "round": 0, "max": 5, "last": last, "sentAt": sent } }),
        )
    };
    let asked = |at: &str| json!({ "github:o/r#5": { "verdict": "changes-needed", "at": at } });

    assert_eq!(
        lane(&front(json!({ "refs": [own()] }))),
        "review",
        "an open PR of yours with no loop waits on a reviewer"
    );
    assert_eq!(lane(&looped("work", json!({}))), "active", "a loop just started owes a review");
    assert_eq!(lane(&looped("fix", json!({}))), "active", "a fix is followed by a review");
    assert_eq!(lane(&looped("review", json!({}))), "mine", "a review that stopped with no verdict is yours");
    assert_eq!(
        lane(&looped("review", asked("2026-12-01T03:00:00Z"))),
        "active",
        "a review that asked for changes owes a fix"
    );
    assert_eq!(lane(&looped("review", asked("2026-12-01T01:00:00Z"))), "mine", "an older review does not answer it");
}

#[test]
fn auto_review_owes_one_review_for_each_push_after_changes_were_requested() {
    let (reviewed, pushed) = ("2026-12-01T01:00:00Z", "2026-12-01T05:00:00Z");
    let theirs =
        |last: &str, over: Value| pr("github:o/r#5", with(json!({ "theirs": true, "lastCommitAt": last }), over));
    let verdict =
        |found: &str| json!({ "github:o/r#5": { "verdict": found, "at": "2026-12-01T02:00:00Z", "commit": reviewed } });
    let auto = |pr: Value, over: Value| front(with(json!({ "refs": [pr], "autoReview": {} }), over));
    let owed = |f: &Front| auto_review_owed(f).is_some();
    let needed = || json!({ "reviews": verdict("changes-needed") });

    let again = auto(theirs(pushed, json!({})), needed());
    assert!(owed(&again), "pushed after the board's review asked for changes");
    assert_eq!(lane(&again), "reading", "the board is about to review it");
    assert_eq!(reading_of(&again).unwrap().column, "queued", "so it is not yours to read yet");
    assert!(!owed(&auto(theirs(reviewed, json!({})), needed())), "nothing was pushed");
    assert!(!owed(&auto(theirs(pushed, json!({})), json!({ "reviews": verdict("passed") }))), "it had passed");
    assert!(!owed(&auto(theirs(pushed, json!({ "reviewDecision": "APPROVED" })), needed())), "it was approved since");
    for busy in [json!({ "status": "running" }), json!({ "loop": { "round": 1, "max": 5, "last": "review" } })] {
        assert!(!owed(&auto(theirs(pushed, json!({})), with(needed(), busy))));
    }
    let mut off = again.clone();
    off.auto_review = None;
    assert!(!owed(&off), "the task has no auto review");

    // Your own request for changes on GitHub counts, and somebody else's does not.
    let on_github = |mine: bool| {
        let asked =
            json!({ "reviewDecision": "CHANGES_REQUESTED", "pushedSinceReview": true, "changesRequestedByMe": mine });
        auto(theirs(pushed, asked), json!({}))
    };
    assert!(owed(&on_github(true)) && !owed(&on_github(false)));

    // A push is sent once. With no verdict on it the task is yours, and the next push is sent again.
    let mut sent = again;
    let pr = sent.refs[0].clone();
    note_review_sent(&mut sent, &pr);
    assert!(!owed(&sent));
    assert_eq!(reading_of(&sent).unwrap().column, "human");
    assert!(reasons_of(Some(&sent), &Stack::default(), true).iter().any(|why| why.contains("gave no verdict")));
    sent.refs[0].last_commit_at = Some("2026-12-01T09:00:00Z".into());
    assert!(owed(&sent));
}

#[test]
fn a_failure_does_not_hold_a_task_whose_work_has_landed() {
    let merged = || pr("github:o/r#5", json!({ "state": "merged" }));
    let open = || pr("github:o/r#5", json!({}));
    assert_eq!(lane(&front(json!({ "status": "failed", "refs": [open()] }))), "mine");
    assert_eq!(lane(&front(json!({ "status": "failed", "refs": [merged()] }))), "done");
    assert_eq!(
        lane(&front(json!({ "status": "needs-input", "refs": [merged()] }))),
        "mine",
        "a question still waits for its answer"
    );
}

#[test]
fn a_review_that_stopped_without_a_verdict_is_your_move() {
    let pr = json!({ "ref": "github:o/r#1", "kind": "pr", "state": "open", "ci": "passing" });
    let looping = |status: &str, at: &str| {
        front(json!({
            "status": status,
            "refs": [pr],
            "loop": { "round": 1, "max": 5, "last": "review", "sentAt": "2026-01-01T00:10:00Z" },
            "reviews": { "github:o/r#1": { "verdict": "passed", "at": at } },
        }))
    };
    // The only verdict is from before the review was sent, and nobody is reviewing.
    let lost = looping("pr-open", "2026-01-01T00:09:00Z");
    assert!(review_lost(&lost));
    assert_eq!(lane_of(Some(&lost), &Stack::default()), "mine");
    assert!(reasons_of(Some(&lost), &Stack::default(), true).iter().any(|why| why.contains("without a verdict")));
    // A review in progress keeps the task running, and a verdict since it was sent answers it.
    assert!(!review_lost(&looping("running", "2026-01-01T00:09:00Z")));
    assert!(!review_lost(&looping("pr-open", "2026-01-01T00:11:00Z")));
}

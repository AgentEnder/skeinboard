//! The review board: which tasks have changes that wait to be read, and by whom.

use serde::Serialize;

use crate::model::{Front, Ref};
use crate::store::{
    auto_review_lost, auto_review_owed, hold_of, is_terminal, loop_owes, rereview_pr, review_lost, time, verdicts_owed,
};

/// The review board's columns, left to right.
///
/// `queued` waits for an agent's place, `agent` has an agent reviewing it or
/// fixing what a review found, and `human` waits for you to read it.
pub const COLUMNS: &[&str] = &["queued", "agent", "human"];

/// Where a task is on the review board.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    pub column: &'static str,
    /// What the agent is at, or why the task waits for you.
    pub why: String,
    /// The task is on this board and not on the main one.
    pub alone: bool,
}

fn agents_wait(front: &Front) -> bool {
    front.status == "needs-input"
}

fn moving(front: &Front) -> bool {
    ["running", "queued", "reproduced"].contains(&front.status.as_str())
}

/// When a review by itself was last sent to an agent that is still on the record.
fn review_sent(front: &Front) -> Option<i64> {
    let reviews = front.blocks().filter(|block| block.action.as_deref() == Some("review"));
    reviews.map(|block| time(block.started_at.as_deref())).filter(|at| *at != 0).max()
}

/// Whether a review sent at `sent` has been answered, by its verdict or by a review of your own.
fn answered(front: &Front, sent: i64) -> bool {
    front.open_prs().any(|r| {
        let verdict = front.reviews.get(&r.r#ref).map_or(0, |v| time(v.at.as_deref()));
        verdict.max(time(r.my_review_at.as_deref())) >= sent
    })
}

/// What the agents on the task are doing to its review, when they are at it.
fn at_it(front: &Front) -> Option<&'static str> {
    let asks = agents_wait(front);
    if !moving(front) && !asks {
        return None;
    }
    let step = match front.r#loop.as_ref() {
        Some(active) => active.last.as_deref().filter(|step| *step != "work").unwrap_or("work"),
        None => review_sent(front).filter(|sent| !answered(front, *sent)).map(|_| "review")?,
    };
    Some(match (asks, step) {
        (true, _) => "asks you something",
        (_, "fix") => "fixing",
        (_, "work") => "working",
        _ => "reviewing",
    })
}

/// Why an agent's review came to nothing, when it did.
fn lost(front: &Front) -> Option<String> {
    let failed = front.status == "failed" && review_sent(front).is_some_and(|sent| !answered(front, sent));
    if failed {
        let note = front.note.as_deref().filter(|note| !note.is_empty());
        return Some(format!("its review failed{}", note.map(|note| format!(": {note}")).unwrap_or_default()));
    }
    let waiting = ["pr-open", "triaged"].contains(&front.status.as_str()) && front.request.is_none();
    let stopped = waiting && front.r#loop.is_none() && review_sent(front).is_some_and(|sent| !answered(front, sent));
    (stopped || review_lost(front) || auto_review_lost(front).is_some())
        .then(|| "its review stopped without a verdict".to_string())
}

/// Where the task is on the review board, or `None` when it is not on it.
///
/// Somebody else's PR is there while its review is yours to do, and is on no
/// other board meanwhile. A task of yours is there while its PR is a draft or
/// in the review loop, or an agent is on a review of it.
pub fn reading_of(front: &Front) -> Option<Reading> {
    let open: Vec<&Ref> = front.open_prs().collect();
    let held = hold_of(front).is_some() && !agents_wait(front);
    if open.is_empty() || is_terminal(&front.status) || held {
        return None;
    }
    let alone = open.iter().all(|r| r.theirs);
    let at = |column: &'static str, why: &str| Some(Reading { column, why: why.to_string(), alone });

    if front.request.as_ref().is_some_and(|request| request.action == "review") {
        return at("queued", "queued");
    }
    if let Some(doing) = at_it(front) {
        return at("agent", doing);
    }
    let fixes = front.r#loop.as_ref().is_some_and(|active| active.last.as_deref() == Some("review"));
    if loop_owes(front) && fixes {
        return at("agent", "fixing");
    }
    if loop_owes(front) || auto_review_owed(front).is_some() {
        return at("queued", "queued");
    }
    if let Some(why) = lost(front).filter(|_| alone || front.r#loop.is_some()) {
        return at("human", &why);
    }
    if front.r#loop.is_some() {
        return at("agent", "in the review loop");
    }
    if alone {
        if let Some((_, verdict)) = verdicts_owed(front).first() {
            return at("human", if *verdict == "passed" { "review passed" } else { "changes needed" });
        }
        return if open.iter().any(|r| rereview_pr(r)) { at("human", "pushed since your review") } else { None };
    }
    let draft = open.iter().find(|r| !r.theirs && r.state_is("draft"))?;
    if moving(front) {
        return at("agent", "working");
    }
    match front.reviews.get(&draft.r#ref).filter(|v| v.commit == draft.last_commit_at) {
        Some(v) if v.verdict == "passed" => at("human", "review passed"),
        Some(_) => at("human", "changes needed"),
        None => at("human", "draft"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Stack, lane_of};
    use serde_json::{Value, json};

    const PUSHED: &str = "2026-12-01T00:00:00Z";
    const SENT: &str = "2026-12-02T00:00:00Z";
    const LATER: &str = "2026-12-03T00:00:00Z";

    fn front(status: &str, pr: Value, over: Value) -> Front {
        let mut fields = json!({ "ref": "github:o/r#1", "kind": "pr", "state": "open", "lastCommitAt": PUSHED });
        fields.as_object_mut().unwrap().extend(pr.as_object().unwrap().clone());
        let mut front = json!({ "id": "t-1", "title": "", "status": status, "refs": [fields] });
        front.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
        serde_json::from_value(front).unwrap()
    }

    fn at(front: &Front) -> (&'static str, String) {
        reading_of(front).map_or(("none", String::new()), |reading| (reading.column, reading.why))
    }

    fn reviewer() -> Value {
        json!([{ "mux": { "driver": "herdr", "action": "review", "startedAt": SENT } }])
    }

    fn verdict(verdict: &str, at: &str) -> Value {
        json!({ "github:o/r#1": { "verdict": verdict, "at": at, "commit": PUSHED } })
    }

    #[test]
    fn somebody_elses_pr_moves_through_the_columns_and_then_leaves_the_board() {
        let theirs = json!({ "theirs": true });
        let on = |status: &str, over: Value| front(status, theirs.clone(), over);
        let lane = |front: &Front| lane_of(Some(front), &Stack::default());

        let untouched = on("triaged", json!({}));
        assert_eq!((at(&untouched).0, lane(&untouched)), ("none", "community"));

        let queued = on("triaged", json!({ "request": { "action": "review" } }));
        assert_eq!((at(&queued).0, lane(&queued)), ("queued", "reading"), "it is only on the review board");

        let reviewing = on("running", json!({ "agents": reviewer() }));
        assert_eq!(at(&reviewing), ("agent", "reviewing".to_string()));
        let asks = on("needs-input", json!({ "agents": reviewer() }));
        assert_eq!(at(&asks), ("agent", "asks you something".to_string()));

        let judged = on("triaged", json!({ "agents": reviewer(), "reviews": verdict("changes-needed", LATER) }));
        assert_eq!((at(&judged), lane(&judged)), (("human", "changes needed".to_string()), "reading"));
        let answering = on("running", json!({ "agents": reviewer(), "reviews": verdict("passed", LATER) }));
        assert_eq!(at(&answering).0, "human", "an agent answering a question does not move the card");

        let mine = json!({ "theirs": true, "myReviewAt": "2026-12-04T00:00:00Z" });
        let posted = front("triaged", mine, json!({ "agents": reviewer(), "reviews": verdict("passed", LATER) }));
        assert_eq!((at(&posted).0, lane(&posted)), ("none", "community"), "posting the review ends it");
    }

    #[test]
    fn a_review_that_came_to_nothing_waits_for_you_with_the_reason() {
        let theirs = || json!({ "theirs": true });
        let lost = front("triaged", theirs(), json!({ "agents": reviewer() }));
        assert_eq!(at(&lost), ("human", "its review stopped without a verdict".to_string()));
        let failed = front("failed", theirs(), json!({ "agents": reviewer(), "note": "no access" }));
        assert_eq!(at(&failed), ("human", "its review failed: no access".to_string()));
    }

    #[test]
    fn your_own_task_is_there_while_its_pr_is_a_draft_or_in_the_loop() {
        let lane = |front: &Front| lane_of(Some(front), &Stack::default());
        let draft = |status: &str, over: Value| front(status, json!({ "state": "draft" }), over);
        let open = |status: &str, over: Value| front(status, json!({}), over);

        let resting = draft("pr-open", json!({}));
        assert_eq!((at(&resting), lane(&resting)), (("human", "draft".to_string()), "review"), "it is on both boards");
        assert_eq!(at(&draft("running", json!({}))), ("agent", "working".to_string()));
        assert_eq!(at(&open("pr-open", json!({}))).0, "none");

        let step = |last: &str| json!({ "loop": { "round": 1, "max": 3, "last": last, "sentAt": SENT } });
        assert_eq!(at(&open("running", step("review"))).1, "reviewing");
        assert_eq!(at(&open("running", step("fix"))).1, "fixing");
        assert_eq!(at(&open("pr-open", step("fix"))).0, "queued", "the fix is followed by another review");
        let mut found = step("review");
        found["reviews"] = verdict("changes-needed", LATER);
        assert_eq!(at(&open("pr-open", found)), ("agent", "fixing".to_string()));
        assert_eq!(at(&open("pr-open", step("review"))).0, "human", "its reviewer gave no verdict");
    }

    #[test]
    fn a_held_or_finished_task_is_on_neither() {
        let held = json!({ "hold": { "on": "community", "commits": { "github:o/r#1": PUSHED } } });
        assert_eq!(at(&front("pr-open", json!({ "state": "draft" }), held)).0, "none");
        assert_eq!(
            at(&front("done", json!({ "theirs": true }), json!({ "reviews": verdict("passed", LATER) }))).0,
            "none"
        );
    }
}

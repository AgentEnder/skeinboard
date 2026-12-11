//! Folding a scan into the store.
//!
//! A scan sees refs and the provider's records linking them. The store already
//! holds tasks with ids an agent may be mid-flight against. Reconciling the two
//! is the part that must not churn. A task's id is assigned once and never
//! recomputed, because a branch, a worktree and a Polygraph session are all
//! named after it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::model::{Front, Ref};
pub use crate::refs::anchor_ref;
use crate::refs::{locale_cmp, same_ref, task_id_of};
use crate::store::{Record, is_terminal};

/// How the note on a task folded into another one starts.
pub const FOLD_NOTE: &str = "merged into ";
/// How the note on a task whose ticket went to somebody else starts.
pub const HANDED_NOTE: &str = "handed to ";

/// A record an earlier sweep put away itself, as opposed to one a person closed.
fn was_folded(front: &Front) -> bool {
    let note = front.note.as_deref().unwrap_or_default();
    front.status == "dismissed" && [FOLD_NOTE, HANDED_NOTE].iter().any(|start| note.starts_with(start))
}

/// A piece of scanned work no task holds yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Create<'a> {
    pub id: String,
    pub refs: &'a [Ref],
}

/// A piece of scanned work and the task that already holds it.
#[derive(Clone, Debug)]
pub struct Update<'a> {
    pub id: String,
    pub refs: &'a [Ref],
    pub existing: &'a Record,
    /// The task was put away by an earlier sweep and has work again.
    pub revive: bool,
}

/// A live task whose refs all moved onto other tasks.
#[derive(Clone, Debug)]
pub struct Merge<'a> {
    /// The task that took the most of it.
    pub into: String,
    pub from: String,
    pub loser: &'a Record,
    /// Finished PRs the sweep no longer fetches, which go with the task.
    pub carry: Vec<&'a Ref>,
}

/// What a scan changes in the store.
#[derive(Clone, Debug, Default)]
pub struct Plan<'a> {
    pub create: Vec<Create<'a>>,
    pub update: Vec<Update<'a>>,
    pub merge: Vec<Merge<'a>>,
}

fn holds(front: &Front, r: &str) -> bool {
    front.refs.iter().any(|m| same_ref(&m.r#ref, r))
}

fn pr_of(refs: &[Ref]) -> Option<&Ref> {
    refs.iter().find(|r| r.kind == "pr" && !r.unresolved)
}

/// Whether an open PR of yours comes from the branch a live task works on, in
/// one of the task's repos. A task started from the board has no ref until
/// its agent opens the PR, so the branch is what ties the two.
fn works_on(front: &Front, pr: &Ref) -> bool {
    let (Some(branch), Some(head)) = (front.branch.as_deref(), pr.head_ref_name.as_deref()) else { return false };
    let id = pr.r#ref.split_once(':').map_or(pr.r#ref.as_str(), |(_, id)| id).to_lowercase();
    let here = front.repos.iter().any(|repo| id.starts_with(&format!("{}#", repo.to_lowercase())));
    !pr.theirs && pr.state_is("open") && !is_terminal(&front.status) && !branch.is_empty() && branch == head && here
}

/// A finished PR, which the sweep stops fetching.
fn is_history(r: &Ref) -> bool {
    r.kind == "pr" && (r.state_is("closed") || r.state_is("merged"))
}

/// Match each piece of scanned work to the task that already holds it.
///
/// Pieces of work can share an issue, so more than one may want the same task.
/// Every (work, task) pair that shares a ref is scored and the best pairs are
/// taken first, one task for each piece of work:
///
///   - the task is named after this work's anchor ref (its issue, if it has one)
///   - the task is named after this work's own PR
///   - the task already holds this work's PR
///   - the PR is yours, and then the older task
///
/// Work left without a task gets a new one. A live task left without work, whose
/// refs all moved onto other tasks, is folded into the one that took the most.
/// A finished PR the sweep no longer fetches does not hold a task open.
pub fn plan<'a>(components: &'a [Vec<Ref>], existing: &'a [Record]) -> Plan<'a> {
    struct Pair {
        c: usize,
        t: usize,
        score: f64,
    }

    let mut out = Plan::default();
    let tasks: Vec<(&Record, &Front)> = existing.iter().filter_map(|t| t.front.as_ref().map(|f| (t, f))).collect();

    let mut pairs: Vec<Pair> = Vec::new();
    for (c, refs) in components.iter().enumerate() {
        let pr = pr_of(refs);
        let anchor_id = task_id_of(refs);
        let pr_id = pr.and_then(|pr| task_id_of(std::slice::from_ref(pr)));
        for (t, (rec, front)) in tasks.iter().enumerate() {
            let shared = refs.iter().filter(|r| holds(front, &r.r#ref)).count();
            if shared == 0 {
                continue;
            }
            let mut score = shared as f64 / 100.0;
            if anchor_id.as_deref() == Some(rec.id.as_str()) {
                score += 8.0;
            }
            if pr_id.as_deref() == Some(rec.id.as_str()) {
                score += 6.0;
            }
            if pr.is_some_and(|pr| holds(front, &pr.r#ref)) {
                score += 2.0;
            }
            if pr.is_some_and(|pr| !pr.theirs) {
                score += 0.5;
            }
            pairs.push(Pair { c, t, score });
        }
    }
    let created = |p: &Pair| tasks[p.t].1.created.as_deref().unwrap_or_default();
    pairs.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| locale_cmp(created(a), created(b)))
            .then_with(|| locale_cmp(&tasks[a.t].0.id, &tasks[b.t].0.id))
            .then_with(|| a.c.cmp(&b.c))
    });

    // The task each piece of work lands on, by its place in `components`.
    let mut home_of: HashMap<usize, (String, Option<usize>)> = HashMap::new();
    let mut taken: HashSet<&str> = HashSet::new();
    for pair in &pairs {
        let id = tasks[pair.t].0.id.as_str();
        if home_of.contains_key(&pair.c) || taken.contains(id) {
            continue;
        }
        home_of.insert(pair.c, (id.to_string(), Some(pair.t)));
        taken.insert(id);
    }

    let mut used: HashSet<String> = existing.iter().map(|t| t.id.clone()).collect();
    for (c, refs) in components.iter().enumerate() {
        if let Some((id, Some(t))) = home_of.get(&c) {
            let (rec, front) = tasks[*t];
            out.update.push(Update { id: id.clone(), refs, existing: rec, revive: was_folded(front) });
            continue;
        }
        // A PR of yours opened from the branch a task works on is that task's.
        let launched = pr_of(refs).and_then(|pr| {
            tasks.iter().position(|(rec, front)| !taken.contains(rec.id.as_str()) && works_on(front, pr))
        });
        if let Some(t) = launched {
            let (rec, front) = tasks[t];
            taken.insert(rec.id.as_str());
            home_of.insert(c, (rec.id.clone(), Some(t)));
            out.update.push(Update { id: rec.id.clone(), refs, existing: rec, revive: was_folded(front) });
            continue;
        }
        let own = pr_of(refs).and_then(|pr| task_id_of(std::slice::from_ref(pr)));
        let Some(id) = [task_id_of(refs), own].into_iter().flatten().find(|id| !used.contains(id)) else { continue };
        used.insert(id.clone());
        out.create.push(Create { id: id.clone(), refs });
        home_of.insert(c, (id, None));
    }

    let scanned: HashSet<String> = components.iter().flatten().map(|r| r.r#ref.to_lowercase()).collect();
    for (rec, front) in &tasks {
        if taken.contains(rec.id.as_str()) || is_terminal(&front.status) {
            continue;
        }
        let seen = |m: &Ref| scanned.contains(&m.r#ref.to_lowercase());
        // A closed or merged PR is history. The sweep stops fetching it, and it
        // follows the issue it was for onto the task that took the issue.
        if front.refs.is_empty() || !front.refs.iter().all(|m| seen(m) || is_history(m)) {
            continue;
        }
        let Some(best) = pairs.iter().find(|p| tasks[p.t].0.id == rec.id) else { continue };
        let Some((into, _)) = home_of.get(&best.c) else { continue };
        if *into != rec.id {
            let carry = front.refs.iter().filter(|m| !seen(m) && is_history(m)).collect();
            out.merge.push(Merge { into: into.clone(), from: rec.id.clone(), loser: rec, carry });
        }
    }

    out
}

/// Stored refs a task should keep, without the ones it should let go of.
///
/// A ref this sweep saw and placed on other work no longer belongs here. That
/// is a second PR that used to share the task, or an issue a PR has since
/// claimed. A ref the sweep did not see is kept, because a narrower scan must
/// never erase what a wider one, or a person, attached. `scanned` holds every
/// ref the sweep saw, in lower case.
pub fn release_refs(stored: &[Ref], component: &[Ref], scanned: &HashSet<String>) -> Vec<Ref> {
    let here: HashSet<String> = component.iter().map(|r| r.r#ref.to_lowercase()).collect();
    stored
        .iter()
        .filter(|r| {
            let key = r.r#ref.to_lowercase();
            here.contains(&key) || !scanned.contains(&key)
        })
        .cloned()
        .collect()
}

fn fields(r: &Ref) -> Map<String, Value> {
    match serde_json::to_value(r) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// GitHub answers `UNKNOWN` while it works out whether a PR still merges. On a
/// branch that has not moved, the last real answer stands until a new one comes.
/// After a push it does not, since the push is what may have fixed it.
fn last_known_merge(prior: &Ref, scanned: &Ref, merged: &mut Ref) {
    let known = prior.mergeable.as_deref().is_some_and(|m| !m.is_empty() && m != "UNKNOWN");
    if scanned.mergeable.as_deref() == Some("UNKNOWN") && known && prior.last_commit_at == scanned.last_commit_at {
        merged.mergeable = prior.mergeable.clone();
        merged.merge_state_status = prior.merge_state_status.clone();
    }
}

/// A stored ref with a scanned one laid over it.
fn overlay(prior: &Ref, scanned: &Ref, named: &[&str]) -> Ref {
    let mut out: Map<String, Value> =
        fields(prior).into_iter().filter(|(key, _)| !named.contains(&key.as_str())).collect();
    out.extend(fields(scanned));
    let mut merged: Ref = serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| scanned.clone());
    last_known_merge(prior, scanned, &mut merged);
    merged
}

/// The ref list a task should carry after a scan.
///
/// Scanned facts win on state, because they came from the provider this minute.
/// Everything the store knows and the scan does not is kept, such as a ref an
/// agent attached by hand or a PR the search did not cover, so a narrower scan
/// never erases a wider one. A field the scanned ref leaves empty keeps its
/// stored value.
pub fn merge_refs(stored: &[Ref], scanned: &[Ref]) -> Vec<Ref> {
    merge_refs_naming(stored, scanned, |_| &[])
}

/// `merge_refs` for refs a provider answered for in full.
///
/// `named` lists the fields a scanned ref names even when they are empty, by
/// their names in a record, such as `reviewDecision` or `openThreads`. Those
/// are taken from the scanned ref as they are, so a review decision that went
/// away or a thread count that fell to none replaces the stored one.
pub fn merge_refs_naming(stored: &[Ref], scanned: &[Ref], named: impl Fn(&Ref) -> &'static [&'static str]) -> Vec<Ref> {
    let mut out: Vec<Ref> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // A ref named twice on either side is still one ref.
    for s in scanned {
        if !seen.insert(s.r#ref.to_lowercase()) {
            continue;
        }
        out.push(match stored.iter().find(|p| same_ref(&p.r#ref, &s.r#ref)) {
            Some(prior) => overlay(prior, s, named(s)),
            None => s.clone(),
        });
    }
    for p in stored {
        if seen.insert(p.r#ref.to_lowercase()) {
            out.push(p.clone());
        }
    }

    let rank = |r: &Ref| if r.kind == "issue" { 0 } else { 1 };
    out.sort_by(|a, b| {
        let by_kind = if a.kind == b.kind { Ordering::Equal } else { rank(a).cmp(&rank(b)) };
        by_kind.then_with(|| locale_cmp(&a.r#ref, &b.r#ref))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(r: &str) -> Ref {
        Ref { state: Some("open".into()), ..Ref::new(r, "pr", None) }
    }

    fn issue(r: &str) -> Ref {
        Ref { state: Some("open".into()), ..Ref::new(r, "issue", None) }
    }

    fn task(id: &str, created: &str, status: &str, refs: Vec<Ref>) -> Record {
        let front =
            Front { id: id.into(), created: Some(created.into()), status: status.into(), refs, ..Front::default() };
        Record { id: id.into(), front: Some(front), ..Record::default() }
    }

    fn at(id: &str, created: &str, refs: Vec<Ref>) -> Record {
        task(id, created, "triaged", refs)
    }

    fn noted(mut rec: Record, status: &str, note: Option<&str>) -> Record {
        let front = rec.front.as_mut().unwrap();
        front.status = status.into();
        front.note = note.map(str::to_string);
        rec
    }

    #[test]
    fn a_pr_opened_from_the_branch_a_task_works_on_joins_that_task() {
        let launched = |status: &str| {
            let mut rec = task("t-port-it", "2026-12-10", status, Vec::new());
            let front = rec.front.as_mut().unwrap();
            (front.branch, front.repos) = (Some("skbd/port-it".into()), vec!["nrwl/nx".into()]);
            rec
        };
        let from = |branch: &str, r: &str| vec![Ref { head_ref_name: Some(branch.into()), ..pr(r) }];

        let (work, tasks) = ([from("skbd/port-it", "github:nrwl/nx#9")], [launched("running")]);
        let planned = plan(&work, &tasks);
        assert_eq!((updated(&planned), created(&planned)), (vec!["t-port-it"], Vec::<&str>::new()));

        let elsewhere = [from("skbd/port-it", "github:nrwl/ocean#9")];
        assert_eq!(created(&plan(&elsewhere, &tasks)), ["t-nrwl-ocean-9"], "the same branch name in another repo");
        let other = [from("fix/other", "github:nrwl/nx#9")];
        assert_eq!(created(&plan(&other, &tasks)), ["t-nrwl-nx-9"]);
        let theirs = [vec![Ref { theirs: true, ..from("skbd/port-it", "github:nrwl/nx#9").remove(0) }]];
        assert_eq!(created(&plan(&theirs, &tasks)), ["t-nrwl-nx-9"], "a PR someone else opened is not the task's");
        assert_eq!(created(&plan(&work, &[launched("done")])), ["t-nrwl-nx-9"], "a finished task takes nothing");

        let two = [from("skbd/port-it", "github:nrwl/nx#9"), from("skbd/port-it", "github:nrwl/nx#10")];
        let planned = plan(&two, &tasks);
        assert_eq!(
            (updated(&planned), created(&planned)),
            (vec!["t-port-it"], vec!["t-nrwl-nx-10"]),
            "one PR for a task"
        );
    }

    fn keys(refs: &[Ref]) -> Vec<&str> {
        refs.iter().map(|r| r.r#ref.as_str()).collect()
    }

    fn updated<'a>(plan: &'a Plan) -> Vec<&'a str> {
        plan.update.iter().map(|u| u.id.as_str()).collect()
    }

    fn created<'a>(plan: &'a Plan) -> Vec<&'a str> {
        plan.create.iter().map(|c| c.id.as_str()).collect()
    }

    fn folds(plan: &Plan) -> Vec<String> {
        plan.merge.iter().map(|m| format!("{}->{}", m.from, m.into)).collect()
    }

    fn existing() -> Vec<Record> {
        vec![
            task("t-a", "2026-01-01", "", vec![issue("github:o/r#1")]),
            task("t-b", "2026-02-01", "", vec![pr("github:o/r#2")]),
        ]
    }

    #[test]
    fn an_unseen_component_is_created() {
        let (components, existing) = (vec![vec![issue("github:o/r#9")]], existing());
        assert_eq!(created(&plan(&components, &existing)), ["t-o-r-9"]);
    }

    #[test]
    fn a_known_component_updates_in_place_and_keeps_its_id() {
        let (components, existing) = (vec![vec![issue("github:o/r#1"), pr("github:o/r#3")]], existing());
        assert_eq!(updated(&plan(&components, &existing)), ["t-a"]);
    }

    #[test]
    fn an_issue_task_becomes_its_pr_task_and_keeps_its_id() {
        let components = vec![vec![issue("github:o/r#1"), pr("github:o/r#2")]];
        let existing = vec![at("t-o-r-1", "2026-01-01", vec![issue("github:o/r#1")])];
        assert_eq!(updated(&plan(&components, &existing)), ["t-o-r-1"]);
    }

    #[test]
    fn two_prs_that_shared_a_task_one_keeps_it() {
        let components =
            vec![vec![issue("github:o/r#1"), pr("github:o/r#2")], vec![issue("github:o/r#1"), pr("github:o/r#3")]];
        let existing =
            vec![at("t-o-r-1", "2026-01-01", vec![issue("github:o/r#1"), pr("github:o/r#2"), pr("github:o/r#3")])];
        let two = plan(&components, &existing);
        assert_eq!(updated(&two), ["t-o-r-1"]);
        // And the other gets a task named after itself.
        assert_eq!(created(&two), ["t-o-r-3"]);
        // Nothing is folded.
        assert!(two.merge.is_empty());
    }

    #[test]
    fn a_pr_folded_away_by_an_earlier_sweep_gets_its_own_task_back() {
        let folded =
            noted(at("t-o-r-3", "2026-02-01", vec![pr("github:o/r#3")]), "dismissed", Some("merged into t-o-r-2"));
        let components = vec![vec![pr("github:o/r#2")], vec![pr("github:o/r#3")]];
        let existing = vec![at("t-o-r-2", "2026-01-01", vec![pr("github:o/r#2"), pr("github:o/r#3")]), folded];
        let revived = plan(&components, &existing);
        assert_eq!(updated(&revived), ["t-o-r-2", "t-o-r-3"]);
        // And is marked for revival.
        assert!(revived.update[1].revive);
    }

    #[test]
    fn a_task_a_person_dismissed_is_not_revived() {
        let components = vec![vec![pr("github:o/r#3")]];
        let existing = vec![noted(at("t-o-r-3", "2026-02-01", vec![pr("github:o/r#3")]), "dismissed", None)];
        assert!(!plan(&components, &existing).update[0].revive);
    }

    #[test]
    fn a_ticket_task_whose_ticket_a_pr_claimed_is_folded_into_the_pr_task() {
        let components = vec![vec![issue("github:o/r#1"), issue("linear:A-1"), pr("github:o/r#2")]];
        let existing = vec![
            at("t-o-r-1", "2026-01-01", vec![issue("github:o/r#1")]),
            at("t-a-1", "2026-02-01", vec![issue("linear:A-1")]),
        ];
        assert_eq!(folds(&plan(&components, &existing)), ["t-a-1->t-o-r-1"]);
    }

    fn superseded(state: &str) -> Vec<String> {
        let old = Ref { state: Some(state.into()), ..pr("github:o/r#4") };
        let components = vec![vec![issue("linear:A-1"), pr("github:o/r#9")]];
        let existing = vec![
            at("t-a-1", "2026-01-01", vec![issue("linear:A-1"), old]),
            at("t-o-r-9", "2026-02-01", vec![issue("linear:A-1"), pr("github:o/r#9")]),
        ];
        plan(&components, &existing)
            .merge
            .iter()
            .map(|m| {
                let carried: Vec<&str> = m.carry.iter().map(|r| r.r#ref.as_str()).collect();
                format!("{}->{} carrying {}", m.from, m.into, carried.join(","))
            })
            .collect()
    }

    #[test]
    fn a_task_left_with_only_a_closed_pr_follows_its_ticket_onto_the_pr_that_took_it() {
        assert_eq!(superseded("closed"), ["t-a-1->t-o-r-9 carrying github:o/r#4"]);
    }

    #[test]
    fn one_whose_other_pr_is_still_open_stays() {
        assert!(superseded("open").is_empty());
    }

    #[test]
    fn a_stored_ref_the_sweep_placed_elsewhere_is_let_go() {
        let scanned: HashSet<String> = ["github:o/r#2", "github:o/r#3"].into_iter().map(str::to_string).collect();
        let kept = release_refs(
            &[pr("github:o/r#2"), pr("github:o/r#3"), issue("github:o/r#77")],
            &[pr("github:o/r#2")],
            &scanned,
        );
        assert_eq!(keys(&kept), ["github:o/r#2", "github:o/r#77"]);
    }

    #[test]
    fn a_task_the_sweep_put_away_for_a_handed_ticket_comes_back_with_the_ticket() {
        let ticket = Ref { handed_to: Some("Sam".into()), ..Ref::new("linear:NXC-1", "issue", None) };
        let components = vec![vec![Ref::new("linear:NXC-1", "issue", None)]];
        let existing = vec![noted(task("t-nxc-1", "", "", vec![ticket]), "dismissed", Some("handed to Sam"))];
        let revive: Vec<bool> = plan(&components, &existing).update.iter().map(|u| u.revive).collect();
        assert_eq!(revive, [true]);
    }

    #[test]
    fn the_task_keeps_its_id_through_a_ticket_moving_teams() {
        let pr_ref = Ref::new("github:o/r#7", "pr", None);
        let component = vec![Ref::new("linear:NXC-5495", "issue", None), pr_ref.clone()];
        let moved = Ref { state: Some("Todo".into()), ..Ref::new("linear:NXC-5495", "issue", None) };
        let before = vec![task("t-cloud-6718", "1", "pr-open", vec![moved, pr_ref])];
        let components = vec![component.clone()];
        let kept = plan(&components, &before);
        assert_eq!(updated(&kept), ["t-cloud-6718"]);
        assert!(kept.create.is_empty());

        // A duplicate an earlier sweep made under the new name takes the old task in.
        let existing = vec![before[0].clone(), task("t-nxc-5495", "2", "pr-open", component)];
        assert_eq!(folds(&plan(&components, &existing)), ["t-cloud-6718->t-nxc-5495"]);
    }

    #[test]
    fn a_ref_named_twice_on_either_side_is_kept_once() {
        let ticket = Ref::new("linear:A-1", "issue", None);
        let two = Ref::new("github:o/r#2", "pr", None);
        let merged = merge_refs(&[ticket.clone(), ticket, two.clone()], &[two.clone(), two]);
        assert_eq!(keys(&merged), ["linear:A-1", "github:o/r#2"]);
    }

    #[test]
    fn scanned_state_wins_over_stored() {
        let stored = Ref { ci: Some("passing".into()), ..pr("github:o/r#1") };
        let scanned = Ref { ci: Some("failing".into()), ..pr("github:o/r#1") };
        assert_eq!(merge_refs(&[stored], &[scanned])[0].ci.as_deref(), Some("failing"));
    }

    fn unsure(over: impl Fn(&mut Ref)) -> Ref {
        let was = Ref {
            mergeable: Some("CONFLICTING".into()),
            merge_state_status: Some("DIRTY".into()),
            last_commit_at: Some("a".into()),
            ..pr("github:o/r#1")
        };
        let mut now = Ref {
            mergeable: Some("UNKNOWN".into()),
            merge_state_status: Some("UNKNOWN".into()),
            last_commit_at: Some("a".into()),
            ..pr("github:o/r#1")
        };
        over(&mut now);
        merge_refs(&[was], &[now]).remove(0)
    }

    #[test]
    fn an_unknown_merge_state_on_an_unmoved_branch_keeps_the_last_real_answer() {
        let kept = unsure(|_| {});
        assert_eq!(
            (kept.mergeable.as_deref(), kept.merge_state_status.as_deref()),
            (Some("CONFLICTING"), Some("DIRTY"))
        );
        // After a push it does not.
        assert_eq!(unsure(|r| r.last_commit_at = Some("b".into())).mergeable.as_deref(), Some("UNKNOWN"));
        // And a real answer always wins.
        let real = unsure(|r| {
            r.mergeable = Some("MERGEABLE".into());
            r.merge_state_status = Some("CLEAN".into());
        });
        assert_eq!(real.mergeable.as_deref(), Some("MERGEABLE"));
    }

    #[test]
    fn stored_fields_the_scan_omits_survive() {
        let stored = Ref { title: Some("kept".into()), ..pr("github:o/r#1") };
        let scanned = Ref { ci: Some("failing".into()), ..pr("github:o/r#1") };
        assert_eq!(merge_refs(&[stored], &[scanned])[0].title.as_deref(), Some("kept"));
    }

    #[test]
    fn a_field_the_scan_names_as_empty_replaces_the_stored_one() {
        let stored = Ref {
            review_decision: Some("CHANGES_REQUESTED".into()),
            open_threads: 3,
            theirs: true,
            title: Some("kept".into()),
            ..pr("github:o/r#1")
        };
        let scanned = pr("github:o/r#1");
        let merged = merge_refs_naming(&[stored], &[scanned], |_| &["reviewDecision", "openThreads", "theirs"]);
        assert_eq!((merged[0].review_decision.as_deref(), merged[0].open_threads, merged[0].theirs), (None, 0, false));
        assert_eq!(merged[0].title.as_deref(), Some("kept"));
    }

    #[test]
    fn a_stored_ref_the_scan_never_saw_is_not_dropped() {
        let merged = merge_refs(&[pr("github:o/r#8")], &[issue("github:o/r#1")]);
        assert_eq!(keys(&merged), ["github:o/r#1", "github:o/r#8"]);
    }

    #[test]
    fn issues_sort_before_prs() {
        let merged = merge_refs(&[], &[pr("github:o/r#2"), issue("github:o/r#1")]);
        let kinds: Vec<&str> = merged.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["issue", "pr"]);
    }
}

//! What can be done to one card, built from the state it is actually in.

use gpui::assets::IconName;

use crate::model::{Ref, Task};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Open(String),
    /// Mark a draft PR ready, by its `owner/repo#N` label. Takes a second press.
    AskReady(String),
    /// Approve the workflow runs held on somebody else's PR. Takes a second press.
    AskApprove(String),
    /// Squash-merge a PR that is ready, by its `owner/repo#N` label.
    Merge(String),
    /// Close an issue with a comment, by its `owner/repo#N` label. Shows the comment first.
    AskClose(String),
    Details,
    Refetch,
    Focus,
    /// Reopen the task's agent in the Claude session it had.
    Resume,
    Work,
    Rebase,
    /// Start an agent on the review feedback, from GitHub and from Linear comments.
    Address,
    Review,
    /// Open the review pane.
    OpenReview,
    /// Stop the review loop "start work" started.
    StopLoop,
    /// Put an open PR you can push to through the review loop.
    StartLoop,
    /// Turn auto review on or off.
    AutoReview(bool),
    /// Set the waiting comments aside as not being review feedback.
    DismissFeedback,
    /// Ask what to tell an agent, then start one or tell the live one.
    Launch,
    /// Start a new agent for the task and leave the old one's tab alone.
    Fresh,
    /// Start another agent beside the task's live one.
    Add,
    Detach,
    Rename,
    Hold(bool),
    CopyId,
    CopyLink(String),
    Mark(&'static str),
}

impl Action {
    /// The icon beside the action in a menu.
    pub fn icon(&self) -> IconName {
        match self {
            Self::Open(_) => IconName::ExternalLink,
            Self::AskReady(_) => IconName::GitPullRequest,
            Self::AskApprove(_) => IconName::CirclePlay,
            Self::Merge(_) => IconName::GitMerge,
            Self::AskClose(_) => IconName::CircleX,
            Self::Details => IconName::Info,
            Self::Refetch => IconName::RefreshCw,
            Self::Focus => IconName::SquareTerminal,
            Self::Resume | Self::Work => IconName::Play,
            Self::Rebase => IconName::GitBranch,
            Self::Address => IconName::MessageSquareReply,
            Self::Review => IconName::Bot,
            Self::OpenReview => IconName::FileDiff,
            Self::StopLoop => IconName::CircleStop,
            Self::StartLoop => IconName::Repeat,
            Self::AutoReview(_) => IconName::RefreshCw,
            Self::DismissFeedback => IconName::X,
            Self::Launch => IconName::BotMessageSquare,
            Self::Fresh => IconName::Replace,
            Self::Add => IconName::Plus,
            Self::Detach => IconName::Unplug,
            Self::Rename => IconName::Pencil,
            Self::Hold(true) => IconName::Users,
            Self::Hold(false) => IconName::Undo2,
            Self::CopyId => IconName::Copy,
            Self::CopyLink(_) => IconName::Link,
            Self::Mark("dismissed") => IconName::CircleSlash,
            Self::Mark("triaged") => IconName::CircleDashed,
            Self::Mark(_) => IconName::CircleCheck,
        }
    }

    /// What `BoardView::doing` or `starting` holds while this action runs,
    /// which is how its button knows to show as busy.
    pub fn doing(&self) -> Option<String> {
        Some(match self {
            Self::Merge(pr) => format!("merge {pr}"),
            Self::AskClose(issue) => format!("close {issue}"),
            Self::AskReady(pr) => format!("ready {pr}"),
            Self::AskApprove(pr) => format!("approve {pr}"),
            Self::Mark(status) => format!("mark {status}"),
            Self::Refetch => "refetch".into(),
            Self::Work => "work".into(),
            Self::Rebase => "rebase".into(),
            Self::Address => "address".into(),
            Self::Review => "review".into(),
            Self::Resume => "resume".into(),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub label: String,
    pub hint: Option<&'static str>,
    pub action: Action,
}

/// A row of the card menu.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Item(Item),
    Sub(Sub, Vec<Item>),
}

/// The menus that open from a row of the card menu, in the order they stand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sub {
    Open,
    Agent,
    Review,
    Copy,
    Mark,
}

impl Sub {
    const ALL: [Self; 5] = [Self::Open, Self::Agent, Self::Review, Self::Copy, Self::Mark];

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Agent => "agent",
            Self::Review => "review",
            Self::Copy => "copy",
            Self::Mark => "mark as",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Open => IconName::ExternalLink,
            Self::Agent => IconName::Bot,
            Self::Review => IconName::FileDiff,
            Self::Copy => IconName::Copy,
            Self::Mark => IconName::CircleCheck,
        }
    }

    /// An item's label under this menu, without the words the menu's own name says.
    pub fn within(self, label: &str) -> String {
        let said = match self {
            Self::Open => "open ",
            Self::Agent => " agent",
            Self::Review => return label.to_string(),
            Self::Copy => "copy ",
            Self::Mark => "mark ",
        };
        label.replacen(said, "", 1)
    }
}

fn short(r: &Ref) -> String {
    if r.provider == "github" { format!("#{}", r.number()) } else { r.label.clone() }
}

/// An open PR whose workflow runs GitHub is holding for a maintainer.
pub fn awaits_approval(r: &Ref) -> bool {
    r.ci.as_deref() == Some("approval") && matches!(r.state.as_deref(), Some("open" | "draft"))
}

/// A task with somebody else's PR open, which is one to review.
pub fn reviewable(t: &Task) -> bool {
    t.prs.iter().any(|r| r.theirs && r.is_open())
}

/// What a review of the task's open PR is called, yours or theirs. None with no open PR.
pub fn review_label(t: &Task) -> Option<&'static str> {
    t.prs.iter().any(Ref::is_open).then_some(if t.review.is_some() { "review PR again" } else { "review PR" })
}

/// Whether the task has changes a review pane can show.
pub fn readable(t: &Task) -> bool {
    t.worktree.is_some() || t.prs.iter().any(Ref::is_open)
}

pub fn job_label(job: &str) -> &'static str {
    match job {
        "ci" => "fix CI",
        "review" => "address feedback",
        "pr" => "look at PR",
        _ => "start work",
    }
}

/// Whether two actions are one job to the person pressing the button. With
/// changes requested, `work` is "address feedback", the same thing `address` asks.
pub fn same_job(t: &Task, one: &str, other: &str) -> bool {
    one == other || (t.job == "review" && matches!((one, other), ("work", "address") | ("address", "work")))
}

/// Whether the details and the menu offer the task's job. Failing checks on a
/// branch that takes a push are offered in every column but the ones where an
/// agent is at work or the task is over, so somebody else's PR gets "fix CI" too.
fn has_job(t: &Task) -> bool {
    let here = match t.lane.as_str() {
        "todo" | "mine" | "community" => true,
        "active" | "done" => false,
        _ => t.job == "ci",
    };
    here && offers_job(t)
}

/// Whether the task's job is offered as a button and in the menu. A PR with
/// nothing named to do is only "look at PR", which an agent already on the
/// task makes pointless: focus it or tell it something.
pub fn offers_job(t: &Task) -> bool {
    !(t.job == "pr" && (t.herdr().is_some() || t.resumable()))
}

/// A task whose agent is gone: its tab was closed, or the board closed it for sitting idle.
pub fn resumable(t: &Task) -> bool {
    let live = t.herdr().is_some_and(|h| h.status.is_some());
    !live && (t.herdr().is_some() || t.resumable())
}

/// The card menu's rows in groups, with a separator between each. What moves
/// the task on is a row of the menu, and the rest is one menu further in.
pub fn grouped(t: &Task, can_spawn: bool) -> Vec<Vec<Entry>> {
    let (mut about, mut moves, mut task) = (Vec::new(), Vec::new(), Vec::new());
    let mut subs = Sub::ALL.map(|sub| (sub, Vec::new()));
    for item in items(t, can_spawn) {
        let sub = match &item.action {
            Action::Open(_) if about.is_empty() => {
                about.push(Entry::Item(item));
                continue;
            }
            Action::Details => {
                about.push(Entry::Item(item));
                continue;
            }
            Action::AskReady(_)
            | Action::AskApprove(_)
            | Action::Merge(_)
            | Action::AskClose(_)
            | Action::Focus
            | Action::Resume
            | Action::Work
            | Action::Address
            | Action::Rebase => {
                moves.push(Entry::Item(item));
                continue;
            }
            Action::Refetch | Action::Hold(_) | Action::Rename => {
                task.push(Entry::Item(item));
                continue;
            }
            Action::Open(_) => Sub::Open,
            Action::Launch | Action::Fresh | Action::Add | Action::Detach => Sub::Agent,
            Action::OpenReview
            | Action::Review
            | Action::StartLoop
            | Action::StopLoop
            | Action::AutoReview(_)
            | Action::DismissFeedback => Sub::Review,
            Action::CopyId | Action::CopyLink(_) => Sub::Copy,
            Action::Mark(_) => Sub::Mark,
        };
        subs.iter_mut().filter(|(of, _)| *of == sub).for_each(|(_, held)| held.push(item.clone()));
    }
    let mut further = Vec::new();
    for (sub, mut held) in subs {
        // A menu of one item is that item.
        let entry = match held.len() {
            0 => continue,
            1 => Entry::Item(held.remove(0)),
            _ => Entry::Sub(sub, held),
        };
        // The other links stand under the first.
        if sub == Sub::Open { about.insert(1, entry) } else { further.push(entry) }
    }
    let mut groups = vec![about, moves, further, task];
    groups.retain(|group| !group.is_empty());
    groups
}

/// Everything that can be done to the task.
pub fn items(t: &Task, can_spawn: bool) -> Vec<Item> {
    let item = |label: String, hint: Option<&'static str>, action: Action| Item { label, hint, action };
    let live = t.herdr().is_some_and(|h| h.status.is_some());
    let mut out = Vec::new();
    for r in t.prs.iter().filter(|r| r.url.is_some()).take(3) {
        let hint = out.is_empty().then_some("enter");
        out.push(item(format!("open PR {}", short(r)), hint, Action::Open(r.url.clone().unwrap_or_default())));
    }
    for r in t.issues.iter().filter(|r| r.url.is_some()).take(3) {
        let kind = if r.provider == "github" { "issue" } else { "ticket" };
        out.push(item(format!("open {kind} {}", short(r)), None, Action::Open(r.url.clone().unwrap_or_default())));
    }
    for r in t.prs.iter().filter(|r| r.state.as_deref() == Some("draft") && !r.theirs) {
        out.push(item(format!("mark {} ready for review", short(r)), None, Action::AskReady(r.label.clone())));
    }
    for r in t.issues.iter().filter(|r| r.closable) {
        out.push(item(format!("close {}\u{2026}", short(r)), None, Action::AskClose(r.label.clone())));
    }
    for r in t.prs.iter().filter(|r| r.merge_ready) {
        out.push(item(format!("merge {}", short(r)), None, Action::Merge(r.label.clone())));
    }
    for r in t.prs.iter().filter(|r| awaits_approval(r)) {
        out.push(item(format!("approve CI on {}", short(r)), None, Action::AskApprove(r.label.clone())));
    }

    if live {
        out.push(item("focus agent".into(), Some("f"), Action::Focus));
    }
    if resumable(t) && can_spawn {
        out.push(item("resume agent".into(), None, Action::Resume));
    }
    let job = has_job(t);
    if job {
        out.push(item(job_label(&t.job).into(), Some("w"), Action::Work));
    }
    if can_spawn {
        // A gone agent comes back to be told.
        let label = if live || resumable(t) { "message agent\u{2026}" } else { "launch agent\u{2026}" };
        out.push(item(label.into(), None, Action::Launch));
    }
    if t.herdr().is_some() {
        if can_spawn {
            out.push(item("replace agent\u{2026}".into(), None, Action::Fresh));
            if live {
                out.push(item("add agent\u{2026}".into(), None, Action::Add));
            }
        }
        out.push(item("detach agent".into(), None, Action::Detach));
    }

    if t.prs.iter().any(|r| r.is_open() && !r.read_only) {
        out.push(item("rebase".into(), Some("b"), Action::Rebase));
    }
    if readable(t) {
        out.push(item("open review".into(), None, Action::OpenReview));
    }
    if let Some(label) = review_label(t) {
        out.push(item(label.into(), None, Action::Review));
    }
    if let Some(active) = &t.review_loop {
        if active.lost {
            out.push(item("review again".into(), None, Action::StartLoop));
        }
        out.push(item("stop review loop".into(), None, Action::StopLoop));
    } else if matches!(t.status.as_deref(), Some("pr-open" | "triaged"))
        && t.prs.iter().any(|r| r.is_open() && (!r.theirs || !r.read_only))
    {
        out.push(item("review and fix until it passes".into(), None, Action::StartLoop));
    }
    if t.auto_review {
        out.push(item("turn off auto review".into(), None, Action::AutoReview(false)));
    } else if t.prs.iter().any(Ref::is_open) {
        out.push(item("turn on auto review".into(), None, Action::AutoReview(true)));
    }
    if !t.feedback.is_empty() {
        // With changes requested, the job above is this one.
        if !(job && t.job == "review") {
            out.push(item("address feedback".into(), None, Action::Address));
        }
        out.push(item("dismiss feedback".into(), None, Action::DismissFeedback));
    }

    out.push(item("details".into(), None, Action::Details));
    out.push(item("refetch".into(), None, Action::Refetch));
    if t.held {
        out.push(item("take back".into(), None, Action::Hold(false)));
    } else if matches!(t.lane.as_str(), "mine" | "review" | "todo" | "reading") {
        out.push(item("hand to the community".into(), None, Action::Hold(true)));
    }
    out.push(item("rename\u{2026}".into(), None, Action::Rename));
    out.push(item("copy task id".into(), Some("c"), Action::CopyId));
    if let Some(url) = t.prs.iter().chain(&t.issues).find_map(|r| r.url.clone()) {
        out.push(item("copy link".into(), None, Action::CopyLink(url)));
    }
    out.extend(
        ["done", "dismissed", "triaged"]
            .into_iter()
            .filter(|status| t.status.as_deref() != Some(status))
            .map(|status| item(format!("mark {status}"), None, Action::Mark(status))),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Feedback, Herdr};

    fn pr(state: &str, theirs: bool) -> Ref {
        Ref {
            kind: "pr".into(),
            provider: "github".into(),
            label: "o/r#7".into(),
            url: Some("https://github.com/o/r/pull/7".into()),
            state: Some(state.into()),
            theirs,
            ..Ref::default()
        }
    }

    #[test]
    fn a_task_with_an_agent_can_be_detached_or_handed_to_a_fresh_one() {
        let with = Task { agents: vec![Herdr { status: Some("idle".into()), ..Herdr::default() }], ..Task::default() };
        let offered = |t: &Task, spawn: bool, label: &str| labels(t, spawn).contains(&label.to_string());
        assert!(offered(&with, true, "detach agent"));
        assert!(offered(&with, true, "replace agent\u{2026}"));
        assert!(offered(&with, false, "detach agent"), "detaching needs no multiplexer");
        assert!(!offered(&with, false, "replace agent\u{2026}"));
        assert!(!offered(&Task::default(), true, "detach agent"));
    }

    #[test]
    fn review_feedback_is_addressed_only_when_some_is_waiting() {
        let with = |feedback: Vec<Feedback>| Task { prs: vec![pr("open", false)], feedback, ..Task::default() };
        let offered = |t: &Task, label: &str| labels(t, true).contains(&label.to_string());
        let said = with(vec![Feedback::default()]);
        assert!(offered(&said, "address feedback"));
        assert!(offered(&said, "dismiss feedback"));
        assert!(!offered(&with(vec![]), "address feedback"));
        assert!(!offered(&with(vec![]), "dismiss feedback"));

        // Changes requested makes the feedback the task's job, which is one row.
        let asked = Task { lane: "mine".into(), job: "review".into(), ..said };
        assert_eq!(labels(&asked, true).iter().filter(|label| *label == "address feedback").count(), 1);
    }

    #[test]
    fn an_open_pr_can_be_reviewed_whoever_wrote_it() {
        let with = |state: &str, theirs: bool| Task { prs: vec![pr(state, theirs)], ..Task::default() };
        assert!(labels(&with("open", false), true).contains(&"review PR".to_string()));
        assert!(labels(&with("draft", false), true).contains(&"review PR".to_string()));
        assert!(labels(&with("open", true), true).contains(&"review PR".to_string()));
        assert!(!labels(&with("merged", false), true).iter().any(|l| l.starts_with("review PR")));
        assert!(!labels(&Task::default(), true).iter().any(|l| l.starts_with("review PR")));
    }

    #[test]
    fn auto_review_is_turned_on_for_an_open_pr() {
        let offered = |t: &Task, label: &str| labels(t, true).contains(&label.to_string());
        let mut t = Task { prs: vec![pr("open", true)], ..Task::default() };
        assert!(offered(&t, "turn on auto review") && !offered(&t, "turn off auto review"));
        t.auto_review = true;
        assert!(offered(&t, "turn off auto review") && !offered(&t, "turn on auto review"));
        assert!(!offered(&Task::default(), "turn on auto review"), "there is no PR to review");
    }

    #[test]
    fn a_review_loop_can_be_stopped_only_while_one_runs() {
        let looping = Task {
            review_loop: Some(crate::model::Loop { round: 1, max: 3, ..Default::default() }),
            ..Task::default()
        };
        assert!(labels(&looping, true).contains(&"stop review loop".to_string()));
        assert!(!labels(&Task::default(), true).contains(&"stop review loop".to_string()));
        assert!(!labels(&looping, true).contains(&"review and fix until it passes".to_string()));
        let mine = Task { status: Some("pr-open".into()), prs: vec![pr("open", false)], ..Task::default() };
        assert!(labels(&mine, true).contains(&"review and fix until it passes".to_string()));
        let theirs = Task { status: Some("triaged".into()), prs: vec![pr("open", true)], ..Task::default() };
        assert!(
            labels(&theirs, true).contains(&"review and fix until it passes".to_string()),
            "their branch takes pushes"
        );
        let locked = Task { prs: vec![Ref { read_only: true, ..pr("open", true) }], ..theirs.clone() };
        assert!(
            !labels(&locked, true).contains(&"review and fix until it passes".to_string()),
            "nothing can be pushed to it"
        );
        let busy = Task { status: Some("running".into()), ..mine.clone() };
        assert!(
            !labels(&busy, true).contains(&"review and fix until it passes".to_string()),
            "its agent is still on it"
        );
    }

    #[test]
    fn held_workflow_runs_can_be_approved_only_while_the_pr_is_open() {
        let held =
            |state: &str| Task { prs: vec![Ref { ci: Some("approval".into()), ..pr(state, true) }], ..Task::default() };
        assert!(labels(&held("open"), true).contains(&"approve CI on #7".to_string()));
        assert!(!labels(&held("merged"), true).iter().any(|l| l.contains("approve CI")));
        let failing = Task { prs: vec![Ref { ci: Some("failing".into()), ..pr("open", true) }], ..Task::default() };
        assert!(!labels(&failing, true).iter().any(|l| l.contains("approve CI")));
    }

    #[test]
    fn a_pr_with_an_agent_on_it_is_not_offered_a_plain_look() {
        let on = |job: &str, agents| Task { job: job.into(), lane: "mine".into(), agents, ..Task::default() };
        let agent = || vec![crate::model::Herdr { status: Some("idle".into()), ..Default::default() }];
        assert!(labels(&on("pr", Vec::new()), true).contains(&"look at PR".to_string()));
        assert!(!labels(&on("pr", agent()), true).contains(&"look at PR".to_string()));
        // A job that names what to do is still offered to the agent that is there.
        assert!(labels(&on("ci", agent()), true).contains(&"fix CI".to_string()));
    }

    fn labels(t: &Task, can_spawn: bool) -> Vec<String> {
        items(t, can_spawn).into_iter().map(|i| i.label).collect()
    }

    #[test]
    fn a_draft_of_yours_can_be_marked_ready_and_theirs_cannot() {
        let mine = Task { prs: vec![pr("draft", false)], lane: "review".into(), ..Task::default() };
        assert!(labels(&mine, true).contains(&"mark #7 ready for review".to_string()));
        let theirs = Task { prs: vec![pr("draft", true)], ..Task::default() };
        assert!(!labels(&theirs, true).iter().any(|l| l.contains("ready for review")));
    }

    #[test]
    fn the_agent_rows_follow_the_tab() {
        let live = Task { agents: vec![Herdr { status: Some("idle".into()), ..Herdr::default() }], ..Task::default() };
        assert!(labels(&live, true).contains(&"focus agent".to_string()));
        let gone =
            Task { agents: vec![Herdr { action: Some("rebase".into()), ..Herdr::default() }], ..Task::default() };
        let rows = items(&gone, true);
        assert!(rows.iter().any(|i| i.action == Action::Resume));
        assert!(labels(&gone, true).contains(&"message agent\u{2026}".to_string()));
        assert!(labels(&Task::default(), true).contains(&"launch agent\u{2026}".to_string()));
        assert!(!labels(&gone, false).contains(&"resume agent".to_string()));
        let session = Herdr { resumable: true, bare: true, ..Herdr::default() };
        let closed = Task { agents: vec![session.clone()], ..Task::default() };
        assert!(labels(&closed, true).contains(&"resume agent".to_string()));
        let beside = Task { agents: vec![session, live.agents[0].clone()], ..Task::default() };
        assert!(!labels(&beside, true).contains(&"resume agent".to_string()));
    }

    #[test]
    fn work_hold_and_status_rows_depend_on_the_column_and_status() {
        let t = Task { lane: "mine".into(), job: "ci".into(), status: Some("triaged".into()), ..Task::default() };
        let l = labels(&t, true);
        assert!(l.contains(&"fix CI".to_string()) && l.contains(&"hand to the community".to_string()));
        assert!(l.contains(&"mark done".to_string()) && !l.contains(&"mark triaged".to_string()));
        let held = Task { held: true, lane: "community".into(), ..Task::default() };
        assert!(labels(&held, true).contains(&"take back".to_string()));
        let active = Task { lane: "active".into(), ..Task::default() };
        assert!(!labels(&active, true).iter().any(|l| l == "start work" || l == "hand to the community"));
    }

    #[test]
    fn failing_checks_are_offered_wherever_no_agent_is_at_work() {
        let offers = |lane: &str, job: &str| {
            let t = Task { lane: lane.into(), job: job.into(), prs: vec![pr("open", true)], ..Task::default() };
            labels(&t, true).iter().any(|l| l == job_label(job))
        };
        assert!(offers("reading", "ci"), "somebody else's PR whose branch takes a push");
        assert!(offers("review", "ci") && offers("mine", "ci"));
        assert!(!offers("active", "ci") && !offers("done", "ci"));
        assert!(!offers("reading", "pr"), "their PR is reviewed, not looked at");
    }

    #[test]
    fn the_menu_groups_every_item_once() {
        let two = vec![pr("open", false), Ref { label: "o/r#8".into(), ..pr("open", false) }];
        let agents = vec![Herdr { status: Some("idle".into()), ..Herdr::default() }];
        let feedback = vec![Feedback::default()];
        let t = Task { lane: "mine".into(), job: "ci".into(), prs: two, agents, feedback, ..Task::default() };
        let groups = grouped(&t, true);
        let mut held: Vec<String> = Vec::new();
        let mut subs = Vec::new();
        for entry in groups.iter().flatten() {
            match entry {
                Entry::Item(item) => held.push(item.label.clone()),
                Entry::Sub(sub, items) => {
                    subs.push(sub.label());
                    held.extend(items.iter().map(|item| item.label.clone()));
                }
            }
        }
        let mut all = labels(&t, true);
        all.sort();
        held.sort();
        assert_eq!(held, all);
        // The second link is alone, so it is a row and has no menu of its own.
        assert_eq!(subs, ["agent", "review", "copy", "mark as"]);
        let top = |label: &str| {
            groups.iter().flatten().any(|entry| matches!(entry, Entry::Item(item) if item.label == label))
        };
        assert!(top("fix CI") && top("rebase") && top("focus agent") && top("open PR #8"));
    }

    #[test]
    fn a_label_leaves_out_what_its_menu_says() {
        assert_eq!(Sub::Agent.within("message agent\u{2026}"), "message\u{2026}");
        assert_eq!(Sub::Mark.within("mark done"), "done");
        assert_eq!(Sub::Copy.within("copy task id"), "task id");
        assert_eq!(Sub::Open.within("open ticket ENG-1"), "ticket ENG-1");
        assert_eq!(Sub::Review.within("open review"), "open review");
    }

    #[test]
    fn addressing_a_review_is_the_same_job_under_either_name() {
        let asked = Task { job: "review".into(), ..Task::default() };
        assert!(same_job(&asked, "address", "work") && same_job(&asked, "work", "address"));
        assert!(!same_job(&asked, "address", "rebase"));
        let red = Task { job: "ci".into(), ..Task::default() };
        assert!(!same_job(&red, "address", "work") && same_job(&red, "work", "work"));
    }

    #[test]
    fn the_first_link_carries_the_enter_hint() {
        let t = Task { prs: vec![pr("open", false)], ..Task::default() };
        let first = &items(&t, true)[0];
        assert_eq!((first.label.as_str(), first.hint), ("open PR #7", Some("enter")));
    }
}

//! What a card shows that the record does not say outright: ages, and the
//! words for a PR's state.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::assets::IconName;

use crate::model::{Ref, Task};

/// How a piece of text is coloured. Each tone also has its own icon or
/// wording, so nothing rests on colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Warn,
    Dim,
    Draft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiShape {
    /// A filled block.
    Fail,
    /// A dashed outline.
    Run,
    /// A thin solid outline.
    Pass,
}

/// Seconds since the epoch for `2026-11-20T18:12:22.197Z`. Only UTC stamps,
/// which is all the store writes.
pub fn epoch_of(iso: &str) -> Option<i64> {
    let num = |from: usize, to: usize| iso.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hh, mm, ss) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !iso.ends_with('Z') || !(1..=12).contains(&m) {
        return None;
    }
    // Days from the civil date, counting years from March.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A UTC stamp for the log: `2026-11-20 18:12:22Z`.
pub fn clock(epoch: i64) -> String {
    let (days, secs) = (epoch.div_euclid(86_400), epoch.rem_euclid(86_400));
    // The civil date from a day count, the inverse of `epoch_of`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

/// A stamp in the time of this machine: `Dec 21 2026, 2:00 PM`.
pub fn local(iso: &str) -> String {
    let Some(at) = epoch_of(iso).and_then(|at| chrono::DateTime::from_timestamp(at, 0)) else { return String::new() };
    at.with_timezone(&chrono::Local).format("%b %-d %Y, %-I:%M %p").to_string()
}

/// `now`, `12m`, `3h`, `5d`.
pub fn rel(iso: Option<&str>, now: i64) -> String {
    iso.and_then(epoch_of).map_or_else(String::new, |at| rel_secs(now - at))
}

pub fn rel_secs(secs: i64) -> String {
    let secs = secs as f64;
    if secs < 90.0 {
        return "now".into();
    }
    let mins = secs / 60.0;
    if mins < 60.0 {
        format!("{}m", mins.round())
    } else if mins < 1440.0 {
        format!("{}h", (mins / 60.0).round())
    } else {
        format!("{}d", (mins / 1440.0).round())
    }
}

/// The clock each column cares about, and whether it has gone stale.
pub fn clock_of(t: &Task, lane: &str, now: i64) -> (String, bool) {
    match lane {
        "active" if t.started_at.is_some() => (format!("run {}", rel(t.started_at.as_deref(), now)), false),
        "todo" => (String::new(), false),
        "review" => {
            let days = t.updated.as_deref().and_then(epoch_of).map_or(0.0, |at| (now - at) as f64 / 86_400.0);
            (rel(t.updated.as_deref(), now), days >= 5.0)
        }
        _ => (rel(t.updated.as_deref(), now), false),
    }
}

/// The badge for an open PR on a fork branch its author closed to maintainer edits.
pub fn read_only_badge(r: &Ref) -> Option<&'static str> {
    (r.read_only && r.is_open()).then_some("read-only")
}

/// A PR a rebase would help and whose branch takes one.
pub fn is_stale(r: &Ref) -> bool {
    r.is_open()
        && !r.read_only
        && (r.mergeable.as_deref() == Some("CONFLICTING")
            || matches!(r.merge_state_status.as_deref(), Some("DIRTY" | "BEHIND")))
}

/// What kind of thing a ref is, as an icon.
pub fn ref_icon(r: &Ref) -> IconName {
    match (r.kind.as_str(), r.provider.as_str()) {
        ("pr", _) => IconName::GitPullRequest,
        (_, "github") => IconName::CircleDot,
        _ => IconName::Ticket,
    }
}

/// A PR's state as an icon and a word. An open PR with nothing to say about it has neither.
pub fn pr_state(r: &Ref) -> Option<(IconName, &'static str, Tone)> {
    let merge = r.merge_state_status.as_deref();
    match r.state.as_deref() {
        Some("merged") => return Some((IconName::GitMerge, "merged", Tone::Good)),
        Some("closed") => return Some((IconName::GitPullRequestClosed, "closed", Tone::Dim)),
        _ => {}
    }
    if r.mergeable.as_deref() == Some("CONFLICTING") || merge == Some("DIRTY") {
        return Some((IconName::GitMergeConflict, "conflicts", Tone::Bad));
    }
    if merge == Some("BEHIND") {
        return Some((IconName::ArrowDownToLine, "behind", Tone::Warn));
    }
    match r.review_decision.as_deref() {
        Some("CHANGES_REQUESTED") if r.pushed_since_review == Some(true) && r.open_threads == 0 => {
            return Some((IconName::MessageSquareDiff, "re-review", Tone::Warn));
        }
        Some("CHANGES_REQUESTED") if r.threads_resolved => {
            return Some((IconName::MessageSquareDiff, "re-review", Tone::Warn));
        }
        Some("CHANGES_REQUESTED") => return Some((IconName::MessageSquareDiff, "changes", Tone::Bad)),
        Some("APPROVED") => return Some((IconName::Check, "approved", Tone::Good)),
        _ => {}
    }
    if r.state.as_deref() == Some("draft") {
        return Some((IconName::GitPullRequestDraft, "draft", Tone::Draft));
    }
    None
}

/// What a PR's state word leaves out, for its tooltip.
pub fn pr_state_about(word: &str, r: &Ref) -> Option<&'static str> {
    match word {
        "changes" => Some("changes requested"),
        "re-review" if r.pushed_since_review == Some(true) => Some("pushed since changes were requested"),
        "re-review" => Some("every review thread is resolved"),
        "conflicts" => Some("conflicts with its base"),
        "behind" => Some("behind its base"),
        _ => None,
    }
}

/// A ref's name without the owner of its repository: `api#12`.
pub fn short_label(r: &Ref) -> &str {
    r.label.rsplit('/').next().unwrap_or(&r.label)
}

/// The reasons a card gives in lines of their own. One that its status chip
/// already gives is left out.
pub fn card_reasons(t: &Task) -> Vec<&str> {
    let said = ["agent is waiting on you", "agent failed"];
    t.reasons.iter().map(String::as_str).filter(|why| !said.contains(why)).collect()
}

/// Whether a line on the card already says that the agent failed, and why.
pub fn failure_said(t: &Task) -> bool {
    t.reasons.iter().any(|why| why.starts_with("agent failed ("))
}

pub fn ci_badge(r: &Ref) -> Option<(IconName, &'static str, CiShape)> {
    if !r.is_open() {
        return None;
    }
    match r.ci.as_deref()? {
        "failing" => Some((IconName::CircleX, "CI failed", CiShape::Fail)),
        "approval" => Some((IconName::CirclePause, "CI held", CiShape::Fail)),
        "pending" => Some((IconName::LoaderCircle, "CI running", CiShape::Run)),
        "passing" => Some((IconName::CircleCheck, "CI passed", CiShape::Pass)),
        _ => None,
    }
}

/// What the open PRs' badges say, for a place that has no room for their rows:
/// `#418 CI failed`. A build that passed or still runs asks nothing and is left out.
pub fn badges_said(t: &Task) -> Option<String> {
    let said: Vec<String> = t
        .prs
        .iter()
        .filter(|r| r.is_open())
        .filter_map(|r| {
            let ci = ci_badge(r).filter(|(_, _, shape)| *shape == CiShape::Fail).map(|(_, word, _)| word);
            // Beside its PR "changes" is enough. A line of its own says what about them.
            let state = pr_state(r).map(|(_, word, _)| if word == "changes" { "changes requested" } else { word });
            let words: Vec<&str> = ci.into_iter().chain(state).collect();
            (!words.is_empty()).then(|| format!("#{} {}", r.number(), words.join(", ")))
        })
        .collect();
    (!said.is_empty()).then(|| said.join(" \u{b7} "))
}

/// Reasons name the full ref. The card's own rows already do, so it is cut to
/// the number.
pub fn shorten(text: &str, t: &Task) -> String {
    let mut out = text.to_string();
    for r in t.prs.iter().chain(&t.issues) {
        if r.provider == "github" {
            out = out.replace(&r.label, &format!("#{}", r.number()));
        }
    }
    out
}

/// A task an agent is on, or is about to be.
pub fn moving(t: &Task) -> bool {
    matches!(t.status.as_deref(), Some("running" | "queued"))
}

/// When each open PR of a task last took a commit, by the PR's label.
pub type Tips = std::collections::HashMap<String, Option<String>>;

pub fn tips(t: &Task) -> Tips {
    t.prs.iter().filter(|r| r.is_open()).map(|r| (r.label.clone(), r.last_commit_at.clone())).collect()
}

/// Whether an open PR of the task has a last commit it did not have at
/// `before`. A rebase and an amend count, because both move the branch.
pub fn pushed(before: &Tips, t: &Task) -> bool {
    tips(t).iter().any(|(pr, at)| at.is_some() && before.get(pr) != Some(at))
}

/// Tasks an agent has just let go of, which hold a PR the store may show as it
/// was before the agent pushed. A task that now waits on you is left alone,
/// because its agent stopped to ask and pushed nothing.
pub fn handed_back<'a>(before: impl Iterator<Item = &'a Task>, after: impl Iterator<Item = &'a Task>) -> Vec<String> {
    let asking = |t: &Task| matches!(t.status.as_deref(), Some("needs-input" | "failed"));
    let was: std::collections::HashSet<&str> = before.filter(|t| moving(t)).map(|t| t.id.as_str()).collect();
    after
        .filter(|t| was.contains(t.id.as_str()) && !moving(t) && !asking(t) && !t.prs.is_empty())
        .map(|t| t.id.clone())
        .collect()
}

/// Where a column's scroll position goes when its cards are replaced.
///
/// `top` is the index in `before` of the card at the top of the view. The
/// answer is that card's index in `after` and whether it is the same card, in
/// which case the offset into it still holds. A card that left the column gives
/// way to the nearest one below it that stayed, then the nearest one above.
pub fn scroll_anchor(before: &[String], top: usize, after: &[String]) -> Option<(usize, bool)> {
    let at = |id: &String| after.iter().position(|other| other == id);
    let below = before.iter().enumerate().skip(top).find_map(|(i, id)| at(id).map(|ix| (ix, i == top)));
    below.or_else(|| before.iter().take(top).rev().find_map(|id| at(id).map(|ix| (ix + 1, false))))
}

/// The first `max` lines of a comment worth showing, and how many were left out.
/// Blank lines and HTML comments, which a bot uses as markers, are skipped.
pub fn excerpt(body: &str, max: usize) -> (Vec<String>, usize) {
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !(l.trim_start().starts_with("<!--") && l.ends_with("-->")))
        .collect();
    let shown = lines.iter().take(max).map(|l| l.chars().take(400).collect()).collect();
    (shown, lines.len().saturating_sub(max))
}

/// The first line of a message that says something, as plain text for a list row.
pub fn plain_line(text: &str) -> String {
    static LINK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    let (lines, _) = excerpt(text, 1);
    let line = lines.first().map(|line| line.trim_start()).unwrap_or_default();
    let line = line.trim_start_matches(['#', '>']).trim_start();
    let line = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
    LINK.replace_all(line, "$1").replace("**", "").replace('`', "")
}

/// A label without its `scope:` or `type:` prefix.
pub fn bare_label(label: &str) -> &str {
    for prefix in ["scope:", "type:"] {
        if let Some(rest) = label.strip_prefix(prefix) {
            return rest.trim_start();
        }
    }
    label
}

pub fn priority_icon(rank: u8) -> IconName {
    match rank {
        1 => IconName::ChevronsUp,
        2 => IconName::ChevronUp,
        3 => IconName::Equal,
        _ => IconName::ChevronDown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_the_badges_of_open_prs_say() {
        let one = |state: &str, ci: &str, review: Option<&str>| Ref {
            label: "o/r#7".into(),
            state: Some(state.into()),
            ci: Some(ci.into()),
            review_decision: review.map(str::to_string),
            ..Ref::default()
        };
        let said = |prs: Vec<Ref>| badges_said(&Task { prs, ..Task::default() });
        assert_eq!(said(vec![one("open", "failing", None)]).as_deref(), Some("#7 CI failed"));
        let both = one("open", "failing", Some("CHANGES_REQUESTED"));
        assert_eq!(said(vec![both]).as_deref(), Some("#7 CI failed, changes requested"));
        assert_eq!(said(vec![one("open", "passing", None)]), None);
        assert_eq!(said(vec![one("merged", "failing", None)]), None, "a merged PR asks nothing");
    }

    #[test]
    fn a_stamp_reads_as_a_date_and_a_time_of_day() {
        let said = local("2026-12-21T19:00:00.000Z");
        assert!(said.contains("2026, ") && (said.ends_with("AM") || said.ends_with("PM")), "{said}");
        assert_eq!(local("yesterday"), "");
    }

    #[test]
    fn a_list_row_shows_a_message_without_its_markdown() {
        assert_eq!(plain_line("**Halfway.** See `main.rs` and:\n\n- one"), "Halfway. See main.rs and:");
        assert_eq!(plain_line("\n## Done\nrest"), "Done");
        assert_eq!(plain_line("- see [the PR](https://x.dev/1), #4"), "see the PR, #4");
        assert_eq!(plain_line("snake_case * 2"), "snake_case * 2");
        assert_eq!(plain_line(""), "");
    }

    #[test]
    fn a_column_keeps_its_place_when_its_cards_change() {
        let ids = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let before = ids("a b c d");
        // The card being read moved down a place, and is followed.
        assert_eq!(scroll_anchor(&before, 2, &ids("x a b c d")), Some((3, true)));
        // It left, so the next card that stayed takes the top.
        assert_eq!(scroll_anchor(&before, 1, &ids("a c d")), Some((1, false)));
        // Nothing below it stayed, so the view sits just under the nearest card above.
        assert_eq!(scroll_anchor(&before, 2, &ids("a b")), Some((2, false)));
        assert_eq!(scroll_anchor(&before, 0, &ids("x y")), None);
    }

    #[test]
    fn a_push_is_a_last_commit_the_pr_did_not_have_when_the_agent_started() {
        let pr = |label: &str, at: Option<&str>, state: &str| Ref {
            label: label.into(),
            last_commit_at: at.map(str::to_string),
            state: Some(state.into()),
            ..Ref::default()
        };
        let task = |prs: Vec<Ref>| Task { prs, ..Task::default() };
        let before = tips(&task(vec![pr("o/r#1", Some("10:00"), "open"), pr("o/r#2", Some("09:00"), "merged")]));
        assert!(!pushed(&before, &task(vec![pr("o/r#1", Some("10:00"), "open")])));
        assert!(pushed(&before, &task(vec![pr("o/r#1", Some("10:30"), "draft")])), "a new commit, or a rebase");
        assert!(pushed(&before, &task(vec![pr("o/r#3", Some("10:30"), "open")])), "a PR opened during the run");
        assert!(!pushed(&before, &task(vec![pr("o/r#1", None, "open")])), "a PR nobody has read yet says nothing");
        assert!(
            !pushed(&before, &task(vec![pr("o/r#2", Some("11:00"), "merged")])),
            "a merged PR has no stack to move"
        );
    }

    #[test]
    fn a_task_its_agent_let_go_of_is_handed_back_once() {
        let task = |id: &str, status: &str, prs: usize| Task {
            id: id.into(),
            status: Some(status.into()),
            prs: vec![Ref::default(); prs],
            ..Task::default()
        };
        let before = [
            task("a", "running", 1),
            task("b", "running", 1),
            task("c", "running", 0),
            task("d", "pr-open", 1),
            task("e", "queued", 1),
        ];
        let after = [
            task("a", "pr-open", 1),
            task("b", "needs-input", 1),
            task("c", "triaged", 0),
            task("d", "pr-open", 1),
            task("e", "running", 1),
        ];
        assert_eq!(handed_back(before.iter(), after.iter()), vec!["a".to_string()]);
        assert!(handed_back(after.iter(), after.iter()).is_empty());
    }

    #[test]
    fn an_excerpt_skips_blank_lines_and_markers_and_counts_what_it_left_out() {
        let (lines, more) = excerpt("<!-- BOT_MARKER -->\nfirst\n\nsecond\nthird", 2);
        assert_eq!(lines, vec!["first".to_string(), "second".to_string()]);
        assert_eq!(more, 1);
    }

    fn pr(state: &str) -> Ref {
        Ref {
            kind: "pr".into(),
            provider: "github".into(),
            label: "o/r#7".into(),
            state: Some(state.into()),
            ..Ref::default()
        }
    }

    #[test]
    fn iso_stamps_become_epoch_seconds() {
        assert_eq!(epoch_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_of("2026-11-20T18:12:22.197Z"), Some(1_795_198_342));
        assert_eq!(epoch_of("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(epoch_of("not a date"), None);
        assert_eq!(epoch_of("2026-11-20T18:12:22+01:00"), None);
    }

    #[test]
    fn a_log_stamp_round_trips_through_the_parser() {
        for stamp in ["1970-01-01T00:00:00Z", "2024-02-29T23:59:59Z", "2026-11-20T18:12:22Z", "2000-03-01T00:00:00Z"] {
            let shown = clock(epoch_of(stamp).unwrap());
            assert_eq!(shown, stamp.replace('T', " "));
        }
    }

    #[test]
    fn ages_round_the_way_the_web_board_did() {
        let at = epoch_of("2026-11-20T12:00:00Z").unwrap();
        let ago = |secs: i64| rel(Some("2026-11-20T12:00:00Z"), at + secs);
        assert_eq!(ago(60), "now");
        assert_eq!(ago(90), "2m");
        assert_eq!(ago(59 * 60), "59m");
        assert_eq!(ago(3 * 3600), "3h");
        assert_eq!(ago(5 * 86_400), "5d");
        assert_eq!(rel(None, at), "");
    }

    #[test]
    fn a_review_card_goes_stale_after_five_days() {
        let t = Task { updated: Some("2026-11-10T00:00:00Z".into()), ..Task::default() };
        let now = epoch_of("2026-11-20T00:00:00Z").unwrap();
        assert_eq!(clock_of(&t, "review", now), ("10d".into(), true));
        assert_eq!(clock_of(&t, "mine", now), ("10d".into(), false));
        assert_eq!(clock_of(&t, "todo", now), (String::new(), false));
    }

    #[test]
    fn a_pr_reads_by_its_most_pressing_state() {
        assert_eq!(pr_state(&pr("merged")).unwrap().2, Tone::Good);
        assert_eq!(pr_state(&pr("draft")).unwrap().1, "draft");
        assert!(pr_state(&pr("open")).is_none());
        let behind = Ref { merge_state_status: Some("BEHIND".into()), ..pr("open") };
        assert_eq!(pr_state(&behind).unwrap().2, Tone::Warn);
        let conflicted =
            Ref { mergeable: Some("CONFLICTING".into()), review_decision: Some("APPROVED".into()), ..pr("open") };
        assert_eq!(pr_state(&conflicted).unwrap().1, "conflicts");
        let pushed =
            Ref { review_decision: Some("CHANGES_REQUESTED".into()), pushed_since_review: Some(true), ..pr("open") };
        assert_eq!(pr_state(&pushed).unwrap().1, "re-review");
        assert_eq!(pr_state_about("re-review", &pushed), Some("pushed since changes were requested"));
        let resolved = Ref { pushed_since_review: None, threads_resolved: true, ..pushed };
        assert_eq!(pr_state(&resolved).unwrap().1, "re-review");
        assert_eq!(pr_state_about("re-review", &resolved), Some("every review thread is resolved"));
        assert!(is_stale(&behind) && !is_stale(&pr("open")));
        assert!(!is_stale(&Ref { read_only: true, ..behind.clone() }));
        assert_eq!(read_only_badge(&Ref { read_only: true, ..pr("open") }), Some("read-only"));
        assert_eq!(read_only_badge(&Ref { read_only: true, ..pr("merged") }), None);
        assert_eq!(read_only_badge(&pr("open")), None);
    }

    #[test]
    fn a_card_says_a_stopped_agent_once() {
        let with = |why: &str| Task { reasons: vec![why.into(), "o/r#7 is stuck".into()], ..Task::default() };
        assert_eq!(card_reasons(&with("agent is waiting on you")), ["o/r#7 is stuck"]);
        let bare = with("agent failed");
        assert_eq!((card_reasons(&bare).len(), failure_said(&bare)), (1, false), "its chip says it");
        let noted = with("agent failed (no disk)");
        assert_eq!((card_reasons(&noted).len(), failure_said(&noted)), (2, true), "the line says more than the chip");
    }

    #[test]
    fn a_ref_is_named_without_its_owner() {
        assert_eq!(short_label(&pr("open")), "r#7");
        assert_eq!(short_label(&Ref { label: "ENG-7".into(), ..Ref::default() }), "ENG-7");
    }

    #[test]
    fn ci_shows_only_on_an_open_pr() {
        let held = Ref { ci: Some("approval".into()), ..pr("open") };
        assert_eq!(ci_badge(&held).unwrap().1, "CI held");
        assert!(ci_badge(&Ref { ci: Some("passing".into()), ..pr("merged") }).is_none());
    }

    #[test]
    fn a_reason_names_its_own_refs_by_number() {
        let t = Task { prs: vec![pr("open")], ..Task::default() };
        assert_eq!(
            shorten("o/r#7 (@c) needs its workflow runs approved", &t),
            "#7 (@c) needs its workflow runs approved"
        );
        assert_eq!(bare_label("scope: core"), "core");
        assert_eq!(bare_label("priority: low"), "priority: low");
    }
}

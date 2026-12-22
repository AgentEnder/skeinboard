//! The Slack message the board drafts for PRs waiting on a reviewer.

use crate::model::Task;
use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewPr {
    pub label: String,
    pub title: Option<String>,
    pub url: String,
    /// The PRs out for review that this one is stacked on, nearest first, by address.
    pub on: Vec<String>,
}

impl ReviewPr {
    pub fn number(&self) -> String {
        format!("#{}", self.label.rsplit('#').next().unwrap_or(&self.label))
    }

    /// The repository it is in, as `owner/name`.
    pub fn repo(&self) -> &str {
        self.label.rsplit_once('#').map_or("", |(repo, _)| repo)
    }
}

/// Your open, non-draft PRs in the review column, once each, in its order.
/// A task stacked on another one there comes right after it, and the PRs of
/// one repository are together. A stack is only followed inside a repository.
pub fn review_prs(review: &[&Task]) -> Vec<ReviewPr> {
    let stacked_on = |t: &Task, under: &Task| t.stack.iter().flat_map(|s| &s.on).any(|link| link.id == under.id);
    let mut out: Vec<ReviewPr> = Vec::new();
    let mut seen: Vec<*const Task> = Vec::new();
    // Each task waiting to be listed, with the PRs it is stacked on, nearest first.
    let mut waiting: Vec<(&Task, Vec<String>)> = Vec::new();
    let roots = review.iter().filter(|t| !review.iter().any(|under| stacked_on(t, under)));
    // Tasks stacked in a ring have no root, and are listed flat after the rest.
    for start in roots.chain(review.iter()) {
        waiting.push((start, Vec::new()));
        while let Some((t, on)) = waiting.pop() {
            if seen.contains(&std::ptr::from_ref(t)) {
                continue;
            }
            seen.push(t);
            let before = out.len();
            for r in &t.prs {
                let Some(url) = &r.url else { continue };
                if r.state.as_deref() != Some("open") || r.theirs || out.iter().any(|p| &p.url == url) {
                    continue;
                }
                out.push(ReviewPr { label: r.label.clone(), title: r.title.clone(), url: url.clone(), on: on.clone() });
            }
            let mut below = on;
            if let Some(first) = out.get(before) {
                below.insert(0, first.url.clone());
            }
            // Pushed last first, so the first task stacked on this one is listed next.
            let above = review.iter().filter(|above| stacked_on(above, t)).rev();
            waiting.extend(above.map(|above| (*above, below.clone())));
        }
    }
    let repo_of: Vec<(String, String)> = out.iter().map(|pr| (pr.url.clone(), pr.repo().to_string())).collect();
    for pr in &mut out {
        let home = pr.repo().to_string();
        pr.on.retain(|url| repo_of.iter().any(|(other, repo)| other == url && *repo == home));
    }
    let first = |pr: &ReviewPr| repo_of.iter().position(|(_, repo)| repo == pr.repo());
    out.sort_by_key(first);
    out
}

/// A PR in the composer's list: whether it is in the message, and when a
/// message naming it was last copied.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub pr: ReviewPr,
    pub on: bool,
    pub asked: Option<i64>,
}

/// A PR asked about within the last day starts unpicked.
const ASKED_RECENTLY: i64 = 86_400;

fn asked_key(label: &str) -> String {
    format!("asked:{label}")
}

pub fn picks(prs: Vec<ReviewPr>, settings: &Settings, now: i64) -> Vec<Pick> {
    prs.into_iter()
        .map(|pr| {
            let asked = settings.get(&asked_key(&pr.label)).and_then(|at| at.parse::<i64>().ok());
            Pick { on: asked.is_none_or(|at| now - at >= ASKED_RECENTLY), asked, pr }
        })
        .collect()
}

/// Remember that every picked PR was asked about now.
pub fn mark_asked(picks: &mut [Pick], settings: &mut Settings, now: i64) {
    for pick in picks.iter_mut().filter(|pick| pick.on) {
        pick.asked = Some(now);
        settings.set(&asked_key(&pick.pr.label), Some(&now.to_string()));
    }
}

pub fn asked_label(asked: Option<i64>, now: i64) -> String {
    match asked {
        None => "never asked".into(),
        Some(at) if now - at < 90 => "asked just now".into(),
        Some(at) => format!("asked {} ago", crate::derive::rel_secs(now - at)),
    }
}

pub fn default_ask(count: usize) -> String {
    format!("Could I get some eyes on {}?", if count == 1 { "this PR" } else { "these PRs" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ref;

    fn pr(n: u32, state: &str, theirs: bool) -> Ref {
        Ref {
            kind: "pr".into(),
            label: format!("o/r#{n}"),
            title: Some(format!("fix <{n}> & more")),
            url: Some(format!("https://github.com/o/r/pull/{n}")),
            state: Some(state.into()),
            theirs,
            ..Ref::default()
        }
    }

    #[test]
    fn only_your_open_prs_are_asked_about_and_only_once() {
        let a = Task { prs: vec![pr(1, "open", false), pr(2, "draft", false), pr(3, "open", true)], ..Task::default() };
        let b = Task { prs: vec![pr(1, "open", false), pr(4, "open", false)], ..Task::default() };
        let labels: Vec<_> = review_prs(&[&a, &b]).into_iter().map(|p| p.label).collect();
        assert_eq!(labels, ["o/r#1", "o/r#4"]);
    }

    #[test]
    fn a_stacked_task_is_listed_after_the_one_it_is_on() {
        use crate::model::{Stack, StackLink};
        let task = |id: &str, n: u32, on: &[&str]| Task {
            id: id.into(),
            prs: vec![pr(n, "open", false)],
            stack: Some(Stack {
                on: on.iter().map(|id| StackLink { id: id.to_string(), ..StackLink::default() }).collect(),
                ..Stack::default()
            }),
            ..Task::default()
        };
        let (top, alone, base, mid) =
            (task("top", 3, &["mid"]), task("alone", 9, &[]), task("base", 1, &[]), task("mid", 2, &["base"]));
        let side = task("side", 4, &["base"]);
        let listed = review_prs(&[&top, &alone, &base, &side, &mid]);
        let url = |n: u32| format!("https://github.com/o/r/pull/{n}");
        assert_eq!(
            listed.iter().map(|p| (p.label.as_str(), p.on.clone())).collect::<Vec<_>>(),
            [
                ("o/r#9", vec![]),
                ("o/r#1", vec![]),
                ("o/r#4", vec![url(1)]),
                ("o/r#2", vec![url(1)]),
                ("o/r#3", vec![url(2), url(1)]),
            ]
        );
        // The PRs of a repository are together, and a stack does not cross into another.
        let elsewhere = Task {
            id: "elsewhere".into(),
            prs: vec![Ref {
                label: "o/other#5".into(),
                url: Some("https://github.com/o/other/pull/5".into()),
                ..pr(5, "open", false)
            }],
            stack: Some(Stack {
                on: vec![StackLink { id: "base".into(), ..StackLink::default() }],
                ..Stack::default()
            }),
            ..Task::default()
        };
        let listed = review_prs(&[&alone, &elsewhere, &base, &mid]);
        assert_eq!(
            listed.iter().map(|p| (p.label.as_str(), p.repo(), p.on.len())).collect::<Vec<_>>(),
            [("o/r#9", "o/r", 0), ("o/r#1", "o/r", 0), ("o/r#2", "o/r", 1), ("o/other#5", "o/other", 0)]
        );
        // A task whose base is not out for review stands alone.
        assert_eq!(review_prs(&[&top])[0].on, Vec::<String>::new());
    }

    #[test]
    fn a_pr_asked_about_today_starts_unpicked_and_copying_remembers_the_rest() {
        let file = std::env::temp_dir().join(format!("skeinboard-asked-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut settings = Settings::load(file.clone());
        let now = 1_000_000;
        settings.set("asked:o/r#1", Some(&(now - 3600).to_string()));
        settings.set("asked:o/r#4", Some(&(now - 3 * 86_400).to_string()));
        let task =
            Task { prs: vec![pr(1, "open", false), pr(4, "open", false), pr(5, "open", false)], ..Task::default() };
        let mut list = picks(review_prs(&[&task]), &settings, now);
        assert_eq!(list.iter().map(|p| p.on).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(
            list.iter().map(|p| asked_label(p.asked, now)).collect::<Vec<_>>(),
            ["asked 1h ago", "asked 3d ago", "never asked"]
        );
        mark_asked(&mut list, &mut settings, now);
        let again = Settings::load(file.clone());
        assert_eq!(again.get("asked:o/r#1"), Some("996400"));
        assert_eq!(again.get("asked:o/r#5"), Some("1000000"));
        assert_eq!(asked_label(list[2].asked, now), "asked just now");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn one_pr_is_asked_about_as_one() {
        assert_eq!(default_ask(1), "Could I get some eyes on this PR?");
        assert_eq!(default_ask(2), "Could I get some eyes on these PRs?");
    }
}

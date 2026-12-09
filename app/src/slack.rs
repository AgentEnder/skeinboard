//! The Slack message the board drafts for PRs waiting on a reviewer.

use crate::model::Task;
use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewPr {
    pub label: String,
    pub title: Option<String>,
    pub url: String,
}

impl ReviewPr {
    pub fn number(&self) -> String {
        format!("#{}", self.label.rsplit('#').next().unwrap_or(&self.label))
    }
}

/// Your open, non-draft PRs in the review column, once each, in its order.
pub fn review_prs(review: &[&Task]) -> Vec<ReviewPr> {
    let mut out: Vec<ReviewPr> = Vec::new();
    for r in review.iter().flat_map(|t| &t.prs) {
        let Some(url) = &r.url else { continue };
        if r.state.as_deref() != Some("open") || r.theirs || out.iter().any(|p| &p.url == url) {
            continue;
        }
        out.push(ReviewPr { label: r.label.clone(), title: r.title.clone(), url: url.clone() });
    }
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

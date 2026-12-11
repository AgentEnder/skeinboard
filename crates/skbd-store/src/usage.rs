//! How much of each coding plan's allowance is left, for the board's footer.
//!
//! A sweep asks each plugin what is left of the plans it knows and keeps the
//! answers, the way the API allowance is kept. Nothing here costs anything
//! to read.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use skbd_plugin_api::{Limit, Plan};

use crate::rate::{clock, day, grouped, parse_ms};
use crate::store::{Store, stamp};

/// One plan's chip in the footer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chip {
    /// The plan's id, such as `claude`, `codex` or `copilot`.
    pub id: String,
    /// `ok`, `low` or `out`.
    pub level: &'static str,
    pub label: String,
    pub about: String,
}

/// A plan as a sweep last read it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// When the sweep read it.
    pub at: Option<String>,
    pub plan: Plan,
}

fn dir(store: &Store) -> PathBuf {
    store.dir.join("cache").join("plans")
}

fn keep<T: Serialize>(file: &Path, value: &T) -> bool {
    let Ok(text) = serde_json::to_string(value) else { return false };
    file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(file, text).is_ok()
}

/// A reset as a reader wants it: a time when it is today, a date otherwise.
fn at(when: &str, now: i64) -> String {
    let near = parse_ms(when).is_some_and(|ms| (ms - now).abs() < 20 * 3600 * 1000);
    if near { clock(when) } else { day(when) }
}

fn level_of(pct: i64) -> &'static str {
    if pct <= 0 {
        "out"
    } else if pct < 20 {
        "low"
    } else {
        "ok"
    }
}

/// The whole number nearest to `n`, with a half going up.
fn round(n: f64) -> i64 {
    (n + 0.5).floor() as i64
}

/// Keep what a sweep learned of a plan. False for a reading that says
/// nothing, which leaves the last one standing.
pub fn record(store: &Store, plan: &Plan, now: i64) -> bool {
    let plain = !plan.id.is_empty() && plan.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !plain || !(plan.unlimited || !plan.limits.is_empty()) {
        return false;
    }
    let kept = Kept { at: Some(stamp(now)), plan: plan.clone() };
    keep(&dir(store).join(format!("{}.json", plan.id)), &kept)
}

/// The plans a sweep kept, in the order of their ids.
pub fn read(store: &Store) -> Vec<Kept> {
    let Ok(entries) = std::fs::read_dir(dir(store)) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort();
    let kept = |file: &PathBuf| serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok();
    files.iter().filter_map(kept).collect()
}

/// The chip for a kept reading.
pub fn chip(now: i64, kept: &Kept) -> Option<Chip> {
    struct Window<'a> {
        limit: &'a Limit,
        left: i64,
        over: bool,
    }
    let Kept { at: read_at, plan } = kept;
    let read_at = read_at.as_deref().filter(|at| !at.is_empty())?;
    let id = plan.id.clone();
    let title = if plan.title.is_empty() { &plan.id } else { &plan.title };
    let tier = match plan.plan.as_deref() {
        Some(tier) if !tier.is_empty() => format!(" ({tier})"),
        _ => String::new(),
    };
    let seen = match plan.at.as_deref().filter(|at| !at.is_empty()) {
        Some(when) => format!(" · as of {}", at(when, now)),
        None => format!(" · read {}", at(read_at, now)),
    };
    if plan.unlimited {
        let about = format!("{title}{tier}: not limited{seen}");
        return Some(Chip { label: format!("{id} ∞"), id, level: "ok", about });
    }
    let timed = |l: &Limit| l.resets_at.clone().filter(|when| !when.is_empty());
    let windows: Vec<Window> = plan
        .limits
        .iter()
        .map(|limit| {
            // A limit whose reset has passed is full again.
            let over = timed(limit).as_deref().and_then(parse_ms).is_some_and(|ms| ms <= now);
            Window { limit, left: if over { 100 } else { round(100.0 - limit.used).max(0) }, over }
        })
        .collect();
    let resets = |w: &Window| match (timed(w.limit), w.limit.resets.clone().filter(|r| !r.is_empty())) {
        (Some(when), _) if !w.over => Some(at(&when, now)),
        (None, Some(said)) => Some(said),
        _ => None,
    };
    let worst = windows.iter().reduce(|a, b| if b.left < a.left { b } else { a })?;
    let level = level_of(worst.left);
    let about: Vec<String> = windows
        .iter()
        .map(|w| {
            let left = match (w.limit.remaining, w.limit.entitlement) {
                (Some(remaining), Some(of)) if !w.over && of != 0.0 => {
                    format!("{} of {} {} left", grouped(remaining), grouped(of), w.limit.name)
                }
                _ => format!("{} {}% left", w.limit.name, w.left),
            };
            format!("{left}{}", resets(w).map(|when| format!(", resets {when}")).unwrap_or_default())
        })
        .collect();
    let label = if level == "out" {
        format!("{id} limit hit{}", resets(worst).map(|when| format!(" · back {when}")).unwrap_or_default())
    } else {
        format!("{id} {}%", worst.left)
    };
    Some(Chip { id, level, label, about: format!("{title}{tier}: {}{seen}", about.join(" · ")) })
}

/// The footer's chips, one for each plan there is a reading for.
pub fn view(store: &Store, now: i64) -> Vec<Chip> {
    read(store).iter().filter_map(|kept| chip(now, kept)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        parse_ms("2026-12-08T18:00:00Z").unwrap()
    }

    fn kept(plan: Plan) -> Kept {
        Kept { at: Some("2026-12-08T17:30:00Z".into()), plan }
    }

    fn limit(name: &str, used: f64, resets_at: Option<&str>) -> Limit {
        Limit { name: name.into(), used, resets_at: resets_at.map(str::to_string), ..Limit::default() }
    }

    #[test]
    fn the_tightest_limit_is_the_one_a_chip_shows() {
        let plan = Plan {
            id: "codex".into(),
            title: "Codex".into(),
            plan: Some("pro".into()),
            limits: vec![
                limit("weekly", 1.0, Some("2026-12-15T00:00:00Z")),
                limit("5-hour", 86.0, Some("2026-12-08T20:00:00Z")),
            ],
            at: Some("2026-12-08T17:00:00Z".into()),
            ..Plan::default()
        };
        let chip_at = |now| chip(now, &kept(plan.clone())).unwrap();
        let tight = chip_at(now());
        assert_eq!((tight.label.as_str(), tight.level, tight.id.as_str()), ("codex 14%", "low", "codex"));
        assert!(tight.about.starts_with("Codex (pro): weekly 99% left, resets "), "{}", tight.about);
        assert!(tight.about.contains("5-hour 14% left, resets "), "{}", tight.about);
        assert!(tight.about.contains(" · as of "), "the plugin said when the numbers were true: {}", tight.about);

        // A limit whose reset has passed is full again.
        assert_eq!(chip_at(parse_ms("2026-12-08T21:00:00Z").unwrap()).label, "codex 99%");
    }

    #[test]
    fn a_spent_limit_says_when_it_is_back_in_the_plans_own_words() {
        let spent =
            Limit { name: "week".into(), used: 100.0, resets: Some("Dec 14 at 12pm".into()), ..Limit::default() };
        let plan = Plan { id: "claude".into(), title: "Claude".into(), limits: vec![spent], ..Plan::default() };
        let out = chip(now(), &kept(plan)).unwrap();
        assert_eq!((out.label.as_str(), out.level), ("claude limit hit · back Dec 14 at 12pm", "out"));
        assert!(out.about.starts_with("Claude: week 0% left, resets Dec 14 at 12pm · read "), "{}", out.about);
    }

    #[test]
    fn a_counted_limit_says_how_many_are_left_and_an_unlimited_plan_says_so() {
        let counted = Limit {
            name: "premium requests".into(),
            used: 40.0,
            remaining: Some(1800.0),
            entitlement: Some(3000.0),
            ..Limit::default()
        };
        let plan = Plan { id: "copilot".into(), title: "Copilot".into(), limits: vec![counted], ..Plan::default() };
        let out = chip(now(), &kept(plan.clone())).unwrap();
        assert_eq!(out.label, "copilot 60%");
        assert!(out.about.starts_with("Copilot: 1,800 of 3,000 premium requests left · read "), "{}", out.about);

        let free = Plan { unlimited: true, limits: Vec::new(), ..plan };
        let out = chip(now(), &kept(free)).unwrap();
        assert_eq!((out.label.as_str(), out.level), ("copilot ∞", "ok"));
    }

    #[test]
    fn a_sweep_keeps_each_plan_it_read_and_a_reading_of_nothing_keeps_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::at(tmp.path());
        let plan = Plan { id: "codex".into(), limits: vec![limit("weekly", 10.0, None)], ..Plan::default() };
        assert!(record(&store, &plan, now()));
        assert!(!record(&store, &Plan { limits: Vec::new(), ..plan.clone() }, now()), "nothing was read");
        assert!(!record(&store, &Plan { id: "../x".into(), ..plan.clone() }, now()), "an id is a file's name");
        assert_eq!(view(&store, now()).iter().map(|chip| chip.label.as_str()).collect::<Vec<_>>(), ["codex 90%"]);
    }
}

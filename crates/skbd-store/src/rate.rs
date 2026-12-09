//! How much of GitHub's hourly API allowance is left.
//!
//! A scan records what `gh api rate_limit` said, which costs nothing against
//! either limit and still answers once one is spent. The board reads the record.

use std::io::Write as _;
use std::path::PathBuf;

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{Store, stamp};

/// The two limits a scan spends, each with the name the footer gives it.
const KINDS: [(&str, &str); 2] = [("graphql", "GraphQL"), ("core", "REST")];

/// One limit as it was last read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    #[serde(default)]
    pub limit: i64,
    #[serde(default)]
    pub remaining: i64,
    #[serde(default)]
    pub reset_at: String,
}

/// What a scan kept of GitHub's `rate_limit` answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphql: Option<Limit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<Limit>,
}

impl Kept {
    fn limit(&self, kind: &str) -> Option<&Limit> {
        if kind == "graphql" { self.graphql.as_ref() } else { self.core.as_ref() }
    }
}

/// The footer's reading of a record.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    /// `ok`, `low` or `out`.
    pub level: &'static str,
    pub label: String,
    pub about: String,
}

fn file(store: &Store) -> PathBuf {
    store.dir.join("cache").join("rate.json")
}

/// A timestamp in milliseconds, or `None` when the text is not one.
pub fn parse_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_millis()).or_else(|| {
        let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
    })
}

fn local(when: &str) -> Option<DateTime<Local>> {
    DateTime::<Utc>::from_timestamp_millis(parse_ms(when)?).map(|d| d.with_timezone(&Local))
}

/// A timestamp as the local time of day, such as `2:25 PM`.
pub fn clock(when: &str) -> String {
    local(when).map_or_else(|| "Invalid Date".to_string(), |d| d.format("%-I:%M %p").to_string())
}

/// A timestamp as a local date, such as `Dec 14`.
pub fn day(when: &str) -> String {
    local(when).map_or_else(|| "Invalid Date".to_string(), |d| d.format("%b %-d").to_string())
}

/// A number with its thousands separated, such as `5,000`.
pub fn grouped(n: f64) -> String {
    let rounded = (n.abs() * 1000.0).round() / 1000.0;
    let whole = rounded.trunc();
    let digits = format!("{whole:.0}");
    let mut out = String::new();
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let part = format!("{:.3}", rounded - whole);
    let part = part.trim_start_matches('0').trim_end_matches('0').trim_end_matches('.');
    let sign = if n < 0.0 && rounded != 0.0 { "-" } else { "" };
    format!("{sign}{out}{part}")
}

fn whole(v: Option<&Value>) -> Option<i64> {
    let Value::Number(n) = v? else { return None };
    n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
}

/// Keep the two limits a scan spends from GitHub's `rate_limit` answer. False
/// when the answer does not hold both, or the record cannot be written.
pub fn record(store: &Store, answer: &Value, now: i64) -> bool {
    let mut kept = Kept { at: Some(stamp(now)), ..Kept::default() };
    for (kind, _) in KINDS {
        let r = answer.get("resources").and_then(|all| all.get(kind));
        let field = |name: &str| whole(r.and_then(|r| r.get(name)));
        let (Some(limit), Some(remaining), Some(reset)) = (field("limit"), field("remaining"), field("reset")) else {
            return false;
        };
        let limit = Some(Limit { limit, remaining, reset_at: stamp(reset * 1000) });
        if kind == "graphql" {
            kept.graphql = limit;
        } else {
            kept.core = limit;
        }
    }
    let file = file(store);
    let Ok(text) = serde_json::to_string(&kept) else { return false };
    file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(file, text).is_ok()
}

/// The record a scan last kept, or `None` when there is none to read.
pub fn read(store: &Store) -> Option<Kept> {
    serde_json::from_str(&std::fs::read_to_string(file(store)).ok()?).ok()
}

/// The footer's reading of a record: a short label, the detail behind it, and
/// `ok`, `low` or `out`. A limit whose reset time has passed is full again.
pub fn view(kept: Option<&Kept>, now: i64) -> Option<View> {
    struct Shown<'a> {
        name: &'static str,
        limit: i64,
        remaining: i64,
        reset_at: &'a str,
        reset: bool,
    }
    let kept = kept?;
    let at = kept.at.as_deref().filter(|at| !at.is_empty())?;
    let limits: Vec<Shown> = KINDS
        .iter()
        .filter_map(|(kind, name)| {
            let r = kept.limit(kind)?;
            let reset = parse_ms(&r.reset_at).is_some_and(|at| at <= now);
            let remaining = if reset { r.limit } else { r.remaining };
            Some(Shown { name, limit: r.limit, remaining, reset_at: &r.reset_at, reset })
        })
        .collect();
    let share = |l: &Shown| if l.limit != 0 { l.remaining as f64 / l.limit as f64 } else { 1.0 };
    let worst = limits.iter().reduce(|a, b| if share(b) < share(a) { b } else { a })?;
    let pct = (share(worst) * 100.0).floor() as i64;
    let level = if worst.remaining == 0 {
        "out"
    } else if pct < 20 {
        "low"
    } else {
        "ok"
    };
    let about: Vec<String> = limits
        .iter()
        .map(|l| {
            let resets = if l.reset { String::new() } else { format!(", resets {}", clock(l.reset_at)) };
            format!("{} {} of {} left{resets}", l.name, grouped(l.remaining as f64), grouped(l.limit as f64))
        })
        .collect();
    let label = if level == "out" {
        format!("github limit hit · back {}", clock(worst.reset_at))
    } else {
        format!("github {pct}%")
    };
    Some(View { level, label, about: format!("GitHub API: {} · read {}", about.join(" · "), clock(at)) })
}

/// What a run spent, as a headline and a line of detail.
///
/// `spent` is this run's own GraphQL cost by step. Whatever else left the
/// allowance between the two readings was some other tool on the same account.
pub fn spent_lines<S: AsRef<str>>(
    what: &str,
    spent: &[(S, i64)],
    before: Option<&Kept>,
    after: Option<&Kept>,
) -> Vec<String> {
    let own: i64 = spent.iter().map(|(_, cost)| cost).sum();
    let g = after.and_then(|k| k.graphql.as_ref());
    let was = before.and_then(|k| k.graphql.as_ref());
    let mut head = vec![format!("{what} cost {own}")];
    if let Some(g) = g {
        head.push(if g.remaining == 0 {
            format!("allowance spent until {}", clock(&g.reset_at))
        } else {
            format!("{} of {} left until {}", g.remaining, g.limit, clock(&g.reset_at))
        });
    }
    if let (Some(g), Some(was)) = (g, was)
        && was.reset_at == g.reset_at
    {
        let elsewhere = was.remaining - g.remaining - own;
        if elsewhere > 0 {
            let since = before.and_then(|k| k.at.as_deref()).unwrap_or_default();
            head.push(format!("{elsewhere} spent elsewhere since {}", clock(since)));
        }
    }
    let mut detail: Vec<String> = spent.iter().map(|(step, cost)| format!("{} {cost}", step.as_ref())).collect();
    if let Some(core) = after.and_then(|k| k.core.as_ref()) {
        detail.push(format!("rest {} left", core.remaining));
    }
    [head.join(" · "), detail.join(" · ")].into_iter().filter(|line| !line.is_empty()).collect()
}

/// One `quota` entry in the board's log.
pub fn log<S: AsRef<str>>(store: &Store, what: &str, spent: &[(S, i64)], before: Option<&Kept>, after: Option<&Kept>) {
    let stamp = Utc::now().format("%Y-%m-%d %H:%M:%SZ");
    let mut lines = spent_lines(what, spent, before, after).into_iter();
    let mut text = format!("{stamp}  {:<9} {}\n", "quota", lines.next().unwrap_or_default());
    for line in lines {
        text.push_str(&format!("{}{line}\n", " ".repeat(20)));
    }
    // A log that cannot be written costs nothing else.
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(store.dir.join("board.log")) {
        let _ = file.write_all(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use regex::Regex;
    use serde_json::json;

    use super::*;

    fn now() -> i64 {
        parse_ms("2026-12-02T19:00:00Z").unwrap()
    }

    fn kept(graphql: i64, core: i64) -> Kept {
        let limit = |remaining| Some(Limit { limit: 5000, remaining, reset_at: "2026-12-02T19:25:00Z".into() });
        Kept { at: Some("2026-12-02T18:59:00Z".into()), graphql: limit(graphql), core: limit(core) }
    }

    fn seen(graphql: i64) -> View {
        view(Some(&kept(graphql, 5000)), now()).unwrap()
    }

    #[test]
    fn plenty_left_reads_as_a_share() {
        assert_eq!((seen(4400).label.as_str(), seen(4400).level), ("github 88%", "ok"));
    }

    #[test]
    fn the_lower_of_the_two_limits_is_the_one_shown() {
        assert_eq!(view(Some(&kept(4400, 500)), now()).unwrap().label, "github 10%");
    }

    #[test]
    fn under_a_fifth_is_low() {
        assert_eq!(seen(611).level, "low");
    }

    #[test]
    fn a_spent_limit_says_so() {
        assert_eq!(seen(0).level, "out");
        assert!(seen(0).label.starts_with("github limit hit"));
    }

    #[test]
    fn a_limit_past_its_reset_is_full_again() {
        let later = parse_ms("2026-12-02T19:30:00Z").unwrap();
        assert_eq!(view(Some(&kept(0, 5000)), later).unwrap().label, "github 100%");
    }

    #[test]
    fn the_detail_names_both_limits() {
        let both = Regex::new(r"GraphQL 611 of 5,000 left.*REST 5,000 of 5,000 left").unwrap();
        assert!(both.is_match(&seen(611).about));
    }

    #[test]
    fn no_reading_shows_nothing() {
        assert_eq!(view(None, now()), None);
        assert_eq!(view(Some(&Kept::default()), now()), None);
    }

    #[test]
    fn a_run_logs_its_cost_what_is_left_and_what_went_elsewhere() {
        let after = kept(4000, 5000);
        let spent = [("github sweep", 48), ("read of comments", 2)];
        let lines = spent_lines("sweep", &spent, Some(&kept(4400, 5000)), Some(&after));
        let head = Regex::new(r"^sweep cost 50 · 4000 of 5000 left until .* · 350 spent elsewhere since ").unwrap();
        assert!(head.is_match(&lines[0]), "{}", lines[0]);
        // With the steps on a line beneath.
        assert_eq!(lines[1], "github sweep 48 · read of comments 2 · rest 5000 left");
    }

    #[test]
    fn a_new_window_has_nothing_to_compare_against() {
        let mut before = kept(10, 5000);
        before.graphql = Some(Limit { limit: 5000, remaining: 10, reset_at: "2026-12-02T18:25:00Z".into() });
        let none: [(&str, i64); 0] = [];
        let lines = spent_lines("sweep", &none, Some(&before), Some(&kept(4000, 5000)));
        assert!(!lines[0].contains("elsewhere"));
    }

    #[test]
    fn a_spent_allowance_says_until_when() {
        let none: [(&str, i64); 0] = [];
        let lines = spent_lines("sweep", &none, None, Some(&kept(0, 5000)));
        assert!(lines[0].starts_with("sweep cost 0 · allowance spent until "), "{}", lines[0]);
    }

    #[test]
    fn a_record_is_kept_in_the_stores_cache_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        assert_eq!(read(&store), None);
        let limit = json!({ "limit": 5000, "remaining": 4400, "reset": 1796239500 });
        assert!(!record(&store, &json!({ "resources": { "graphql": limit } }), now()));
        assert!(record(&store, &json!({ "resources": { "graphql": limit, "core": limit } }), now()));
        let read = read(&store).unwrap();
        assert_eq!(read.at.as_deref(), Some("2026-12-02T19:00:00.000Z"));
        assert_eq!(read.graphql.as_ref().unwrap().reset_at, stamp(1796239500 * 1000));
        let text = std::fs::read_to_string(dir.path().join("cache/rate.json")).unwrap();
        assert!(
            text.starts_with(
                r#"{"at":"2026-12-02T19:00:00.000Z","graphql":{"limit":5000,"remaining":4400,"resetAt":""#
            )
        );

        log(&store, "sweep", &[("github sweep", 48)], None, Some(&read));
        let logged = std::fs::read_to_string(dir.path().join("board.log")).unwrap();
        let entry = Regex::new(
            r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\dZ  quota     sweep cost 48 · .*\n {20}github sweep 48 · rest 4400 left\n$",
        )
        .unwrap();
        assert!(entry.is_match(&logged), "{logged}");
    }

    #[test]
    fn a_number_is_grouped_in_thousands() {
        assert_eq!(grouped(5000.0), "5,000");
        assert_eq!(grouped(611.0), "611");
        assert_eq!(grouped(1234567.5), "1,234,567.5");
        assert_eq!(grouped(0.0), "0");
    }
}

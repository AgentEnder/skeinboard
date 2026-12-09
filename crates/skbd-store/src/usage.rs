//! How much of each coding plan's allowance is left, for the board's footer.
//!
//! Codex writes its limits into every session it runs, so the newest session
//! on disk is the reading. Claude Code and Copilot keep nothing on disk, so a
//! sweep asks each and keeps the answer, the way the API allowance is kept.
//! Nothing here costs anything to read.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use skbd_config::config;
use crate::rate::{clock, day, grouped, parse_ms};
use crate::store::{Store, stamp};

/// One plan's chip in the footer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chip {
    /// `claude`, `codex` or `copilot`.
    pub id: &'static str,
    /// `ok`, `low` or `out`.
    pub level: &'static str,
    pub label: String,
    pub about: String,
}

fn kept(store: &Store, name: &str) -> PathBuf {
    store.dir.join("cache").join(format!("{name}.json"))
}

fn keep<T: Serialize>(file: &Path, value: &T) -> bool {
    let Ok(text) = serde_json::to_string(value) else { return false };
    file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(file, text).is_ok()
}

/// Where Codex keeps its sessions. `SKBD_CODEX_SESSIONS` overrides it.
pub fn codex_root() -> PathBuf {
    match std::env::var_os("SKBD_CODEX_SESSIONS") {
        Some(root) => PathBuf::from(root),
        None => config::home_dir().join(".codex").join("sessions"),
    }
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

/// A number written without a fraction when it has none.
fn plain<S: Serializer>(n: &f64, to: S) -> Result<S::Ok, S::Error> {
    if n.fract() == 0.0 && n.abs() < 9e15 { to.serialize_i64(*n as i64) } else { to.serialize_f64(*n) }
}

fn plain_or_null<S: Serializer>(n: &Option<f64>, to: S) -> Result<S::Ok, S::Error> {
    match n {
        Some(n) => plain(n, to),
        None => to.serialize_none(),
    }
}

fn finite(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.is_finite())
}

/// The whole number nearest to `n`, with a half going up.
fn round(n: f64) -> i64 {
    (n + 0.5).floor() as i64
}

/// The names in `dir`, newest name first. Codex names its directories by date.
fn newest_first(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names.reverse();
    names
}

/// A Codex session file and when it was last written.
#[derive(Clone, Debug, PartialEq)]
pub struct Rollout {
    pub file: PathBuf,
    pub touched: SystemTime,
}

/// The session files Codex touched most recently, `want` at most.
pub fn recent_rollouts(root: &Path, want: usize) -> Vec<Rollout> {
    let mut found: Vec<Rollout> = Vec::new();
    let newest = |mut found: Vec<Rollout>| {
        found.sort_by_key(|r| std::cmp::Reverse(r.touched));
        found
    };
    for year in newest_first(root) {
        for month in newest_first(&root.join(&year)) {
            for date in newest_first(&root.join(&year).join(&month)) {
                let dir = root.join(&year).join(&month).join(&date);
                for name in newest_first(&dir) {
                    if !name.ends_with(".jsonl") {
                        continue;
                    }
                    let file = dir.join(&name);
                    // It may be gone between the listing and the stat.
                    if let Ok(touched) = std::fs::metadata(&file).and_then(|m| m.modified()) {
                        found.push(Rollout { file, touched });
                    }
                }
                // Two days of sessions is enough to find the last one that ran.
                if found.len() >= want {
                    let mut found = newest(found);
                    found.truncate(want);
                    return found;
                }
            }
        }
    }
    newest(found)
}

/// The limits a session file recorded, and when.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub at: Option<String>,
    /// Codex's `rate_limits` object as it wrote it.
    pub limits: Value,
}

fn tail_of(file: &Path, tail: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(file)?;
    let size = f.metadata()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(tail)))?;
    let mut bytes = Vec::new();
    f.take(tail).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// The last limits a session file recorded, read from its last `tail` bytes.
pub fn limits_in(file: &Path, tail: u64) -> Option<Reading> {
    let text = tail_of(file, tail).ok()?;
    for line in text.split('\n').rev() {
        if !line.contains("\"rate_limits\"") {
            continue;
        }
        // The first line of the tail is usually cut short.
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let payload = event.get("payload");
        let limits = payload
            .and_then(|p| p.get("rate_limits"))
            .filter(|l| !l.is_null())
            .or_else(|| payload.and_then(|p| p.get("info")).and_then(|i| i.get("rate_limits")));
        let Some(limits) = limits else { continue };
        if truthy(limits.get("primary")) || truthy(limits.get("secondary")) {
            let at = event.get("timestamp").and_then(Value::as_str).map(str::to_string);
            return Some(Reading { at, limits: limits.clone() });
        }
    }
    None
}

/// Codex's own name for a window of that many minutes.
fn window_name(minutes: Option<f64>) -> String {
    match minutes {
        None => "limit".to_string(),
        Some(m) if m >= 7.0 * 24.0 * 60.0 => "weekly".to_string(),
        Some(m) if m >= 24.0 * 60.0 => format!("{}-day", round(m / 1440.0)),
        Some(m) => format!("{}-hour", round(m / 60.0)),
    }
}

/// The Codex chip, from the newest session under `root` that recorded limits.
pub fn codex(now: i64, root: &Path) -> Option<Chip> {
    struct Window {
        name: String,
        left: i64,
        reset_at: Option<String>,
        over: bool,
    }
    let reading = recent_rollouts(root, 6).iter().find_map(|r| limits_in(&r.file, 512 * 1024))?;
    let windows: Vec<Window> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let w = reading.limits.get(key)?;
            let used = finite(w.get("used_percent"))?;
            let reset_at = finite(w.get("resets_at")).map(|secs| stamp((secs * 1000.0) as i64));
            // A window whose reset has passed is full again.
            let over = reset_at.as_deref().and_then(parse_ms).is_some_and(|ms| ms <= now);
            let left = if over { 100 } else { round(100.0 - used).max(0) };
            Some(Window { name: window_name(finite(w.get("window_minutes"))), left, reset_at, over })
        })
        .collect();
    let worst = windows.iter().reduce(|a, b| if b.left < a.left { b } else { a })?;
    let level = level_of(worst.left);
    let about: Vec<String> = windows
        .iter()
        .map(|w| {
            let resets = match &w.reset_at {
                Some(when) if !w.over => format!(", resets {}", at(when, now)),
                _ => String::new(),
            };
            format!("{} {}% left{resets}", w.name, w.left)
        })
        .collect();
    let plan = match reading.limits.get("plan_type").and_then(Value::as_str) {
        Some(plan) if !plan.is_empty() => format!(" ({plan})"),
        _ => String::new(),
    };
    let label = if level == "out" {
        let back = worst.reset_at.as_deref().map(|when| format!(" · back {}", at(when, now))).unwrap_or_default();
        format!("codex limit hit{back}")
    } else {
        format!("codex {}%", worst.left)
    };
    let as_of = match reading.at.as_deref() {
        Some(when) if !when.is_empty() => format!(" · as of its last session, {}", at(when, now)),
        _ => String::new(),
    };
    Some(Chip { id: "codex", level, label, about: format!("Codex{plan}: {}{as_of}", about.join(" · ")) })
}

/// What a sweep kept of the Copilot plan.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Copilot {
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub unlimited: bool,
    #[serde(default, serialize_with = "plain")]
    pub percent: f64,
    #[serde(default, serialize_with = "plain_or_null")]
    pub remaining: Option<f64>,
    #[serde(default, serialize_with = "plain_or_null")]
    pub entitlement: Option<f64>,
    #[serde(default)]
    pub reset_at: Option<String>,
}

/// Keep what a sweep learned of the Copilot plan. False when the answer has no
/// quota in it.
pub fn record_copilot(store: &Store, answer: &Value, now: i64) -> bool {
    let q = answer.get("quota_snapshots").and_then(|s| s.get("premium_interactions"));
    let Some(percent) = finite(q.and_then(|q| q.get("percent_remaining"))) else { return false };
    let text = |key: &str| answer.get(key).and_then(Value::as_str).map(str::to_string);
    let reading = Copilot {
        at: Some(stamp(now)),
        plan: text("copilot_plan"),
        unlimited: q.and_then(|q| q.get("unlimited")) == Some(&Value::Bool(true)),
        percent,
        remaining: finite(q.and_then(|q| q.get("remaining"))),
        entitlement: finite(q.and_then(|q| q.get("entitlement"))),
        reset_at: text("quota_reset_date_utc"),
    };
    keep(&kept(store, "copilot"), &reading)
}

/// The Copilot reading a sweep last kept.
pub fn read_copilot(store: &Store) -> Option<Copilot> {
    serde_json::from_str(&std::fs::read_to_string(kept(store, "copilot")).ok()?).ok()
}

/// The Copilot chip for a kept reading.
pub fn copilot(now: i64, reading: Option<&Copilot>) -> Option<Chip> {
    let reading = reading?;
    let read_at = reading.at.as_deref().filter(|at| !at.is_empty())?;
    let plan = match reading.plan.as_deref() {
        Some(plan) if !plan.is_empty() => format!(" ({plan})"),
        _ => String::new(),
    };
    let read = format!(" · read {}", at(read_at, now));
    if reading.unlimited {
        let about = format!("Copilot{plan}: premium requests are not limited{read}");
        return Some(Chip { id: "copilot", level: "ok", label: "copilot ∞".to_string(), about });
    }
    let reset_at = reading.reset_at.as_deref().filter(|when| !when.is_empty());
    let over = reset_at.and_then(parse_ms).is_some_and(|ms| ms <= now);
    let left = if over { 100 } else { (reading.percent.floor() as i64).max(0) };
    let level = level_of(left);
    let count = match (reading.remaining, reading.entitlement) {
        (Some(remaining), Some(entitlement)) if !over && entitlement != 0.0 => {
            format!("{} of {} premium requests left", grouped(remaining), grouped(entitlement))
        }
        _ => format!("{left}% of premium requests left"),
    };
    let label = if level == "out" {
        let back = reset_at.map(|when| format!(" · back {}", at(when, now))).unwrap_or_default();
        format!("copilot limit hit{back}")
    } else {
        format!("copilot {left}%")
    };
    let resets = match reset_at {
        Some(when) if !over => format!(", resets {}", at(when, now)),
        _ => String::new(),
    };
    Some(Chip { id: "copilot", level, label, about: format!("Copilot{plan}: {count}{resets}{read}") })
}

/// One limit Claude Code's `/usage` prints.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClaudeLimit {
    #[serde(default)]
    pub name: String,
    #[serde(default, serialize_with = "plain")]
    pub used: f64,
    #[serde(default)]
    pub resets: Option<String>,
}

/// What a sweep kept of the Claude plan.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Claude {
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub limits: Vec<ClaudeLimit>,
}

static CLAUDE_LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*Current ([^:]+):\s*([0-9]+(?:\.[0-9]+)?)% used(?:\s*·\s*resets (.+?))?\s*$")
        .expect("a valid pattern")
});
static ZONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^)]*\)$").expect("a valid pattern"));

/// The limits in what `claude -p /usage --no-session-persistence` prints, such as
/// `Current week (all models): 13% used · resets Dec 14 at 12pm (America/New_York)`.
pub fn parse_claude(text: &str) -> Vec<ClaudeLimit> {
    text.split('\n')
        .filter_map(|line| {
            let m = CLAUDE_LIMIT.captures(line)?;
            Some(ClaudeLimit {
                name: m[1].trim().to_string(),
                used: m[2].parse().ok()?,
                resets: m.get(3).map(|resets| ZONE.replace(resets.as_str(), "").into_owned()),
            })
        })
        .collect()
}

/// Keep what a sweep read of the Claude plan. False when the text names no limit.
pub fn record_claude(store: &Store, text: &str, now: i64) -> bool {
    let limits = parse_claude(text);
    !limits.is_empty() && keep(&kept(store, "claude"), &Claude { at: Some(stamp(now)), limits })
}

/// The Claude reading a sweep last kept.
pub fn read_claude(store: &Store) -> Option<Claude> {
    serde_json::from_str(&std::fs::read_to_string(kept(store, "claude")).ok()?).ok()
}

/// The Claude chip for a kept reading.
pub fn claude(now: i64, reading: Option<&Claude>) -> Option<Chip> {
    let reading = reading?;
    let read_at = reading.at.as_deref().filter(|at| !at.is_empty())?;
    let left = |l: &ClaudeLimit| round(100.0 - l.used).max(0);
    let resets = |l: &ClaudeLimit| l.resets.clone().filter(|r| !r.is_empty());
    let worst = reading.limits.iter().reduce(|a, b| if left(b) < left(a) { b } else { a })?;
    let level = level_of(left(worst));
    let about: Vec<String> = reading
        .limits
        .iter()
        .map(|l| {
            let resets = resets(l).map(|r| format!(", resets {r}")).unwrap_or_default();
            format!("{} {}% left{resets}", l.name, left(l))
        })
        .collect();
    let label = if level == "out" {
        format!("claude limit hit{}", resets(worst).map(|r| format!(" · back {r}")).unwrap_or_default())
    } else {
        format!("claude {}%", left(worst))
    };
    let about = format!("Claude: {} · read {}", about.join(" · "), at(read_at, now));
    Some(Chip { id: "claude", level, label, about })
}

/// The footer's chips, one for each plan there is a reading for.
pub fn view(store: &Store, now: i64) -> Vec<Chip> {
    let claude = claude(now, read_claude(store).as_ref());
    let codex = codex(now, &codex_root());
    let copilot = copilot(now, read_copilot(store).as_ref());
    [claude, codex, copilot].into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn now() -> i64 {
        parse_ms("2026-12-08T18:00:00Z").unwrap()
    }

    fn secs(when: &str) -> i64 {
        parse_ms(when).unwrap() / 1000
    }

    fn limits(primary: Value, secondary: Value) -> String {
        json!({
            "timestamp": "2026-12-08T17:00:00Z",
            "type": "event_msg",
            "payload": { "type": "token_count", "rate_limits": { "primary": primary, "secondary": secondary, "plan_type": "pro" } },
        })
        .to_string()
    }

    fn week(used: i64) -> Value {
        json!({ "used_percent": used, "window_minutes": 10080, "resets_at": secs("2026-12-15T00:00:00Z") })
    }

    fn touch(file: &Path, ms: i64) {
        let when = SystemTime::UNIX_EPOCH + Duration::from_millis(ms as u64);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(when).unwrap();
    }

    #[test]
    fn codex_reads_the_last_limits_its_newest_session_wrote() {
        let root = tempfile::tempdir().unwrap();
        let day_dir = root.path().join("2026").join("12").join("08");
        std::fs::create_dir_all(&day_dir).unwrap();
        let a = day_dir.join("rollout-a.jsonl");
        let text = format!(
            "{{\"type\":\"session_meta\"}}\n{}\n{}\n",
            limits(week(40), Value::Null),
            limits(week(1), Value::Null)
        );
        std::fs::write(&a, text).unwrap();
        let chip = codex(now(), root.path()).unwrap();
        assert_eq!((chip.label.as_str(), chip.level, chip.id), ("codex 99%", "ok", "codex"));

        // The tighter of two windows is the one shown.
        let b = day_dir.join("rollout-b.jsonl");
        let five = json!({ "used_percent": 86, "window_minutes": 300, "resets_at": secs("2026-12-08T20:00:00Z") });
        std::fs::write(&b, format!("{}\n", limits(week(1), five))).unwrap();
        touch(&a, now() - 60000);
        touch(&b, now() + 1000);
        let tight = codex(now(), root.path()).unwrap();
        assert_eq!((tight.label.as_str(), tight.level), ("codex 14%", "low"));
        assert!(tight.about.contains("5-hour 14% left"), "{}", tight.about);
        assert!(tight.about.starts_with("Codex (pro): weekly 99% left, resets "), "{}", tight.about);

        // A window whose reset has passed is full again.
        let later = parse_ms("2026-12-08T21:00:00Z").unwrap();
        assert_eq!(codex(later, root.path()).unwrap().label, "codex 99%");

        // No sessions is no chip.
        assert_eq!(codex(now(), &root.path().join("nope")), None);
    }

    fn kept_copilot() -> Copilot {
        Copilot {
            at: Some("2026-12-08T17:00:00Z".into()),
            plan: Some("individual".into()),
            unlimited: false,
            percent: 98.6,
            remaining: Some(1479.0),
            entitlement: Some(1500.0),
            reset_at: Some("2027-01-01T00:00:00.000Z".into()),
        }
    }

    #[test]
    fn copilot_shows_what_is_left_of_its_premium_requests() {
        let plan = copilot(now(), Some(&kept_copilot())).unwrap();
        assert_eq!((plan.label.as_str(), plan.level), ("copilot 98%", "ok"));
        assert!(plan.about.contains("1,479 of 1,500 premium requests left"), "{}", plan.about);
    }

    #[test]
    fn a_spent_plan_says_when_it_is_back() {
        let spent = Copilot { percent: 0.0, remaining: Some(0.0), ..kept_copilot() };
        let chip = copilot(now(), Some(&spent)).unwrap();
        assert_eq!(chip.level, "out");
        assert!(chip.label.starts_with("copilot limit hit · back "), "{}", chip.label);
    }

    #[test]
    fn an_unlimited_plan_has_no_number() {
        let unlimited = Copilot { unlimited: true, ..kept_copilot() };
        assert_eq!(copilot(now(), Some(&unlimited)).unwrap().label, "copilot \u{221e}");
        // And no reading is no chip.
        assert_eq!(copilot(now(), None), None);
    }

    #[test]
    fn an_answer_with_no_quota_in_it_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        assert!(!record_copilot(&store, &json!({ "login": "x" }), now()));
        assert_eq!(read_copilot(&store), None);

        let answer = json!({
            "copilot_plan": "individual",
            "quota_reset_date_utc": "2027-01-01T00:00:00.000Z",
            "quota_snapshots": { "premium_interactions": { "percent_remaining": 98.6, "remaining": 1479, "entitlement": 1500, "unlimited": false } },
        });
        assert!(record_copilot(&store, &answer, parse_ms("2026-12-08T17:00:00Z").unwrap()));
        assert_eq!(
            read_copilot(&store),
            Some(Copilot { at: Some("2026-12-08T17:00:00.000Z".into()), ..kept_copilot() })
        );
        let text = std::fs::read_to_string(dir.path().join("cache/copilot.json")).unwrap();
        assert!(text.contains(r#""percent":98.6,"remaining":1479,"entitlement":1500,"#), "{text}");
    }

    const PRINTED: &str = "You are currently using your subscription\n\nCurrent session: 85% used · resets 3pm (America/New_York)\nCurrent week (all models): 13% used · resets Dec 14 at 12pm (America/New_York)\n\nLast 24h · 3803 requests\n  88%  Check which models your subagents use\n";

    fn printed_limits() -> Vec<ClaudeLimit> {
        vec![
            ClaudeLimit { name: "session".into(), used: 85.0, resets: Some("3pm".into()) },
            ClaudeLimit { name: "week (all models)".into(), used: 13.0, resets: Some("Dec 14 at 12pm".into()) },
        ]
    }

    #[test]
    fn claude_usage_is_read_from_the_limits_usage_prints() {
        assert_eq!(parse_claude(PRINTED), printed_limits());
        let bare = parse_claude("Current session: 2.5% used");
        assert_eq!(bare, [ClaudeLimit { name: "session".into(), used: 2.5, resets: None }]);
    }

    #[test]
    fn and_the_tighter_limit_is_the_one_shown() {
        let reading = Claude { at: Some("2026-12-08T17:00:00Z".into()), limits: printed_limits() };
        let ours = claude(now(), Some(&reading)).unwrap();
        assert_eq!((ours.label.as_str(), ours.level), ("claude 15%", "low"));
        assert!(ours.about.contains("week (all models) 87% left, resets Dec 14 at 12pm"), "{}", ours.about);
        assert_eq!(claude(now(), Some(&Claude::default())), None);
    }

    #[test]
    fn text_that_names_no_limit_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        assert!(!record_claude(&store, "Please run /login", now()));
        assert_eq!(read_claude(&store), None);

        assert!(record_claude(&store, PRINTED, now()));
        let text = std::fs::read_to_string(dir.path().join("cache/claude.json")).unwrap();
        assert!(
            text.starts_with(
                r#"{"at":"2026-12-08T18:00:00.000Z","limits":[{"name":"session","used":85,"resets":"3pm"}"#
            ),
            "{text}"
        );
        let chip = claude(now(), read_claude(&store).as_ref()).unwrap();
        assert_eq!(chip.label, "claude 15%");
    }
}

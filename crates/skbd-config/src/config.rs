//! The board's settings, read from `~/.skeinboard/config.json`, or from
//! `config.json` in `SKBD_DIR` when that is set.
//!
//! Whose GitHub org to sweep, where repos are checked out and which programs
//! to run are facts about one person's machine, so none of them has a value
//! until the file gives it one. What does have a fallback is mechanical: the
//! name of a binary, a page size. An environment variable still overrides the
//! file, for one run or for a test.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// What a setting's text is read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Path,
    Number,
    Boolean,
    Duration,
    Json,
}

impl Kind {
    /// The name the settings reference and the app show.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Kind::Text => None,
            Kind::Path => Some("path"),
            Kind::Number => Some("number"),
            Kind::Boolean => Some("boolean"),
            Kind::Duration => Some("duration"),
            Kind::Json => Some("json"),
        }
    }
}

/// What a setting is when neither a variable nor the file gives it a value.
#[derive(Clone, Copy, Debug)]
pub enum Fallback {
    None,
    Text(&'static str),
    Number(f64),
    Boolean(bool),
    EmptyList,
    EmptyMap,
    /// The directory the settings file is in.
    Dir,
    /// A directory inside the store.
    InStore(&'static str),
}

/// One setting: the variable that overrides it, its kind, and what it is for.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub key: &'static str,
    pub env: Option<&'static str>,
    pub kind: Kind,
    pub fallback: Fallback,
    pub about: &'static str,
}

const fn setting(
    key: &'static str,
    env: Option<&'static str>,
    kind: Kind,
    fallback: Fallback,
    about: &'static str,
) -> Setting {
    Setting { key, env, kind, fallback, about }
}

/// Every setting, in the order the reference lists them.
pub const SETTINGS: &[Setting] = &[
    setting(
        "store",
        Some("SKBD_STORE"),
        Kind::Path,
        Fallback::Dir,
        "where tasks, notes, the log and theme packs are kept",
    ),
    setting(
        "mux",
        Some("SKBD_MUX"),
        Kind::Text,
        Fallback::None,
        "where new agents open: builtin, herdr, tmux, orca or a driver of yours",
    ),
    setting(
        "github.org",
        Some("SKBD_SCAN_ORG"),
        Kind::Text,
        Fallback::None,
        "the one org a sweep covers; unset sweeps everything of yours",
    ),
    setting(
        "github.defaultRepo",
        Some("SKBD_DEFAULT_REPO"),
        Kind::Text,
        Fallback::None,
        "the owner/repo a bare issue or PR number means",
    ),
    setting(
        "github.limit",
        Some("SKBD_SCAN_GH_LIMIT"),
        Kind::Number,
        Fallback::Number(100.0),
        "issues and PRs a sweep asks for",
    ),
    setting("github.bin", Some("SKBD_GH_BIN"), Kind::Text, Fallback::Text("gh"), "the gh program"),
    setting(
        "feedback.ignore",
        None,
        Kind::Json,
        Fallback::EmptyList,
        "logins whose comments and reviews never count as review feedback, such as a CI bot",
    ),
    setting(
        "linear.limit",
        Some("SKBD_SCAN_LINEAR_LIMIT"),
        Kind::Number,
        Fallback::Number(100.0),
        "tickets a sweep asks for",
    ),
    setting(
        "checkouts",
        Some("SKBD_CHECKOUTS"),
        Kind::Json,
        Fallback::EmptyMap,
        "owner/repo to {path, baseRef}: its main checkout, and the ref new work is cut from when pinned",
    ),
    setting(
        "reposDir",
        Some("SKBD_REPOS_DIR"),
        Kind::Path,
        Fallback::None,
        "where a repo not named in checkouts is looked for, as <reposDir>/<repo>",
    ),
    setting(
        "worktreeRoot",
        None,
        Kind::Path,
        Fallback::InStore("worktrees"),
        "worktrees are made at <worktreeRoot>/<repo>/<name>",
    ),
    setting("themesDir", Some("SKBD_THEMES_DIR"), Kind::Path, Fallback::InStore("themes"), "your theme packs"),
    setting(
        "ui.rescan",
        None,
        Kind::Duration,
        Fallback::Text("5m"),
        "how often the open board sweeps, such as 5m or 90s; \"off\" for never",
    ),
    setting("ui.scan", None, Kind::Boolean, Fallback::Boolean(true), "whether the board sweeps once as it opens"),
    setting(
        "agent",
        Some("SKBD_AGENT"),
        Kind::Text,
        Fallback::Text("claude"),
        "the agent new work is given to: claude or codex",
    ),
    setting(
        "agents.idleClose",
        Some("SKBD_IDLE_CLOSE"),
        Kind::Duration,
        Fallback::Text("2h"),
        "how long an agent the board opened may sit idle before its tab is closed, such as 2h or 45m; \"off\" for never",
    ),
    setting(
        "prompts",
        None,
        Kind::Json,
        Fallback::EmptyMap,
        "your own instructions added to the briefs agents get, by owner/repo (or \"*\") and then by job; `skbd prompt` edits it",
    ),
    setting(
        "work.reviewRounds",
        None,
        Kind::Number,
        Fallback::Number(5.0),
        "how many reviews one reviewer gives a PR in a review loop, with a fix after each, before the loop stops and asks you; the count starts again when another agent takes the review over; 0 for no loop",
    ),
    setting(
        "work.fixCi",
        None,
        Kind::Text,
        Fallback::Text("on"),
        "whether the board starts \"fix CI\" by itself when a PR of yours has failing checks, once for each commit: on or off",
    ),
    setting(
        "work.secondReviewer",
        None,
        Kind::Text,
        Fallback::Text("auto"),
        "who reviews once more after a review loop passes: auto for the other installed agent (codex after claude), an agent's name, or off",
    ),
    setting(
        "claude.bin",
        Some("SKBD_CLAUDE_BIN"),
        Kind::Text,
        Fallback::Text("claude"),
        "the claude program a sweep asks for plan usage",
    ),
    setting("herdr.bin", Some("SKBD_HERDR_BIN"), Kind::Text, Fallback::Text("herdr"), "the herdr program"),
    setting(
        "herdr.space",
        Some("SKBD_HERDR_SPACE"),
        Kind::Text,
        Fallback::Text("skeinboard"),
        "the herdr workspace agents open in",
    ),
    setting("tmux.bin", Some("SKBD_TMUX_BIN"), Kind::Text, Fallback::Text("tmux"), "the tmux program"),
    setting(
        "tmux.socket",
        Some("SKBD_TMUX_SOCKET"),
        Kind::Text,
        Fallback::Text("skeinboard"),
        "the tmux server agents open on",
    ),
    setting(
        "orca.bin",
        Some("SKBD_ORCA_BIN"),
        Kind::Text,
        Fallback::None,
        "the orca program; unset looks in Orca.app, then on PATH",
    ),
];

/// The settings window's sections, in the order it lists them.
pub const GROUPS: &[&str] = &["sweeps", "repos", "agents", "board"];

/// Which section of the settings window a setting is listed in.
pub fn group_of(key: &str) -> &'static str {
    if key == "github.defaultRepo" || ["checkouts", "reposDir", "worktreeRoot"].contains(&key) {
        return "repos";
    }
    let swept = ["github.", "linear.", "feedback."].iter().any(|p| key.starts_with(p));
    if swept || ["ui.scan", "ui.rescan"].contains(&key) {
        return "sweeps";
    }
    if ["store", "themesDir"].contains(&key) {
        return "board";
    }
    "agents"
}

/// The home directory: `HOME` when it is set, else what the system says,
/// else the current directory.
/// The `Contents` directory of the app bundle this program runs from, when it
/// runs from one. An installed copy finds the board and its packs there.
pub fn bundle_dir() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?.canonicalize().ok()?;
    let contents = me.parent()?.parent()?;
    let bundled = me.parent()?.ends_with("MacOS") && contents.ends_with("Contents");
    bundled.then(|| contents.to_path_buf())
}

pub fn home_dir() -> PathBuf {
    let named = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    named.or_else(std::env::home_dir).unwrap_or_else(|| PathBuf::from("."))
}

/// Where the settings file is. The store sits here too unless `store` moves it.
pub fn dir() -> PathBuf {
    match std::env::var_os("SKBD_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home_dir().join(".skeinboard"),
    }
}

/// The settings file.
pub fn file() -> PathBuf {
    dir().join("config.json")
}

fn read() -> Map<String, Value> {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

fn dig<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut parts = key.split('.');
    let mut at = obj.get(parts.next()?)?;
    for part in parts {
        at = at.as_object()?.get(part)?;
    }
    Some(at)
}

/// A path with a leading `~` swapped for the home directory.
pub fn expand_home(text: &str) -> String {
    if text == "~" {
        return home_dir().to_string_lossy().into_owned();
    }
    match home_relative(text) {
        Some(rest) => home_dir().join(rest).to_string_lossy().into_owned(),
        None => text.to_string(),
    }
}

/// What follows a leading `~` and a separator, when the text starts with them.
pub fn home_relative(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('~')?;
    rest.strip_prefix(std::path::is_separator)
}

/// A duration such as `5m`, `90s` or `1h` in seconds, or `None` when it is not one.
pub fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().last() {
        Some((at, c)) if c.is_ascii_alphabetic() => (text[..at].trim_end(), c.to_ascii_lowercase()),
        _ => (text, 's'),
    };
    let plain = !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.matches('.').count() <= 1
        && !digits.ends_with('.');
    if !plain {
        return None;
    }
    let scale = match unit {
        's' => 1.0,
        'm' => 60.0,
        'h' => 3600.0,
        _ => return None,
    };
    digits.parse::<f64>().ok().map(|n| n * scale)
}

/// What can go wrong reading or changing a setting.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no setting {key} — one of {}", keys().join(", "))]
    UnknownKey { key: String },
    /// The text given is not a value of the setting's kind. `given` is left
    /// out where the sentence does not repeat it.
    #[error("{key} wants {wants}{}", .given.as_ref().map(|text| format!(", not {text}")).unwrap_or_default())]
    BadValue { key: String, wants: &'static str, given: Option<String> },
    /// A command needs a setting that has no value.
    #[error("{why}: set it with `skbd config set {key} <value>`")]
    Unset { key: String, why: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// What this module's functions return.
pub type Result<T, E = Error> = std::result::Result<T, E>;

fn keys() -> Vec<&'static str> {
    SETTINGS.iter().map(|s| s.key).collect()
}

fn find(key: &str) -> Result<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key).ok_or_else(|| Error::UnknownKey { key: key.to_string() })
}

/// Turn the text of a variable or a `config set` into the setting's kind.
pub fn parse(key: &str, text: &str) -> Result<Value> {
    let kind = SETTINGS.iter().find(|s| s.key == key).map(|s| s.kind).unwrap_or(Kind::Text);
    let bad = |wants: &'static str, given: Option<&str>| Error::BadValue {
        key: key.to_string(),
        wants,
        given: given.map(str::to_string),
    };
    match kind {
        Kind::Number => match text.trim().parse::<f64>() {
            Ok(n) if n.is_finite() && !text.trim().is_empty() => Ok(number(n)),
            _ => Err(bad("a number", Some(text))),
        },
        Kind::Boolean => match text {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(bad("true or false", Some(text))),
        },
        Kind::Duration => {
            if text != "off" && seconds(text).is_none() {
                return Err(bad("a duration such as 5m, 90s or 1h, or \"off\"", None));
            }
            Ok(Value::String(text.to_string()))
        }
        Kind::Json => serde_json::from_str(text).map_err(|_| bad("JSON", Some(text))),
        Kind::Text | Kind::Path => Ok(Value::String(text.to_string())),
    }
}

/// A whole number stays one in JSON, so `100` is not written as `100.0`.
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

/// A setting's value and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub value: Option<Value>,
    /// `env`, `config`, `fallback` or `unset`.
    pub from: &'static str,
}

/// A setting's value and where it came from: `env`, `config`, `fallback` or `unset`.
pub fn resolve(key: &str) -> Result<Resolved> {
    let setting = find(key)?;
    let finish = |value: Value, from: &'static str| {
        let value = match (&value, setting.kind) {
            (Value::String(text), Kind::Path) => Value::String(expand_home(text)),
            _ => value,
        };
        Resolved { value: Some(value), from }
    };
    if let Some(text) = setting.env.and_then(|name| std::env::var(name).ok()).filter(|t| !t.is_empty()) {
        return Ok(finish(parse(key, &text)?, "env"));
    }
    if let Some(stored) = dig(&read(), key).filter(|v| !v.is_null()) {
        return Ok(finish(stored.clone(), "config"));
    }
    let fallback = match setting.fallback {
        Fallback::None => return Ok(Resolved { value: None, from: "unset" }),
        Fallback::Text(text) => Value::String(text.to_string()),
        Fallback::Number(n) => number(n),
        Fallback::Boolean(b) => Value::Bool(b),
        Fallback::EmptyList => json!([]),
        Fallback::EmptyMap => json!({}),
        Fallback::Dir => Value::String(dir().to_string_lossy().into_owned()),
        Fallback::InStore(name) => Value::String(store_dir().join(name).to_string_lossy().into_owned()),
    };
    Ok(finish(fallback, "fallback"))
}

/// A setting's value, or `None` when it has none. An unknown key has none.
pub fn get(key: &str) -> Option<Value> {
    resolve(key).ok().and_then(|r| r.value)
}

/// A setting's value as text.
pub fn text(key: &str) -> Option<String> {
    match get(key)? {
        Value::String(text) => Some(text),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// A setting's value as a number.
pub fn num(key: &str) -> Option<f64> {
    match get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// A setting's value as a path.
pub fn path(key: &str) -> Option<PathBuf> {
    text(key).map(PathBuf::from)
}

/// Where tasks, notes, the log and theme packs are kept.
pub fn store_dir() -> PathBuf {
    path("store").unwrap_or_else(dir)
}

/// Write one setting to the file, or drop it when `value` is `None`.
pub fn set(key: &str, value: Option<Value>) -> Result<()> {
    find(key)?;
    let mut next = read();
    let mut parts: Vec<&str> = key.split('.').collect();
    let last = parts.pop().unwrap_or(key);
    {
        let mut at = &mut next;
        for part in &parts {
            let slot = at.entry(*part).or_insert_with(|| json!({}));
            if !slot.is_object() {
                *slot = json!({});
            }
            at = slot.as_object_mut().expect("just made an object");
        }
        match value {
            Some(value) => {
                at.insert(last.to_string(), value);
            }
            None => {
                at.remove(last);
            }
        }
    }
    // A group left empty is not worth a line in the file.
    for part in &parts {
        if next.get(*part).and_then(Value::as_object).is_some_and(Map::is_empty) {
            next.remove(*part);
        }
    }
    write_file(&file(), &next)
}

fn write_file(file: &Path, settings: &Map<String, Value>) -> Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(file, format!("{}\n", serde_json::to_string_pretty(settings)?))?;
    Ok(())
}

/// The setting a command needs, or an error saying how to give it one.
pub fn need(key: &str, why: &str) -> Result<Value> {
    get(key).ok_or_else(|| Error::Unset { key: key.to_string(), why: why.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_reads_in_seconds() {
        assert_eq!(seconds("5m"), Some(300.0));
        assert_eq!(seconds("90s"), Some(90.0));
        assert_eq!(seconds("1h"), Some(3600.0));
        assert_eq!(seconds("45"), Some(45.0));
        assert_eq!(seconds("1.5m"), Some(90.0));
        assert_eq!(seconds("soon"), None);
        assert_eq!(seconds("5d"), None);
        assert_eq!(seconds(""), None);
    }

    #[test]
    fn text_is_parsed_as_the_settings_kind() {
        assert_eq!(parse("github.limit", "50").unwrap(), json!(50));
        assert!(parse("github.limit", "many").is_err());
        assert_eq!(parse("ui.scan", "false").unwrap(), json!(false));
        assert!(parse("ui.scan", "no").is_err());
        assert_eq!(parse("ui.rescan", "off").unwrap(), json!("off"));
        assert!(parse("ui.rescan", "later").is_err());
        assert_eq!(parse("checkouts", "{\"o/r\":{\"path\":\"/x\"}}").unwrap(), json!({"o/r": {"path": "/x"}}));
        assert!(parse("checkouts", "{").is_err());
        assert_eq!(parse("agent", "codex").unwrap(), json!("codex"));
    }

    #[test]
    fn each_setting_has_a_section() {
        assert_eq!(group_of("github.defaultRepo"), "repos");
        assert_eq!(group_of("github.org"), "sweeps");
        assert_eq!(group_of("ui.rescan"), "sweeps");
        assert_eq!(group_of("store"), "board");
        assert_eq!(group_of("agent"), "agents");
    }

    #[test]
    fn a_tilde_means_home() {
        let home = home_dir();
        assert_eq!(expand_home("~/x"), home.join("x").to_string_lossy());
        assert_eq!(expand_home("/abs/~"), "/abs/~");
        assert_eq!(home_relative("~/x/y"), Some("x/y"));
        assert_eq!(home_relative("~x"), None);
        assert_eq!(home_relative(&format!("~{}x", std::path::MAIN_SEPARATOR)), Some("x"));
    }
}

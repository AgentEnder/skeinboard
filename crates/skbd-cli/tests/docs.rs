//! The two reference pages that are derived from the code:
//!
//!   docs/cli-reference.md   from `skbd help` and `skbd scan --help`
//!   docs/settings.md        from the settings table in `skbd_config::config`
//!
//! The test fails when either page is out of date. Run it with
//! `SKBD_WRITE_DOCS=1` to rewrite them.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use skbd_config::config::{self, Fallback};

fn docs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs")
}

/// Help text as a reader on any machine would see it.
fn help_of(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let home = std::env::var("HOME").unwrap_or_default();
    let out = Command::new(env!("CARGO_BIN_EXE_skbd"))
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("SKBD_DIR", dir.path())
        .env("SKBD_NO_SPAWN", "1")
        .env("SKBD_NO_DAEMON", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "skbd {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    let real = dir.path().canonicalize().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .replace(&*real.to_string_lossy(), "~/.skeinboard")
        .replace(&*dir.path().to_string_lossy(), "~/.skeinboard")
        .replace(&home, "~")
}

/// The column `skbd help` starts its descriptions in.
const ABOUT_AT: usize = 40;

struct Entry {
    name: String,
    usages: Vec<String>,
    about: Vec<String>,
}

/// The commands in a usage text, in the order given. A command starts on a
/// line indented by two spaces. Its description starts in a fixed column on
/// that line, and carries on in any deeper line under it.
fn commands_in(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut at: Option<usize> = None;
    for line in text.lines() {
        let chars: Vec<char> = line.chars().collect();
        let indent = chars.iter().take_while(|c| **c == ' ').count();
        if indent == 2 && chars.len() > 2 {
            let described = chars.len() > ABOUT_AT
                && chars[ABOUT_AT - 2] == ' '
                && chars[ABOUT_AT - 1] == ' '
                && chars[ABOUT_AT] != ' ';
            let head: String = if described { chars[..ABOUT_AT].iter().collect() } else { line.to_string() };
            let usage = head.split_whitespace().collect::<Vec<_>>().join(" ");
            let name = usage.split([' ', '|']).next().unwrap_or_default().to_string();
            let found = out.iter().position(|e| e.name == name).unwrap_or_else(|| {
                out.push(Entry { name, usages: Vec::new(), about: Vec::new() });
                out.len() - 1
            });
            let entry = &mut out[found];
            if !entry.usages.is_empty() && !entry.about.is_empty() {
                entry.about.push(String::new());
            }
            entry.usages.push(usage);
            if described {
                entry.about.push(chars[ABOUT_AT..].iter().collect::<String>().trim().to_string());
            }
            at = Some(found);
        } else if let (Some(found), true) = (at, indent >= 8 && chars.len() > indent) {
            out[found].about.push(line.trim().to_string());
        } else {
            at = None;
        }
    }
    out
}

/// Description lines as paragraphs, one per usage they were written under.
fn paragraphs(lines: &[String]) -> Vec<String> {
    lines
        .join("\n")
        .split("\n\n")
        .map(|p| p.replace('\n', " ").trim().to_string())
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut chars = p.chars();
            let first = chars.next().unwrap().to_uppercase().collect::<String>();
            let end = if p.ends_with(['.', '!', '?']) { "" } else { "." };
            format!("{first}{}{end}", chars.as_str())
        })
        .collect()
}

/// The commands under what somebody wants to do, in the order the page has them.
const TOPICS: &[(&str, &[&str])] = &[
    ("Open the board", &["skbd", "ui", "themes", "theme"]),
    ("Read tasks", &["list", "board", "show", "feedback", "needs-rebase", "watch", "monitor", "--version"]),
    ("Change tasks", &["new", "set", "field", "note", "attach", "link", "detach", "split", "hold", "release"]),
    ("Start and reach agents", &["launch", "spawn", "focus", "tell", "agents", "adopt", "move", "mux", "prompt"]),
    ("Review and merge", &["review", "verdict", "loop", "auto-review", "ready", "approve-ci", "merge", "close-issue"]),
    ("What agents run", &["start", "finish", "ask-user", "preview", "comment", "comments", "reply", "propose"]),
    ("Checkouts and worktrees", &["checkout", "worktree", "cleanup"]),
    ("Queue work for a script", &["request", "requests", "take"]),
    ("Settings and plugins", &["config", "plugins", "plugin", "hooks"]),
    ("Sweeps, the daemon and records", &["scan", "daemon", "term", "rm", "prune", "recover"]),
];

/// Flags and `<placeholders>` set as code. A bare placeholder is an HTML tag to Markdown.
fn as_code(text: &str) -> String {
    let mut quoted = false;
    let word = |word: &str| {
        let was = quoted;
        quoted ^= word.matches('`').count() % 2 == 1;
        let core = word.trim_end_matches([',', ';', '.', ':', ')']);
        if was || word.contains('`') || !(core.starts_with("--") || core.contains('<')) {
            return word.to_string();
        }
        format!("`{core}`{}", &word[core.len()..])
    };
    text.split(' ').map(word).collect::<Vec<_>>().join(" ")
}

/// A usage line folded before the option that would run past the page's column.
fn folded(usage: &str) -> String {
    let mut lines = vec![String::new()];
    for part in usage.replace(" [", "\n[").split('\n') {
        let line = lines.last_mut().unwrap();
        if line.is_empty() {
            line.push_str(part);
        } else if line.len() + part.len() < 76 {
            line.push(' ');
            line.push_str(part);
        } else {
            lines.push(format!("    {part}"));
        }
    }
    lines.join("\n")
}

fn cli_reference() -> String {
    let skbd = help_of(&["help"]);
    let scan = help_of(&["scan", "--help"]);
    let mut lines: Vec<String> = [
        "# All commands",
        "",
        "<!-- Generated by `crates/skbd-cli/tests/docs.rs` from `skbd help`. Edit the usage text in `crates/skbd-cli/src/cli/mod.rs`, then run `nx run docs:generate`. -->",
        "",
        "Every `skbd` command, by what you want to do. `<id>` is a task id, an issue or PR number, an `owner/repo#N` ref or a link. `skbd <command> --help` prints the same text in a terminal.",
        "",
    ]
    .map(String::from)
    .to_vec();
    let mut entries = commands_in(&skbd);
    for (topic, names) in TOPICS {
        lines.extend([format!("## {topic}"), String::new()]);
        for name in *names {
            let at = entries.iter().position(|e| e.name == *name);
            let entry = entries.remove(at.unwrap_or_else(|| panic!("`skbd help` has no `{name}`")));
            let bare = entry.name == "skbd";
            let title = if bare { "skbd".to_string() } else { format!("skbd {name}") };
            lines.extend([format!("### `{title}`"), String::new(), "```text".to_string()]);
            lines.extend(entry.usages.iter().map(|u| if bare { u.clone() } else { folded(&format!("skbd {u}")) }));
            lines.extend(["```".to_string(), String::new()]);
            for p in paragraphs(&entry.about) {
                lines.extend([as_code(&p), String::new()]);
            }
        }
    }
    let left: Vec<_> = entries.iter().map(|e| &e.name).collect();
    assert!(left.is_empty(), "TOPICS leaves out {left:?}");
    lines.extend(["## The flags of `skbd scan`", "", "```text", scan.trim(), "```", ""].map(String::from));
    lines.join("\n")
}

/// A setting's shipped default, as the page shows it.
fn shown(fallback: Fallback) -> String {
    let text = match fallback {
        // A default that follows the store has no one value to show.
        Fallback::None | Fallback::InStore(_) => return "unset".to_string(),
        Fallback::Text(text) => text.to_string(),
        Fallback::Number(n) => serde_json::json!(n).to_string().trim_end_matches(".0").to_string(),
        Fallback::Boolean(b) => b.to_string(),
        Fallback::EmptyList => "[]".to_string(),
        Fallback::EmptyMap => "{}".to_string(),
        Fallback::Dir => "~/.skeinboard".to_string(),
    };
    format!("`{}`", text.replace('|', "\\|"))
}

/// Settings as a table of key, meaning, default and variable. The last column
/// is there only when one of them has a variable.
fn table(rows: &[[String; 4]]) -> Vec<String> {
    let vars = rows.iter().any(|[.., env]| !env.is_empty());
    let row = |cells: [&str; 4]| format!("| {} |", cells[..if vars { 4 } else { 3 }].join(" | "));
    let mut lines = vec![row(["Setting", "What it is", "Default", "Variable"]), row(["---"; 4])];
    for [key, about, default, env] in rows {
        let mut about = about.chars();
        let first = about.next().unwrap().to_uppercase().collect::<String>();
        let about = as_code(&format!("{first}{}", about.as_str())).replace('|', "\\|");
        let env = if env.is_empty() { String::new() } else { format!("`{env}`") };
        lines.push(row([&format!("`{key}`"), &about, default, &env]));
    }
    lines.push(String::new());
    lines
}

fn settings_reference() -> String {
    let mut lines: Vec<String> = [
        "# Settings",
        "",
        "<!-- Generated by `crates/skbd-cli/tests/docs.rs` from `crates/skbd-config/src/config.rs`. Edit the table there, then run `nx run docs:generate`. -->",
        "",
        "Settings live in `~/.skeinboard/config.json`. Read them with `skbd config` and change one with `skbd config set <key> <value>` or `skbd config unset <key>`. The settings window in the board edits the same file.",
        "",
        "Where a setting has an environment variable, the variable wins over the file.",
        "",
    ]
    .map(String::from)
    .to_vec();
    for group in config::GROUPS {
        let rows: Vec<_> = config::SETTINGS
            .iter()
            .filter(|s| config::group_of(s.key) == *group)
            .map(|s| [s.key.to_string(), s.about.to_string(), shown(s.fallback), s.env.unwrap_or_default().to_string()])
            .collect();
        if rows.is_empty() {
            continue;
        }
        let title = match *group {
            "sweeps" => "Sweeps",
            "repos" => "Repositories",
            "agents" => "Agents",
            "board" => "The board",
            "plugins" => "Plugins",
            other => other,
        };
        lines.extend([format!("## {title}"), String::new()]);
        lines.extend(table(&rows));
    }
    lines.extend([
        "Each plugin has settings of its own, saved under its name. These belong to the built-in plugins. `skbd config` lists the settings of the ones you install.".to_string(),
        String::new(),
    ]);
    for manifest in skbd_plugins::built_in_manifests().iter().filter(|manifest| !manifest.settings.is_empty()) {
        let plain = |default: &serde_json::Value| default.as_str().map_or(default.to_string(), str::to_string);
        let rows: Vec<_> = manifest
            .settings
            .iter()
            .map(|s| {
                let default = s.default.as_ref().map_or("unset".to_string(), |default| format!("`{}`", plain(default)));
                let key = format!("{}.{}", manifest.name, s.key);
                [key, s.about.to_string(), default, s.env.as_deref().unwrap_or_default().to_string()]
            })
            .collect();
        lines.extend([format!("### `{}`", manifest.name), String::new()]);
        lines.extend(table(&rows));
    }
    lines.join("\n")
}

#[test]
fn the_reference_pages_match_the_code() {
    let write = std::env::var_os("SKBD_WRITE_DOCS").is_some();
    let mut stale = Vec::new();
    for (name, text) in [("cli-reference.md", cli_reference()), ("settings.md", settings_reference())] {
        let file = docs().join(name);
        if std::fs::read_to_string(&file).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        if write {
            std::fs::write(&file, text).unwrap();
            println!("wrote docs/{name}");
        } else {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "out of date: {stale:?}. Run `nx run docs:generate`");
}

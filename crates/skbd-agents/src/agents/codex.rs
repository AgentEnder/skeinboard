//! Codex. One rollout per thread at
//! `~/.codex/sessions/<yyyy>/<mm>/<dd>/rollout-<time>-<thread id>.jsonl`, and
//! the thread id is what `codex resume` takes.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::transcripts::{head, text_of, truthy, walk};
use super::{Activity, Adapter, ArgOpts, Opening, Said, Transcript};
use skbd_config::config;
use skbd_config::paths;

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^rollout-.*-([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})$").unwrap());

/// The Codex adapter, reading rollouts under `root`.
#[derive(Clone, Debug)]
pub struct Codex {
    root: PathBuf,
}

impl Codex {
    /// Rollouts are under `SKBD_CODEX_SESSIONS`, else `~/.codex/sessions`.
    pub fn new() -> Self {
        let root = std::env::var_os("SKBD_CODEX_SESSIONS")
            .map(PathBuf::from)
            .unwrap_or_else(|| config::home_dir().join(".codex").join("sessions"));
        Codex { root }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Codex { root: root.into() }
    }
}

/// How much of a rollout's end is read for its last turn marker.
const TAIL: u64 = 512 * 1024;

/// Whether this Codex can run without its shared background server.
fn takes_no_daemon(help: &str) -> bool {
    help.contains("--no-daemon")
}

/// What a rollout's last turn marker says: a turn that began and has not
/// ended is `working`, and one that ended or was cut short is `idle`.
fn state_of(tail: &str) -> Option<&'static str> {
    tail.lines().rev().find_map(|line| {
        let event: Value = serde_json::from_str(line).ok()?;
        if event.get("type").and_then(Value::as_str) != Some("event_msg") {
            return None;
        }
        match event.get("payload")?.get("type")?.as_str()? {
            "task_started" => Some("working"),
            "task_complete" | "turn_aborted" => Some("idle"),
            _ => None,
        }
    })
}

fn tail(file: &Path) -> String {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(file).and_then(|mut f| {
        let size = f.metadata()?.len();
        f.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
        f.read_to_end(&mut bytes)
    });
    if read.is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn same_dir(a: &str, b: &str) -> bool {
    paths::real(a) == paths::real(b)
}

/// The words that follow the program in the hook Codex runs to report its state.
pub const HOOK_ARGS: &[&str] = &["hook", "codex-state"];

/// The events the hook listens to.
const HOOK_EVENTS: &[&str] =
    &["UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest", "Stop", "Interrupt"];

/// What a Codex hook event says its session is doing, when it says anything.
pub fn hook_state(input: &str) -> Option<&'static str> {
    let event: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    match event.get("hook_event_name").and_then(Value::as_str) {
        Some("UserPromptSubmit" | "PreToolUse" | "PostToolUse") => Some("working"),
        // Codex is about to ask whether a tool may run.
        Some("PermissionRequest") => Some("blocked"),
        Some("Stop" | "Interrupt") => Some("idle"),
        _ => None,
    }
}

/// Codex's hooks file: under `CODEX_HOME`, else `~/.codex`.
pub fn hooks_file() -> PathBuf {
    let home = std::env::var_os("CODEX_HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    home.unwrap_or_else(|| config::home_dir().join(".codex")).join("hooks.json")
}

fn is_ours(group: &Value) -> bool {
    let ours =
        |hook: &Value| hook.get("command").and_then(Value::as_str).is_some_and(|c| c.ends_with(&HOOK_ARGS.join(" ")));
    group.get("hooks").and_then(Value::as_array).is_some_and(|hooks| hooks.iter().any(ours))
}

/// Put the state hook in Codex's hooks file, or take it out, leaving every
/// other hook as it is. Returns whether the file changed.
pub fn set_hooks(file: &Path, skbd: Option<&Path>) -> anyhow::Result<bool> {
    use anyhow::Context;
    let was = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err).with_context(|| format!("could not read {}", file.display())),
    };
    let mut all: Value = if was.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&was).with_context(|| format!("{} is not JSON", file.display()))?
    };
    let Some(root) = all.as_object_mut() else { anyhow::bail!("{} does not hold an object", file.display()) };
    let hooks = root.entry("hooks").or_insert_with(|| serde_json::json!({}));
    let Some(hooks) = hooks.as_object_mut() else { anyhow::bail!("hooks in {} is not an object", file.display()) };
    for groups in hooks.values_mut().filter_map(Value::as_array_mut) {
        groups.retain(|group| !is_ours(group));
    }
    if let Some(skbd) = skbd {
        // Forward slashes, which every shell that runs the hook reads as a path.
        let path = skbd.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        let command = format!("{} {}", Value::String(path), HOOK_ARGS.join(" "));
        for event in HOOK_EVENTS {
            let groups = hooks.entry(*event).or_insert_with(|| serde_json::json!([]));
            let Some(groups) = groups.as_array_mut() else {
                anyhow::bail!("{event} in {} is not a list", file.display())
            };
            groups.push(serde_json::json!({ "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }));
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
    let now = format!("{}\n", serde_json::to_string_pretty(&all)?);
    if serde_json::from_str::<Value>(&was).ok() == serde_json::from_str::<Value>(&now).ok() {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, now).with_context(|| format!("could not write {}", file.display()))?;
    Ok(true)
}

impl Default for Codex {
    fn default() -> Self {
        Codex::new()
    }
}

impl Adapter for Codex {
    fn name(&self) -> &str {
        "codex"
    }

    fn title(&self) -> &str {
        "Codex"
    }

    fn bin(&self) -> &str {
        "codex"
    }

    fn takes_settings(&self) -> bool {
        false
    }

    fn prompt_args(&self, prompt: &str, _opts: &ArgOpts) -> Vec<String> {
        vec![prompt.to_string()]
    }

    fn resume_args(&self, id: &str, opts: &ArgOpts) -> Vec<String> {
        let mut args = vec!["resume".to_string(), id.to_string()];
        args.extend(opts.prompt.filter(|p| !p.is_empty()).map(str::to_string));
        args
    }

    fn session_here(&self) -> Option<String> {
        std::env::var("CODEX_THREAD_ID").ok()
    }

    /// A hosted Codex runs by itself. Sharing the background server ties its
    /// turns to a process the daemon does not own.
    fn hosted_args(&self) -> Vec<String> {
        let help = Command::new(paths::program(self.bin())).arg("--help").output();
        let takes = help.is_ok_and(|out| takes_no_daemon(&String::from_utf8_lossy(&out.stdout)));
        if takes { vec!["--no-daemon".to_string()] } else { Vec::new() }
    }

    /// Codex has no hooks to report through, and its terminal is never quiet,
    /// so its rollout is the one thing that says whether a turn is running.
    fn state_in(&self, cwd: &str, since: f64) -> Option<&'static str> {
        // A rollout is born a moment after its terminal, and the clocks are one clock.
        let mut began: Vec<Transcript> = self.transcripts().into_iter().filter(|t| t.born >= since - 2000.0).collect();
        began.sort_by(|a, b| a.born.total_cmp(&b.born));
        let rollout = began.iter().find(|t| self.opening(&t.file).cwd.is_some_and(|dir| same_dir(&dir, cwd)))?;
        state_of(&tail(&rollout.file))
    }

    /// The last item of the rollout says what Codex is on, between the events
    /// that start and end a turn.
    fn activity(&self, file: &Path) -> Option<Activity> {
        let mut last = None;
        for line in tail(file).lines() {
            let Ok(l) = serde_json::from_str::<Value>(line) else { continue };
            let p = &l["payload"];
            let name = || p["name"].as_str().unwrap_or("a tool").to_string();
            last = match (l["type"].as_str(), p["type"].as_str()) {
                (Some("event_msg"), Some("task_started")) => Some(Activity::Thinking),
                (Some("event_msg"), Some("task_complete" | "turn_aborted")) => Some(Activity::Idle),
                (Some("response_item"), Some("function_call" | "custom_tool_call")) => Some(Activity::Running(name())),
                (Some("response_item"), Some("function_call_output" | "custom_tool_call_output" | "reasoning")) => {
                    Some(Activity::Thinking)
                }
                (Some("response_item"), Some("message")) if p["role"].as_str() == Some("assistant") => {
                    Some(Activity::Typing)
                }
                _ => last,
            };
        }
        last
    }

    /// A rollout holds what was typed as user messages, beside the project's
    /// instructions and environment, which arrive in the same role inside
    /// tags or under an `AGENTS.md` heading. The answer that ends a turn is
    /// the assistant message in the `final_answer` phase.
    fn said(&self, file: &Path) -> Vec<Said> {
        use std::io::BufRead;
        let Ok(file) = std::fs::File::open(file) else { return Vec::new() };
        let mut out = Vec::new();
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"role\":\"user\"") && !line.contains("\"phase\":\"final_answer\"") {
                continue;
            }
            let Ok(l) = serde_json::from_str::<Value>(&line) else { continue };
            let p = &l["payload"];
            if l["type"].as_str() != Some("response_item") || p["type"].as_str() != Some("message") {
                continue;
            }
            let agent = match (p["role"].as_str(), p["phase"].as_str()) {
                (Some("user"), _) => false,
                (Some("assistant"), Some("final_answer")) => true,
                _ => continue,
            };
            let blocks = p["content"].as_array().map(Vec::as_slice).unwrap_or_default();
            let texts = blocks.iter().filter_map(|b| b["text"].as_str());
            let typed = |text: &&str| agent || !(text.starts_with('<') || text.starts_with("# AGENTS.md"));
            let text = texts.filter(typed).collect::<Vec<_>>().join("\n");
            if let (Some(at), false) = (l["timestamp"].as_str(), text.is_empty()) {
                out.push(Said { at: at.to_string(), agent, text });
            }
        }
        out
    }

    fn transcripts(&self) -> Vec<Transcript> {
        walk(&self.root, 3)
            .into_iter()
            .filter_map(|t| {
                let id = NAME.captures(&t.name)?.get(1)?.as_str().to_string();
                Some(Transcript { id, file: t.file, born: t.born })
            })
            .collect()
    }

    /// Codex puts the project's instructions in as user messages ahead of the
    /// prompt, so every user message before its first reply counts.
    fn opening(&self, file: &Path) -> Opening {
        let lines = head(file);
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let mut prompts = Vec::new();
        for l in &lines {
            if text(l, "type").as_deref() != Some("response_item") || !truthy(l.get("payload")) {
                continue;
            }
            let p = &l["payload"];
            let message = text(p, "type").as_deref() == Some("message");
            let role = text(p, "role");
            if message && role.as_deref() == Some("user") {
                prompts.push(text_of(p.get("content")));
            } else if !message || role.as_deref() == Some("assistant") {
                break;
            }
        }
        let meta = lines.iter().find(|l| text(l, "type").as_deref() == Some("session_meta"));
        Opening { prompts, cwd: meta.and_then(|l| l.get("payload")).and_then(|p| text(p, "cwd")) }
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    const META: &str = r#"{"type":"session_meta","payload":{"cwd":"CWD"}}"#;
    const STARTED: &str = r#"{"type":"event_msg","payload":{"type":"task_started"}}"#;
    const WROTE: &str = r#"{"type":"event_msg","payload":{"type":"token_count"}}"#;
    const DONE: &str = r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#;

    #[test]
    fn the_last_turn_marker_says_whether_a_turn_is_running() {
        assert_eq!(state_of(&[STARTED, WROTE, WROTE].join("\n")), Some("working"));
        assert_eq!(state_of(&[STARTED, WROTE, DONE, WROTE].join("\n")), Some("idle"));
        assert_eq!(state_of(&[STARTED, DONE, STARTED].join("\n")), Some("working"));
        assert_eq!(state_of(&STARTED.replace("task_started", "turn_aborted")), Some("idle"));
        assert_eq!(state_of(&format!("{{\"cut short\n{WROTE}")), None, "nothing says yet");
    }

    #[test]
    fn a_hosted_codex_leaves_the_shared_server_alone_when_it_can() {
        assert!(takes_no_daemon("      --no-daemon\n          Run without the shared background server"));
        assert!(!takes_no_daemon("      --remote <ADDR>"));
    }

    #[test]
    fn a_terminal_is_matched_to_the_rollout_that_began_in_its_directory() {
        let root = std::env::temp_dir().join(format!("skbd-codex-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let day = root.join("2026/12/08");
        std::fs::create_dir_all(&day).unwrap();
        let write = |name: &str, cwd: &str, rest: &[&str]| {
            let file = day.join(format!("rollout-2026-12-08T10-00-00-{name}.jsonl"));
            std::fs::write(file, format!("{}\n{}\n", META.replace("CWD", cwd), rest.join("\n"))).unwrap();
        };
        write("11111111-2222-3333-4444-555555555555", "/elsewhere", &[STARTED]);
        write("21111111-2222-3333-4444-555555555555", "/repo", &[STARTED, WROTE, DONE]);
        let codex = Codex::at(&root);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() * 1000.0;
        assert_eq!(codex.state_in("/repo", now - 60_000.0), Some("idle"));
        assert_eq!(codex.state_in("/elsewhere", now - 60_000.0), Some("working"));
        assert_eq!(codex.state_in("/nowhere", now - 60_000.0), None);
        assert_eq!(codex.state_in("/repo", now + 60_000.0), None, "an older session is another terminal's");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod hook_tests {
    use super::*;

    #[test]
    fn a_hook_event_says_what_the_session_is_doing() {
        let after = |name: &str| hook_state(&serde_json::json!({ "hook_event_name": name }).to_string());
        assert_eq!(after("UserPromptSubmit"), Some("working"));
        assert_eq!(after("PostToolUse"), Some("working"));
        assert_eq!(after("PermissionRequest"), Some("blocked"), "it is about to ask");
        assert_eq!(after("Stop"), Some("idle"));
        assert_eq!(after("Interrupt"), Some("idle"));
        assert_eq!(after("SessionStart"), None);
        assert_eq!(hook_state("not json"), None);
    }

    #[test]
    fn the_state_hook_goes_in_beside_the_hooks_already_there_and_comes_out_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hooks.json");
        let theirs =
            serde_json::json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other" }] }] } });
        std::fs::write(&file, theirs.to_string()).unwrap();

        assert!(set_hooks(&file, Some(Path::new("/bin/sk bd"))).unwrap());
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let with = read();
        assert_eq!(with["hooks"]["Stop"][0], theirs["hooks"]["Stop"][0], "theirs is first and untouched");
        assert_eq!(with["hooks"]["Stop"][1]["hooks"][0]["command"], "\"/bin/sk bd\" hook codex-state");
        assert_eq!(with["hooks"]["PermissionRequest"].as_array().map(Vec::len), Some(1));
        assert!(!set_hooks(&file, Some(Path::new("/bin/sk bd"))).unwrap(), "a second time changes nothing");
        assert!(set_hooks(&file, Some(Path::new("/new/skbd"))).unwrap(), "a moved program replaces the old line");
        assert_eq!(read()["hooks"]["Stop"].as_array().map(Vec::len), Some(2));

        assert!(set_hooks(&file, None).unwrap());
        assert_eq!(read(), theirs);
        assert!(!set_hooks(&file, None).unwrap());
    }

    #[test]
    fn a_hooks_file_that_is_not_there_is_made_and_one_that_is_not_json_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("codex").join("hooks.json");
        assert!(set_hooks(&file, Some(Path::new("/bin/skbd"))).unwrap());
        assert!(file.exists());
        std::fs::write(&file, "{ broken").unwrap();
        assert!(set_hooks(&file, Some(Path::new("/bin/skbd"))).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken");
    }
}

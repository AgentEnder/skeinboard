//! Codex. One rollout per thread at
//! `~/.codex/sessions/<yyyy>/<mm>/<dd>/rollout-<time>-<thread id>.jsonl`, and
//! the thread id is what `codex resume` takes.

use std::path::Path;

use serde_json::Value;
use skbd_plugin_api::agent::{Activity, Adapter, ArgOpts, Hooked, Opening, Said, Transcript};
use skbd_plugin_api::sessions::Reading;
use skbd_plugin_api::sessions::{Machine, head, is_id, lines, tail, text_of};
use skbd_plugin_api::{Limit, Plan};

/// Where Codex keeps its rollouts, as the manifest lists it.
pub const ROOT: &str = "~/.codex/sessions";

/// The Codex adapter, reading rollouts under `root`.
pub struct Codex<M> {
    pub machine: M,
    pub root: String,
    pub hooks: String,
}

impl<M: Machine> Codex<M> {
    pub fn new(machine: M) -> Self {
        Codex { machine, root: ROOT.to_string(), hooks: HOOKS.to_string() }
    }
}

/// How much of a rollout's end is read for what Codex is on.
const TAIL: u64 = 512 * 1024;

/// Codex's hooks file, as the manifest lists it.
pub const HOOKS: &str = "~/.codex/hooks.json";

/// The events the state hook listens to.
const HOOK_EVENTS: [&str; 6] =
    ["UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest", "Stop", "Interrupt"];

/// The hooks file with the board's hook put in or taken out, or `None` when
/// that changes nothing. A hook is the board's when its command ends the way
/// the board's does, whichever program it names.
fn hooked(was: &str, command: Option<&str>, ours: &str) -> Result<Option<String>, String> {
    let mut all: Value = match was.trim() {
        "" => serde_json::json!({}),
        text => serde_json::from_str(text).map_err(|_| "it is not JSON".to_string())?,
    };
    let root = all.as_object_mut().ok_or("it does not hold an object")?;
    let hooks = root.entry("hooks").or_insert_with(|| serde_json::json!({}));
    let hooks = hooks.as_object_mut().ok_or("its hooks are not an object")?;
    let is_ours = |group: &Value| {
        let named = |hook: &Value| hook["command"].as_str().is_some_and(|c| c.ends_with(ours));
        group["hooks"].as_array().is_some_and(|hooks| hooks.iter().any(named))
    };
    for groups in hooks.values_mut().filter_map(Value::as_array_mut) {
        groups.retain(|group| !is_ours(group));
    }
    if let Some(command) = command {
        for event in HOOK_EVENTS {
            let groups = hooks.entry(event).or_insert_with(|| serde_json::json!([]));
            let groups = groups.as_array_mut().ok_or(format!("its {event} is not a list"))?;
            groups.push(serde_json::json!({ "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }));
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
    let now = format!("{}\n", serde_json::to_string_pretty(&all).map_err(|err| err.to_string())?);
    let same = serde_json::from_str::<Value>(was).ok() == serde_json::from_str::<Value>(&now).ok();
    Ok((!same).then_some(now))
}

/// Whether this Codex can run without its shared background server.
fn takes_no_daemon(help: &str) -> bool {
    help.contains("--no-daemon")
}

/// The thread a rollout's file is named for.
fn thread_of(name: &str) -> Option<&str> {
    let at = name.len().checked_sub(36).filter(|at| name.is_char_boundary(*at))?;
    let (before, id) = name.split_at(at);
    (before.starts_with("rollout-") && before.ends_with('-') && before.len() > 9 && is_id(id)).then_some(id)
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

/// Codex's own name for a window of that many minutes.
fn window_name(minutes: Option<f64>) -> String {
    match minutes {
        None => "limit".to_string(),
        Some(m) if m >= 7.0 * 24.0 * 60.0 => "weekly".to_string(),
        Some(m) if m >= 24.0 * 60.0 => format!("{}-day", (m / 1440.0).round()),
        Some(m) => format!("{}-hour", (m / 60.0).round()),
    }
}

/// A time in seconds since 1970 as a timestamp.
fn stamp(secs: f64) -> String {
    let secs = secs.floor() as i64;
    let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Days to a date, counted from March so a leap day ends its year.
    let z = days + 719_468;
    let (era, day_of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let (day, month) =
        (day_of_year - (153 * shifted + 2) / 5 + 1, if shifted < 10 { shifted + 3 } else { shifted - 9 });
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The plan a rollout last recorded limits for, read from its end.
fn plan_in(tail: &str) -> Option<Plan> {
    let finite = |v: &Value| v.as_f64().filter(|n| n.is_finite());
    for line in tail.lines().rev().filter(|line| line.contains("\"rate_limits\"")) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let payload = &event["payload"];
        let limits = match &payload["rate_limits"] {
            Value::Null => &payload["info"]["rate_limits"],
            own => own,
        };
        let windows = ["primary", "secondary"].into_iter().filter_map(|key| {
            let window = &limits[key];
            Some(Limit {
                name: window_name(finite(&window["window_minutes"])),
                used: finite(&window["used_percent"])?,
                resets_at: finite(&window["resets_at"]).map(stamp),
                ..Limit::default()
            })
        });
        let limits_read: Vec<Limit> = windows.collect();
        if limits_read.is_empty() {
            continue;
        }
        return Some(Plan {
            id: "codex".into(),
            title: "Codex".into(),
            plan: limits["plan_type"].as_str().map(str::to_string),
            limits: limits_read,
            at: event["timestamp"].as_str().map(str::to_string),
            ..Plan::default()
        });
    }
    None
}

fn path(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}

impl<M: Machine> Adapter for Codex<M> {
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
        self.machine.env("CODEX_THREAD_ID")
    }

    /// A hosted Codex runs by itself. Sharing the background server ties its
    /// turns to a process the daemon does not own.
    fn hosted_args(&self) -> Vec<String> {
        let takes = self.machine.run(self.bin(), &["--help"]).is_some_and(|help| takes_no_daemon(&help));
        if takes { vec!["--no-daemon".to_string()] } else { Vec::new() }
    }

    /// Codex has no hooks of its own to report through, and its terminal is
    /// never quiet, so its rollout says whether a turn is running.
    fn state(&self, file: &Path) -> Option<&'static str> {
        state_of(&tail(&self.machine, &path(file), TAIL))
    }

    fn hook_state(&self, event: &str) -> Option<&'static str> {
        let event: Value = serde_json::from_str(event).unwrap_or(Value::Null);
        match event["hook_event_name"].as_str() {
            Some("UserPromptSubmit" | "PreToolUse" | "PostToolUse") => Some("working"),
            // Codex is about to ask whether a tool may run.
            Some("PermissionRequest") => Some("blocked"),
            Some("Stop" | "Interrupt") => Some("idle"),
            _ => None,
        }
    }

    fn set_hooks(&self, command: Option<&str>) -> Option<Hooked> {
        let file = self.hooks.clone();
        let reading = Reading { path: file.clone(), ..Reading::default() };
        let was = self.machine.read(&reading).map(|part| part.text).unwrap_or_default();
        // The board's command ends with the words that name this agent's hook.
        let ours = command.and_then(|command| command.rfind(" hook ").map(|at| &command[at + 1..]));
        let done = hooked(&was, command, ours.unwrap_or("hook codex-state")).and_then(|now| match now {
            Some(now) => self.machine.write(&file, &now).map(|()| true),
            None => Ok(false),
        });
        // Codex skips a hook it has not been told to trust.
        let trust = "Codex skips a hook it has not been told to trust. Run /hooks in it once and trust it.";
        Some(match done {
            Ok(changed) => {
                let notes = if changed && command.is_some() { vec![trust.to_string()] } else { Vec::new() };
                Hooked { file, changed, problem: None, notes }
            }
            Err(problem) => Hooked { file, changed: false, problem: Some(problem), notes: Vec::new() },
        })
    }

    /// Codex writes its limits into every session it runs, so the session it
    /// wrote last that recorded any is the reading.
    fn usage(&self) -> Vec<Plan> {
        let mut found = self.machine.list(&self.root, 3);
        found.sort_by(|a, b| b.touched.total_cmp(&a.touched));
        let read = found.iter().take(6).find_map(|rollout| plan_in(&tail(&self.machine, &rollout.file, TAIL)));
        read.into_iter().collect()
    }

    /// The last item of the rollout says what Codex is on, between the events
    /// that start and end a turn.
    fn activity(&self, file: &Path) -> Option<Activity> {
        let mut last = None;
        for line in tail(&self.machine, &path(file), TAIL).lines() {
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
        let mut out = Vec::new();
        let likely = ["\"role\":\"user\"", "\"phase\":\"final_answer\""];
        lines(&self.machine, &path(file), &likely, |line| {
            let Ok(l) = serde_json::from_str::<Value>(line) else { return };
            let p = &l["payload"];
            if l["type"].as_str() != Some("response_item") || p["type"].as_str() != Some("message") {
                return;
            }
            let agent = match (p["role"].as_str(), p["phase"].as_str()) {
                (Some("user"), _) => false,
                (Some("assistant"), Some("final_answer")) => true,
                _ => return,
            };
            let blocks = p["content"].as_array().map(Vec::as_slice).unwrap_or_default();
            let texts = blocks.iter().filter_map(|b| b["text"].as_str());
            let typed = |text: &&str| agent || !(text.starts_with('<') || text.starts_with("# AGENTS.md"));
            let text = texts.filter(typed).collect::<Vec<_>>().join("\n");
            if let (Some(at), false) = (l["timestamp"].as_str(), text.is_empty()) {
                out.push(Said { at: at.to_string(), agent, text });
            }
        });
        out
    }

    fn transcripts(&self) -> Vec<Transcript> {
        let found = self.machine.list(&self.root, 3).into_iter();
        found
            .filter_map(|t| {
                let id = thread_of(&t.name)?.to_string();
                Some(Transcript { id, file: t.file.into(), born: t.born })
            })
            .collect()
    }

    /// Codex puts the project's instructions in as user messages ahead of the
    /// prompt, so every user message of the first turn before its reply counts.
    fn opening(&self, file: &Path) -> Opening {
        let lines = head(&self.machine, &path(file));
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let (mut prompts, mut turns) = (Vec::new(), 0);
        for l in &lines {
            let p = &l["payload"];
            // The first turn ends where the second one starts.
            if text(l, "type").as_deref() == Some("event_msg") && text(p, "type").as_deref() == Some("task_started") {
                turns += 1;
                if turns > 1 {
                    break;
                }
            }
            // Tool lists and developer messages come ahead of what the person said.
            if text(l, "type").as_deref() != Some("response_item") || text(p, "type").as_deref() != Some("message") {
                continue;
            }
            match text(p, "role").as_deref() {
                Some("user") => prompts.push(text_of(p.get("content"))),
                Some("assistant") => break,
                _ => {}
            }
        }
        let meta = lines.iter().find(|l| text(l, "type").as_deref() == Some("session_meta")).map(|l| &l["payload"]);
        // A session Codex started for itself, such as the one that reviews an
        // approval, quotes its parent's history. Nobody typed what it was told.
        if meta.is_some_and(|meta| meta["source"].get("subagent").is_some()) {
            prompts.clear();
        }
        Opening { prompts, cwd: meta.and_then(|meta| text(meta, "cwd")) }
    }
}

#[cfg(target_arch = "wasm32")]
skbd_plugin_sdk::export_agent!(Codex::new(skbd_plugin_sdk::Board));

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use skbd_plugin_api::sessions::Disk;

    const ID: &str = "11111111-2222-4333-8444-555555555555";

    fn codex(lines: &[Value]) -> (tempfile::TempDir, Codex<Disk>, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("2026/12/11");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("rollout-2026-12-11T10-00-00-{ID}.jsonl"));
        std::fs::write(&file, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        std::fs::write(dir.join("notes.jsonl"), "{}").unwrap();
        let hooks = tmp.path().join("home/hooks.json").to_string_lossy().into_owned();
        let codex = Codex { machine: Disk, root: tmp.path().to_string_lossy().into_owned(), hooks };
        (tmp, codex, file)
    }

    fn event(kind: &str) -> Value {
        json!({ "type": "event_msg", "payload": { "type": kind } })
    }

    fn message(role: &str, phase: Option<&str>, text: &str) -> Value {
        json!({ "type": "response_item", "timestamp": "t1",
                "payload": { "type": "message", "role": role, "phase": phase, "content": [{ "text": text }] } })
    }

    #[test]
    fn a_rollout_is_found_by_its_thread_and_says_how_it_began() {
        let (_tmp, codex, file) = codex(&[
            json!({ "type": "session_meta", "payload": { "cwd": "/w" } }),
            message("user", None, "# AGENTS.md\nrules"),
            message("user", None, "Brief for t-a."),
            message("assistant", None, "on it"),
            message("user", None, "later"),
        ]);
        let found = codex.transcripts();
        assert_eq!(found.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), [ID]);
        let opening = codex.opening(&file);
        assert_eq!(opening.cwd.as_deref(), Some("/w"));
        assert_eq!(opening.prompts.len(), 2, "every user message before the first reply counts");
        assert!(opening.prompts[1].contains("Brief for t-a."));
    }

    #[test]
    fn what_was_typed_and_the_final_answers_are_what_was_said() {
        let (_tmp, codex, file) = codex(&[
            message("user", None, "<environment_context>x</environment_context>"),
            message("user", None, "do it"),
            message("assistant", Some("commentary"), "looking"),
            message("assistant", Some("final_answer"), "done"),
        ]);
        let said: Vec<(bool, String)> = codex.said(&file).into_iter().map(|s| (s.agent, s.text)).collect();
        assert_eq!(said, [(false, "do it".to_string()), (true, "done".to_string())]);
    }

    #[test]
    fn the_last_turn_marker_says_whether_a_turn_is_running() {
        let (_tmp, codex, file) = codex(&[event("task_started"), message("assistant", None, "typing")]);
        assert_eq!(codex.state(&file), Some("working"));
        assert_eq!(codex.activity(&file), Some(Activity::Typing));

        let call = json!({ "type": "response_item", "payload": { "type": "function_call", "name": "shell" } });
        std::fs::write(&file, [event("task_started"), call].map(|l| l.to_string()).join("\n")).unwrap();
        assert_eq!(codex.activity(&file), Some(Activity::Running("shell".into())));

        for ended in ["task_complete", "turn_aborted"] {
            std::fs::write(&file, [event("task_started"), event(ended)].map(|l| l.to_string()).join("\n")).unwrap();
            assert_eq!(codex.state(&file), Some("idle"), "{ended}");
            assert_eq!(codex.activity(&file), Some(Activity::Idle));
        }
        std::fs::write(&file, json!({ "type": "response_item" }).to_string()).unwrap();
        assert_eq!(codex.state(&file), None, "a rollout with no marker says nothing");
    }

    #[test]
    fn the_plan_is_what_the_last_session_recorded_of_its_limits() {
        let limits = |primary: Value, secondary: Value| {
            json!({ "timestamp": "2026-12-08T17:00:00Z", "type": "event_msg",
                    "payload": { "type": "token_count",
                                 "rate_limits": { "primary": primary, "secondary": secondary, "plan_type": "pro" } } })
        };
        let week = |used: i64| json!({ "used_percent": used, "window_minutes": 10080, "resets_at": 1797292800 });
        let five = json!({ "used_percent": 86, "window_minutes": 300, "resets_at": 1796760000 });
        let (_tmp, codex, _file) = codex(&[limits(week(40), Value::Null), limits(week(1), five)]);
        let plans = codex.usage();
        let plan = &plans[0];
        assert_eq!(
            (plan.id.as_str(), plan.plan.as_deref(), plan.at.as_deref()),
            ("codex", Some("pro"), Some("2026-12-08T17:00:00Z"))
        );
        let read: Vec<(&str, f64)> = plan.limits.iter().map(|limit| (limit.name.as_str(), limit.used)).collect();
        assert_eq!(read, [("weekly", 1.0), ("5-hour", 86.0)], "the last limits written are the ones read");
        assert_eq!(plan.limits[0].resets_at.as_deref(), Some("2026-12-15T00:00:00Z"));

        assert_eq!(stamp(951_782_400.0), "2000-02-29T00:00:00Z");
        assert_eq!(stamp(1_796_760_000.5), "2026-12-08T20:00:00Z");
    }

    #[test]
    fn the_state_hook_goes_in_beside_the_hooks_already_there_and_comes_out_alone() {
        let (_tmp, codex, _file) = codex(&[]);
        let file = std::path::PathBuf::from(&codex.hooks);
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let set = |command: Option<&str>| codex.set_hooks(command).unwrap();

        assert!(set(Some("\"/bin/sk bd\" hook codex-state")).changed, "a file that is not there is made");
        let theirs = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other" }] }] } });
        std::fs::write(&file, theirs.to_string()).unwrap();

        assert!(set(Some("\"/bin/sk bd\" hook codex-state")).changed);
        let with = read();
        assert_eq!(with["hooks"]["Stop"][0], theirs["hooks"]["Stop"][0], "theirs is first and untouched");
        assert_eq!(with["hooks"]["Stop"][1]["hooks"][0]["command"], "\"/bin/sk bd\" hook codex-state");
        assert_eq!(with["hooks"]["PermissionRequest"].as_array().map(Vec::len), Some(1));
        assert!(!set(Some("\"/bin/sk bd\" hook codex-state")).changed, "a second time changes nothing");
        assert!(set(Some("\"/new/skbd\" hook codex-state")).changed, "a moved program replaces the old line");
        assert_eq!(read()["hooks"]["Stop"].as_array().map(Vec::len), Some(2));

        assert!(set(None).changed);
        assert_eq!(read(), theirs);
        assert!(!set(None).changed);

        std::fs::write(&file, "{ broken").unwrap();
        assert_eq!(set(Some("x hook codex-state")).problem.as_deref(), Some("it is not JSON"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken", "a file that is not JSON is left");
    }

    #[test]
    fn a_hook_event_says_what_the_session_is_doing() {
        let codex = Codex::new(Disk);
        let after = |name: &str| codex.hook_state(&json!({ "hook_event_name": name }).to_string());
        assert_eq!(after("PostToolUse"), Some("working"));
        assert_eq!(after("PermissionRequest"), Some("blocked"), "it is about to ask");
        assert_eq!(after("Interrupt"), Some("idle"));
        assert_eq!(after("SessionStart"), None);
        assert_eq!(codex.hook_state("not json"), None);
    }

    #[test]
    fn the_opening_reads_past_tool_lists_and_developer_messages_to_what_the_person_said() {
        let said = |role: &str, text: &str| {
            json!({ "type": "response_item",
                    "payload": { "type": "message", "role": role, "content": [{ "type": "input_text", "text": text }] } })
        };
        let started = json!({ "type": "event_msg", "payload": { "type": "task_started" } });
        let (_tmp, codex, file) = codex(&[
            json!({ "type": "session_meta", "payload": { "id": ID, "cwd": "/w" } }),
            started.clone(),
            json!({ "type": "response_item", "payload": { "type": "additional_tools", "role": "developer" } }),
            said("developer", "how to behave"),
            said("user", "AGENTS.md says"),
            said("user", "Brief for task t-a."),
            json!({ "type": "response_item", "payload": { "type": "reasoning" } }),
            said("assistant", "on it"),
            said("user", "and another thing"),
        ]);
        let opening = codex.opening(&file);
        assert_eq!(opening.prompts.len(), 2, "{:?}", opening.prompts);
        assert!(opening.prompts[0].contains("AGENTS.md says") && opening.prompts[1].contains("Brief for task t-a."));
        assert_eq!(opening.cwd.as_deref(), Some("/w"));

        let own = json!({ "type": "session_meta", "payload": { "cwd": "/w", "source": { "subagent": { "other": "guardian" } } } });
        let (_tmp, codex, file) = self::codex(&[own, started.clone(), said("user", "Brief for task t-a.")]);
        assert_eq!(
            codex.opening(&file).prompts,
            Vec::<String>::new(),
            "a session Codex began for itself opens with nothing"
        );
        let typed = json!({ "type": "session_meta", "payload": { "cwd": "/w", "source": "cli" } });
        let (_tmp, codex, file) = self::codex(&[typed, started.clone(), said("user", "Brief for task t-a.")]);
        assert_eq!(codex.opening(&file).prompts.len(), 1);

        let (_tmp, codex, file) =
            self::codex(&[started.clone(), said("user", "first"), started, said("user", "second")]);
        let prompts = codex.opening(&file).prompts;
        assert!(prompts.len() == 1 && prompts[0].contains("first"), "a turn with no reply ends where the next starts");
    }

    #[test]
    fn a_thread_is_named_at_the_end_of_a_rollouts_file() {
        assert_eq!(thread_of(&format!("rollout-2026-{ID}")), Some(ID));
        assert_eq!(thread_of(ID), None);
        assert_eq!(thread_of(&format!("notes-{ID}")), None);
        assert!(takes_no_daemon("  --no-daemon  run alone"));
        assert!(!takes_no_daemon("usage: codex"));
    }
}

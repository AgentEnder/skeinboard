//! Claude Code. One transcript per session at
//! `~/.claude/projects/<project>/<session id>.jsonl`.

use std::path::Path;

use serde_json::Value;
use skbd_plugin_api::agent::{Activity, Adapter, ArgOpts, Asking, Opening, Said, Transcript};
use skbd_plugin_api::sessions::{Machine, head, is_id, lines, tail, text_of, truthy};
use skbd_plugin_api::{Limit, Plan};

/// Where Claude Code keeps its transcripts, as the manifest lists it.
pub const ROOT: &str = "~/.claude/projects";

/// The Claude Code adapter, reading transcripts under `root`.
pub struct Claude<M> {
    pub machine: M,
    pub root: String,
}

impl<M: Machine> Claude<M> {
    pub fn new(machine: M) -> Self {
        Claude { machine, root: ROOT.to_string() }
    }
}

fn with_settings(opts: &ArgOpts) -> Vec<String> {
    match opts.settings {
        Some(settings) if !settings.is_empty() => vec!["--settings".to_string(), settings.to_string()],
        _ => Vec::new(),
    }
}

/// How much of a transcript's end says what Claude is doing now.
const ACTIVITY_TAIL: u64 = 512 * 1024;

/// The text between two markers in a line.
fn between<'a>(line: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let rest = &line[line.find(open)? + open.len()..];
    Some(&rest[..rest.find(close)?])
}

/// The tool Claude Code asks the person with.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// The limits in what `claude -p /usage` prints, such as
/// `Current week (all models): 13% used · resets Dec 14 at 12pm (America/New_York)`.
pub fn limits_in(text: &str) -> Vec<Limit> {
    let limit = |line: &str| {
        let (name, rest) = line.trim().strip_prefix("Current ")?.split_once(':')?;
        let (used, after) = rest.trim().split_once("% used")?;
        let resets = after.trim().strip_prefix('·').and_then(|said| said.trim().strip_prefix("resets "));
        // The time zone in brackets is the reader's own.
        let resets = resets.map(|said| match said.rfind(" (") {
            Some(zone) if said.ends_with(')') => said[..zone].to_string(),
            _ => said.trim().to_string(),
        });
        Some(Limit { name: name.trim().to_string(), used: used.trim().parse().ok()?, resets, ..Limit::default() })
    };
    text.lines().filter_map(limit).collect()
}

fn path(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}

impl<M: Machine> Adapter for Claude<M> {
    fn name(&self) -> &str {
        "claude"
    }

    fn title(&self) -> &str {
        "Claude"
    }

    /// The last name given with `/rename`. The title Claude makes up itself is not one.
    fn session_name(&self, file: &Path) -> Option<String> {
        let mut last = None;
        lines(&self.machine, &path(file), &["\"type\":\"custom-title\""], |line| {
            if let Ok(named) = serde_json::from_str::<Value>(line) {
                last = Some(named);
            }
        });
        last?["customTitle"].as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string)
    }

    fn bin(&self) -> &str {
        "claude"
    }

    /// Hooks passed as `--settings` report what the agent is doing.
    fn takes_settings(&self) -> bool {
        true
    }

    fn settings(&self, command: &str) -> Option<String> {
        let hook = serde_json::json!({ "type": "command", "command": command });
        let on = |matcher: Option<&str>| match matcher {
            Some(matcher) => serde_json::json!([{ "matcher": matcher, "hooks": [hook] }]),
            None => serde_json::json!([{ "hooks": [hook] }]),
        };
        let hooks = serde_json::json!({
            "UserPromptSubmit": on(None),
            "PreToolUse": on(Some("*")),
            "PostToolUse": on(Some("*")),
            "Stop": on(None),
            "Notification": on(None),
            "SessionEnd": on(None),
        });
        Some(serde_json::json!({ "hooks": hooks }).to_string())
    }

    /// Claude asks with `AskUserQuestion`, whose input is already the shape the board takes.
    fn asking(&self, event: &str) -> Option<Asking> {
        let event: Value = serde_json::from_str(event).ok()?;
        let asks = event["hook_event_name"] == "PreToolUse" && event["tool_name"] == QUESTION_TOOL;
        asks.then(|| Asking { tool: QUESTION_TOOL.to_string(), questions: event["tool_input"].clone() })
    }

    fn turn_away(&self, reason: &str) -> Option<String> {
        let decision = serde_json::json!({
            "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason,
        });
        Some(serde_json::json!({ "hookSpecificOutput": decision }).to_string())
    }

    fn hook_state(&self, event: &str) -> Option<&'static str> {
        let event: Value = serde_json::from_str(event).unwrap_or(Value::Null);
        // A background shell, subagent or other task still running wakes the session when it ends.
        const OVER: [&str; 6] = ["completed", "failed", "killed", "stopped", "cancelled", "canceled"];
        let over = |task: &Value| task["status"].as_str().is_some_and(|status| OVER.contains(&status));
        let waits = event["background_tasks"].as_array().is_some_and(|tasks| !tasks.iter().all(over));
        match event["hook_event_name"].as_str() {
            Some("UserPromptSubmit" | "PreToolUse" | "PostToolUse") => Some("working"),
            Some("Stop") if waits => Some("working"),
            Some("Stop") => Some("idle"),
            Some("Notification") => {
                let asks = ["permission_prompt", "elicitation_dialog"];
                event["notification_type"].as_str().is_some_and(|kind| asks.contains(&kind)).then_some("blocked")
            }
            Some("SessionEnd") => Some("gone"),
            _ => None,
        }
    }

    fn prompt_args(&self, prompt: &str, opts: &ArgOpts) -> Vec<String> {
        let mut args = with_settings(opts);
        args.push(prompt.to_string());
        args
    }

    /// `opts.prompt` is what the resumed session is told first.
    fn resume_args(&self, id: &str, opts: &ArgOpts) -> Vec<String> {
        let mut args = with_settings(opts);
        args.extend(["--resume".to_string(), id.to_string()]);
        args.extend(opts.prompt.filter(|p| !p.is_empty()).map(str::to_string));
        args
    }

    /// The session this process runs inside, when Claude started it.
    fn session_here(&self) -> Option<String> {
        self.machine.env("CLAUDE_CODE_SESSION_ID")
    }

    fn transcripts(&self) -> Vec<Transcript> {
        let found = self.machine.list(&self.root, 1).into_iter().filter(|t| is_id(&t.name));
        found.map(|t| Transcript { id: t.name, file: t.file.into(), born: t.born }).collect()
    }

    /// Claude marks skill text, summaries and the notifications of its own
    /// background work apart from the turns somebody typed. A turn ends on the
    /// message whose stop reason is `end_turn`.
    fn said(&self, file: &Path) -> Vec<Said> {
        let mut out = Vec::new();
        // Most lines are tool output, and some run to megabytes, so only a likely line is parsed.
        let likely = ["\"type\":\"user\"", "\"stop_reason\":\"end_turn\""];
        lines(&self.machine, &path(file), &likely, |line| {
            let Ok(l) = serde_json::from_str::<Value>(line) else { return };
            let agent = match l["type"].as_str() {
                // A session another program started has no origin on its prompts.
                Some("user") if matches!(l["origin"]["kind"].as_str(), Some("human") | None) => false,
                Some("assistant") if l["message"]["stop_reason"].as_str() == Some("end_turn") => true,
                _ => return,
            };
            if truthy(l.get("isMeta")) || truthy(l.get("isSidechain")) || truthy(l.get("isCompactSummary")) {
                return;
            }
            let text = match &l["message"]["content"] {
                Value::String(text) => text.clone(),
                Value::Array(blocks) => {
                    let texts = blocks.iter().filter(|b| b["type"].as_str() == Some("text"));
                    texts.filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
                }
                _ => return,
            };
            // What was pasted may open with a tag of its own.
            let tagged = text.starts_with('<') && !text.starts_with("<pasted_content");
            let text = if agent { text } else { unwrapped(&text) };
            // A turn of tool results has no text, and Claude's own commands and interruptions are in tags or brackets.
            let own = !agent && (text.is_empty() || tagged || text.starts_with("[Request interrupted"));
            if let (Some(at), false) = (l["timestamp"].as_str(), own) {
                out.push(Said { at: at.to_string(), agent, text });
            }
        });
        out
    }

    /// The last thing in the transcript says what Claude is on: a block of
    /// thinking, of text or of a tool call, or a tool's result coming back. A
    /// turn that ended with a background task still out is waiting on it.
    fn activity(&self, file: &Path) -> Option<Activity> {
        let tail = tail(&self.machine, &path(file), ACTIVITY_TAIL);
        let mut out: Vec<String> = Vec::new();
        let mut last = None;
        for line in tail.lines() {
            // A background task is out from the result that names it to the notice that it finished.
            if let Some(id) = between(line, "\"backgroundTaskId\":\"", "\"") {
                out.push(id.to_string());
            }
            out.retain(|id| !line.contains(&format!("<task-id>{id}</task-id>")));
            let assistant = line.contains("\"type\":\"assistant\"");
            if !assistant && !line.contains("\"type\":\"user\"") {
                continue;
            }
            let Ok(l) = serde_json::from_str::<Value>(line) else { continue };
            if truthy(l.get("isSidechain")) || truthy(l.get("isMeta")) {
                continue;
            }
            last = match l["type"].as_str() {
                Some("user") => Some(Activity::Thinking),
                Some("assistant") => {
                    let block = l["message"]["content"].as_array().and_then(|blocks| blocks.last());
                    match block.and_then(|b| b["type"].as_str()) {
                        Some("tool_use") => {
                            Some(Activity::Running(block?["name"].as_str().unwrap_or_default().to_string()))
                        }
                        Some("text") if l["message"]["stop_reason"].as_str() == Some("end_turn") => {
                            Some(Activity::Idle)
                        }
                        Some("text") => Some(Activity::Typing),
                        _ => Some(Activity::Thinking),
                    }
                }
                _ => last,
            };
        }
        match last? {
            Activity::Idle if !out.is_empty() => Some(Activity::Waiting("a command".to_string())),
            other => Some(other),
        }
    }

    /// `/usage` is answered by Claude Code itself, so no model is asked.
    fn usage(&self) -> Vec<Plan> {
        let asked = self.machine.run_within(self.bin(), &["-p", "/usage", "--no-session-persistence"], 60_000);
        let limits = asked.map(|printed| limits_in(&printed)).unwrap_or_default();
        if limits.is_empty() {
            return Vec::new();
        }
        vec![Plan { id: "claude".into(), title: "Claude".into(), limits, ..Plan::default() }]
    }

    /// What was first said to a session, and where it ran.
    fn opening(&self, file: &Path) -> Opening {
        let lines = head(&self.machine, &path(file));
        let first =
            lines.iter().find(|l| l.get("type").and_then(Value::as_str) == Some("user") && truthy(l.get("message")));
        // A session carried on after compaction opens with a summary of the old
        // one, which nobody typed and which names whatever the old one touched.
        let first = first.filter(|l| l["isCompactSummary"] != true);
        Opening {
            prompts: first.map(|l| vec![text_of(l["message"].get("content"))]).unwrap_or_default(),
            cwd: lines.iter().find_map(|l| l.get("cwd").and_then(Value::as_str)).map(str::to_string),
        }
    }
}

/// What somebody typed, without the tags Claude puts around text that was
/// pasted. A turn that is all paste would otherwise read as one of Claude's own.
fn unwrapped(typed: &str) -> String {
    let mut out = String::new();
    let mut rest = typed;
    while let Some(at) = [rest.find("<pasted_content"), rest.find("</pasted_content")].into_iter().flatten().min() {
        let Some(end) = rest[at..].find('>').filter(|end| !rest[at..at + end].contains('\n')) else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

#[cfg(target_arch = "wasm32")]
skbd_plugin_sdk::export_agent!(Claude::new(skbd_plugin_sdk::Board));

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use skbd_plugin_api::sessions::Disk;

    const ID: &str = "11111111-2222-4333-8444-555555555555";

    fn claude(lines: &[Value]) -> (tempfile::TempDir, Claude<Disk>, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("-w");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{ID}.jsonl"));
        std::fs::write(&file, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        std::fs::write(dir.join("notes.jsonl"), "{}").unwrap();
        let claude = Claude { machine: Disk, root: tmp.path().to_string_lossy().into_owned() };
        (tmp, claude, file)
    }

    #[test]
    fn a_session_is_found_by_its_id_and_says_how_it_began() {
        let (_tmp, claude, file) = claude(&[
            json!({ "type": "summary" }),
            json!({ "type": "user", "cwd": "/w", "message": { "content": "Brief for t-a." } }),
        ]);
        let found = claude.transcripts();
        assert_eq!(
            found.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            [ID],
            "a file not named for a session is not one"
        );
        assert_eq!(found[0].file, file);
        assert_eq!(claude.opening(&file), Opening { prompts: vec!["Brief for t-a.".into()], cwd: Some("/w".into()) });
    }

    #[test]
    fn what_was_typed_and_what_ended_a_turn_are_what_was_said() {
        let turn = |text: &str, stop: &str| {
            json!({ "type": "assistant", "timestamp": "t2",
                    "message": { "stop_reason": stop, "content": [{ "type": "text", "text": text }] } })
        };
        let (_tmp, claude, file) = claude(&[
            json!({ "type": "user", "timestamp": "t1", "message": { "content": "do it" } }),
            json!({ "type": "user", "timestamp": "t1", "isMeta": true, "message": { "content": "skill text" } }),
            json!({ "type": "user", "timestamp": "t1", "message": { "content": "<command-name>x</command-name>" } }),
            json!({ "type": "user", "timestamp": "t1", "message": { "content":
                "see\n\n<pasted_content id=\"a33e\">\nthe log\n</pasted_content id=\"a33e\">\n" } }),
            json!({ "type": "user", "timestamp": "t1", "message": { "content":
                "\n\n<pasted_content id=\"b1\">\n<p>all paste</p>\n</pasted_content id=\"b1\">\n" } }),
            turn("working on it", "tool_use"),
            turn("done", "end_turn"),
            json!({ "type": "custom-title", "customTitle": " first " }),
            json!({ "type": "custom-title", "customTitle": "the fix" }),
        ]);
        let said: Vec<(bool, String)> = claude.said(&file).into_iter().map(|s| (s.agent, s.text)).collect();
        let typed = ["do it", "see\n\n\nthe log", "<p>all paste</p>"].map(|text| (false, text.to_string()));
        assert_eq!(said[..3], typed, "pasted text is said without the tags Claude puts around it");
        assert_eq!(said[3..], [(true, "done".to_string())]);
        assert_eq!(claude.session_name(&file).as_deref(), Some("the fix"), "the last name given wins");
        assert_eq!(claude.activity(&file), Some(Activity::Idle));
    }

    #[test]
    fn a_turn_that_ended_with_a_command_still_out_is_waiting_on_it() {
        let ended = json!({ "type": "assistant",
            "message": { "stop_reason": "end_turn", "content": [{ "type": "text", "text": "started it" }] } });
        let began =
            json!({ "type": "user", "toolUseResult": { "backgroundTaskId": "b1" }, "message": { "content": [] } });
        let (_tmp, claude, file) = claude(&[began.clone(), ended.clone()]);
        assert_eq!(claude.activity(&file), Some(Activity::Waiting("a command".into())));

        let noticed = json!({ "type": "user", "isMeta": true, "message": { "content": "<task-id>b1</task-id>" } });
        std::fs::write(&file, [began, noticed, ended].map(|l| l.to_string()).join("\n")).unwrap();
        assert_eq!(claude.activity(&file), Some(Activity::Idle));
    }

    #[test]
    fn the_limits_claude_prints_are_read_with_when_each_resets() {
        let printed = "Usage\n  Current session: 4% used\n  Current week (all models): 13.5% used · resets Dec 14 at 12pm (America/New_York)\nnothing here";
        let limits = limits_in(printed);
        assert_eq!(limits.len(), 2);
        assert_eq!((limits[0].name.as_str(), limits[0].used, limits[0].resets.as_deref()), ("session", 4.0, None));
        let week = &limits[1];
        assert_eq!((week.name.as_str(), week.used), ("week (all models)", 13.5));
        assert_eq!(week.resets.as_deref(), Some("Dec 14 at 12pm"));
    }

    #[test]
    fn a_hook_event_says_what_the_session_is_doing() {
        let claude = Claude::new(Disk);
        let after = |event: Value| claude.hook_state(&event.to_string());
        assert_eq!(after(json!({ "hook_event_name": "PreToolUse" })), Some("working"));
        let asked = json!({ "hook_event_name": "Notification", "notification_type": "permission_prompt" });
        assert_eq!(after(asked), Some("blocked"));
        let reminded = json!({ "hook_event_name": "Notification", "notification_type": "idle_prompt" });
        assert_eq!(after(reminded), None, "an idle reminder changes nothing");
        let waiting = |tasks: Value| after(json!({ "hook_event_name": "Stop", "background_tasks": tasks }));
        assert_eq!(waiting(json!([])), Some("idle"));
        let shell = json!({ "id": "b1", "type": "shell", "status": "running" });
        assert_eq!(waiting(json!([shell])), Some("working"), "it will be woken when the command ends");
        assert_eq!(waiting(json!([{ "id": "b1", "status": "completed" }])), Some("idle"));
        assert_eq!(after(json!({ "hook_event_name": "SessionEnd" })), Some("gone"));
        assert_eq!(claude.hook_state("not json"), None);

        let settings: Value = serde_json::from_str(&claude.settings("x hook claude-state").unwrap()).unwrap();
        let mut events: Vec<&str> = settings["hooks"].as_object().unwrap().keys().map(String::as_str).collect();
        events.sort();
        assert_eq!(events, ["Notification", "PostToolUse", "PreToolUse", "SessionEnd", "Stop", "UserPromptSubmit"]);
        assert_eq!(settings["hooks"]["PreToolUse"][0]["matcher"], "*");
        assert_eq!(settings["hooks"]["Stop"][0].get("matcher"), None);
    }

    #[test]
    fn a_session_that_opens_with_a_compaction_summary_has_no_opening_prompt() {
        let said = |text: &str| json!({ "type": "user", "cwd": "/w", "message": { "content": text } });
        let mut summary = said("This session is being continued. It worked on t-a.");
        summary["isCompactSummary"] = json!(true);
        let (_tmp, claude, file) = claude(&[summary, said("carry on with t-b")]);
        let opening = claude.opening(&file);
        assert_eq!(opening.prompts, Vec::<String>::new(), "neither the summary nor what was typed after it");
        assert_eq!(opening.cwd.as_deref(), Some("/w"));

        let (_tmp, claude, file) = self::claude(&[said("Brief for task t-a.")]);
        assert_eq!(claude.opening(&file).prompts, ["Brief for task t-a."]);
    }

    #[test]
    fn hooks_ride_in_as_settings_ahead_of_the_prompt_or_the_session() {
        let claude = Claude::new(Disk);
        let opts = ArgOpts { settings: Some("{}"), prompt: Some("carry on") };
        assert_eq!(claude.prompt_args("go", &opts), ["--settings", "{}", "go"]);
        assert_eq!(claude.resume_args(ID, &opts), ["--settings", "{}", "--resume", ID, "carry on"]);
        assert_eq!(claude.resume_args(ID, &ArgOpts::default()), ["--resume", ID]);
    }
}

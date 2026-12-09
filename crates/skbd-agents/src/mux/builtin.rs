//! The built-in multiplexer: terminals the `skbd daemon` hosts, shown in a
//! pane of the board itself.
//!
//! The daemon owns each agent's process, so closing the board ends nothing.
//! A Claude reports what it is doing through a hook, which is this program
//! run as `skbd hook claude-state` inside the terminal. An agent with no
//! hooks is read by whether it has written anything lately.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::tmux::{HOOK_ARGS, claude_state};
use super::{Driver, Open, shown};
use crate::agents::{self, ArgOpts};
use skbd_daemon_client::daemon::{self, OpenTerm, Request, TermInfo, encode};
use skbd_store::model::MuxBlock;

/// The variable the daemon sets in each terminal, naming it.
pub const TERM_VAR: &str = "SKBD_TERM";

/// How long after its last output a hookless agent still counts as working.
const QUIET_AFTER: Duration = Duration::from_secs(5);

/// The built-in driver.
pub struct Builtin {
    store: PathBuf,
    /// The program Claude runs as its state hook.
    hook: PathBuf,
}

impl Builtin {
    pub fn new(store: &Path) -> Self {
        Builtin { store: store.to_path_buf(), hook: daemon::skbd_bin() }
    }

    /// Hooks for Claude, as `claude --settings` takes them. The hook finds
    /// its terminal in its own environment, so every agent gets the same ones.
    pub fn settings(&self) -> String {
        // Forward slashes, which every shell that runs the hook reads as a path.
        let path = self.hook.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        let quoted = Value::String(path).to_string();
        let hook = json!({ "type": "command", "command": format!("{quoted} {}", HOOK_ARGS.join(" ")) });
        let on = |matcher: Option<&str>| match matcher {
            Some(matcher) => json!([{ "matcher": matcher, "hooks": [hook] }]),
            None => json!([{ "hooks": [hook] }]),
        };
        json!({
            "hooks": {
                "UserPromptSubmit": on(None),
                "PreToolUse": on(Some("*")),
                "PostToolUse": on(Some("*")),
                "Stop": on(None),
                "Notification": on(None),
            }
        })
        .to_string()
    }

    fn ask(&self, request: &Request) -> Result<daemon::Reply> {
        daemon::call(&self.store, request)
    }

    fn state(&self, term: &str, state: &str) -> Result<()> {
        self.ask(&Request::State { term: term.to_string(), state: state.to_string() }).map(|_| ())
    }
}

fn term_of(block: &MuxBlock) -> Result<String> {
    match block.field("term").filter(|t| !t.is_empty()) {
        Some(term) => Ok(term.to_string()),
        None => bail!("this agent names no built-in terminal"),
    }
}

/// What an agent's own transcript says it is doing, by its kind, where it started and when.
type Told<'a> = &'a dyn Fn(&str, &str, f64) -> Option<&'static str>;

fn told_by_transcript(kind: &str, cwd: &str, since: f64) -> Option<&'static str> {
    agents::named(kind).ok()?.state_in(cwd, since)
}

/// What a terminal's agent is doing, from the daemon's row for it. An agent
/// that reports in is believed first, then its transcript, then how lately it wrote.
fn status_at(block: &MuxBlock, rows: &[Value], now: DateTime<Utc>, told: Told) -> Option<String> {
    let term = block.field("term")?;
    let row = rows.iter().find(|row| row.get("term").and_then(Value::as_str) == Some(term))?;
    let info: TermInfo = serde_json::from_value(row.clone()).ok()?;
    if info.exited.is_some() {
        return None;
    }
    if let Some(state) = info.state.filter(|s| !s.is_empty()) {
        return Some(state);
    }
    let began = DateTime::parse_from_rfc3339(&info.started_at).ok().map(|at| at.timestamp_millis() as f64);
    if let (Some(kind), Some(cwd), Some(began)) = (block.kind.as_deref(), info.cwd.as_deref(), began)
        && let Some(state) = told(kind, cwd, began)
    {
        return Some(state.to_string());
    }
    let wrote = info.output_at.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    let lately = wrote.is_some_and(|at| (now - at.with_timezone(&Utc)).to_std().is_ok_and(|ago| ago < QUIET_AFTER));
    Some(if lately { "working" } else { "idle" }.to_string())
}

impl Driver for Builtin {
    fn name(&self) -> &str {
        "builtin"
    }

    fn available(&self) -> bool {
        true
    }

    /// The daemon's terminals. A daemon that is not running hosts none, and
    /// asking does not start one.
    fn list(&self) -> Vec<Value> {
        if !daemon::is_running(&self.store) {
            return Vec::new();
        }
        self.ask(&Request::List).and_then(|reply| reply.field::<Vec<Value>>("terms")).unwrap_or_default()
    }

    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String> {
        status_at(block, rows, Utc::now(), &told_by_transcript)
    }

    fn open(&self, what: &Open) -> Result<MuxBlock> {
        let agent = what.agent;
        let prompt = what.prompt.filter(|p| !p.is_empty());
        let settings = agent.takes_settings().then(|| self.settings());
        let opts = ArgOpts { settings: settings.as_deref(), prompt: None };
        let mut argv = vec![agent.bin().to_string()];
        argv.extend(agent.hosted_args());
        argv.extend(match what.resume {
            Some(id) => agent.resume_args(id, &ArgOpts { prompt: what.prompt, ..opts }),
            None => agent.prompt_args(what.prompt.unwrap_or_default(), &opts),
        });
        let open = OpenTerm {
            name: what.label.to_string(),
            cwd: Some(what.cwd.to_string()),
            argv,
            shell: true,
            ..OpenTerm::default()
        };
        let info: TermInfo = self.ask(&Request::Open(open))?.field("term")?;
        // A Claude reports in through its hooks. Until the first one it is
        // working, unless it was resumed with nothing to do.
        if agent.takes_settings() {
            let quiet = what.resume.is_some() && prompt.is_none();
            self.state(&info.term, if quiet { "idle" } else { "working" })?;
        }
        let mut block = MuxBlock { agent: Some(what.name.to_string()), ..MuxBlock::default() };
        block.set_field("term", info.term);
        Ok(block)
    }

    /// Paste the prompt and press Enter, as a person at the terminal would.
    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()> {
        let term = term_of(block)?;
        let write = |bytes: &[u8]| self.ask(&Request::Write { term: term.clone(), data: encode(bytes) });
        write(format!("\x1b[200~{prompt}\x1b[201~").as_bytes())?;
        // The agent reads a paste and the Enter after it apart only when they arrive apart.
        std::thread::sleep(Duration::from_millis(150));
        write(b"\r")?;
        // Only a terminal whose agent reports in has a state to reset.
        let reports = self.list().iter().any(|row| {
            row.get("term").and_then(Value::as_str) == Some(term.as_str())
                && row.get("state").is_some_and(|s| !s.is_null())
        });
        if reports && !block.adopted {
            self.state(&term, "working")?;
        }
        Ok(())
    }

    fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool> {
        Ok(self.ask(&Request::Rename { term: term_of(block)?, name: label.to_string() }).is_ok())
    }

    /// Ask every open board to show the terminal. With no board open there is
    /// nowhere to show it.
    fn focus(&self, block: &MuxBlock) -> Result<bool> {
        let reply = self.ask(&Request::Focus { term: term_of(block)? })?;
        Ok(reply.field::<u64>("boards").unwrap_or(0) > 0)
    }

    fn close(&self, block: &MuxBlock) -> Result<bool> {
        Ok(self.ask(&Request::Close { term: term_of(block)? }).is_ok())
    }

    fn where_(&self, block: &MuxBlock) -> Result<String> {
        Ok(format!("skbd term attach {}", shown(block.field("term"))))
    }

    fn here(&self) -> Result<MuxBlock> {
        let term = std::env::var(TERM_VAR).ok().filter(|t| !t.is_empty());
        let Some(term) = term else { bail!("not inside a built-in terminal (no {TERM_VAR})") };
        let mut block = MuxBlock::default();
        block.set_field("term", term);
        Ok(block)
    }
}

/// Tell the daemon what the Claude in this terminal is doing. `input` is the
/// hook event Claude wrote to stdin. Outside a built-in terminal it does nothing.
pub fn claude_state_hook(input: &str, store: &Path, term: Option<&str>) -> Result<()> {
    tell_state(claude_state(input), store, term)
}

/// The same for the Codex in this terminal.
pub fn codex_state_hook(input: &str, store: &Path, term: Option<&str>) -> Result<()> {
    tell_state(crate::agents::codex::hook_state(input), store, term)
}

fn tell_state(state: Option<&str>, store: &Path, term: Option<&str>) -> Result<()> {
    let (Some(term), Some(state)) = (term.filter(|t| !t.is_empty()), state) else { return Ok(()) };
    // A daemon that is gone has no terminal to tell, and a hook must not fail its agent.
    if let Ok(mut client) = daemon::Client::connect(store) {
        let _ = client.request(&Request::State { term: term.to_string(), state: state.to_string() });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(term: &str) -> MuxBlock {
        let mut block = MuxBlock::default();
        block.set_field("term", term);
        block
    }

    fn row(term: &str, more: Value) -> Value {
        let mut row = json!({ "term": term, "name": "x", "cols": 80, "rows": 24, "startedAt": "2026-12-08T10:00:00Z" });
        row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        row
    }

    #[test]
    fn a_reported_state_is_the_status() {
        let now = Utc::now();
        let rows = [row("a", json!({ "state": "blocked" })), row("b", json!({ "state": "idle", "exited": 0 }))];
        assert_eq!(status_at(&block("a"), &rows, now, &|_, _, _| None).as_deref(), Some("blocked"));
        // An ended program is gone, whatever it last said.
        assert_eq!(status_at(&block("b"), &rows, now, &|_, _, _| None), None);
        assert_eq!(status_at(&block("c"), &rows, now, &|_, _, _| None), None);
        assert_eq!(status_at(&MuxBlock::default(), &rows, now, &|_, _, _| None), None);
    }

    #[test]
    fn an_agent_with_no_hooks_is_read_by_its_output() {
        let now = DateTime::parse_from_rfc3339("2026-12-08T10:00:10Z").unwrap().with_timezone(&Utc);
        let rows = [
            row("fresh", json!({ "outputAt": "2026-12-08T10:00:08Z" })),
            row("stale", json!({ "outputAt": "2026-12-08T09:59:00Z" })),
            row("silent", json!({})),
        ];
        assert_eq!(status_at(&block("fresh"), &rows, now, &|_, _, _| None).as_deref(), Some("working"));
        assert_eq!(status_at(&block("stale"), &rows, now, &|_, _, _| None).as_deref(), Some("idle"));
        assert_eq!(status_at(&block("silent"), &rows, now, &|_, _, _| None).as_deref(), Some("idle"));
    }

    #[test]
    fn a_transcript_is_believed_over_a_terminal_that_keeps_writing() {
        let now = DateTime::parse_from_rfc3339("2026-12-08T10:00:10Z").unwrap().with_timezone(&Utc);
        let rows = [row("busy", json!({ "outputAt": "2026-12-08T10:00:09Z", "cwd": "/repo" }))];
        let codex = MuxBlock { kind: Some("codex".into()), ..block("busy") };
        let told = |kind: &str, cwd: &str, _: f64| (kind == "codex" && cwd == "/repo").then_some("idle");
        assert_eq!(status_at(&codex, &rows, now, &told).as_deref(), Some("idle"));
        // A hook's word still comes first.
        let rows = [row("busy", json!({ "state": "blocked", "cwd": "/repo" }))];
        assert_eq!(status_at(&codex, &rows, now, &told).as_deref(), Some("blocked"));
    }

    #[test]
    fn the_hooks_run_this_program_with_no_state_file() {
        let builtin = Builtin { store: PathBuf::from("/s"), hook: PathBuf::from("/bin/sk bd") };
        let settings: Value = serde_json::from_str(&builtin.settings()).unwrap();
        let command = settings["hooks"]["Stop"][0]["hooks"][0]["command"].as_str().unwrap();
        assert_eq!(command, "\"/bin/sk bd\" hook claude-state");
        assert_eq!(settings["hooks"]["PreToolUse"][0]["matcher"], "*");
    }

    #[test]
    fn a_block_with_no_terminal_is_refused() {
        let builtin = Builtin::new(Path::new("/nonexistent/skbd-store"));
        assert!(builtin.close(&MuxBlock::default()).is_err());
        assert_eq!(builtin.where_(&block("term-3")).unwrap(), "skbd term attach term-3");
        // A daemon that is not running hosts nothing, and is not started to say so.
        assert!(builtin.list().is_empty());
    }
}

//! herdr: one tab per task in a workspace of the board's own.
//!
//! herdr may not be running at all, so every call reports failure instead of
//! raising it, apart from `open` and `send`, whose callers need the reason.

use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;

use super::{Driver, Open, exec, raise, shown};
use crate::agents::ArgOpts;
use skbd_config::config;
use skbd_store::model::MuxBlock;

/// How long a call may take when its caller names no limit.
const UNHURRIED: u64 = 150_000;

/// What one herdr call answered.
struct Answer {
    ok: bool,
    json: Value,
    error: Option<String>,
}

impl Answer {
    fn text(&self, pointer: &str) -> Option<&str> {
        self.json.pointer(pointer).and_then(Value::as_str).filter(|t| !t.is_empty())
    }
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The herdr driver.
pub struct Herdr {
    bin: String,
    space: String,
    /// The wait between tries to start an agent in a new pane.
    retry: Duration,
}

impl Default for Herdr {
    fn default() -> Self {
        Herdr::new()
    }
}

impl Herdr {
    /// The driver over the `herdr.bin` and `herdr.space` settings.
    pub fn new() -> Self {
        let mut herdr = Herdr::with(
            config::text("herdr.bin").unwrap_or_else(|| "herdr".to_string()),
            config::text("herdr.space").unwrap_or_else(|| "skeinboard".to_string()),
        );
        herdr.retry = Duration::from_secs(3);
        herdr
    }

    /// The driver over a named program and workspace. It does not wait
    /// between tries to start an agent.
    pub fn with(bin: impl Into<String>, space: impl Into<String>) -> Self {
        Herdr { bin: bin.into(), space: space.into(), retry: Duration::ZERO }
    }

    /// One herdr call. It answers with JSON on stdout, and reports errors as
    /// JSON on stderr with exit 1. A missing binary arrives with neither stream.
    fn run(&self, args: &[&str], timeout: u64) -> Answer {
        let ran = exec(&self.bin, args, None, Duration::from_millis(timeout));
        if ran.succeeded() {
            return Answer { ok: true, json: parse(&ran.stdout), error: None };
        }
        let json = match parse(&ran.stdout) {
            Value::Null => parse(&ran.stderr),
            json => json,
        };
        let code = match json.pointer("/error/code") {
            None | Some(Value::Null) => ran.code.unwrap_or_else(|| "herdr_failed".to_string()),
            Some(Value::String(code)) => code.clone(),
            Some(code) => code.to_string(),
        };
        Answer { ok: false, json, error: Some(code) }
    }

    fn exists(&self, target: &str) -> bool {
        !target.is_empty() && self.run(&["agent", "get", target], 10_000).ok
    }

    /// A free agent name, so forcing a second agent onto one task cannot collide.
    fn free_name(&self, base: &str) -> Result<String> {
        for n in 1..=9 {
            let name = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
            if !self.exists(&name) {
                return Ok(name);
            }
        }
        bail!("9 live agents are already named after {base}")
    }

    fn rename_tab(&self, tab_id: &str, label: &str) -> bool {
        self.run(&["tab", "rename", tab_id, label], 10_000).ok
    }

    /// The workspace the board's agents live in, made on first use.
    ///
    /// Agent tabs go here instead of wherever the board was launched from, so
    /// they do not pile up among the tabs somebody is working in by hand. A
    /// new workspace comes with one tab. It is kept, as `home`, so the
    /// workspace is still there after the last agent's tab closes.
    fn space(&self) -> Result<String> {
        let listed = self.run(&["workspace", "list"], 10_000);
        let found =
            listed.json.pointer("/result/workspaces").and_then(Value::as_array).and_then(|all| {
                all.iter().find(|w| w.get("label").and_then(Value::as_str) == Some(self.space.as_str()))
            });
        if let Some(found) = found {
            return Ok(found.get("workspace_id").and_then(Value::as_str).unwrap_or_default().to_string());
        }
        let home = config::home_dir();
        let made = self.run(
            &["workspace", "create", "--label", &self.space, "--cwd", &home.to_string_lossy(), "--no-focus"],
            20_000,
        );
        let Some(id) = made.text("/result/workspace/workspace_id").filter(|_| made.ok) else {
            bail!("herdr workspace create failed ({})", made.error.as_deref().unwrap_or("no workspace id"));
        };
        if let Some(first) = made.text("/result/tab/tab_id") {
            self.rename_tab(first, "home");
        }
        Ok(id.to_string())
    }

    /// Start the agent in a pane that exists, and hand it the prompt.
    fn start(&self, pane_id: &str, what: &Open) -> Result<String> {
        let agent = self.free_name(what.name)?;
        let kind = what.agent;
        let mut args = vec!["agent", "start", &agent, "--kind", kind.name(), "--pane", pane_id, "--timeout", "120000"];
        let resumed =
            what.resume.map(|id| kind.resume_args(id, &ArgOpts { prompt: what.prompt, ..ArgOpts::default() }));
        if let Some(resumed) = &resumed {
            args.push("--");
            args.extend(resumed.iter().map(String::as_str));
        }
        // A freshly created pane is not always at its shell prompt on the first ask.
        let mut started = self.run(&args, UNHURRIED);
        for _ in 2..=3 {
            if started.ok {
                break;
            }
            std::thread::sleep(self.retry);
            started = self.run(&args, UNHURRIED);
        }
        if !started.ok {
            bail!("herdr agent start failed in {pane_id} ({})", shown(started.error.as_deref()));
        }
        if what.resume.is_none() {
            self.paste(Some(pane_id), what.prompt.unwrap_or_default())?;
        }
        Ok(agent)
    }

    /// Hand a prompt to the agent already sitting in a pane.
    ///
    /// `pane run` submits text and Enter as one bracketed paste. `agent prompt`
    /// types the line but leaves a slash command sitting in the box, because
    /// Claude Code's completion menu takes that Enter (measured 2026-11-19).
    /// The whole prompt goes in as one argument, because extra words get dropped.
    fn paste(&self, pane_id: Option<&str>, prompt: &str) -> Result<()> {
        let sent = self.run(&["pane", "run", pane_id.unwrap_or_default(), prompt], UNHURRIED);
        if !sent.ok {
            bail!("herdr pane run failed in {} ({})", shown(pane_id), shown(sent.error.as_deref()));
        }
        Ok(())
    }

    /// The pane this process is running in, given the ids herdr put in its environment.
    fn here_in(&self, pane_id: Option<&str>, tab_id: Option<&str>) -> Result<MuxBlock> {
        let (Some(pane_id), Some(tab_id)) = (pane_id.filter(|p| !p.is_empty()), tab_id.filter(|t| !t.is_empty()))
        else {
            bail!("not inside a herdr pane (no HERDR_PANE_ID)");
        };
        let agent = self
            .list()
            .iter()
            .find(|a| a.get("pane_id").and_then(Value::as_str) == Some(pane_id))
            .and_then(|a| a.get("name").and_then(Value::as_str).map(str::to_string));
        let mut block = MuxBlock { agent: agent.filter(|a| !a.is_empty()), ..MuxBlock::default() };
        block.set_field("tabId", tab_id);
        block.set_field("paneId", pane_id);
        Ok(block)
    }
}

impl Driver for Herdr {
    fn name(&self) -> &str {
        "herdr"
    }

    /// Whether herdr answers. `HERDR_ENV` says it launched us, not that it is up.
    fn available(&self) -> bool {
        self.run(&["tab", "list"], 10_000).ok
    }

    fn list(&self) -> Vec<Value> {
        let got = self.run(&["agent", "list"], 20_000);
        match got.json.pointer("/result/agents") {
            Some(Value::Array(rows)) if got.ok => rows.clone(),
            _ => Vec::new(),
        }
    }

    /// The pane must still be this task's own agent in this tab. Ids can come
    /// round again after herdr restarts, and that tab would be somebody else's.
    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String> {
        let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
        let own = rows.iter().find(|a| {
            text(a, "pane_id").as_deref() == block.field("paneId")
                && text(a, "tab_id").as_deref() == block.field("tabId")
                && text(a, "name") == block.agent
        })?;
        text(own, "agent_status")
    }

    /// Create a tab, start the agent in it, hand it the prompt. With `resume`,
    /// the agent picks that session back up, and a prompt rides in on its
    /// command line.
    ///
    /// A failure after the tab exists closes it again, so a half-spawn leaves
    /// no empty tab for someone to find later and wonder about.
    fn open(&self, what: &Open) -> Result<MuxBlock> {
        let space = self.space()?;
        let created = self.run(
            &["tab", "create", "--workspace", &space, "--cwd", what.cwd, "--label", what.label, "--no-focus"],
            UNHURRIED,
        );
        let tab_id = created.text("/result/tab/tab_id");
        let Some(pane_id) = created.text("/result/root_pane/pane_id").filter(|_| created.ok) else {
            bail!("herdr tab create failed ({})", created.error.as_deref().unwrap_or("no pane id"));
        };
        match self.start(pane_id, what) {
            Ok(agent) => {
                let mut block = MuxBlock { agent: Some(agent), ..MuxBlock::default() };
                if let Some(tab_id) = tab_id {
                    block.set_field("tabId", tab_id);
                }
                block.set_field("paneId", pane_id);
                Ok(block)
            }
            Err(err) => {
                self.run(&["tab", "close", tab_id.unwrap_or_default()], UNHURRIED);
                Err(err)
            }
        }
    }

    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()> {
        self.paste(block.field("paneId"), prompt)
    }

    /// Relabel a tab. A tab that will not rename is not worth failing over.
    fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool> {
        Ok(self.rename_tab(block.field("tabId").unwrap_or_default(), label))
    }

    /// Switch to the agent's tab, then bring up the terminal herdr is showing in.
    fn focus(&self, block: &MuxBlock) -> Result<bool> {
        let named = block.agent.as_deref().filter(|a| !a.is_empty());
        let tab = block.field("tabId").filter(|t| !t.is_empty());
        let switched = named.is_some_and(|agent| self.run(&["agent", "focus", agent], 20_000).ok)
            || tab.is_some_and(|tab| self.run(&["tab", "focus", tab], 20_000).ok);
        if switched {
            let rows = raise::processes();
            raise::raise(&raise::on_terminal(&rows, "herdr"), &rows);
        }
        Ok(switched)
    }

    fn close(&self, block: &MuxBlock) -> Result<bool> {
        Ok(self.run(&["tab", "close", block.field("tabId").unwrap_or_default()], 20_000).ok)
    }

    /// Where a person finds this agent, for messages.
    fn where_(&self, block: &MuxBlock) -> Result<String> {
        Ok(format!("herdr tab {}", shown(block.field("tabId"))))
    }

    /// The pane this process is running in, as a block. herdr puts the ids in
    /// the environment of every pane. The agent's name is looked up, because
    /// a pane's own agent is what `status` checks a block against.
    fn here(&self) -> Result<MuxBlock> {
        let var = |name: &str| std::env::var(name).ok();
        self.here_in(var("HERDR_PANE_ID").as_deref(), var("HERDR_TAB_ID").as_deref())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::testing::{logged, script};
    use super::*;
    use crate::agents::{Adapter, Claude};

    /// A herdr whose every answer is scripted by the `case` arms given.
    fn fake(dir: &std::path::Path, arms: &str) -> Herdr {
        let log = dir.join("herdr.log");
        let body = format!(
            "echo \"$@\" >> \"{}\"\ncase \"$1 $2\" in\n{arms}\n  *) echo '{{\"result\":{{}}}}' ;;\nesac",
            log.display()
        );
        Herdr::with(script(dir, "fake-herdr", &body).to_string_lossy(), "skeinboard")
    }

    fn what<'a>(agent: &'a dyn Adapter) -> Open<'a> {
        Open { label: "l", cwd: "/w", prompt: Some("p"), name: "t-1", agent, resume: None }
    }

    #[test]
    fn a_herdr_that_is_not_there_reports_failure() {
        let herdr = Herdr::with("/nonexistent/herdr", "skeinboard");
        assert!(!herdr.available());
        assert!(herdr.list().is_empty());
        assert!(!herdr.close(&MuxBlock::default()).unwrap());
        let claude = Claude::at("/nonexistent");
        assert_eq!(herdr.open(&what(&claude)).unwrap_err().to_string(), "herdr workspace create failed (ENOENT)");
    }

    #[test]
    fn the_workspace_is_made_on_first_use_and_its_first_tab_kept_as_home() {
        let dir = tempfile::tempdir().unwrap();
        let herdr = fake(
            dir.path(),
            r#"  "workspace list") echo '{"result":{"workspaces":[{"label":"mine","workspace_id":"w0"}]}}' ;;
  "workspace create") echo '{"result":{"workspace":{"workspace_id":"w2"},"tab":{"tab_id":"w2:t1"}}}' ;;"#,
        );
        assert_eq!(herdr.space().unwrap(), "w2");
        let calls = logged(&dir.path().join("herdr.log"));
        assert!(calls[1].starts_with("workspace create --label skeinboard --cwd "));
        assert_eq!(calls[2], "tab rename w2:t1 home");
    }

    #[test]
    fn a_half_spawn_closes_its_tab_again() {
        let dir = tempfile::tempdir().unwrap();
        let herdr = fake(
            dir.path(),
            r#"  "workspace list") echo '{"result":{"workspaces":[{"label":"skeinboard","workspace_id":"w1"}]}}' ;;
  "tab create") echo '{"result":{"tab":{"tab_id":"w1:t9"},"root_pane":{"pane_id":"w1:p9"}}}' ;;
  "agent get") echo '{"error":{"code":"not_found"}}' >&2; exit 1 ;;
  "agent start") echo '{"error":{"code":"pane_busy"}}' >&2; exit 1 ;;"#,
        );
        let claude = Claude::at("/nonexistent");
        assert_eq!(
            herdr.open(&what(&claude)).unwrap_err().to_string(),
            "herdr agent start failed in w1:p9 (pane_busy)"
        );
        let calls = logged(&dir.path().join("herdr.log"));
        assert_eq!(calls.iter().filter(|l| l.starts_with("agent start")).count(), 3);
        assert_eq!(calls.last().map(String::as_str), Some("tab close w1:t9"));
    }

    #[test]
    fn a_second_agent_on_one_task_gets_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let herdr = fake(dir.path(), r#"  "agent get") [ "$3" = "t-1" ] || exit 1 ;;"#);
        assert_eq!(herdr.free_name("t-1").unwrap(), "t-1-2");
        let full = fake(dir.path(), r#"  "agent get") ;;"#);
        assert_eq!(full.free_name("t-1").unwrap_err().to_string(), "9 live agents are already named after t-1");
    }

    #[test]
    fn inside_a_herdr_pane_the_ids_come_from_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let herdr = fake(
            dir.path(),
            r#"  "agent list") echo '{"result":{"agents":[{"name":"somebody-else","pane_id":"w1:p3","tab_id":"w1:t3"}]}}' ;;"#,
        );
        let block = herdr.here_in(Some("w1:p3"), Some("w1:t3")).unwrap();
        assert_eq!(
            [block.field("paneId"), block.field("tabId"), block.agent.as_deref()],
            [Some("w1:p3"), Some("w1:t3"), Some("somebody-else")]
        );
        assert_eq!(herdr.here_in(Some("w1:p4"), Some("w1:t4")).unwrap().agent, None);
        assert_eq!(
            herdr.here_in(None, Some("w1:t3")).unwrap_err().to_string(),
            "not inside a herdr pane (no HERDR_PANE_ID)"
        );
        assert_eq!(herdr.where_(&block).unwrap(), "herdr tab w1:t3");
    }

    #[test]
    fn a_prompt_goes_in_as_one_argument() {
        let dir = tempfile::tempdir().unwrap();
        let herdr = fake(dir.path(), r#"  "pane run") echo "$#" >> "$0.argc" ;;"#);
        let mut block = MuxBlock::default();
        block.set_field("paneId", "w1:p1");
        herdr.send(&block, "/review  two words").unwrap();
        assert_eq!(logged(&dir.path().join("fake-herdr.argc")), ["4"]);
        let refusing = fake(dir.path(), r#"  "pane run") echo '{"error":{"code":"no_pane"}}'; exit 1 ;;"#);
        assert_eq!(refusing.send(&block, "p").unwrap_err().to_string(), "herdr pane run failed in w1:p1 (no_pane)");
    }
}

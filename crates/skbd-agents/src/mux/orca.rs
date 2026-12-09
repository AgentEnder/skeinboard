//! Orca: one terminal agent per task in the Orca app or a headless `orca serve`.
//!
//! Orca works on registered projects, so a checkout it has not seen is added
//! first. Orca titles the tab from the conversation, so a label is not forced
//! onto it.
//!
//! Orca hands out new terminal handles and new pane ids when its runtime
//! restarts, as it does on an update. So an agent is found again by its
//! handle, then by its pane, then by being the one terminal in the directory
//! it was started in. Orca keeps an agent's row after its terminal is gone,
//! so a row alone does not mean the agent is there. It also restores a
//! terminal after a restart without the agent that ran in it, so a terminal
//! alone does not either.
//!
//! [`Driver::list`] returns one row, `{agents, terminals}`.

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};

use super::{Driver, Open, Ran, exec, raise, shown};
use crate::agents::ArgOpts;
use skbd_config::config;
use skbd_store::model::MuxBlock;
use skbd_store::store;

const BUNDLED: &str = "/Applications/Orca.app/Contents/Resources/bin/orca";

/// How long a new agent may go without reporting in.
const STARTING: i64 = 3 * 60 * 1000;

static PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w@%+=:,./-]+$").unwrap());
static APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?\.app)/").unwrap());

/// The JSON in what a command printed, with any prose around it ignored.
fn json_in(text: &str) -> Option<Value> {
    let all = text.trim();
    let inner = all.find('{').zip(all.rfind('}')).filter(|(from, to)| from <= to).map(|(from, to)| &all[from..=to]);
    [Some(all), inner]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .find_map(|part| serde_json::from_str::<Value>(part).ok())
        .filter(|json| !json.is_null())
}

/// What one run of the orca CLI amounted to.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub json: Option<Value>,
    pub error: Option<String>,
}

impl Outcome {
    fn at(&self, pointer: &str) -> Option<&Value> {
        self.json.as_ref()?.pointer(pointer).filter(|v| !v.is_null())
    }
}

fn first_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// A JSON value as a message shows it.
fn said(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

/// Judge one run of the orca CLI.
///
/// The exit status decides, and JSON saying `ok: false` does. Unreadable
/// output from a run that exited cleanly is still a success, because the
/// thing was done. A failure always says something a person can act on,
/// which is orca's own error, or the receipt of a send it did not accept, or
/// what it printed.
pub fn outcome(stdout: &str, stderr: &str, status: Option<i32>, code: Option<&str>) -> Outcome {
    let json = json_in(stdout).or_else(|| json_in(stderr));
    let code = code.filter(|c| !c.is_empty());
    let field = |pointer: &str| json.as_ref().and_then(|j| j.pointer(pointer)).filter(|v| !v.is_null());
    if status == Some(0) && code.is_none() && field("/ok") != Some(&Value::Bool(false)) {
        return Outcome { ok: true, json, error: None };
    }
    let refused = field("/result/send")
        .filter(|send| send.get("accepted") == Some(&Value::Bool(false)))
        .map(|send| format!("the terminal did not accept the input: {}", first_chars(&send.to_string(), 240)));
    let printed = || {
        let text = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        first_chars(text.split('\n').next().unwrap_or_default(), 240)
    };
    let error = field("/error/message")
        .or_else(|| field("/error/code"))
        .or_else(|| field("/error").filter(|e| e.is_string()))
        .map(said)
        .or(refused)
        .or_else(|| code.map(str::to_string))
        .unwrap_or_else(printed);
    let exit = || format!("exit {}", status.map_or_else(|| "null".to_string(), |s| s.to_string()));
    Outcome { ok: false, json, error: Some(if error.is_empty() { exit() } else { error }) }
}

fn pane_of(terminal: &Value) -> String {
    let part = |key: &str| terminal.get(key).map_or_else(|| "undefined".to_string(), said);
    format!("{}:{}", part("tabId"), part("leafId"))
}

fn rows_of<'a>(rows: &'a [Value], key: &str) -> &'a [Value] {
    rows.first().and_then(|r| r.get(key)).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

/// The live terminal a block points at, or `None` when it is gone. `rows` is
/// what [`Driver::list`] returned.
pub fn locate<'a>(block: &MuxBlock, rows: &'a [Value]) -> Option<&'a Value> {
    let live = rows_of(rows, "terminals");
    let known = live
        .iter()
        .find(|t| text(t, "handle") == block.field("terminal"))
        .or_else(|| live.iter().find(|t| Some(pane_of(t).as_str()) == block.field("paneKey")));
    let cwd = block.cwd.as_deref().filter(|c| !c.is_empty());
    if known.is_some() || cwd.is_none() {
        return known;
    }
    let mut there = live.iter().filter(|t| text(t, "worktreePath") == cwd);
    there.next().filter(|_| there.next().is_none())
}

/// Orca's words for what an agent is doing, as the board's three.
fn state_of(state: &str) -> &str {
    match state {
        "waiting" | "blocked" => "blocked",
        "done" => "idle",
        other => other,
    }
}

/// One word of a shell command line.
fn quoted(word: &str) -> String {
    if PLAIN.is_match(word) { word.to_string() } else { format!("'{}'", word.replace('\'', "'\\''")) }
}

/// The Orca driver.
pub struct Orca {
    bin: String,
}

impl Default for Orca {
    fn default() -> Self {
        Orca::new()
    }
}

impl Orca {
    /// The driver over the `orca.bin` setting. Unset looks in Orca.app, then on PATH.
    pub fn new() -> Self {
        let bundled = || if std::path::Path::new(BUNDLED).exists() { BUNDLED } else { "orca" };
        Orca::with(config::text("orca.bin").unwrap_or_else(|| bundled().to_string()))
    }

    /// The driver over a named program.
    pub fn with(bin: impl Into<String>) -> Self {
        Orca { bin: bin.into() }
    }

    fn run(&self, args: &[&str], timeout: u64) -> Outcome {
        let mut all = args.to_vec();
        all.push("--json");
        let Ran { stdout, stderr, status, code } = exec(&self.bin, &all, None, Duration::from_millis(timeout));
        outcome(&stdout, &stderr, status, code.as_deref())
    }

    /// Open agents and live terminals. An agent has no row until it first reports in.
    fn listed(&self) -> Value {
        let rows = |noun: &str, key: &str| match self.run(&[noun, "list"], 20_000).at(&format!("/result/{key}")) {
            Some(Value::Array(rows)) => rows.clone(),
            _ => Vec::new(),
        };
        json!({ "agents": rows("agent", "agents"), "terminals": rows("terminal", "terminals") })
    }

    /// The handle to use for a block right now. A stale one is tried as it
    /// is, so Orca's own error is what is reported.
    fn handle_of(&self, block: &MuxBlock) -> String {
        let rows = [self.listed()];
        let found = locate(block, &rows).and_then(|t| text(t, "handle"));
        found.or(block.field("terminal")).unwrap_or_default().to_string()
    }

    /// Make sure the agent's workspace is in Orca's sidebar.
    ///
    /// Orca hides worktrees it did not create unless their project says to
    /// show them, and the board makes its own. An agent in a hidden one runs
    /// with no tab anywhere, so the project is switched to showing them.
    fn reveal(&self, worktree_id: Option<&str>, cwd: &str) {
        let repo_id = worktree_id.unwrap_or_default().split("::").next().unwrap_or_default();
        let listed = self.run(&["repo", "list"], 20_000);
        let repos = listed.at("/result/repos").and_then(Value::as_array);
        let Some(repo) = repos.and_then(|all| all.iter().find(|r| text(r, "id") == Some(repo_id))) else { return };
        if text(repo, "path") == Some(cwd) || text(repo, "externalWorktreeVisibility") == Some("show") {
            return;
        }
        self.run(
            &["repo", "set", "--repo", &format!("id:{repo_id}"), "--external-worktree-visibility", "show"],
            20_000,
        );
    }

    /// The Orca terminal this process is running in, given the pane Orca put
    /// in its environment.
    fn here_in(&self, pane_key: Option<&str>) -> Result<MuxBlock> {
        let Some(pane_key) = pane_key.filter(|p| !p.is_empty()) else {
            bail!("not inside an Orca terminal (no ORCA_AGENT_PANE)");
        };
        let rows = [self.listed()];
        let Some(own) = rows_of(&rows, "terminals").iter().find(|t| pane_of(t) == pane_key) else {
            bail!("orca does not list a terminal for this pane ({pane_key})");
        };
        let cwd = text(own, "worktreePath").filter(|c| !c.is_empty()).map(str::to_string);
        let mut block = MuxBlock { cwd, ..MuxBlock::default() };
        block.extra.insert("terminal".to_string(), own.get("handle").cloned().unwrap_or(Value::Null));
        block.set_field("paneKey", pane_key);
        Ok(block)
    }
}

impl Driver for Orca {
    fn name(&self) -> &str {
        "orca"
    }

    fn available(&self) -> bool {
        self.run(&["status"], 10_000).at("/result/runtime/reachable") == Some(&Value::Bool(true))
    }

    fn list(&self) -> Vec<Value> {
        vec![self.listed()]
    }

    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String> {
        let pane = pane_of(locate(block, rows)?);
        if let Some(own) = rows_of(rows, "agents").iter().find(|a| text(a, "paneKey") == Some(pane.as_str())) {
            return Some(text(own, "state").filter(|s| !s.is_empty()).map_or("idle", state_of).to_string());
        }
        // An agent has no row until it first reports in, which takes seconds.
        // A terminal still without one after that is a bare shell, because
        // Orca restores its tabs after a restart and the agent that was in
        // one does not come back.
        let opened = store::time(block.started_at.as_deref());
        (opened != 0 && chrono::Utc::now().timestamp_millis() - opened < STARTING).then(|| "working".to_string())
    }

    /// Start an agent with the prompt. With `resume`, a terminal is opened on
    /// the agent's own resume command instead, because an agent launch passes
    /// it no arguments. A prompt given with it is the first thing the session
    /// is told.
    fn open(&self, what: &Open) -> Result<MuxBlock> {
        let (cwd, agent) = (what.cwd, what.agent);
        let at = format!("path:{cwd}");
        let command = what.resume.map(|id| {
            let mut argv = vec![agent.bin().to_string()];
            argv.extend(agent.resume_args(id, &ArgOpts { prompt: what.prompt, ..ArgOpts::default() }));
            argv.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
        });
        let launch = || match &command {
            Some(command) => self
                .run(&["terminal", "create", "--worktree", &at, "--title", what.label, "--command", command], 120_000),
            None => {
                let prompt = what.prompt.unwrap_or_default();
                let agent = ["agent", "launch", "--agent", agent.name()];
                self.run(
                    &[&agent[..], &["--worktree", &at, "--surface", "terminal", "--prompt", prompt]].concat(),
                    120_000,
                )
            }
        };
        let mut made = launch();
        if !made.ok {
            // An unknown path is usually a project Orca has not been told about.
            self.run(&["repo", "add", "--path", cwd], 30_000);
            made = launch();
        }
        if !made.ok {
            let verb = if command.is_some() { "terminal create" } else { "agent launch" };
            bail!("orca {verb} failed ({})", shown(made.error.as_deref()));
        }
        let named = made.at("/result/outcome").or_else(|| made.at("/result/terminal"));
        let field = |key: &str| named.and_then(|n| n.get(key)).filter(|v| !v.is_null());
        let Some(handle) = field("handle").filter(|h| h.as_str() != Some("")) else {
            bail!("orca started the agent but named no terminal for it");
        };
        let worktree = made.at("/result/worktreeId").or_else(|| field("worktreeId")).and_then(Value::as_str);
        self.reveal(worktree, cwd);
        let mut block =
            MuxBlock { agent: Some(what.label.to_string()), cwd: Some(cwd.to_string()), ..MuxBlock::default() };
        block.extra.insert("terminal".to_string(), handle.clone());
        block.extra.insert("paneKey".to_string(), field("paneKey").cloned().unwrap_or(Value::Null));
        Ok(block)
    }

    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()> {
        let handle = self.handle_of(block);
        let sent = self.run(&["terminal", "send", "--terminal", &handle, "--text", prompt, "--enter"], 120_000);
        if !sent.ok {
            bail!("orca could not send to {handle} ({})", shown(sent.error.as_deref()));
        }
        Ok(())
    }

    fn rename(&self, _block: &MuxBlock, _label: &str) -> Result<bool> {
        Ok(true)
    }

    /// Switch to the agent's tab, then bring Orca's window up.
    fn focus(&self, block: &MuxBlock) -> Result<bool> {
        let switched = self.run(&["terminal", "switch", "--terminal", &self.handle_of(block)], 20_000).ok;
        if switched {
            let app = APP.captures(&self.bin).map(|m| m[1].to_string());
            raise::activate(Some(app.as_deref().unwrap_or("Orca")));
        }
        Ok(switched)
    }

    /// Close the agent's tab. A tab that is already gone leaves the process,
    /// which is ended on its own.
    fn close(&self, block: &MuxBlock) -> Result<bool> {
        let handle = self.handle_of(block);
        let at = ["terminal", "close", "--terminal", &handle];
        Ok(self.run(&[&at[..], &["--tab"]].concat(), 20_000).ok || self.run(&at, 20_000).ok)
    }

    fn where_(&self, block: &MuxBlock) -> Result<String> {
        Ok(format!("Orca terminal {}", shown(block.field("terminal"))))
    }

    /// The Orca terminal this process is running in, as a block.
    fn here(&self) -> Result<MuxBlock> {
        self.here_in(std::env::var("ORCA_AGENT_PANE").ok().as_deref())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::testing::{logged, script};
    use super::*;
    use crate::agents::Claude;

    fn orca() -> Orca {
        Orca::with("/nonexistent/orca")
    }

    fn block() -> MuxBlock {
        let mut block = MuxBlock { driver: Some("orca".to_string()), ..MuxBlock::default() };
        block.set_field("terminal", "term_1");
        block.set_field("paneKey", "tab:leaf");
        block
    }

    fn in_dir(cwd: &str) -> MuxBlock {
        MuxBlock { cwd: Some(cwd.to_string()), ..block() }
    }

    fn started(at: &str) -> MuxBlock {
        MuxBlock { started_at: Some(at.to_string()), ..block() }
    }

    fn rows(state: Option<&str>, live: bool) -> Vec<Value> {
        let agents: Vec<Value> = state.map(|s| json!({ "paneKey": "tab:leaf", "state": s })).into_iter().collect();
        let terminals =
            if live { vec![json!({ "handle": "term_1", "tabId": "tab", "leafId": "leaf" })] } else { vec![] };
        vec![json!({ "agents": agents, "terminals": terminals })]
    }

    fn sent() -> String {
        json!({ "ok": true, "result": { "send": { "accepted": true, "handle": "term_1" } } }).to_string()
    }

    #[test]
    fn a_clean_run_is_a_success() {
        assert!(outcome(&sent(), "", Some(0), None).ok);
    }

    #[test]
    fn and_so_is_one_with_prose_around_its_json() {
        assert!(outcome(&format!("notice\n{}\n", sent()), "", Some(0), None).ok);
        let got = outcome(&format!("notice\n{}", sent()), "", Some(0), None);
        assert_eq!(got.at("/result/send/handle"), Some(&json!("term_1")));
    }

    #[test]
    fn a_clean_exit_that_printed_no_json_still_did_the_thing() {
        assert!(outcome("sent", "", Some(0), None).ok);
    }

    #[test]
    fn orcas_own_error_is_what_is_reported() {
        let out =
            json!({ "ok": false, "error": { "code": "terminal_handle_stale", "message": "the handle is stale" } });
        assert_eq!(outcome(&out.to_string(), "", Some(1), None).error.as_deref(), Some("the handle is stale"));
        let coded = json!({ "ok": false, "error": { "code": "terminal_handle_stale" } });
        assert_eq!(outcome(&coded.to_string(), "", Some(0), None).error.as_deref(), Some("terminal_handle_stale"));
        assert_eq!(outcome("{\"error\":\"no runtime\"}", "", Some(1), None).error.as_deref(), Some("no runtime"));
    }

    #[test]
    fn a_send_orca_did_not_accept_says_so_with_its_receipt() {
        let out =
            json!({ "ok": true, "result": { "send": { "accepted": false, "handle": "term_1", "reason": "busy" } } });
        let refused = outcome(&out.to_string(), "", Some(1), None);
        let error = refused.error.unwrap_or_default();
        assert!(!refused.ok);
        assert!(error.starts_with("the terminal did not accept the input: "));
        assert!(error.contains("\"reason\":\"busy\""));
    }

    #[test]
    fn a_run_that_timed_out_says_that() {
        assert_eq!(outcome("", "", None, Some("ETIMEDOUT")).error.as_deref(), Some("ETIMEDOUT"));
    }

    #[test]
    fn a_failure_with_only_prose_reports_the_prose() {
        let got = outcome("", "orca: cannot reach the app\nmore", Some(1), None);
        assert_eq!(got.error.as_deref(), Some("orca: cannot reach the app"));
    }

    #[test]
    fn and_one_that_said_nothing_gives_its_exit_status() {
        assert_eq!(outcome("", "", Some(3), None).error.as_deref(), Some("exit 3"));
    }

    #[test]
    fn orca_waiting_on_you_is_blocked() {
        assert_eq!(orca().status(&block(), &rows(Some("waiting"), true)).as_deref(), Some("blocked"));
    }

    #[test]
    fn orca_done_is_idle() {
        assert_eq!(orca().status(&block(), &rows(Some("done"), true)).as_deref(), Some("idle"));
    }

    #[test]
    fn an_agent_that_has_not_reported_yet_is_working() {
        assert_eq!(orca().status(&started(&store::now()), &rows(None, true)).as_deref(), Some("working"));
    }

    #[test]
    fn a_terminal_with_no_agent_long_after_it_opened_is_a_bare_shell() {
        assert_eq!(orca().status(&started("2026-01-01T00:00:00Z"), &rows(None, true)), None);
    }

    #[test]
    fn so_is_one_that_never_said_when_it_opened() {
        assert_eq!(orca().status(&block(), &rows(None, true)), None);
    }

    #[test]
    fn and_one_with_no_terminal_left_is_gone() {
        assert_eq!(orca().status(&block(), &rows(None, false)), None);
    }

    #[test]
    fn a_row_orca_kept_for_a_terminal_that_is_gone_is_not_a_live_agent() {
        assert_eq!(orca().status(&block(), &rows(Some("done"), false)), None);
    }

    // After Orca restarts, the same pane has a new handle, or a new handle and a new pane.
    fn term(over: Value) -> Value {
        let mut term = json!({ "handle": "term_9", "tabId": "tab", "leafId": "leaf", "worktreePath": "/w/a" });
        if let (Some(term), Value::Object(over)) = (term.as_object_mut(), over) {
            term.extend(over);
        }
        term
    }

    fn listed(terminals: Vec<Value>, agents: Vec<Value>) -> Vec<Value> {
        vec![json!({ "agents": agents, "terminals": terminals })]
    }

    fn moved() -> Value {
        term(json!({ "tabId": "tab2", "leafId": "leaf2" }))
    }

    fn handle(found: Option<&Value>) -> Option<&str> {
        found.and_then(|t| text(t, "handle"))
    }

    #[test]
    fn a_reissued_handle_is_found_by_its_pane() {
        assert_eq!(handle(locate(&block(), &listed(vec![term(json!({}))], vec![]))), Some("term_9"));
    }

    #[test]
    fn a_reissued_pane_is_found_by_the_one_terminal_in_its_directory() {
        assert_eq!(handle(locate(&in_dir("/w/a"), &listed(vec![moved()], vec![]))), Some("term_9"));
    }

    #[test]
    fn two_terminals_there_are_not_guessed_between() {
        let two = listed(vec![moved(), term(json!({ "handle": "term_8", "tabId": "t3" }))], vec![]);
        assert_eq!(locate(&in_dir("/w/a"), &two), None);
    }

    #[test]
    fn a_block_that_never_recorded_its_directory_is_not_guessed_at() {
        assert_eq!(locate(&block(), &listed(vec![moved()], vec![])), None);
    }

    #[test]
    fn its_state_is_read_from_the_pane_it_has_now() {
        let now = listed(vec![moved()], vec![json!({ "paneKey": "tab2:leaf2", "state": "waiting" })]);
        assert_eq!(orca().status(&in_dir("/w/a"), &now).as_deref(), Some("blocked"));
    }

    #[test]
    fn a_word_with_a_quote_in_it_is_one_word_of_a_command_line() {
        assert_eq!(quoted("--resume"), "--resume");
        assert_eq!(quoted("it's two words"), r"'it'\''s two words'");
        assert_eq!(quoted(""), "''");
    }

    /// An orca whose answers are scripted by the `case` arms given.
    fn fake(dir: &std::path::Path, arms: &str) -> Orca {
        let log = dir.join("orca.log");
        let body = format!(
            "echo \"$@\" >> \"{}\"\ncase \"$1 $2\" in\n{arms}\n  *) echo '{{\"ok\":true,\"result\":{{}}}}' ;;\nesac",
            log.display()
        );
        Orca::with(script(dir, "fake-orca", &body).to_string_lossy())
    }

    const LISTS: &str = r#"  "terminal list") echo '{"ok":true,"result":{"terminals":[{"handle":"term_9","tabId":"tab","leafId":"leaf","worktreePath":"/w/a"}]}}' ;;
  "agent list") echo '{"ok":true,"result":{"agents":[{"paneKey":"tab:leaf","state":"working"}]}}' ;;
  "repo list") echo '{"ok":true,"result":{"repos":[{"id":"r1","path":"/w"}]}}' ;;"#;

    #[test]
    fn a_checkout_orca_has_not_seen_is_added_and_its_worktrees_shown() {
        let dir = tempfile::tempdir().unwrap();
        let arms = format!(
            r#"{LISTS}
  "agent launch") if [ -e "$0.added" ]; then echo '{{"ok":true,"result":{{"worktreeId":"r1::/w/a","outcome":{{"handle":"term_9","paneKey":"tab:leaf"}}}}}}'; else echo '{{"ok":false,"error":{{"message":"unknown worktree"}}}}'; exit 1; fi ;;
  "repo add") touch "$0.added"; echo '{{"ok":true}}' ;;"#
        );
        let orca = fake(dir.path(), &arms);
        let claude = Claude::at("/nonexistent");
        let made = orca.open(&Open {
            label: "fix it",
            cwd: "/w/a",
            prompt: Some("the brief"),
            name: "t-1",
            agent: &claude,
            resume: None,
        });
        let made = made.unwrap();
        assert_eq!(
            [made.field("terminal"), made.field("paneKey"), made.agent.as_deref(), made.cwd.as_deref()],
            [Some("term_9"), Some("tab:leaf"), Some("fix it"), Some("/w/a")]
        );
        let calls = logged(&dir.path().join("orca.log"));
        let launch = "agent launch --agent claude --worktree path:/w/a --surface terminal --prompt the brief --json";
        assert_eq!(calls[..3], [launch, "repo add --path /w/a --json", launch]);
        assert_eq!(
            calls.last().map(String::as_str),
            Some("repo set --repo id:r1 --external-worktree-visibility show --json")
        );

        // The agent is found again by its pane, under the handle it has now.
        assert_eq!(orca.status(&made, &orca.list()).as_deref(), Some("working"));
        assert!(orca.close(&block()).unwrap());
        assert_eq!(
            logged(&dir.path().join("orca.log")).last().unwrap(),
            "terminal close --terminal term_9 --tab --json"
        );
    }

    #[test]
    fn a_resume_opens_a_terminal_on_the_agents_own_command() {
        let dir = tempfile::tempdir().unwrap();
        let arms = format!(
            "{LISTS}\n  \"terminal create\") echo '{{\"ok\":true,\"result\":{{\"terminal\":{{\"handle\":\"term_5\"}}}}}}' ;;"
        );
        let orca = fake(dir.path(), &arms);
        let claude = Claude::at("/nonexistent");
        let sid = "11111111-2222-4333-8444-555555555555";
        let what = Open {
            label: "l",
            cwd: "/w",
            prompt: Some("go on, it's time"),
            name: "t-1",
            agent: &claude,
            resume: Some(sid),
        };
        let made = orca.open(&what).unwrap();
        assert_eq!((made.field("terminal"), made.extra.get("paneKey")), (Some("term_5"), Some(&Value::Null)));
        let create = format!(
            "terminal create --worktree path:/w --title l --command claude --resume {sid} 'go on, it'\\''s time' --json"
        );
        assert_eq!(logged(&dir.path().join("orca.log"))[0], create);
    }

    #[test]
    fn a_failure_names_what_orca_said() {
        let dir = tempfile::tempdir().unwrap();
        let orca = fake(
            dir.path(),
            r#"  "terminal send") echo '{"ok":false,"error":{"message":"the handle is stale"}}'; exit 1 ;;
  "agent launch") echo '{"ok":true,"result":{}}' ;;"#,
        );
        assert_eq!(
            orca.send(&block(), "p").unwrap_err().to_string(),
            "orca could not send to term_1 (the handle is stale)"
        );
        let claude = Claude::at("/nonexistent");
        let what = Open { label: "l", cwd: "/w", prompt: Some("p"), name: "t-1", agent: &claude, resume: None };
        assert_eq!(orca.open(&what).unwrap_err().to_string(), "orca started the agent but named no terminal for it");
        let gone = Orca::with("/nonexistent/orca");
        assert_eq!(gone.open(&what).unwrap_err().to_string(), "orca agent launch failed (ENOENT)");
        assert!(!gone.available());
        assert_eq!(gone.where_(&block()).unwrap(), "Orca terminal term_1");
        assert_eq!(gone.here_in(None).unwrap_err().to_string(), "not inside an Orca terminal (no ORCA_AGENT_PANE)");
    }

    #[test]
    fn inside_an_orca_terminal_the_pane_comes_from_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let orca = fake(dir.path(), LISTS);
        let here = orca.here_in(Some("tab:leaf")).unwrap();
        assert_eq!(
            [here.field("terminal"), here.field("paneKey"), here.cwd.as_deref()],
            [Some("term_9"), Some("tab:leaf"), Some("/w/a")]
        );
        let err = orca.here_in(Some("tab:other")).unwrap_err().to_string();
        assert_eq!(err, "orca does not list a terminal for this pane (tab:other)");
    }
}

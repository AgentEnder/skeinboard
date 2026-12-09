//! tmux: one detached session per task, on a server of the board's own.
//!
//! Nothing is on screen until somebody attaches. tmux cannot tell what an
//! agent is doing, so each Claude is started with hooks that write its state
//! to a file, and that file is what `status` reads. The hook is this program
//! run as `skbd hook claude-state <state file>`, which is [`claude_state_hook`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use super::{Driver, Open, exec, raise, shown};
use crate::agents::ArgOpts;
use skbd_config::config;
use skbd_daemon_client::daemon::skbd_bin;
use skbd_store::model::MuxBlock;

/// The arguments that make this program the state hook.
pub const HOOK_ARGS: &[&str] = &["hook", "claude-state"];

/// What one tmux call answered.
struct Answer {
    ok: bool,
    out: String,
    error: Option<String>,
}

/// The tmux driver.
pub struct Tmux {
    bin: String,
    socket: String,
    state_dir: PathBuf,
    /// The program Claude runs as its state hook.
    hook: PathBuf,
    /// How long a new session is given to die before it counts as started.
    settle: Duration,
}

impl Tmux {
    /// The driver over the `tmux.bin` and `tmux.socket` settings, keeping
    /// agent state under `<store>/mux/tmux`.
    pub fn new(store_dir: &Path) -> Self {
        let mut tmux = Tmux::with(
            config::text("tmux.bin").unwrap_or_else(|| "tmux".to_string()),
            config::text("tmux.socket").unwrap_or_else(|| "skeinboard".to_string()),
            store_dir,
        );
        tmux.settle = Duration::from_millis(2500);
        tmux
    }

    /// The driver over a named program and server. It does not wait to see
    /// whether a new session survives.
    pub fn with(bin: impl Into<String>, socket: impl Into<String>, store_dir: &Path) -> Self {
        Tmux {
            bin: bin.into(),
            socket: socket.into(),
            state_dir: store_dir.join("mux").join("tmux"),
            hook: skbd_bin(),
            settle: Duration::ZERO,
        }
    }

    fn state_file(&self, session: &str) -> PathBuf {
        self.state_dir.join(format!("{session}.state"))
    }

    fn attach_file(&self, session: &str) -> PathBuf {
        self.state_dir.join(format!("attach-{session}.command"))
    }

    /// One tmux call, on the board's own server unless a block names another.
    fn run(&self, args: &[&str], input: Option<&str>, block: Option<&MuxBlock>) -> Answer {
        let mut all = match block.and_then(|b| b.field("socket")).filter(|s| !s.is_empty()) {
            Some(socket) => vec!["-S", socket],
            None => vec!["-L", self.socket.as_str()],
        };
        all.extend(args);
        let ran = exec(&self.bin, &all, input, Duration::from_secs(20));
        if ran.succeeded() {
            return Answer { ok: true, out: ran.stdout, error: None };
        }
        let said =
            if ran.stderr.is_empty() { ran.code.unwrap_or_else(|| "tmux_failed".to_string()) } else { ran.stderr };
        Answer { ok: false, out: String::new(), error: Some(said.trim().to_string()) }
    }

    fn sessions(&self) -> Vec<String> {
        let got = self.run(&["list-sessions", "-F", "#{session_name}"], None, None);
        got.out.split('\n').filter(|s| got.ok && !s.is_empty()).map(str::to_string).collect()
    }

    /// The hooks that keep the state file current, as `claude --settings` takes them.
    pub fn settings_for(&self, session: &str) -> String {
        let quoted = |text: &str| Value::String(text.to_string()).to_string();
        let command = format!(
            "{} {} {}",
            quoted(&self.hook.to_string_lossy()),
            HOOK_ARGS.join(" "),
            quoted(&self.state_file(session).to_string_lossy())
        );
        let hook = json!({ "type": "command", "command": command });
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
                "SessionEnd": on(None),
            },
        })
        .to_string()
    }

    fn where_is(&self, block: &MuxBlock) -> String {
        let server = match block.field("socket").filter(|s| !s.is_empty()) {
            Some(socket) => format!("-S {socket}"),
            None => format!("-L {}", self.socket),
        };
        format!("tmux {server} attach -t {}", shown(block.field("session")))
    }

    /// The session this process is running in, given what tmux put in `TMUX`.
    fn here_in(&self, tmux: Option<&str>) -> Result<MuxBlock> {
        let socket = tmux.unwrap_or_default().split(',').next().unwrap_or_default();
        if socket.is_empty() {
            bail!("not inside a tmux pane (no TMUX)");
        }
        let mut block = MuxBlock::default();
        block.set_field("socket", socket);
        let named = self.run(&["display-message", "-p", "#{session_name}"], None, Some(&block));
        let session = named.out.trim();
        if !named.ok || session.is_empty() {
            bail!("tmux would not name this session ({})", shown(named.error.as_deref()));
        }
        let mut here = MuxBlock::default();
        here.set_field("session", session);
        here.set_field("socket", socket);
        Ok(here)
    }
}

fn session_of(block: &MuxBlock) -> &str {
    block.field("session").unwrap_or_default()
}

fn forget(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

impl Driver for Tmux {
    fn name(&self) -> &str {
        "tmux"
    }

    fn available(&self) -> bool {
        self.run(&["-V"], None, None).ok
    }

    /// The names of the live sessions. No server running means none.
    fn list(&self) -> Vec<Value> {
        self.sessions().into_iter().map(Value::String).collect()
    }

    fn status(&self, block: &MuxBlock, rows: &[Value]) -> Option<String> {
        let session = block.field("session");
        // A session on somebody's own server is asked for by name.
        let alive = if block.field("socket").is_some_and(|s| !s.is_empty()) {
            self.run(&["has-session", "-t", session.unwrap_or_default()], None, Some(block)).ok
        } else {
            rows.iter().any(|row| row.as_str().is_some() && row.as_str() == session)
        };
        if !alive {
            return None;
        }
        let state = std::fs::read_to_string(self.state_file(session.unwrap_or_default())).unwrap_or_default();
        Some(if state.trim().is_empty() { "idle".to_string() } else { state.trim().to_string() })
    }

    /// Start the agent in a new detached session with the prompt as its first
    /// message, or resuming the session named by `resume`, which is told the
    /// prompt when there is one.
    ///
    /// It goes through a login shell so the agent is found the way it is in a
    /// terminal. The session ends when the agent does, which is what "gone" means.
    fn open(&self, what: &Open) -> Result<MuxBlock> {
        let (name, agent) = (what.name, what.agent);
        let prompt = what.prompt.filter(|p| !p.is_empty());
        let live = self.sessions();
        let free =
            (1..=9).map(|n| if n == 1 { name.to_string() } else { format!("{name}-{n}") }).find(|s| !live.contains(s));
        let Some(session) = free else { bail!("9 live tmux sessions are already named after {name}") };
        std::fs::create_dir_all(&self.state_dir)?;
        // An agent with no hooks never reports in, so it reads as working for as long as it lives.
        let quiet = what.resume.is_some() && prompt.is_none() && agent.takes_settings();
        std::fs::write(self.state_file(&session), if quiet { "idle" } else { "working" })?;
        let settings = agent.takes_settings().then(|| self.settings_for(&session));
        let opts = ArgOpts { settings: settings.as_deref(), prompt: None };
        let mut argv = vec![agent.bin().to_string()];
        argv.extend(match what.resume {
            Some(id) => agent.resume_args(id, &ArgOpts { prompt: what.prompt, ..opts }),
            None => agent.prompt_args(what.prompt.unwrap_or_default(), &opts),
        });
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
        let mut args =
            vec!["new-session", "-d", "-s", &session, "-n", what.label, "-c", what.cwd, "-x", "220", "-y", "55"];
        args.extend([shell.as_str(), "-lic", "exec \"$@\"", "skeinboard"]);
        args.extend(argv.iter().map(String::as_str));
        let made = self.run(&args, None, None);
        if !made.ok {
            bail!("tmux new-session failed ({})", shown(made.error.as_deref()));
        }
        // A Claude that cannot start takes its session with it straight away.
        std::thread::sleep(self.settle);
        if !self.sessions().contains(&session) {
            forget(&self.state_file(&session))?;
            bail!("{} exited as soon as it started in {}", agent.name(), what.cwd);
        }
        let mut block = MuxBlock { agent: Some(session.clone()), ..MuxBlock::default() };
        block.set_field("session", session);
        Ok(block)
    }

    /// Paste the prompt as one bracketed paste, then submit it.
    fn send(&self, block: &MuxBlock, prompt: &str) -> Result<()> {
        let session = session_of(block);
        let sent = self.run(&["load-buffer", "-"], Some(prompt), Some(block)).ok
            && self.run(&["paste-buffer", "-p", "-d", "-t", session], None, Some(block)).ok
            && self.run(&["send-keys", "-t", session, "Enter"], None, Some(block)).ok;
        if !sent {
            bail!("tmux could not send to {}", shown(block.field("session")));
        }
        // An adopted session has no hooks to reset the state, so it stays idle.
        if block.adopted {
            return Ok(());
        }
        std::fs::create_dir_all(&self.state_dir)?;
        std::fs::write(self.state_file(session), "working")?;
        Ok(())
    }

    fn rename(&self, block: &MuxBlock, label: &str) -> Result<bool> {
        Ok(self.run(&["rename-window", "-t", session_of(block), label], None, Some(block)).ok)
    }

    /// Bring a person to the session. With nobody attached there is no window
    /// to raise, so this opens a terminal attached to it. `where_` is the same
    /// command, to run by hand.
    fn focus(&self, block: &MuxBlock) -> Result<bool> {
        if !cfg!(target_os = "macos") {
            return Ok(false);
        }
        let session = session_of(block);
        // Somebody is already attached, so their terminal comes up instead of a new one.
        let clients = self.run(&["list-clients", "-t", session, "-F", "#{client_pid}"], None, Some(block));
        let pids: Vec<i64> = clients.out.split('\n').filter_map(|p| p.trim().parse().ok()).collect();
        if !pids.is_empty() && raise::raise(&pids, &raise::processes()) {
            return Ok(true);
        }
        let file = self.attach_file(session);
        std::fs::create_dir_all(&self.state_dir)?;
        std::fs::write(&file, format!("#!/bin/sh\nexec {}\n", self.where_is(block)))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(exec("open", &[&file], None, Duration::from_secs(10)).succeeded())
    }

    fn close(&self, block: &MuxBlock) -> Result<bool> {
        let session = session_of(block);
        let killed = self.run(&["kill-session", "-t", session], None, Some(block)).ok;
        forget(&self.state_file(session))?;
        forget(&self.attach_file(session))?;
        Ok(killed)
    }

    fn where_(&self, block: &MuxBlock) -> Result<String> {
        Ok(self.where_is(block))
    }

    /// The tmux session this process is running in, as a block. `TMUX` holds
    /// the server's socket, which is usually somebody's own server and not
    /// the board's. A session started by hand has no state hooks, so it
    /// always reads as idle.
    fn here(&self) -> Result<MuxBlock> {
        self.here_in(std::env::var("TMUX").ok().as_deref())
    }
}

fn event_text(input: &str, key: &str) -> Option<String> {
    // An unreadable event says nothing.
    let event: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    event.get(key).and_then(Value::as_str).map(str::to_string)
}

fn ended(input: &str) -> bool {
    event_text(input, "hook_event_name").as_deref() == Some("SessionEnd")
}

/// What a Claude hook event says its session is doing, when it says anything.
pub fn claude_state(input: &str) -> Option<&'static str> {
    match event_text(input, "hook_event_name").as_deref() {
        Some("UserPromptSubmit" | "PreToolUse" | "PostToolUse") => Some("working"),
        // A turn that ends with its own background work in flight has not stopped.
        Some("Stop") if waits_on_its_own_work(input) => Some("working"),
        Some("Stop") => Some("idle"),
        Some("Notification") => {
            let asks = ["permission_prompt", "elicitation_dialog"];
            event_text(input, "notification_type")
                .is_some_and(|kind| asks.contains(&kind.as_str()))
                .then_some("blocked")
        }
        _ => None,
    }
}

/// Whether a Stop event lists a background shell, subagent or other task that
/// will wake the session when it ends.
fn waits_on_its_own_work(input: &str) -> bool {
    const OVER: [&str; 6] = ["completed", "failed", "killed", "stopped", "cancelled", "canceled"];
    let event: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    let tasks = event.get("background_tasks").and_then(Value::as_array);
    tasks.is_some_and(|tasks| {
        tasks
            .iter()
            .any(|task| !task.get("status").and_then(Value::as_str).is_some_and(|status| OVER.contains(&status)))
    })
}

/// Record what a Claude Code session is doing, for a multiplexer that cannot
/// tell. `input` is the hook event Claude wrote to stdin, and `file` is the
/// state file the hook was given as its only argument.
pub fn claude_state_hook(input: &str, file: Option<&Path>) -> Result<()> {
    let Some(file) = file else { return Ok(()) };
    // The end of the session clears the file.
    if ended(input) {
        let _ = std::fs::remove_file(file);
    }
    let state = claude_state(input);
    // A state that cannot be written reads as the last one that could.
    if let Some(state) = state {
        let _ = std::fs::write(file, state);
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::testing::{logged, script};
    use super::*;
    use crate::agents::{Claude, Codex};

    /// A tmux that keeps its sessions in a file and logs its calls.
    fn fake(dir: &Path) -> Tmux {
        let body = format!(
            r#"echo "$@" >> "{dir}/tmux.log"
case "$3" in
  -V) echo "tmux 3.5" ;;
  list-sessions) cat "{dir}/sessions" 2>/dev/null || {{ echo "no server running" >&2; exit 1; }} ;;
  new-session) [ -e "{dir}/dies" ] || echo "$6" >> "{dir}/sessions" ;;
  load-buffer) cat > "{dir}/buffer" ;;
  has-session) grep -qx "$5" "{dir}/sessions" ;;
  display-message) echo "by-hand" ;;
  kill-session) grep -qx "$5" "{dir}/sessions" ;;
esac"#,
            dir = dir.display()
        );
        Tmux::with(script(dir, "fake-tmux", &body).to_string_lossy(), "skeinboard", &dir.join("store"))
    }

    fn session(name: &str) -> MuxBlock {
        let mut block = MuxBlock::default();
        block.set_field("session", name);
        block
    }

    fn what<'a>(agent: &'a dyn crate::agents::Adapter, prompt: Option<&'a str>, resume: Option<&'a str>) -> Open<'a> {
        Open { label: "fix it", cwd: "/w", prompt, name: "t-a", agent, resume }
    }

    const SID: &str = "11111111-2222-4333-8444-555555555555";

    #[test]
    fn tmux_agents_report_their_own_state_through_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Tmux::with("/nonexistent/tmux", "skeinboard", dir.path());
        let settings: Value = serde_json::from_str(&tmux.settings_for("t-a")).unwrap();
        let mut events: Vec<&str> = settings["hooks"].as_object().unwrap().keys().map(String::as_str).collect();
        events.sort();
        assert_eq!(events, ["Notification", "PostToolUse", "PreToolUse", "SessionEnd", "Stop", "UserPromptSubmit"]);
        assert_eq!(settings["hooks"]["PreToolUse"][0]["matcher"], "*");
        assert_eq!(settings["hooks"]["Stop"][0].get("matcher"), None);
        let exe = skbd_bin();
        let state = dir.path().join("mux/tmux/t-a.state");
        let command = format!("\"{}\" hook claude-state \"{}\"", exe.display(), state.display());
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0], json!({ "type": "command", "command": command }));
    }

    #[test]
    fn a_tmux_session_that_is_not_listed_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Tmux::with("/nonexistent/tmux", "skeinboard", dir.path());
        assert_eq!(tmux.status(&session("t-a"), &[json!("t-b")]), None);
        // One that is listed and has written no state is idle.
        assert_eq!(tmux.status(&session("t-a"), &[json!("t-a")]).as_deref(), Some("idle"));
    }

    #[test]
    fn the_hook_records_what_the_session_is_doing() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("s");
        let after = |event: Value| {
            claude_state_hook(&event.to_string(), Some(&state)).unwrap();
            std::fs::read_to_string(&state).ok()
        };
        // A tool call means working.
        assert_eq!(after(json!({ "hook_event_name": "PreToolUse" })).as_deref(), Some("working"));
        // A permission prompt means blocked.
        let asked = json!({ "hook_event_name": "Notification", "notification_type": "permission_prompt" });
        assert_eq!(after(asked).as_deref(), Some("blocked"));
        // An idle reminder changes nothing.
        let reminded = json!({ "hook_event_name": "Notification", "notification_type": "idle_prompt" });
        assert_eq!(after(reminded).as_deref(), Some("blocked"));
        // Stopping means idle.
        assert_eq!(after(json!({ "hook_event_name": "Stop" })).as_deref(), Some("idle"));
        let waiting = |tasks: Value| after(json!({ "hook_event_name": "Stop", "background_tasks": tasks }));
        assert_eq!(waiting(json!([])).as_deref(), Some("idle"));
        let shell = json!({ "id": "b1", "type": "shell", "status": "running", "command": "pnpm test" });
        assert_eq!(waiting(json!([shell])).as_deref(), Some("working"), "it will be woken when the command ends");
        assert_eq!(waiting(json!([{ "id": "b1", "type": "shell", "status": "completed" }])).as_deref(), Some("idle"));
        // An unreadable event changes nothing.
        claude_state_hook("not json", Some(&state)).unwrap();
        assert_eq!(std::fs::read_to_string(&state).unwrap(), "idle");
        claude_state_hook("{\"hook_event_name\":\"Stop\"}", None).unwrap();
        // The end of the session clears the file.
        assert_eq!(after(json!({ "hook_event_name": "SessionEnd" })), None);
        assert_eq!(after(json!({ "hook_event_name": "SessionEnd" })), None);
    }

    #[test]
    fn an_agent_starts_in_a_detached_session_through_a_login_shell() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        let claude = Claude::at("/nonexistent");
        let block = tmux.open(&what(&claude, Some("the brief"), None)).unwrap();
        assert_eq!([block.field("session"), block.agent.as_deref()], [Some("t-a"), Some("t-a")]);
        assert_eq!(tmux.status(&block, &tmux.list()).as_deref(), Some("working"));
        let calls = logged(&dir.path().join("tmux.log"));
        let made = calls.iter().find(|l| l.contains("new-session")).unwrap();
        assert!(made.starts_with("-L skeinboard new-session -d -s t-a -n fix it -c /w -x 220 -y 55 "));
        assert!(made.contains(" -lic exec \"$@\" skeinboard claude --settings {\"hooks\":"));
        assert!(made.ends_with(" the brief"));

        // A second agent on the task gets a session of its own.
        let codex = Codex::at("/nonexistent");
        let second = tmux.open(&what(&codex, Some("p"), None)).unwrap();
        assert_eq!(second.field("session"), Some("t-a-2"));
        let calls = logged(&dir.path().join("tmux.log"));
        assert!(calls.iter().rfind(|l| l.contains("new-session")).unwrap().ends_with(" skeinboard codex p"));
    }

    #[test]
    fn a_resumed_claude_with_nothing_to_do_starts_idle() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        let claude = Claude::at("/nonexistent");
        let block = tmux.open(&what(&claude, None, Some(SID))).unwrap();
        assert_eq!(tmux.status(&block, &tmux.list()).as_deref(), Some("idle"));
        assert!(logged(&dir.path().join("tmux.log"))[1].ends_with(&format!(" --resume {SID}")));
        // A codex has no hooks, so it reads as working for as long as it lives.
        let codex = Codex::at("/nonexistent");
        let other = tmux.open(&what(&codex, None, Some(SID))).unwrap();
        assert_eq!(tmux.status(&other, &tmux.list()).as_deref(), Some("working"));
    }

    #[test]
    fn an_agent_that_exits_as_it_starts_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        std::fs::write(dir.path().join("dies"), "").unwrap();
        let claude = Claude::at("/nonexistent");
        let err = tmux.open(&what(&claude, Some("p"), None)).unwrap_err().to_string();
        assert_eq!(err, "claude exited as soon as it started in /w");
        assert!(!tmux.state_file("t-a").exists());
        let gone = Tmux::with("/nonexistent/tmux", "skeinboard", dir.path());
        assert_eq!(
            gone.open(&what(&claude, Some("p"), None)).unwrap_err().to_string(),
            "tmux new-session failed (ENOENT)"
        );
    }

    #[test]
    fn a_prompt_is_pasted_and_submitted() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        std::fs::create_dir_all(&tmux.state_dir).unwrap();
        std::fs::write(tmux.state_file("t-a"), "idle").unwrap();
        tmux.send(&session("t-a"), "more work\nover two lines").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("buffer")).unwrap(), "more work\nover two lines");
        assert_eq!(
            logged(&dir.path().join("tmux.log")),
            [
                "-L skeinboard load-buffer -",
                "-L skeinboard paste-buffer -p -d -t t-a",
                "-L skeinboard send-keys -t t-a Enter"
            ]
        );
        assert_eq!(std::fs::read_to_string(tmux.state_file("t-a")).unwrap(), "working");

        // An adopted session is on its own server and keeps its state.
        let mut adopted = MuxBlock { adopted: true, ..session("by-hand") };
        adopted.set_field("socket", "/tmp/tmux-1/default");
        tmux.send(&adopted, "p").unwrap();
        assert!(!tmux.state_file("by-hand").exists());
        assert_eq!(
            logged(&dir.path().join("tmux.log")).last().unwrap(),
            "-S /tmp/tmux-1/default send-keys -t by-hand Enter"
        );
        let gone = Tmux::with("/nonexistent/tmux", "skeinboard", dir.path());
        assert_eq!(gone.send(&session("t-a"), "p").unwrap_err().to_string(), "tmux could not send to t-a");
    }

    #[test]
    fn closing_a_session_clears_its_state() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        let claude = Claude::at("/nonexistent");
        let block = tmux.open(&what(&claude, Some("p"), None)).unwrap();
        assert!(tmux.close(&block).unwrap());
        assert!(!tmux.state_file("t-a").exists());
        assert!(!tmux.close(&session("t-z")).unwrap());
    }

    #[test]
    fn a_session_says_where_to_attach() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = fake(dir.path());
        assert_eq!(tmux.where_(&session("t-a")).unwrap(), "tmux -L skeinboard attach -t t-a");
        let here = tmux.here_in(Some("/tmp/tmux-1/default,1,0")).unwrap();
        assert_eq!([here.field("session"), here.field("socket")], [Some("by-hand"), Some("/tmp/tmux-1/default")]);
        assert_eq!(tmux.where_(&here).unwrap(), "tmux -S /tmp/tmux-1/default attach -t by-hand");
        assert_eq!(tmux.here_in(None).unwrap_err().to_string(), "not inside a tmux pane (no TMUX)");
        // A session on somebody's own server is asked for by name.
        std::fs::write(dir.path().join("sessions"), "by-hand\n").unwrap();
        assert_eq!(tmux.status(&here, &[]).as_deref(), Some("idle"));
        assert!(tmux.available());
    }
}

//! `skbd daemon`: what the daemon is doing, and starting and stopping it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde_json::{Value, json};
use skbd_agents::agents;
use skbd_agents::mux::Registry;
use skbd_config::config;
use skbd_daemon_client::daemon::{self, TermInfo};
use skbd_store::model::{Front, MuxBlock};
use skbd_store::store::Store;

const USAGE: &str = "usage: skbd daemon [status [--json] | start | stop | restart | reload | run]";

/// One agent a task has in a built-in terminal.
struct Agent {
    task: String,
    kind: String,
    term: String,
    /// `working`, `blocked` or `idle` while its terminal is open. After that
    /// `resumable` when its session can be picked back up, else `ended`.
    state: String,
    session: Option<String>,
}

/// The built-in agents of one task, judged against the daemon's terminals.
/// `sessions` holds the session each of the task's agents can be resumed in.
fn agents_of(
    front: &Front,
    sessions: &[Option<String>],
    rows: &[Value],
    status: &dyn Fn(&MuxBlock) -> Option<String>,
) -> Vec<Agent> {
    let open = |term: &str| rows.iter().any(|row| row.get("term").and_then(Value::as_str) == Some(term));
    front
        .agents
        .iter()
        .enumerate()
        .filter_map(|(at, agent)| {
            let block = agent.terminal().filter(|b| b.driver.as_deref() == Some("builtin"))?;
            let term = block.field("term")?.to_string();
            let session = sessions.get(at).cloned().flatten();
            let live = status(block).or_else(|| open(&term).then(|| "ended".to_string()));
            let state = match live.as_deref() {
                Some("ended") | None if session.is_some() => "resumable".to_string(),
                Some(state) => state.to_string(),
                None => "ended".to_string(),
            };
            let kind = block.kind.clone().unwrap_or_default();
            Some(Agent { task: front.id.clone(), kind, term, state, session })
        })
        .collect()
}

fn every_agent(store: &Store, rows: &[Value]) -> Vec<Agent> {
    let registry = Registry::at(store.clone());
    let driver = registry.driver("builtin").ok();
    let status = |block: &MuxBlock| driver.as_ref().and_then(|d| d.status(block, rows));
    let sessions = |front: &Front| -> Vec<Option<String>> {
        let found = agents::sessions_of(front).unwrap_or_default();
        found.into_iter().map(|session| session.and_then(|s| s.id)).collect()
    };
    let mut all: Vec<Agent> = store
        .list(false)
        .iter()
        .filter_map(|r| r.front.as_ref())
        .flat_map(|f| agents_of(f, &sessions(f), rows, &status))
        .collect();
    let rank = |state: &str| ["blocked", "idle", "working", "resumable", "ended"].iter().position(|s| *s == state);
    all.sort_by_key(|agent| (rank(&agent.state), agent.task.clone()));
    all
}

fn age(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86400, secs % 86400 / 3600),
    }
}

fn status(json_out: bool) -> Result<()> {
    let store = Store::open();
    let dir = config::store_dir();
    let pong = daemon::ping(&dir).ok().map(|reply| reply.body);
    let listed = pong.as_ref().and_then(|_| daemon::Client::connect(&dir).ok()?.request(&daemon::Request::List).ok());
    let rows: Vec<Value> = listed.and_then(|reply| reply.field("terms").ok()).unwrap_or_default();
    let agents = every_agent(&store, &rows);
    let taken: BTreeSet<&str> = agents.iter().map(|a| a.term.as_str()).collect();
    let loose: Vec<TermInfo> = rows
        .iter()
        .filter_map(|row| serde_json::from_value::<TermInfo>(row.clone()).ok())
        .filter(|info| !taken.contains(info.term.as_str()))
        .collect();

    if json_out {
        let agents: Vec<Value> = agents
            .iter()
            .map(|a| json!({ "task": a.task, "state": a.state, "kind": a.kind, "term": a.term, "session": a.session }))
            .collect();
        let mut out = json!({ "running": pong.is_some(), "store": dir, "agents": agents, "terminals": loose });
        for key in ["pid", "upSecs", "stale", "holds"] {
            out[key] = pong.as_ref().and_then(|p| p.get(key)).cloned().unwrap_or(Value::Null);
        }
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    match &pong {
        None => println!("daemon     not running for {}", dir.display()),
        Some(pong) => {
            let number = |key: &str| pong.get(key).and_then(Value::as_u64).unwrap_or(0);
            let up = pong.get("upSecs").and_then(Value::as_u64).map(|secs| format!(", up {}", age(secs)));
            println!("daemon     pid {}{}, for {}", number("pid"), up.unwrap_or_default(), dir.display());
            let holds: Vec<&str> =
                pong.get("holds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            if !holds.is_empty() {
                println!("           holds {}", holds.join(", "));
            }
            let flag = |key: &str| pong.get(key).and_then(Value::as_bool) == Some(true);
            if flag("stale") {
                let next = if flag("reloadable") {
                    "reloads at the next command"
                } else {
                    "is replaced at the next command that finds it hosting no terminal"
                };
                println!("           the skbd on disk is newer than this daemon, which {next}");
            }
        }
    }
    if agents.is_empty() && loose.is_empty() {
        println!("\nno agents in built-in terminals");
        return Ok(());
    }
    if !agents.is_empty() {
        println!("\nagents");
    }
    for a in &agents {
        let note = match (a.state.as_str(), &a.session) {
            ("resumable", Some(id)) => format!("session {id}, `skbd spawn {} --resume`", a.task),
            ("ended", _) => "no session to resume".to_string(),
            _ => a.term.clone(),
        };
        println!("  {:<10} {:<24} {:<7} {note}", a.state, a.task, a.kind);
    }
    if !loose.is_empty() {
        println!("\nterminals with no task");
    }
    for info in &loose {
        let state = if info.exited.is_some() { "ended" } else { "open" };
        println!("  {state:<10} {:<24} {}", info.name, info.term);
    }
    Ok(())
}

/// What stopping ends, said after the fact.
fn said_stopped(pong: &serde_json::Map<String, Value>) {
    let pid = pong.get("pid").and_then(Value::as_u64).unwrap_or(0);
    match pong.get("terms").and_then(Value::as_u64).unwrap_or(0) {
        0 => println!("stopped the daemon (pid {pid})"),
        n => println!(
            "stopped the daemon (pid {pid}) and the {n} terminal(s) it hosted; `skbd daemon` lists what can be resumed"
        ),
    }
}

pub fn command(args: &[String], env: &BTreeMap<String, String>) -> Result<()> {
    let dir = config::store_dir();
    let word = args.first().map(String::as_str);
    match word {
        None | Some("status" | "--json") => {
            // Asking is a command like any other, so a running daemon gets this one's tokens too.
            let _ = daemon::hand_on(&dir, env);
            status(args.iter().any(|a| a == "--json"))
        }
        Some("run") => super::run(),
        Some("accepts") => {
            println!("{}", super::reads());
            Ok(())
        }
        Some("host") => crate::sys::host(),
        Some("reload") => {
            let kept = daemon::reload(&dir)?;
            println!("reloaded the daemon, and kept its {kept} terminal(s)");
            daemon::hand_on(&dir, env)
        }
        Some("stop") => {
            match daemon::stop(&dir)? {
                Some(pong) => said_stopped(&pong.body),
                None => println!("the daemon was not running"),
            }
            Ok(())
        }
        Some("start" | "restart") => {
            if word == Some("restart")
                && let Some(pong) = daemon::stop(&dir)?
            {
                said_stopped(&pong.body);
            }
            if daemon::is_running(&dir) {
                println!("the daemon is already running");
            } else {
                daemon::start(&dir)?;
                println!("started the daemon");
            }
            daemon::hand_on(&dir, env)
        }
        Some(other) => bail!("unknown daemon command {other}\n{USAGE}"),
    }
}

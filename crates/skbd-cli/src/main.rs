//! `skbd`: Skeinboard's command line and daemon.

mod cli;
mod hooks;
mod scan;
mod sys;
mod term;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use anyhow::{Result, bail};
use skbd_agents::mux::{builtin, tmux};
use skbd_config::config;

/// `skbd hook claude-state [<state file>]`: what Claude Code runs to report
/// its state. With a file it is a tmux agent's. Without one it is in a
/// built-in terminal, which the daemon named in its environment.
/// `skbd hook <agent>-state` is the same for any other agent in a built-in
/// terminal. `skbd hook <plugin>` is what a plugin's own hook runs, and
/// `skbd hook pushed` is the process a push leaves behind. See [`hooks`].
fn hook(args: &[String]) -> Result<()> {
    let agent = args.first().map(String::as_str);
    let Some(kind) = agent.and_then(|agent| agent.strip_suffix("-state")) else {
        return match agent {
            Some("pushed") => hooks::pushed(&args[1..]),
            Some(name) if hooks::names().iter().any(|known| known == name) => hooks::event(name, &args[1..]),
            _ => bail!("hook wants <agent>-state or one of {}", hooks::names().join(", ")),
        };
    };
    let mut event = String::new();
    std::io::stdin().read_to_string(&mut event)?;
    let term = std::env::var(builtin::TERM_VAR).ok();
    match (agent, args.get(1)) {
        (_, Some(file)) => tmux::state_hook(kind, &event, Some(Path::new(file))),
        (_, None) => {
            turn_away_a_question(kind, &event, term.as_deref());
            builtin::agent_state_hook(kind, &event, &config::store_dir(), term.as_deref())
        }
    }
}

/// In a task's built-in terminal, an agent's own question tool is refused and
/// the agent is told to run `skbd ask-user`, so the question shows in the board.
fn turn_away_a_question(kind: &str, event: &str, term: Option<&str>) {
    use skbd_board::asks;
    let Ok(agent) = skbd_agents::agents::named(kind) else { return };
    if agent.asking(event).is_none() {
        return;
    }
    let store = skbd_store::store::Store::at(config::store_dir());
    let Some(_task) = term.and_then(|term| asks::task_of_term(&store, term)) else { return };
    let skbd = skbd_daemon_client::daemon::skbd_bin().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    if let Some(refusal) = asks::refusal(agent.as_ref(), event, &skbd, &std::env::temp_dir()) {
        println!("{refusal}");
    }
}

/// Start the daemon unless one answers, so terminals and sweeps have a host,
/// and hand it `env`, the tokens this command was run with.
/// A command that only prints help, or that the daemon itself runs, starts nothing.
fn wake_daemon(command: Option<&str>, env: &BTreeMap<String, String>) {
    let quiet = matches!(command, None | Some("help" | "--help" | "-h" | "scan"));
    if quiet || std::env::var_os("SKBD_NO_DAEMON").is_some() {
        return;
    }
    // A daemon that cannot start is said by whatever needs it.
    let store = config::store_dir();
    let _ = skbd_daemon_client::daemon::ensure_running(&store);
    let _ = skbd_daemon_client::daemon::hand_on(&store, env);
}

/// Whether a command keeps `LINEAR_TOKEN`. Only a sweep reads Linear, so only
/// what runs one does: the board, a scan and the daemon. No command, or only
/// flags, opens the board.
fn keeps_linear_token(command: Option<&str>) -> bool {
    match command {
        None | Some("ui" | "scan" | "daemon") => true,
        Some(word) => word.is_empty() || word.starts_with("--"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str);
    let env = skbd_daemon_client::daemon::handed_on(|key| std::env::var(key).ok());
    // Only a sweep reads Linear, so only what runs one keeps the token. An agent never inherits it.
    if !keeps_linear_token(command) {
        // SAFETY: nothing else is running yet, so no thread is reading the environment.
        unsafe { std::env::remove_var("LINEAR_TOKEN") };
    }
    let outcome = match command {
        Some("--version" | "-V") => {
            println!("skbd {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("daemon") => skbd_daemon::control::command(&args[1..], &env),
        Some("term") => term::run(&args[1..]),
        Some("hook") => hook(&args[1..]),
        _ => {
            wake_daemon(command, &env);
            std::process::exit(cli::run(&args))
        }
    };
    if let Err(err) = outcome {
        eprintln!("skbd: {err:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_a_scan_and_the_daemon_keep_the_linear_token() {
        for opens_the_board in [None, Some("ui"), Some("--no-spawn"), Some("")] {
            assert!(keeps_linear_token(opens_the_board), "{opens_the_board:?}");
        }
        assert!(keeps_linear_token(Some("scan")) && keeps_linear_token(Some("daemon")));
        // Anything that may start an agent drops it, so no agent inherits it.
        for other in ["spawn", "agents", "list", "help", "-h"] {
            assert!(!keeps_linear_token(Some(other)), "{other}");
        }
    }
}

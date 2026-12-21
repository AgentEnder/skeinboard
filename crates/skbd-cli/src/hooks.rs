//! The hooks a plugin keeps in another program: putting one in, and what the board does when one runs.
//!
//! A plugin says what a run of its hook means. A push is the one thing the
//! board acts on. The program sending it is still running when its hook
//! does, so the hook starts a process of its own that outlives it, waits for
//! that program to end and then asks the daemon for a refetch.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use skbd_config::config;
use skbd_daemon_client::daemon::{self, Client, Request};
use skbd_ops::Ops;
use skbd_ops::push::{self, Push};
use skbd_plugin_api::Capability;
use skbd_plugin_api::hook::{Event, Happened, Hooked, Pushed};

/// How long a push may take before the refetch stops waiting for it.
const LONGEST_PUSH: Duration = Duration::from_secs(600);

/// The plugins that are on and take a hook, by name.
pub fn names() -> Vec<String> {
    config::manifests().into_iter().filter(|manifest| manifest.can(Capability::Hooks)).map(|m| m.name).collect()
}

fn plugin(name: &str) -> Result<skbd_plugins::Hook> {
    skbd_plugins::hook(&config::plugins_dir(), &config::home_dir(), &config::plugin_setup(), name)
}

/// Have a plugin put its hook in so that it runs `skbd hook <name>`, or take it out.
pub fn set(name: &str, remove: bool) -> Result<Hooked> {
    // Forward slashes, which every shell that runs the hook reads as a path.
    let path = daemon::skbd_bin().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    let command = format!("{} hook {name}", serde_json::Value::String(path));
    plugin(name)?.set((!remove).then_some(command.as_str()))
}

/// `skbd hook <plugin> <args>...`, with what the program gave the hook on its input.
pub fn event(name: &str, args: &[String]) -> Result<()> {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    match plugin(name)?.event(&Event { args: args.to_vec(), input })? {
        Some(Happened::Pushed(pushed)) => after_push(&pushed),
        None => Ok(()),
    }
}

/// Start the process that waits for a push to end.
fn after_push(pushed: &Pushed) -> Result<()> {
    let (dir, skbd) = (std::env::current_dir()?, std::env::current_exe()?);
    let sending = pushed.after.as_deref().map_or(0, above);
    let mut after = Command::new(skbd);
    after.args(["hook", "pushed", &sending.to_string(), &dir.to_string_lossy(), &pushed.url]).args(&pushed.branches);
    after.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut after, 0);
    after.spawn()?;
    Ok(())
}

/// The program of that name this hook runs under, which a shell may stand between. Its parent when none is found.
#[cfg(unix)]
fn above(program: &str) -> u32 {
    let parent = std::os::unix::process::parent_id();
    let mut at = parent;
    for _ in 0..4 {
        let Ok(out) = Command::new("ps").args(["-o", "ppid=,comm=", "-p", &at.to_string()]).output() else { break };
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let Some((above, command)) = line.split_once(char::is_whitespace) else { break };
        if command.trim().rsplit('/').next() == Some(program) {
            return at;
        }
        let Ok(above) = above.parse() else { break };
        at = above;
    }
    parent
}

#[cfg(not(unix))]
fn above(_program: &str) -> u32 {
    0
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 sends nothing and only asks whether the process is there.
    let sent = unsafe { libc::kill(pid as libc::pid_t, 0) };
    sent == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn alive(_pid: u32) -> bool {
    false
}

/// `skbd hook pushed <pid> <dir> <url> <branch>...`: wait for the push to end, then refetch its tasks.
/// Each task is printed. With no daemon running there is no board to tell, so the push is only logged.
pub fn pushed(args: &[String]) -> Result<()> {
    let [pid, dir, url, branches @ ..] = args else { bail!("hook pushed wants <pid> <dir> <url> <branch>...") };
    let (pid, began) = (pid.parse::<u32>().unwrap_or(0), Instant::now());
    while pid > 0 && alive(pid) && began.elapsed() < LONGEST_PUSH {
        std::thread::sleep(Duration::from_millis(200));
    }
    let ops = Ops::open();
    let push = Push { dir: dir.clone(), repo: push::repo_of(url), branches: branches.to_vec() };
    let store = ops.store.dir.clone();
    let board = std::env::var_os("SKBD_NO_DAEMON").is_none() && daemon::is_running(&store);
    for task in push::tasks_of(&ops, &push) {
        println!("{task}");
        if !board {
            ops.store.log("action", &format!("{task} was pushed, but no daemon is running to refetch it"));
            continue;
        }
        // The refetch reads the task's worktree again too, and not what was remembered of it.
        let front = ops.store.read(&task).and_then(|record| record.front);
        if let Some(tree) = front.and_then(|front| front.worktree) {
            skbd_worktrees::worktrees::forget(&store, &tree);
        }
        let asked = Request::Scan { task: Some(task.clone()), linear_token: None, wait: true };
        let line = match Client::connect(&store).and_then(|mut daemon| daemon.request(&asked)) {
            Ok(_) => format!("refetched {task} after a push of {}", branches.join(", ")),
            Err(err) => format!("could not refetch {task} after a push: {err:#}"),
        };
        ops.store.log("action", &line);
    }
    Ok(())
}

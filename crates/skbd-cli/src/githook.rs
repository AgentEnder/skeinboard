//! The hook git runs before a push, which has the board read the pushed task again once the push ends.
//!
//! Git has no hook for after a push. `pre-push` starts a process of its own
//! that outlives the hook, waits for the `git push` above it to end and then
//! asks the daemon for a refetch.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use skbd_daemon_client::daemon::{self, Client, Request};
use skbd_ops::Ops;
use skbd_ops::push::{self, Push};

/// The name the hook goes by in git's config.
const NAME: &str = "hook.skeinboard";
/// The first git that runs a hook named in its config.
const NEEDS: (u32, u32) = (2, 54);
/// How long a push may take before the refetch stops waiting for it.
const LONGEST_PUSH: Duration = Duration::from_secs(600);

/// `skbd hook git-push <remote> <url>`, with what is pushed on its input. It never fails a push.
pub fn pre_push(args: &[String]) {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let branches = push::branches_of(&input);
    let (Some(url), Ok(dir), Ok(skbd)) = (args.get(1), std::env::current_dir(), std::env::current_exe()) else {
        return;
    };
    if branches.is_empty() {
        return;
    }
    let mut after = Command::new(skbd);
    after.args(["hook", "git-pushed", &pushing().to_string(), &dir.to_string_lossy(), url]).args(&branches);
    after.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut after, 0);
    let _ = after.spawn();
}

/// The `git push` this hook runs under, which a shell may stand between. Its parent when no git is found.
#[cfg(unix)]
fn pushing() -> u32 {
    let parent = std::os::unix::process::parent_id();
    let mut at = parent;
    for _ in 0..4 {
        let Ok(out) = Command::new("ps").args(["-o", "ppid=,comm=", "-p", &at.to_string()]).output() else { break };
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let Some((above, command)) = line.split_once(char::is_whitespace) else { break };
        if command.trim().rsplit('/').next() == Some("git") {
            return at;
        }
        let Ok(above) = above.parse() else { break };
        at = above;
    }
    parent
}

#[cfg(not(unix))]
fn pushing() -> u32 {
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

/// `skbd hook git-pushed <pid> <dir> <url> <branch>...`: wait for the push to end, then refetch its tasks.
/// Each task is printed. With no daemon running there is no board to tell, so the push is only logged.
pub fn pushed(args: &[String]) -> Result<()> {
    let [pid, dir, url, branches @ ..] = args else { bail!("hook git-pushed wants <pid> <dir> <url> <branch>...") };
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
            ops.store.log("action", &format!("{task} was pushed, with no daemon running to refetch it"));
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

fn git(args: &[&str]) -> Result<(bool, String)> {
    let out = Command::new("git").args(args).output().map_err(|err| anyhow::anyhow!("git did not run: {err}"))?;
    Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

/// The major and minor version in what `git --version` prints.
fn version_of(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split_whitespace().nth(2)?.split('.').map(str::parse::<u32>);
    Some((parts.next()?.ok()?, parts.next()?.ok()?))
}

/// What git is told to run. A skbd that has gone, or that fails, must not stop a push.
fn command(skbd: &Path) -> String {
    let path = skbd.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    format!("{} hook git-push \"$@\" || true", serde_json::Value::String(path))
}

/// `skbd hooks git [--remove]`: name the hook in git's global config, or take it out.
pub fn install(remove: bool) -> Result<()> {
    let (_, version) = git(&["--version"])?;
    let (command_key, event_key) = (format!("{NAME}.command"), format!("{NAME}.event"));
    let had = git(&["config", "--global", "--get-all", &command_key])?.1;
    if remove {
        if had.is_empty() {
            println!("git's global config had no push hook");
        } else {
            git(&["config", "--global", "--remove-section", NAME])?;
            println!("took the push hook out of git's global config");
        }
        return Ok(());
    }
    if version_of(&version).is_none_or(|found| found < NEEDS) {
        bail!(
            "{version} runs no hook named in its config, which takes git {}.{} or newer. Update git and run this again.",
            NEEDS.0,
            NEEDS.1
        );
    }
    let wanted = command(&daemon::skbd_bin());
    let events = git(&["config", "--global", "--get-all", &event_key])?.1;
    if had == wanted && events == "pre-push" {
        println!("git's global config already has the push hook");
        return Ok(());
    }
    for (key, value) in [(&command_key, wanted.as_str()), (&event_key, "pre-push")] {
        if !git(&["config", "--global", "--replace-all", key, value])?.0 {
            bail!("git's global config was left as it is: git would not set {key}");
        }
    }
    println!("added the push hook to git's global config");
    println!("A push in any repo now has the board read the pushed task again as soon as it lands.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_version_is_read_from_what_git_prints() {
        assert_eq!(version_of("git version 2.56.1"), Some((2, 56)));
        assert_eq!(version_of("git version 2.50.1 (Apple Git-155)"), Some((2, 50)));
        assert!(version_of("git version 2.44.0").is_some_and(|found| found < NEEDS));
        assert_eq!(version_of("nonsense"), None);
    }

    #[test]
    fn the_hook_passes_on_what_git_tells_it_and_cannot_fail_a_push() {
        let line = command(Path::new("/opt/my apps/skbd"));
        assert_eq!(line, "\"/opt/my apps/skbd\" hook git-push \"$@\" || true");
    }
}

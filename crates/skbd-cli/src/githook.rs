//! The hook git runs before a push, which has the board read the pushed task again once the push ends.
//!
//! Git has no hook for after a push. `pre-push` starts a process of its own
//! that outlives the hook, waits for the `git push` above it to end and then
//! asks the daemon for a refetch.

use std::io::Read;
use std::path::{Path, PathBuf};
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

/// One git on `PATH`, with what it says its version is.
#[derive(Debug, Clone, PartialEq)]
struct Git {
    path: PathBuf,
    says: String,
}

impl Git {
    fn runs_the_hook(&self) -> bool {
        version_of(&self.says).is_some_and(|found| found >= NEEDS)
    }

    /// Its version as a reader wants it, such as `2.50.1 (Apple Git-155)`.
    fn version(&self) -> &str {
        let says = self.says.strip_prefix("git version ").unwrap_or(&self.says);
        if says.is_empty() { "of no version it would say" } else { says }
    }
}

/// Every git on `PATH`, in the order a shell finds them. The first is the one a bare `git` runs.
fn gits_on_path() -> Vec<Git> {
    let name = format!("git{}", std::env::consts::EXE_SUFFIX);
    let mut found: Vec<Git> = Vec::new();
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let path = dir.join(&name);
        // A directory listed twice, or one that links to another, is the same git.
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let seen = |git: &Git| std::fs::canonicalize(&git.path).is_ok_and(|other| other == real);
        if !path.is_file() || found.iter().any(seen) {
            continue;
        }
        let Ok(out) = Command::new(&path).arg("--version").output() else { continue };
        found.push(Git { path, says: String::from_utf8_lossy(&out.stdout).trim().to_string() });
    }
    found
}

/// Why the hook cannot be installed with these gits on `PATH`, and what to do about it.
/// `None` when the first of them runs it.
fn too_old(gits: &[Git]) -> Option<String> {
    let needs = format!("{}.{}", NEEDS.0, NEEDS.1);
    let Some(first) = gits.first() else {
        return Some(format!("No git is on PATH. The push hook takes git {needs} or newer."));
    };
    if first.runs_the_hook() {
        return None;
    }
    let mut lines = vec![
        format!("The git on PATH is {}, which is {}.", first.path.display(), first.version()),
        format!("A hook named in git's config takes git {needs} or newer, and an older git skips it without a word."),
    ];
    let dir = |git: &Git| git.path.parent().unwrap_or(Path::new("")).display().to_string();
    match gits.iter().find(|git| git.runs_the_hook()) {
        Some(newer) => lines.push(format!(
            "{} is {} and would run it. Put {} ahead of {} on PATH, then run `skbd hooks git` again.",
            newer.path.display(),
            newer.version(),
            dir(newer),
            dir(first)
        )),
        None if cfg!(target_os = "macos") => lines.push(
            "Update it with `brew upgrade git`, or `brew install git` when this is the git Apple ships, \
             then run `skbd hooks git` again."
                .to_string(),
        ),
        None => lines.push("Update git, then run `skbd hooks git` again.".to_string()),
    }
    Some(lines.join("\n"))
}

/// The gits further along `PATH` that skip the hook, for a reader whose tools run one of them by its path.
fn skipped_by(gits: &[Git]) -> Vec<String> {
    let old = gits.iter().skip(1).filter(|git| !git.runs_the_hook());
    old.map(|git| {
        format!(
            "{} is {} and skips the hook, so a tool that runs it pushes unnoticed.",
            git.path.display(),
            git.version()
        )
    })
    .collect()
}

/// What git is told to run. A skbd that has gone, or that fails, must not stop a push.
fn command(skbd: &Path) -> String {
    let path = skbd.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    format!("{} hook git-push \"$@\" || true", serde_json::Value::String(path))
}

/// `skbd hooks git [--remove]`: name the hook in git's global config, or take it out.
pub fn install(remove: bool) -> Result<()> {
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
    let gits = gits_on_path();
    if let Some(why) = too_old(&gits) {
        bail!("git's global config was left as it is.\n{why}");
    }
    let wanted = command(&daemon::skbd_bin());
    let events = git(&["config", "--global", "--get-all", &event_key])?.1;
    if had == wanted && events == "pre-push" {
        println!("git's global config already has the push hook");
        for line in skipped_by(&gits) {
            println!("{line}");
        }
        return Ok(());
    }
    for (key, value) in [(&command_key, wanted.as_str()), (&event_key, "pre-push")] {
        if !git(&["config", "--global", "--replace-all", key, value])?.0 {
            bail!("git's global config was left as it is: git would not set {key}");
        }
    }
    println!("added the push hook to git's global config");
    println!("A push in any repo now has the board read the pushed task again as soon as it lands.");
    for line in skipped_by(&gits) {
        println!("{line}");
    }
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
    fn a_git_too_old_for_the_hook_is_named_with_what_to_do_about_it() {
        let git = |path: &str, says: &str| Git { path: path.into(), says: says.into() };
        let apple = git("/usr/bin/git", "git version 2.50.1 (Apple Git-155)");
        let brew = git("/opt/homebrew/bin/git", "git version 2.56.1");

        assert_eq!(too_old(&[brew.clone(), apple.clone()]), None);
        assert_eq!(skipped_by(&[brew.clone(), apple.clone()]).len(), 1);
        assert!(skipped_by(&[brew.clone(), apple.clone()])[0].starts_with("/usr/bin/git is 2.50.1 (Apple Git-155)"));
        assert!(skipped_by(std::slice::from_ref(&brew)).is_empty());

        // A newer git further along PATH is pointed at, since no update is needed.
        let shadowed = too_old(&[apple.clone(), brew]).unwrap();
        assert!(
            shadowed.starts_with("The git on PATH is /usr/bin/git, which is 2.50.1 (Apple Git-155)."),
            "{shadowed}"
        );
        assert!(shadowed.contains("Put /opt/homebrew/bin ahead of /usr/bin on PATH"), "{shadowed}");

        let alone = too_old(&[apple]).unwrap();
        assert!(alone.contains("takes git 2.54 or newer") && alone.contains("run `skbd hooks git` again"), "{alone}");
        assert!(too_old(&[git("/bin/git", "")]).unwrap().contains("which is of no version it would say"));
        assert!(too_old(&[]).unwrap().starts_with("No git is on PATH"));
    }

    #[test]
    fn the_hook_passes_on_what_git_tells_it_and_cannot_fail_a_push() {
        let line = command(Path::new("/opt/my apps/skbd"));
        assert_eq!(line, "\"/opt/my apps/skbd\" hook git-push \"$@\" || true");
    }
}

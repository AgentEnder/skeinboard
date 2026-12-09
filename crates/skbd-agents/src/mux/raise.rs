//! Bringing the app that shows an agent to the front.
//!
//! Switching to a tab inside a terminal does nothing for somebody looking at
//! another window. The app is found by walking up from a process that runs in
//! it, a multiplexer's client for one, to the first ancestor that is an app.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use super::exec;

static APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?\.app)/Contents/MacOS/").unwrap());
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.*)$").unwrap());

/// One line of `ps`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: i64,
    pub ppid: i64,
    pub tty: String,
    pub comm: String,
}

/// Every process on the machine.
pub fn processes() -> Vec<Process> {
    let ran = exec("ps", &["-axo", "pid=,ppid=,tty=,comm="], None, Duration::from_secs(10));
    if !ran.succeeded() {
        return Vec::new();
    }
    ran.stdout
        .split('\n')
        .filter_map(|line| ROW.captures(line))
        .filter_map(|m| {
            Some(Process {
                pid: m[1].parse().ok()?,
                ppid: m[2].parse().ok()?,
                tty: m[3].to_string(),
                comm: m[4].to_string(),
            })
        })
        .collect()
}

/// The app bundle a process runs inside, going up through its parents.
pub fn app_of(rows: &[Process], pid: i64) -> Option<String> {
    let mut pid = pid;
    for _ in 0..30 {
        if pid <= 1 {
            break;
        }
        let row = rows.iter().find(|r| r.pid == pid)?;
        if let Some(app) = APP.captures(&row.comm) {
            return Some(app[1].to_string());
        }
        pid = row.ppid;
    }
    None
}

/// Processes of a program that sit on a terminal, which is what a client is.
pub fn on_terminal(rows: &[Process], program: &str) -> Vec<i64> {
    rows.iter()
        .filter(|r| r.tty != "??" && r.comm.strip_prefix('-').unwrap_or(&r.comm).rsplit('/').next() == Some(program))
        .map(|r| r.pid)
        .collect()
}

/// Bring an app to the front. Only macOS has a way to.
pub fn activate(app: Option<&str>) -> bool {
    let Some(app) = app.filter(|a| !a.is_empty()) else { return false };
    cfg!(target_os = "macos") && exec("open", &["-a", app], None, Duration::from_secs(10)).succeeded()
}

/// Raise the app behind the first of these processes that has one.
pub fn raise(pids: &[i64], rows: &[Process]) -> bool {
    activate(pids.iter().find_map(|pid| app_of(rows, *pid)).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Process> {
        let row =
            |pid, ppid, tty: &str, comm: &str| Process { pid, ppid, tty: tty.to_string(), comm: comm.to_string() };
        vec![
            row(10, 1, "??", "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
            row(11, 10, "??", "/usr/bin/login"),
            row(12, 11, "ttys002", "-/bin/zsh"),
            row(13, 12, "ttys002", "herdr"),
            row(14, 13, "??", "/Users/me/.local/bin/herdr"),
            row(20, 1, "ttys009", "sshd"),
        ]
    }

    #[test]
    fn the_client_is_the_herdr_that_sits_on_a_terminal() {
        assert_eq!(on_terminal(&rows(), "herdr"), [13]);
    }

    #[test]
    fn its_app_is_the_first_ancestor_that_is_one() {
        assert_eq!(app_of(&rows(), 13).as_deref(), Some("/Applications/Ghostty.app"));
    }

    #[test]
    fn a_process_with_no_app_above_it_has_none() {
        assert_eq!(app_of(&rows(), 20), None);
    }

    #[test]
    fn and_neither_does_one_that_is_gone() {
        assert_eq!(app_of(&rows(), 99), None);
    }

    #[test]
    fn a_login_shell_counts_as_its_program() {
        assert_eq!(on_terminal(&rows(), "zsh"), [12]);
    }
}

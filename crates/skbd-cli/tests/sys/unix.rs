//! `cat`, `sh` and `sleep`, counted with `pgrep`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A program that writes back each line it is sent, and its arguments.
pub const ECHO: (&str, &[&str]) = ("/bin/cat", &[]);

/// What ends a line typed into a terminal, and what ends its input.
pub const ENTER: &str = "\n";
pub const END_OF_INPUT: &str = "\u{4}";

/// Whether a daemon that reloads is the same process afterwards.
pub const RELOAD_KEEPS_PID: bool = true;

/// What a terminal shows once `line` has been typed and echoed back.
pub fn echoed(line: &str) -> String {
    format!("{line}\r\n{line}")
}

fn sh(script: &str) -> Vec<String> {
    ["/bin/sh", "-c", script].map(String::from).to_vec()
}

/// Says whether it has the Linear token and what its GitHub token is, and stays.
pub fn says_its_tokens() -> Vec<String> {
    sh("echo L=${LINEAR_TOKEN:-none} G=$GH_TOKEN; sleep 30")
}

/// Echoes its input beside a child that sleeps for `nap` and outlives a hangup.
pub fn echo_beside_a_sleeper(nap: u32) -> Vec<String> {
    sh(&format!("(trap '' HUP; exec sleep {nap}) & exec cat"))
}

/// How many sleepers for `nap` are running.
pub fn sleeping(nap: u32) -> usize {
    let found = Command::new("pgrep").args(["-f", &format!("sleep {nap}")]).output().unwrap();
    String::from_utf8_lossy(&found.stdout).lines().count()
}

/// Copy a program to run. Copied from outside, because Linux will not run a
/// file that is open for writing, and a test forking meanwhile holds it open.
pub fn copy(from: &Path, to: &Path) {
    assert!(Command::new("cp").args([from, to]).status().unwrap().success());
}

/// Make a program look newly built. Stamped from outside, because macOS will
/// not run a signed program that was opened for writing.
pub fn stamp(bin: &Path) {
    assert!(Command::new("touch").arg(bin).status().unwrap().success());
}

/// Write a program to run. Written from outside, because Linux will not run a
/// file that is open for writing, and a test forking meanwhile holds it open.
fn program(file: &Path, text: &str) {
    let write = r#"printf %s "$2" > "$1" && chmod 755 "$1""#;
    let done = Command::new("sh").args(["-c", write, "sh"]).arg(file).arg(text).status().unwrap();
    assert!(done.success());
}

/// A program in `dir` that prints `says` whatever it is asked.
pub fn program_that_says(dir: &Path, says: &str) -> PathBuf {
    let at = dir.join("says");
    program(&at, &format!("#!/bin/sh\necho {says}\n"));
    at
}

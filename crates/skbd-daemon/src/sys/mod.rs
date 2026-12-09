//! What hosting terminals takes from the system the daemon runs on: how a
//! pty is reached, and how the daemon's process is replaced.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Variables that tell a program which multiplexer or agent it runs inside.
/// The daemon may have been started from one, and its terminals are in neither.
/// `LINEAR_TOKEN` is the sweep's alone.
const NOT_OURS: &[&str] = &[
    "TMUX",
    "TMUX_PANE",
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SSE_PORT",
    "LINEAR_TOKEN",
    "SKBD_HANDOFF",
];
const NOT_OURS_PREFIXES: &[&str] = &["HERDR_", "ORCA_"];

/// Whether a variable of the daemon's is kept from its terminals.
fn not_ours(key: &str) -> bool {
    NOT_OURS.contains(&key) || NOT_OURS_PREFIXES.iter().any(|p| key.starts_with(p))
}

/// Names what a daemon was handed as it replaced another.
const HANDOFF_VAR: &str = "SKBD_HANDOFF";

/// Where a daemon writes what it hands its successor.
fn handoff_path(store: &Path) -> PathBuf {
    store.join(format!("daemon.handoff.{}", std::process::id()))
}

/// A new file for a handoff.
fn new_handoff(at: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(at)
}

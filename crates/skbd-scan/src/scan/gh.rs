//! Running a program to its end and keeping what it printed.

use std::process::{Command, Stdio};

use skbd_config::paths;

/// What one program exited with and printed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    /// The exit code, the signal that ended it, or `unknown`.
    pub code: String,
}

impl Output {
    /// A run that exited cleanly and printed `stdout`.
    pub fn ok(stdout: impl Into<String>) -> Self {
        Output { stdout: stdout.into(), stderr: String::new(), code: "0".into() }
    }
}

/// A program that could not be run or exited with a failure.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failed {
    pub message: String,
    pub output: Output,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failed {}

/// The first line of a message.
pub(crate) fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn spawn_problem(cmd: &str, err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::NotFound {
        format!("spawn {cmd} ENOENT")
    } else {
        format!("spawn {cmd}: {err}")
    }
}

fn finish(
    cmd: &str,
    args: &[String],
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
) -> Result<Output, Failed> {
    if status.success() {
        return Ok(Output { stdout, stderr, code: "0".into() });
    }
    let code = match status.code() {
        Some(code) => code.to_string(),
        None => exit_signal(status),
    };
    let message = match stderr.trim() {
        "" => format!("Command failed: {cmd} {}", args.join(" ")),
        said => said.to_string(),
    };
    Err(Failed { message, output: Output { stdout, stderr, code } })
}

#[cfg(unix)]
fn exit_signal(status: std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map_or_else(|| "unknown".to_string(), |signal| format!("signal {signal}"))
}

#[cfg(not(unix))]
fn exit_signal(_status: std::process::ExitStatus) -> String {
    "unknown".to_string()
}

/// Run a program to its end and keep what it printed.
pub fn run(cmd: &str, args: &[String]) -> Result<Output, Failed> {
    let out = Command::new(paths::program(cmd)).args(args).stdin(Stdio::null()).output().map_err(|err| Failed {
        message: spawn_problem(cmd, &err),
        output: Output { code: "unknown".into(), ..Output::default() },
    })?;
    finish(cmd, args, out.status, text_of(&out.stdout), text_of(&out.stderr))
}

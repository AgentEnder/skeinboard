//! Calls to the `gh` program, and what they cost.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::Result;
use regex::Regex;
use serde_json::Value;

use skbd_config::paths;
use skbd_store::rate;

static RATE_LIMIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""rateLimit":\s*(\{[^}]*\})"#).expect("a valid pattern"));
/// A failure on GitHub's side that a retry gets past: a gateway error, or an
/// answer cut off before any of it arrived, which `gh` reports as bad JSON.
static GATEWAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"HTTP 50[234]|unexpected end of JSON input|unexpected EOF").expect("a valid pattern"));
static REFUSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""RATE_LIMIT(ED)?""#).expect("a valid pattern"));
static STEP_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \(.*| of .*").expect("a valid pattern"));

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

/// An error that says which step of the scan failed and what the step saw.
///
/// `detail` is printed under the message, one line each, so a failure in the
/// board's log can be diagnosed without rerunning the scan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failure {
    pub step: String,
    pub message: String,
    pub detail: Vec<String>,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// An error that names the step of the scan that failed.
pub fn failure(step: &str, message: impl Into<String>, detail: Vec<String>) -> Failure {
    Failure { step: step.to_string(), message: message.into(), detail }
}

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

/// `run` in a directory, ended when it takes longer than `limit`.
pub fn run_within(cmd: &str, args: &[String], cwd: &Path, limit: Duration) -> Result<Output, Failed> {
    let failed = |message: String| Failed { message, output: Output { code: "unknown".into(), ..Output::default() } };
    let mut child = Command::new(paths::program(cmd))
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| failed(spawn_problem(cmd, &err)))?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let stderr = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!("{cmd} took longer than {}s", limit.as_secs())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => return Err(failed(err.to_string())),
        }
    };
    let stdout = text_of(&stdout.join().unwrap_or_default());
    let stderr = text_of(&stderr.join().unwrap_or_default());
    finish(cmd, args, status, stdout, stderr)
}

/// Ask GitHub to price a GraphQL query alongside its answer.
pub fn priced(args: &[String]) -> Vec<String> {
    let at = args.iter().position(|a| a.starts_with("query="));
    let (Some(at), Some("graphql")) = (at, args.get(1).map(String::as_str)) else { return args.to_vec() };
    let open = args[at].find('{').map_or(0, |i| i + 1);
    let asked = format!("{} rateLimit {{ cost remaining limit resetAt }} {}", &args[at][..open], &args[at][open..]);
    args.iter().enumerate().map(|(i, a)| if i == at { asked.clone() } else { a.clone() }).collect()
}

/// What is left of the GraphQL allowance, as one answer gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct Allowance {
    pub limit: i64,
    pub remaining: i64,
    /// When the allowance is full again, in seconds since the epoch.
    pub reset: f64,
}

/// The `gh` program for one run, with what the run's GraphQL calls cost.
#[derive(Clone, Debug)]
pub struct Gh {
    pub bin: String,
    /// How long the first retry of a gateway error waits. Each later one waits that much longer.
    pub retry: Duration,
    /// What each step's GraphQL calls cost against the hourly allowance, in points.
    pub spent: Vec<(String, i64)>,
    /// The allowance as each priced answer gave it.
    pub left: Vec<Allowance>,
}

impl Gh {
    pub fn new(bin: impl Into<String>) -> Self {
        Gh { bin: bin.into(), retry: Duration::from_secs(3), spent: Vec::new(), left: Vec::new() }
    }

    /// Count what one priced answer says it cost.
    pub fn spend(&mut self, step: &str, out: &str) {
        let Some(m) = RATE_LIMIT.captures(out) else { return };
        // An answer cut short prices nothing.
        let Ok(priced) = serde_json::from_str::<Value>(&m[1]) else { return };
        let cost = priced["cost"].as_i64().unwrap_or(0);
        match self.spent.iter_mut().find(|(name, _)| name == step) {
            Some((_, total)) => *total += cost,
            None => self.spent.push((step.to_string(), cost)),
        }
        let reset = priced["resetAt"].as_str().and_then(rate::parse_ms).map_or(f64::NAN, |ms| ms as f64 / 1000.0);
        self.left.push(Allowance {
            limit: priced["limit"].as_i64().unwrap_or(0),
            remaining: priced["remaining"].as_i64().unwrap_or(0),
            reset,
        });
    }

    /// `gh`, retried when GitHub answers with a gateway error or cuts its answer off.
    ///
    /// The sweep's query is heavy and GitHub occasionally answers it with a 502.
    /// That is the server having a moment, and one retry a few seconds later
    /// almost always succeeds. Anything else fails straight away.
    pub fn call(&mut self, args: &[String], step: &str) -> Result<Output, Failed> {
        let args = priced(args);
        let mut attempt = 0u32;
        loop {
            match run(&self.bin, &args) {
                Ok(res) => {
                    self.spend(step, &res.stdout);
                    return Ok(res);
                }
                Err(err) => {
                    self.spend(step, &err.output.stdout);
                    if attempt >= 2 || !GATEWAY.is_match(&err.message) {
                        return Err(err);
                    }
                    std::thread::sleep(self.retry * (attempt + 1));
                    attempt += 1;
                }
            }
        }
    }

    /// One GraphQL call through `gh`, with the step named on any failure.
    pub fn graphql(&mut self, step: &str, args: &[String]) -> Result<Value> {
        let mut all = vec!["api".to_string(), "graphql".to_string()];
        all.extend_from_slice(args);
        let res = self
            .call(&all, &STEP_TAIL.replace(step, ""))
            .map_err(|err| failure(step, first_line(&err.message), evidence(&err.output)))?;
        Ok(parse_answer(step, &res)?)
    }

    /// One GraphQL query with no variables.
    pub fn query(&mut self, step: &str, query: &str) -> Result<Value> {
        self.graphql(step, &["-f".to_string(), format!("query={query}")])
    }

    /// A GraphQL call whose answer is used even when `gh` exits with a failure.
    ///
    /// One ref that is gone, or is neither an issue nor a PR, makes `gh` exit
    /// non-zero while still printing the rest.
    pub fn partial(&mut self, cost: &str, query: &str) -> Result<Output, Failed> {
        let args = ["api", "graphql", "-f"].iter().map(|a| a.to_string()).chain([format!("query={query}")]);
        match self.call(&args.collect::<Vec<_>>(), cost) {
            Err(err) if !err.output.stdout.trim().is_empty() => Ok(err.output),
            other => other,
        }
    }
}

fn clip(text: &str, n: usize) -> String {
    let count = text.chars().count();
    if count > n {
        format!("{}… ({count} chars)", text.chars().take(n).collect::<String>())
    } else {
        text.to_string()
    }
}

/// What one `gh` call exited with and printed, as detail lines.
pub fn evidence(res: &Output) -> Vec<String> {
    // A spent allowance explains itself, and the quota line says when it is back.
    if REFUSED.is_match(&res.stdout) {
        return vec!["GitHub refused the query: the GraphQL allowance is spent".to_string()];
    }
    let code = if res.code.is_empty() { "0" } else { &res.code };
    let mut lines =
        vec![format!("gh exit {code}, stdout {} byte(s), stderr {} byte(s)", res.stdout.len(), res.stderr.len())];
    if !res.stdout.trim().is_empty() {
        let starts = Value::String(clip(res.stdout.trim(), 300));
        lines.push(format!("stdout starts {starts}"));
    }
    let said: Vec<&str> = res.stderr.trim().split('\n').filter(|line| !line.is_empty()).collect();
    for line in &said[said.len().saturating_sub(6)..] {
        lines.push(format!("stderr | {}", clip(line, 300)));
    }
    lines
}

/// The parsed body of one `gh api graphql` answer.
pub fn parse_answer(step: &str, res: &Output) -> Result<Value, Failure> {
    if res.stdout.trim().is_empty() {
        return Err(failure(step, "gh printed nothing", evidence(res)));
    }
    serde_json::from_str(&res.stdout)
        .map_err(|err| failure(step, format!("gh printed something that is not JSON ({err})"), evidence(res)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn caught(res: Output) -> Option<Failure> {
        parse_answer("github sweep", &res).err()
    }

    #[test]
    fn an_empty_answer_names_the_step_and_keeps_stderr() {
        let err =
            caught(Output { stdout: String::new(), stderr: "approval denied\n".into(), code: "0".into() }).unwrap();
        assert_eq!(err.step, "github sweep");
        assert_eq!(err.message, "gh printed nothing");
        assert_eq!(err.detail, ["gh exit 0, stdout 0 byte(s), stderr 16 byte(s)", "stderr | approval denied"]);
    }

    #[test]
    fn a_non_json_answer_shows_how_it_starts() {
        let err = caught(Output::ok("<html>")).unwrap();
        assert_eq!(err.detail, ["gh exit 0, stdout 6 byte(s), stderr 0 byte(s)", "stdout starts \"<html>\""]);
        assert!(err.message.starts_with("gh printed something that is not JSON ("));
    }

    #[test]
    fn a_good_answer_parses() {
        assert_eq!(parse_answer("x", &Output::ok("{\"data\":{}}")).unwrap(), json!({ "data": {} }));
    }

    #[test]
    fn a_refused_query_is_not_dumped_as_evidence() {
        let res = Output {
            stdout: r#"{"errors":[{"type":"RATE_LIMIT","code":"graphql_rate_limit"}]}"#.into(),
            stderr: String::new(),
            code: "1".into(),
        };
        assert_eq!(evidence(&res), ["GitHub refused the query: the GraphQL allowance is spent"]);
    }

    #[test]
    fn evidence_keeps_the_last_six_lines_of_stderr_and_clips_long_ones() {
        let stderr = (1..=8).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let lines = evidence(&Output { stdout: "x".repeat(400), stderr, code: "1".into() });
        assert_eq!(lines.len(), 8);
        assert!(lines[1].ends_with("… (400 chars)\""));
        assert_eq!(lines[2], "stderr | line 3");
        assert_eq!(lines[7], "stderr | line 8");
    }

    #[test]
    fn a_failure_carries_its_step_and_detail() {
        let err = failure("github sweep", "gh said no", vec!["a".into()]);
        assert_eq!((err.step.as_str(), err.to_string().as_str(), err.detail.len()), ("github sweep", "gh said no", 1));
    }

    #[test]
    fn a_graphql_query_is_priced_and_anything_else_is_left_alone() {
        let args: Vec<String> =
            ["api", "graphql", "-f", "query=query($n: Int!) { viewer { login } }"].map(String::from).into();
        assert_eq!(
            priced(&args)[3],
            "query=query($n: Int!) { rateLimit { cost remaining limit resetAt }  viewer { login } }"
        );
        let rest: Vec<String> = ["api", "rate_limit"].map(String::from).into();
        assert_eq!(priced(&rest), rest);
    }

    #[test]
    fn each_priced_answer_adds_to_its_step_and_records_the_allowance() {
        let mut gh = Gh::new("gh");
        let out =
            r#"{"data":{"rateLimit": {"cost":3,"remaining":4000,"limit":5000,"resetAt":"2026-12-02T19:25:00Z"}}}"#;
        gh.spend("github sweep", out);
        gh.spend("github sweep", out);
        gh.spend("read of comments", "{\"data\":{\"rateLimit\": {\"cost\":");
        assert_eq!(gh.spent, [("github sweep".to_string(), 6)]);
        assert_eq!(gh.left.len(), 2);
        assert_eq!(gh.left[0], Allowance { limit: 5000, remaining: 4000, reset: 1796239500.0 });
    }

    #[cfg(unix)]
    #[test]
    fn a_gateway_error_is_retried_and_any_other_failure_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            use std::os::unix::fs::PermissionsExt;
            let file = tmp.path().join(name);
            std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file.to_string_lossy().into_owned()
        };
        let count = tmp.path().join("count");
        let flaky = script(
            "flaky",
            &format!(
                "echo x >> {0}\nif [ $(wc -l < {0}) -lt 3 ]; then echo 'gh: HTTP 502' >&2; exit 1; fi\necho '{{\"data\":{{}}}}'",
                count.display()
            ),
        );
        let mut gh = Gh { retry: Duration::from_millis(1), ..Gh::new(flaky) };
        assert_eq!(gh.query("github sweep", "{ viewer { login } }").unwrap(), json!({ "data": {} }));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 3);

        // An answer cut off on the way is retried the same way.
        std::fs::remove_file(&count).unwrap();
        let cut = script(
            "cut",
            &format!(
                "echo x >> {0}\nif [ $(wc -l < {0}) -lt 2 ]; then echo 'unexpected end of JSON input' >&2; exit 1; fi\necho '{{\"data\":{{}}}}'",
                count.display()
            ),
        );
        let mut gh = Gh { retry: Duration::from_millis(1), ..Gh::new(cut) };
        assert_eq!(gh.query("github sweep", "{ viewer { login } }").unwrap(), json!({ "data": {} }));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 2);

        let broken = script("broken", "echo 'gh: Not Found (HTTP 404)' >&2\necho 'more' >&2\nexit 1");
        let mut gh = Gh { retry: Duration::from_millis(1), ..Gh::new(broken) };
        let err = gh.query("refetch of t-1", "{ viewer { login } }").unwrap_err();
        let err = err.downcast_ref::<Failure>().unwrap();
        assert_eq!((err.step.as_str(), err.message.as_str()), ("refetch of t-1", "gh: Not Found (HTTP 404)"));
        assert_eq!(err.detail[0], "gh exit 1, stdout 0 byte(s), stderr 30 byte(s)");

        let missing = Gh::new(tmp.path().join("nope").to_string_lossy().into_owned()).query("x", "{ a }").unwrap_err();
        assert!(missing.to_string().ends_with("ENOENT"));
    }
}

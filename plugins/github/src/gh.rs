//! Calls to the `gh` program, and what they cost.

use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde_json::Value;
use skbd_plugin_api::{Allowance, Failure, Limit, Plan, Spent, failure};

use crate::{Host, parse_ms};

static HEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^x-ratelimit-(limit|remaining|reset):\s*(\d+)").expect("a valid pattern"));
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

/// The first line of a message.
pub fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}
/// Ask GitHub to price a GraphQL query alongside its answer.
pub fn priced(args: &[String]) -> Vec<String> {
    let at = args.iter().position(|a| a.starts_with("query="));
    let (Some(at), Some("graphql")) = (at, args.get(1).map(String::as_str)) else { return args.to_vec() };
    let open = args[at].find('{').map_or(0, |i| i + 1);
    let asked = format!("{} rateLimit {{ cost remaining limit resetAt }} {}", &args[at][..open], &args[at][open..]);
    args.iter().enumerate().map(|(i, a)| if i == at { asked.clone() } else { a.clone() }).collect()
}

/// The `gh` program for one run, with what the run's GraphQL calls cost.
pub struct Gh {
    host: Box<dyn Host + Send>,
    /// How long the first retry of a gateway error waits, in milliseconds.
    /// Each later one waits that much longer.
    pub retry: u64,
    /// What each step's GraphQL calls cost against the hourly allowance, in points.
    pub spent: Vec<(String, i64)>,
    /// The allowance as each priced answer gave it.
    pub left: Vec<Allowance>,
}

impl Gh {
    pub fn new(host: impl Host + Send + 'static) -> Self {
        Gh { host: Box::new(host), retry: 3000, spent: Vec::new(), left: Vec::new() }
    }

    /// Run `gh` once, as it is, with nothing priced and nothing retried.
    pub fn run(&self, args: &[String]) -> Result<Output, Failed> {
        self.host.gh(args)
    }

    /// GitHub's own count of what is left, with the GraphQL counter as a
    /// GraphQL answer's headers give it, which a refused query still carries.
    pub fn allowance(&mut self) -> Option<Value> {
        let args = |args: &[&str]| args.iter().map(|arg| (*arg).to_string()).collect::<Vec<_>>();
        let answer: Value = serde_json::from_str(&self.run(&args(&["api", "rate_limit"])).ok()?.stdout).ok()?;
        if !answer["resources"].is_object() {
            return None;
        }
        let out = match self.run(&args(&["api", "graphql", "-i", "-f", "query={ rateLimit { remaining } }"])) {
            Ok(res) => res.stdout,
            Err(err) => err.output.stdout,
        };
        let head = |name: &str| {
            HEADER.captures_iter(&out).find(|m| m[1].eq_ignore_ascii_case(name)).and_then(|m| m[2].parse::<i64>().ok())
        };
        if let (Some(limit), Some(remaining), Some(reset)) = (head("limit"), head("remaining"), head("reset")) {
            self.left.push(Allowance { limit, remaining, reset: reset as f64 });
        }
        Some(answer)
    }

    /// What is left of the Copilot plan this account has, when it has one.
    pub fn copilot(&mut self) -> Option<Plan> {
        let args: Vec<String> = ["api", "copilot_internal/user"].map(str::to_string).to_vec();
        let answer: Value = serde_json::from_str(&self.run(&args).ok()?.stdout).ok()?;
        let quota = &answer["quota_snapshots"]["premium_interactions"];
        let finite = |v: &Value| v.as_f64().filter(|n| n.is_finite());
        let left = finite(&quota["percent_remaining"])?;
        let text = |key: &str| answer[key].as_str().map(str::to_string);
        let limit = Limit {
            name: "premium requests".into(),
            used: 100.0 - left.floor(),
            resets_at: text("quota_reset_date_utc"),
            remaining: finite(&quota["remaining"]),
            entitlement: finite(&quota["entitlement"]),
            ..Limit::default()
        };
        let unlimited = quota["unlimited"] == Value::Bool(true);
        Some(Plan {
            id: "copilot".into(),
            title: "Copilot".into(),
            plan: text("copilot_plan"),
            unlimited,
            limits: if unlimited { Vec::new() } else { vec![limit] },
            ..Plan::default()
        })
    }

    /// What the calls since the last asking cost.
    pub fn take_spent(&mut self) -> Spent {
        Spent { steps: std::mem::take(&mut self.spent), left: std::mem::take(&mut self.left) }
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
        let reset = priced["resetAt"].as_str().and_then(parse_ms).map_or(f64::NAN, |ms| ms as f64 / 1000.0);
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
            match self.host.gh(&args) {
                Ok(res) => {
                    self.spend(step, &res.stdout);
                    return Ok(res);
                }
                Err(err) => {
                    self.spend(step, &err.output.stdout);
                    if attempt >= 2 || !GATEWAY.is_match(&err.message) {
                        return Err(err);
                    }
                    self.host.wait(self.retry * u64::from(attempt + 1));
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
        let mut gh = Gh::new(crate::tests::Never);
        let out =
            r#"{"data":{"rateLimit": {"cost":3,"remaining":4000,"limit":5000,"resetAt":"2026-12-02T19:25:00Z"}}}"#;
        gh.spend("github sweep", out);
        gh.spend("github sweep", out);
        gh.spend("read of comments", "{\"data\":{\"rateLimit\": {\"cost\":");
        assert_eq!(gh.spent, [("github sweep".to_string(), 6)]);
        assert_eq!(gh.left.len(), 2);
        assert_eq!(gh.left[0], Allowance { limit: 5000, remaining: 4000, reset: 1796239500.0 });
    }

    /// A host whose first answers fail with what it was given.
    struct Flaky {
        fails: std::sync::Mutex<Vec<&'static str>>,
        waits: std::sync::Arc<std::sync::Mutex<Vec<u64>>>,
    }

    impl Host for Flaky {
        fn gh(&self, _args: &[String]) -> Result<Output, Failed> {
            match self.fails.lock().unwrap().pop() {
                Some(said) => Err(Failed {
                    message: said.lines().next().unwrap_or_default().to_string(),
                    output: Output { stderr: said.to_string(), code: "1".into(), ..Output::default() },
                }),
                None => Ok(Output::ok("{\"data\":{}}")),
            }
        }

        fn wait(&self, milliseconds: u64) {
            self.waits.lock().unwrap().push(milliseconds);
        }
    }

    fn flaky(fails: &[&'static str]) -> (Gh, std::sync::Arc<std::sync::Mutex<Vec<u64>>>) {
        let waits = std::sync::Arc::default();
        let host = Flaky { fails: std::sync::Mutex::new(fails.to_vec()), waits: std::sync::Arc::clone(&waits) };
        (Gh { retry: 10, ..Gh::new(host) }, waits)
    }

    /// A host that answers every call with one text.
    struct Says(&'static str);

    impl Host for Says {
        fn gh(&self, _args: &[String]) -> Result<Output, Failed> {
            Ok(Output::ok(self.0))
        }

        fn wait(&self, _milliseconds: u64) {}
    }

    #[test]
    fn the_copilot_plan_is_read_from_what_github_says_is_left() {
        let counted = r#"{ "copilot_plan": "business", "quota_reset_date_utc": "2027-01-01T00:00:00Z",
            "quota_snapshots": { "premium_interactions":
                { "percent_remaining": 60.4, "remaining": 181, "entitlement": 300, "unlimited": false } } }"#;
        let plan = Gh::new(Says(counted)).copilot().unwrap();
        assert_eq!((plan.id.as_str(), plan.plan.as_deref(), plan.unlimited), ("copilot", Some("business"), false));
        let limit = &plan.limits[0];
        assert_eq!((limit.used, limit.remaining, limit.entitlement), (40.0, Some(181.0), Some(300.0)));
        assert_eq!(limit.resets_at.as_deref(), Some("2027-01-01T00:00:00Z"));

        let free =
            r#"{ "quota_snapshots": { "premium_interactions": { "percent_remaining": 100, "unlimited": true } } }"#;
        let plan = Gh::new(Says(free)).copilot().unwrap();
        assert!(plan.unlimited && plan.limits.is_empty());
        assert_eq!(Gh::new(Says("{}")).copilot(), None, "an account with no plan has no chip");
    }

    #[test]
    fn a_gateway_error_is_retried_and_any_other_failure_is_not() {
        let (mut gh, waits) = flaky(&["gh: HTTP 502", "gh: HTTP 502"]);
        assert_eq!(gh.query("github sweep", "{ viewer { login } }").unwrap(), json!({ "data": {} }));
        assert_eq!(*waits.lock().unwrap(), [10, 20], "each retry waits longer than the last");

        // An answer cut off on the way is retried the same way.
        let (mut gh, waits) = flaky(&["unexpected end of JSON input"]);
        assert_eq!(gh.query("github sweep", "{ viewer { login } }").unwrap(), json!({ "data": {} }));
        assert_eq!(waits.lock().unwrap().len(), 1);

        let (mut gh, waits) = flaky(&["gh: HTTP 502", "gh: HTTP 502", "gh: HTTP 502"]);
        assert!(gh.query("github sweep", "{ viewer { login } }").is_err(), "it gives up after two retries");
        assert_eq!(waits.lock().unwrap().len(), 2);

        let (mut gh, waits) = flaky(&["gh: Not Found (HTTP 404)\nmore"]);
        let err = gh.query("refetch of t-1", "{ viewer { login } }").unwrap_err();
        let err = err.downcast_ref::<Failure>().unwrap();
        assert_eq!((err.step.as_str(), err.message.as_str()), ("refetch of t-1", "gh: Not Found (HTTP 404)"));
        assert_eq!(err.detail[0], "gh exit 1, stdout 0 byte(s), stderr 29 byte(s)");
        assert!(waits.lock().unwrap().is_empty());
    }
}

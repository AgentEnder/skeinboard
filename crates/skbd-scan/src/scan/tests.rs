//! The run loop against a fake `gh`, a canned Linear and a store in a temp dir.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use super::linear::tests::lin_fixture;
use super::*;
use skbd_store::model::{Agent, MuxBlock};

const PRICE: &str = r#""rateLimit":{"cost":7,"remaining":3900,"limit":5000,"resetAt":"2099-01-01T00:00:00Z"}"#;

/// How the fake `gh` answers a call whose arguments hold a pattern.
enum Answer {
    Prints(Value),
    Fails(&'static str),
}

struct Fixture {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    env: Env,
}

/// `gh` as the GitHub plugin reaches it: the fake program a test wrote.
struct Runs(String);

impl skbd_plugin_github::Host for Runs {
    fn gh(&self, args: &[String]) -> Result<skbd_plugin_github::Output, skbd_plugin_github::Failed> {
        let output = |o: Output| skbd_plugin_github::Output { stdout: o.stdout, stderr: o.stderr, code: o.code };
        gh::run(&self.0, args)
            .map(output)
            .map_err(|err| skbd_plugin_github::Failed { message: err.message, output: output(err.output) })
    }

    fn wait(&self, _milliseconds: u64) {}
}

/// Linear as the plugin reaches it, answering from a test.
struct Canned {
    token: Option<String>,
    call: LinearCall,
}

type LinearCall = Box<dyn Fn(&str, &str, &Value) -> Result<Value>>;

// SAFETY: a test runs its fixture on one thread, and the provider never leaves it.
unsafe impl Send for Canned {}

impl skbd_plugin_linear::Host for Canned {
    fn env(&self, name: &str) -> Option<String> {
        self.token.clone().filter(|_| name == "LINEAR_TOKEN")
    }

    fn post(&self, _url: &str, authorization: &str, body: &str) -> Result<(u16, String)> {
        let sent: Value = serde_json::from_str(body)?;
        let answer = (self.call)(authorization, sent["query"].as_str().unwrap_or_default(), &sent["variables"])?;
        Ok((200, answer.to_string()))
    }
}

impl Fixture {
    /// Put the Linear plugin in the sweep, with this token and these answers.
    fn linear(&self, token: Option<&str>, call: impl Fn(&str, &str, &Value) -> Result<Value> + 'static) {
        let host = Canned { token: token.map(str::to_string), call: Box::new(call) };
        let mut loaded = self.env.plugins.loaded.lock().unwrap();
        loaded.retain(|plugin| plugin.manifest().name != "linear");
        // Linear comes after GitHub, as it does in the board.
        let at = loaded.len().min(1);
        loaded.insert(at, Box::new(skbd_plugin_linear::Linear::new(host)));
    }

    fn run(&self, args: &[&str]) -> Outcome {
        run_in(&self.env, &strings(args))
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default()
    }

    fn front(&self, id: &str) -> Front {
        self.env.store.read(id).unwrap().front.unwrap()
    }

    fn keep(&self, front: Front, body: &str) {
        self.env.store.write(&front.id.clone(), &front, body).unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("store").join("board.log")).unwrap()
    }
}

/// A fake `gh` that answers by the first pattern its arguments hold.
fn fake_gh(dir: &Path, routes: &[(&str, Answer)]) -> String {
    let rate = json!({ "resources": {
        "core": { "limit": 5000, "remaining": 4990, "reset": 4070908800u64 },
        "graphql": { "limit": 5000, "remaining": 4000, "reset": 4070908800u64 },
    } });
    std::fs::write(dir.join("rate.json"), rate.to_string()).unwrap();
    let mut script = format!("#!/bin/sh\necho \"$*\" >> '{0}/calls'\ncase \"$*\" in\n", dir.display());
    for (n, (pattern, answer)) in routes.iter().enumerate() {
        match answer {
            Answer::Prints(body) => {
                std::fs::write(dir.join(format!("route{n}.json")), body.to_string()).unwrap();
                script.push_str(&format!("  *\"{pattern}\"*) cat '{}/route{n}.json';;\n", dir.display()));
            }
            Answer::Fails(said) => script.push_str(&format!("  *\"{pattern}\"*) echo '{said}' >&2; exit 1;;\n")),
        }
    }
    script.push_str(&format!("  *\"api rate_limit\"*) cat '{}/rate.json';;\n", dir.display()));
    script.push_str("  *copilot_internal*) exit 1;;\n  *) echo '{\"data\":{}}';;\nesac\n");
    let file = dir.join("gh");
    // Written from outside, because Linux will not run a file that is open for
    // writing, and a test forking meanwhile holds it open.
    let write = r#"printf %s "$2" > "$1" && chmod 755 "$1""#;
    assert!(
        std::process::Command::new("sh").args(["-c", write, "sh"]).arg(&file).arg(script).status().unwrap().success()
    );
    file.to_string_lossy().into_owned()
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

fn fixture(routes: &[(&str, Answer)]) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let env = Env {
        store: Store::at(dir.join("store")),
        gh_bin: fake_gh(&dir, routes),
        org: None,
        gh_limit: 100,
        linear_limit: 100,
        repos: Some(Repos::default()),
        hooks: Hooks::none(),
        plugins: Plugins::default(),
        spent: Mutex::default(),
    };
    let fx = Fixture { _tmp: tmp, dir, env };
    let mut github = skbd_plugin_github::Github::new(Runs(fx.env.gh_bin.clone()));
    github.gh.retry = 1;
    fx.env.plugins.loaded.lock().unwrap().push(Box::new(github));
    fx.linear(None, |_, _, _| panic!("linear is not asked without a token"));
    fx
}

fn priced_data(data: Value) -> Value {
    let mut answer: Value = serde_json::from_str(&format!("{{\"data\":{{{PRICE}}}}}")).unwrap();
    answer["data"].as_object_mut().unwrap().extend(data.as_object().unwrap().clone());
    answer
}

fn issue_node(n: u32) -> Value {
    json!({
        "url": format!("https://github.com/o/r/issues/{n}"),
        "title": "a bug",
        "state": "OPEN",
        "updatedAt": "2026-11-01T00:00:00Z",
        "assignees": { "nodes": [{ "login": "me" }] },
    })
}

fn pr_node(n: u32, author: &str, closes: Option<u32>) -> Value {
    let closing: Vec<Value> =
        closes.iter().map(|n| json!({ "url": format!("https://github.com/o/r/issues/{n}") })).collect();
    json!({
        "url": format!("https://github.com/o/r/pull/{n}"),
        "title": "the fix",
        "state": "OPEN",
        "updatedAt": "2026-11-02T00:00:00Z",
        "author": { "login": author },
        "closingIssuesReferences": { "nodes": closing },
    })
}

fn swept(issues: Vec<Value>, prs: Vec<Value>) -> Answer {
    Answer::Prints(priced_data(json!({
        "viewer": { "login": "me" },
        "issues": { "nodes": issues },
        "prs": { "nodes": prs },
    })))
}

fn stored_pr(n: u32) -> Ref {
    let url = format!("https://github.com/o/r/pull/{n}");
    Ref { state: Some("open".into()), ..Ref::new(format!("github:o/r#{n}"), "pr", Some(&url)) }
}

fn task(id: &str, status: &str, created: &str, refs: Vec<Ref>) -> Front {
    Front { id: id.into(), status: status.into(), created: Some(created.into()), refs, ..Front::default() }
}

/// What GitHub answers a sweep with, for the fixture below.
fn gh_fixture() -> Value {
    json!({
        "issues": {
            "nodes": [
                {
                    "url": "https://github.com/nrwl/nx/issues/36629",
                    "title": "a bug",
                    "state": "OPEN",
                    "labels": { "nodes": [{ "name": "type: bug" }] },
                },
                null,
                { "title": "no url, skipped" },
            ],
        },
        "prs": {
            "nodes": [
                {
                    "url": "https://github.com/nrwl/nx/pull/37730",
                    "title": "the fix",
                    "state": "OPEN",
                    "isDraft": true,
                    "mergeable": "MERGEABLE",
                    "mergeStateStatus": "BEHIND",
                    "reviewDecision": "REVIEW_REQUIRED",
                    "headRefName": "fix/x",
                    "baseRefName": "master",
                    "closingIssuesReferences": { "nodes": [{ "url": "https://github.com/nrwl/nx/issues/36629" }] },
                    "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] },
                },
            ],
        },
    })
}

#[test]
fn end_to_end_a_ticket_two_issues_and_a_pr_become_one_task() {
    let (gh, lin) = (skbd_plugin_github::parse_github(&gh_fixture()), skbd_plugin_linear::parse(&lin_fixture()));
    let items: Vec<Ref> = gh.items.into_iter().chain(lin.items).collect();
    let edges: Vec<(String, String)> = gh.edges.into_iter().chain(lin.edges).collect();
    assert_eq!(group_work(&items, &edges, &[]).len(), 1, "three refs, one piece of work");
}

#[test]
fn flags_take_a_value_after_them_or_an_equals_sign() {
    let f = Flags::parse(&strings(&["--task", "t-1", "--no-linear", "--json=", "extra", "--dry-run"]));
    assert_eq!(f.text("task"), Some("t-1"));
    assert!(f.on("no-linear") && f.on("dry-run"));
    assert!(!f.on("json"), "an empty value is off");
    assert_eq!(f.text("no-linear"), None, "a bare flag has no text");
    assert_eq!(f.rest, ["extra"]);
    assert_eq!(Flags::parse(&strings(&["--task=t-2"])).text("task"), Some("t-2"));
}

#[test]
fn help_names_the_scope_and_asks_github_nothing() {
    let mut fx = fixture(&[]);
    let out = fx.run(&["--help"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.starts_with("skbd scan refreshes the task store from every provider.\n"));
    assert!(out.stdout.contains("Scope: everything of yours (`skbd config set github.org <org>`)."));
    assert_eq!(fx.calls(), "");
    fx.env.org = Some("nrwl".into());
    assert!(fx.run(&["--help"]).stdout.contains("Scope: org:nrwl ("));
}

#[test]
fn a_sweep_makes_one_task_of_an_issue_and_the_pr_that_closes_it() {
    let comments = json!({ "data": {
        "viewer": { "login": "me" },
        "f0": { "issue": { "comments": { "nodes": [
            { "url": "u", "createdAt": "2026-11-03T00:00:00Z", "body": "any news?", "author": { "login": "ada", "__typename": "User" } },
        ] } } },
        "f1": { "pullRequest": { "comments": { "nodes": [] }, "reviews": { "nodes": [] } } },
    } });
    let mut fx = fixture(&[
        ("issues: search", swept(vec![issue_node(1)], vec![pr_node(2, "me", Some(1))])),
        ("comments(last: 30)", Answer::Prints(comments)),
    ]);
    fx.env.hooks =
        Hooks { sweep_agents: Box::new(|_| vec!["closed 1 finished agent(s)".to_string()]), ..Hooks::none() };

    let out = fx.run(&[]);
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        "github 2 item(s), linear 0 item(s), 1 link edge(s)\n\
         correlated into 1 task(s)\n\
         \x20 new 1   updated 0   merged 0   files written 1\n\
         \x20 + t-o-r-1  github:o/r#1 github:o/r#2\n\
         \x20 ! linear skipped: LINEAR_TOKEN not set, so tickets are missing\n\
         \x20 ! closed 1 finished agent(s)\n"
    );
    let front = fx.front("t-o-r-1");
    assert_eq!((front.status.as_str(), front.title.as_str()), ("pr-open", "a bug"));
    assert_eq!(front.ref_keys(), ["github:o/r#1", "github:o/r#2"]);
    assert_eq!(front.refs[1].author.as_deref(), Some("me"));

    let said = fx.env.store.read_feedback("github:o/r#1").unwrap();
    assert_eq!(said.stamp.as_deref(), Some("2026-11-01T00:00:00Z"));
    assert_eq!(said.items[0].author.as_deref(), Some("ada"));

    let calls = fx.calls();
    for search in ["assignee:@me is:issue is:open", "author:@me is:pr is:open", "assignee:@me is:pr is:open"] {
        assert!(calls.contains(&format!("-f q={search} -F n=25")), "each search is its own call: {search}");
    }
    assert!(calls.contains("rateLimit { cost remaining limit resetAt }"), "the sweep is priced");

    let kept = rate::read(&fx.env.store).unwrap();
    assert_eq!(kept.graphql.unwrap().remaining, 3900, "the lowest allowance still running is the one kept");
    assert!(fx.log().contains("quota     sweep cost 7 · 3900 of 5000 left until "), "{}", fx.log());
    assert!(fx.log().contains("github sweep 7 · rest 4990 left"), "{}", fx.log());

    let again = fx.run(&["--no-cleanup"]);
    assert!(again.stdout.contains("  new 0   updated 1   merged 0   files written 0\n"), "{}", again.stdout);
    assert!(!again.stdout.contains("finished agent"), "no cleanup leaves the agents alone");
    assert_eq!(fx.calls().matches("f0: repository").count(), 1, "a ref that has not moved is not read again");
}

#[test]
fn a_dry_run_reports_and_writes_nothing() {
    let fx = fixture(&[("issues: search", swept(vec![issue_node(1)], vec![pr_node(2, "me", Some(1))]))]);
    let out = fx.run(&["--dry-run", "--json"]);
    let summary: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(
        summary,
        json!({
            "scanned": { "github": 2, "linear": 0, "edges": 1 },
            "tasks": 1,
            "create": 1,
            "update": 0,
            "merge": 0,
            "notes": ["linear skipped: LINEAR_TOKEN not set, so tickets are missing"],
            "dryRun": true,
        })
    );
    assert!(out.stdout.starts_with("{\n  \"scanned\": {\n    \"github\": 2,"));
    assert!(fx.env.store.list(true).is_empty());
    assert!(!fx.calls().contains("rate_limit"), "a dry run does not record the allowance");
    let told = fx.run(&["--dry-run", "--no-linear"]).stdout;
    assert!(told.ends_with("  ! linear skipped (--no-linear)\n(dry run, nothing written)\n"), "{told}");
}

#[test]
fn a_review_that_was_dismissed_and_threads_that_were_resolved_clear_on_the_next_sweep() {
    let fx = fixture(&[("issues: search", swept(vec![], vec![pr_node(2, "me", None)]))]);
    let stored = Ref {
        review_decision: Some("CHANGES_REQUESTED".into()),
        open_threads: 2,
        ci: Some("failing".into()),
        ..stored_pr(2)
    };
    fx.keep(task("t-o-r-2", "pr-open", "2026-01-01", vec![stored]), "notes\n");
    let out = fx.run(&["--no-cleanup"]);
    assert!(out.stdout.contains("  new 0   updated 1   merged 0   files written 1\n"), "{}", out.stdout);
    let r = &fx.front("t-o-r-2").refs[0];
    assert_eq!((r.review_decision.as_deref(), r.open_threads, r.ci.as_deref()), (None, 0, Some("none")));
    assert_eq!(fx.env.store.read("t-o-r-2").unwrap().body.trim(), "notes");
}

#[test]
fn held_runs_and_optional_failures_are_asked_about_by_name() {
    let mut failing = pr_node(7, "c", None);
    failing["commits"] = json!({ "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] });
    let held = json!({ "data": { "r1": { "pullRequest": { "commits": { "nodes": [{ "commit": { "checkSuites": { "nodes": [
        { "conclusion": "ACTION_REQUIRED", "app": { "slug": "github-actions" } },
    ] } } }] } } } } });
    let optional = json!({ "data": { "r0": { "pullRequest": { "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "contexts": { "nodes": [
        { "conclusion": "SUCCESS", "isRequired": true },
        { "conclusion": "FAILURE", "isRequired": false },
    ] } } } }] } } } } });
    let fx = fixture(&[
        ("issues: search", swept(vec![], vec![failing, pr_node(8, "c", None)])),
        ("checkSuites", Answer::Prints(held)),
        ("isRequired", Answer::Prints(optional)),
    ]);
    let out = fx.run(&["--no-cleanup"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let seven = &fx.front("t-o-r-7").refs[0];
    assert_eq!((seven.ci.as_deref(), seven.ci_optional, seven.theirs), (Some("passing"), 1, true));
    assert_eq!(fx.front("t-o-r-8").refs[0].ci.as_deref(), Some("approval"));
}

#[test]
fn a_gh_failure_names_its_step_and_what_gh_said() {
    let fx = fixture(&[("issues: search", Answer::Fails("gh: Bad credentials (HTTP 401)"))]);
    let out = fx.run(&[]);
    assert_eq!(out.code, 1);
    assert_eq!(
        out.stderr,
        "skbd scan: github sweep: gh: Bad credentials (HTTP 401)\n\
         \x20 gh exit 1, stdout 0 byte(s), stderr 31 byte(s)\n\
         \x20 stderr | gh: Bad credentials (HTTP 401)\n"
    );
    assert_eq!(out.stdout, "");
    assert!(fx.calls().contains("api rate_limit"), "the allowance is recorded after a failure too");
}

#[test]
fn an_unresolved_token_stops_the_sweep() {
    let fx = fixture(&[("issues: search", swept(vec![], vec![]))]);
    fx.linear(Some("secret://op/linear"), |_, _, _| panic!("an unresolved token is never sent"));
    let out = fx.run(&[]);
    assert_eq!(out.code, 1);
    assert_eq!(
        out.stderr,
        "skbd scan: LINEAR_TOKEN holds a secret:// reference and not a token, so Linear cannot be read\n"
    );
    assert_eq!(fx.run(&["--no-linear", "--no-cleanup"]).code, 0, "unless Linear is skipped outright");
}

fn ticket(key: &str, pr: Option<u32>) -> Value {
    let attached: Vec<Value> = pr
        .iter()
        .map(|n| json!({ "url": format!("https://github.com/o/r/pull/{n}"), "sourceType": "github" }))
        .collect();
    json!({
        "identifier": key,
        "title": "the ticket",
        "description": "do the thing",
        "url": format!("https://linear.app/x/issue/{key}/slug"),
        "updatedAt": "2026-11-04T00:00:00Z",
        "state": { "name": "In Progress", "type": "started" },
        "assignee": { "isMe": true, "name": "Me" },
        "attachments": { "nodes": attached },
    })
}

#[test]
fn a_ticket_joins_the_pr_linear_attached_to_it() {
    let fx = fixture(&[("issues: search", swept(vec![issue_node(1)], vec![pr_node(2, "me", Some(1))]))]);
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = Rc::clone(&asked);
    fx.linear(Some("lin_api_secret"), move |token, query, variables| {
        assert_eq!(token, "lin_api_secret");
        seen.borrow_mut().push(format!("{query} {variables}"));
        if query.contains("assignedIssues") {
            return Ok(json!({ "data": { "viewer": { "assignedIssues": { "nodes": [ticket("NXC-1", Some(2))] } } } }));
        }
        Ok(json!({ "data": { "t0": { "comments": { "nodes": [
            { "url": "l1", "body": "is this still wanted?", "createdAt": "2026-11-05T00:00:00Z", "user": { "name": "Ada", "isMe": false } },
        ] } } } }))
    });

    let out = fx.run(&["--no-cleanup"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stdout.starts_with("github 2 item(s), linear 1 item(s), 2 link edge(s)\ncorrelated into 1 task(s)\n"),
        "{}",
        out.stdout
    );
    let front = fx.front("t-o-r-1");
    assert_eq!(front.ref_keys(), ["github:o/r#1", "linear:NXC-1", "github:o/r#2"]);
    assert_eq!(front.refs[1].state_type.as_deref(), Some("started"));
    assert_eq!(fx.env.store.read_ticket_text("NXC-1").as_deref(), Some("do the thing"));
    assert_eq!(fx.env.store.read_feedback("linear:NXC-1").unwrap().items[0].author.as_deref(), Some("Ada"));
    assert_eq!(
        fx.env.store.read_ticket_comments("NXC-1").unwrap().text,
        "### Ada, 2026-11-05T00:00:00Z\n\nis this still wanted?"
    );
    assert!(asked.borrow()[0].ends_with("{\"n\":100}"), "the sweep passes its limit as a variable");
    assert!(!fx.calls().contains("lin_api_secret"), "the token never reaches a command line");
    assert!(!fx.log().contains("lin_api_secret"), "nor the log");
}

#[test]
fn a_linear_outage_does_not_cost_the_github_half() {
    let fx = fixture(&[("issues: search", swept(vec![issue_node(1)], vec![]))]);
    fx.linear(Some("lin_api_secret"), |_, _, _| anyhow::bail!("linear HTTP 503"));
    let out = fx.run(&["--no-cleanup"]);
    assert!(out.stdout.contains("  ! linear skipped: linear HTTP 503\n"), "{}", out.stdout);
    assert_eq!(fx.front("t-o-r-1").status, "triaged");
}

#[test]
fn a_task_whose_refs_all_moved_is_folded_into_the_one_that_took_them() {
    let fx = fixture(&[("issues: search", swept(vec![issue_node(1)], vec![pr_node(2, "me", Some(1))]))]);
    let open_issue = Ref { state: Some("open".into()), ..Ref::new("github:o/r#1", "issue", None) };
    fx.keep(task("t-o-r-1", "triaged", "2026-01-01", vec![open_issue]), "the issue's notes\n");
    let mut block = MuxBlock::default();
    block.set_field("paneId", "p1");
    let working = Front {
        agents: vec![Agent::in_terminal(block.clone())],
        ..task("t-o-r-2", "running", "2026-02-01", vec![stored_pr(2)])
    };
    fx.keep(working, "the pr's notes\n");

    let out = fx.run(&["--no-cleanup"]);
    assert!(out.stdout.contains("  new 0   updated 1   merged 1   files written 2\n"), "{}", out.stdout);
    assert!(out.stdout.contains("  = t-o-r-2 folded into t-o-r-1\n"));
    let kept = fx.env.store.read("t-o-r-1").unwrap();
    let front = kept.front.unwrap();
    assert_eq!((front.status.as_str(), front.lead_block()), ("running", Some(&block)));
    assert_eq!(front.ref_keys(), ["github:o/r#1", "github:o/r#2"]);
    assert_eq!(kept.body.trim_start(), "the issue's notes\n\n## merged t-o-r-2\n\nthe pr's notes\n");
    let gone = fx.env.store.read("t-o-r-2").unwrap();
    assert!(gone.archived);
    let gone = gone.front.unwrap();
    assert_eq!((gone.status.as_str(), gone.note.as_deref()), ("dismissed", Some("merged into t-o-r-1")));
}

#[test]
fn work_joined_by_hand_stays_together_before_and_after_its_pr_opens() {
    let open = |n: u32| Ref { state: Some("open".into()), ..Ref::new(format!("github:o/r#{n}"), "issue", None) };
    // Issue 5 leads, though issue 1 sorts before it. Issue 9 was never joined.
    let joined = || Front {
        joined: vec!["github:o/r#1".into(), "github:o/r#3".into()],
        ..task("t-o-r-5", "running", "2026-02-01", vec![open(1), open(3), open(5)])
    };
    let put_away =
        || Front { note: Some("merged into t-o-r-5".into()), ..task("t-o-r-1", "dismissed", "2026-01-01", vec![]) };
    let issues = || vec![issue_node(1), issue_node(3), issue_node(5), issue_node(9)];

    let after = |prs: Vec<Value>, front: Front| {
        let fx = fixture(&[("issues: search", swept(issues(), prs))]);
        fx.keep(front, "");
        fx.keep(put_away(), "");
        let out = fx.run(&["--no-cleanup"]);
        assert!(fx.env.store.read("t-o-r-3").is_none(), "{}", out.stdout);
        assert_eq!(fx.front("t-o-r-1").status, "dismissed", "the one merged away stays away");
        assert_eq!(fx.front("t-o-r-9").ref_keys(), ["github:o/r#9"], "other work is left alone");
        fx.front("t-o-r-5").ref_keys()
    };
    assert_eq!(after(vec![], joined()), ["github:o/r#1", "github:o/r#3", "github:o/r#5"], "with no pr");
    let all = ["github:o/r#1", "github:o/r#3", "github:o/r#5", "github:o/r#8"];
    assert_eq!(after(vec![pr_node(8, "me", Some(5))], joined()), all, "the pr closes the lead's issue only");
    let mut reported = joined();
    reported.refs.push(stored_pr(8));
    assert_eq!(after(vec![pr_node(8, "me", None)], reported), all, "the pr closes none, and the agent reported it");
}

#[test]
fn a_pr_joined_by_hand_stays_beside_the_tasks_own() {
    let joined = Front {
        joined: vec!["github:o/r#2".into()],
        ..task("t-o-r-8", "running", "2026-02-01", vec![stored_pr(8), stored_pr(2)])
    };
    let put_away =
        Front { note: Some("merged into t-o-r-8".into()), ..task("t-o-r-2", "dismissed", "2026-01-01", vec![]) };
    let prs = vec![pr_node(2, "me", Some(5)), pr_node(8, "me", None), pr_node(9, "me", None)];
    let fx = fixture(&[("issues: search", swept(vec![issue_node(5)], prs))]);
    fx.keep(joined, "");
    fx.keep(put_away, "");
    // The second sweep reads what the first one wrote.
    for _ in 0..2 {
        let out = fx.run(&["--no-cleanup"]);
        let mut held = fx.front("t-o-r-8").ref_keys();
        held.sort();
        assert_eq!(held, ["github:o/r#2", "github:o/r#5", "github:o/r#8"], "{}", out.stdout);
        assert_eq!(fx.front("t-o-r-2").status, "dismissed");
        assert_eq!(fx.front("t-o-r-9").ref_keys(), ["github:o/r#9"], "a pr nobody joined has its own task");
    }
}

#[test]
fn a_pr_that_left_the_sweep_is_asked_about_by_name() {
    let mut merged = pr_node(2, "me", None);
    merged["state"] = json!("MERGED");
    merged["mergedAt"] = json!("2026-11-06T00:00:00Z");
    merged["__typename"] = json!("PullRequest");
    let looked_up = json!({ "data": { "viewer": { "login": "me" }, "r0": { "issueOrPullRequest": merged } } });
    let fx = fixture(&[("issues: search", swept(vec![], vec![])), ("issueOrPullRequest", Answer::Prints(looked_up))]);
    fx.keep(task("t-o-r-2", "pr-open", "2026-01-01", vec![stored_pr(2)]), "");
    let out = fx.run(&["--no-cleanup"]);
    assert!(out.stdout.contains("  ! rechecked 1 github item(s) that left the sweep's scope\n"), "{}", out.stdout);
    let r = &fx.front("t-o-r-2").refs[0];
    assert_eq!((r.state.as_deref(), r.merged_at.as_deref()), (Some("merged"), Some("2026-11-06T00:00:00Z")));
}

#[test]
fn one_task_is_refetched_without_a_sweep() {
    let mut merged = pr_node(2, "me", None);
    merged["state"] = json!("MERGED");
    merged["__typename"] = json!("PullRequest");
    let answer = priced_data(json!({ "viewer": { "login": "me" }, "r0": { "issueOrPullRequest": merged } }));
    let mut fx = fixture(&[("issueOrPullRequest", Answer::Prints(answer))]);
    fx.env.hooks =
        Hooks { sweep_agents: Box::new(|_| vec!["closed 1 finished agent(s)".to_string()]), ..Hooks::none() };
    fx.keep(task("t-o-r-2", "pr-open", "2026-01-01", vec![stored_pr(2)]), "notes\n");

    let out = fx.run(&["--task", "t-o-r-2", "--no-linear"]);
    assert_eq!(out.stdout, "t-o-r-2 refetched\n  ! linear skipped (--no-linear)\n  ! closed 1 finished agent(s)\n");
    let front = fx.front("t-o-r-2");
    assert_eq!((front.refs[0].state.as_deref(), front.title.as_str()), (Some("merged"), "the fix"));
    assert!(!fx.calls().contains("issues: search"), "a refetch does not sweep");
    assert!(!fx.calls().contains("copilot_internal"), "nor ask what is left of the plans");
    assert!(fx.log().contains("refetch t-o-r-2 cost 7"), "{}", fx.log());
    assert!(fx.log().contains("refetch 7 · rest 4990 left"), "{}", fx.log());

    let again = fx.run(&["--task", "t-o-r-2", "--no-linear"]);
    assert_eq!(again.stdout, "t-o-r-2 is already current\n  ! linear skipped (--no-linear)\n");
    let unasked = fx.run(&["--task", "t-o-r-2"]);
    assert_eq!(unasked.stdout, "t-o-r-2 is already current\n  ! linear not checked: LINEAR_TOKEN not set\n");

    let missing = fx.run(&["--task", "t-nope"]);
    assert_eq!((missing.code, missing.stderr.as_str()), (1, "skbd scan: no task t-nope\n"));
}

#[test]
fn a_refetch_picks_up_the_ticket_that_attaches_the_tasks_pr() {
    let mut open = pr_node(2, "me", None);
    open["__typename"] = json!("PullRequest");
    let answer = json!({ "data": { "viewer": { "login": "me" }, "r0": { "issueOrPullRequest": open } } });
    let fx = fixture(&[("issueOrPullRequest", Answer::Prints(answer))]);
    fx.linear(Some("lin_api_secret"), |_, query, _| {
        if !query.contains("attachmentsForURL(url: \"https://github.com/o/r/pull/2\"") {
            return Ok(json!({ "data": {} }));
        }
        let mut mine = ticket("NXC-9", Some(2));
        mine["comments"] = json!({ "nodes": [] });
        let mut theirs = ticket("NXC-8", Some(2));
        theirs["assignee"] = json!({ "isMe": false, "name": "Sam" });
        Ok(
            json!({ "data": { "a0": { "nodes": [{ "issue": mine }, { "issue": theirs }] } }, "errors": [{ "message": "x" }] }),
        )
    });
    fx.keep(task("t-o-r-2", "pr-open", "2026-01-01", vec![stored_pr(2)]), "");

    let out = fx.run(&["--task", "t-o-r-2"]);
    assert_eq!(out.stdout, "t-o-r-2 refetched\n  ! linear could not read 1 lookup(s)\n");
    assert_eq!(fx.front("t-o-r-2").ref_keys(), ["linear:NXC-9", "github:o/r#2"], "a ticket that is not mine stays out");
    assert_eq!(fx.env.store.read_ticket_text("NXC-9").as_deref(), Some("do the thing"));
    assert_eq!(fx.env.store.read_ticket_comments("NXC-9").unwrap().text, "");
}

#[test]
fn a_task_with_nothing_to_ask_about_says_so() {
    let fx = fixture(&[]);
    fx.keep(Front { adhoc: true, ..task("t-adhoc", "triaged", "2026-01-01", vec![]) }, "");
    let out = fx.run(&["--task", "t-adhoc", "--no-linear"]);
    assert_eq!(out.stdout, "t-adhoc holds nothing to refetch\n  ! linear skipped (--no-linear)\n");
}

#[test]
fn a_sweep_reads_each_search_a_page_at_a_time() {
    let page = |prs: Vec<Value>, next: Option<&str>| {
        Answer::Prints(json!({ "data": {
            "viewer": { "login": "me" },
            "prs": { "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next }, "nodes": prs },
        } }))
    };
    let fx = fixture(&[
        ("after=c1", page(vec![pr_node(3, "me", None)], None)),
        ("prs: search", page(vec![pr_node(2, "me", None)], Some("c1"))),
    ]);
    assert_eq!(fx.run(&[]).code, 0);
    let held: Vec<String> =
        fx.env.store.list(false).iter().flat_map(|rec| rec.front.clone().unwrap().ref_keys()).collect();
    assert!(held.contains(&"github:o/r#2".to_string()) && held.contains(&"github:o/r#3".to_string()), "{held:?}");
    assert_eq!(fx.calls().matches("prs: search").count(), 2, "the second page is asked for by its cursor");
}

/// A provider as a plugin supplies one: issues under the `example` prefix.
struct Tracker {
    manifest: Manifest,
    answer: Option<Scanned>,
    fetched: std::sync::Arc<Mutex<Vec<String>>>,
}

fn tracker(answer: Option<Scanned>) -> Tracker {
    let manifest = serde_json::from_value(json!({
        "name": "example",
        "version": "1",
        "api": 1,
        "capabilities": ["issues"],
        "ids": { "prefix": "example", "written": [{ "find": "\\bEX-\\d+\\b" }] },
    }))
    .unwrap();
    Tracker { manifest, answer, fetched: Default::default() }
}

fn tracked(id: &str, title: &str) -> Ref {
    Ref {
        r#ref: format!("example:{id}"),
        kind: "issue".into(),
        title: Some(title.into()),
        state: Some("open".into()),
        ..Ref::default()
    }
}

impl Provider for Tracker {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn sweep(&mut self, _scope: &Scope) -> Result<Scanned> {
        self.answer.clone().ok_or_else(|| anyhow::anyhow!("the tracker is down\nwith a long trace"))
    }

    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        self.fetched.lock().unwrap().extend(refs.iter().cloned());
        let items = refs
            .iter()
            .map(|r| Ref { state: Some("closed".into()), ..tracked(&r["example:".len()..], "gone") })
            .collect();
        Ok(Scanned { items, ..Scanned::default() })
    }
}

#[test]
fn a_plugins_items_join_the_sweep_and_a_pr_that_names_one_is_linked_to_it() {
    let mut pr = pr_node(2, "me", None);
    pr["body"] = json!("Does EX-1, as o/r#9 and UTF-8 and EX-404 do not.");
    let fx = fixture(&[("issues: search", swept(vec![], vec![pr]))]);
    let answer = Scanned {
        items: vec![tracked("EX-1", "Tidy the shed"), tracked("EX-7", "Mend the gate"), tracked_as("github:o/r#2")],
        ..Scanned::default()
    };
    let plugin = tracker(Some(answer));
    let fetched = plugin.fetched.clone();
    fx.env.plugins.loaded.lock().unwrap().push(Box::new(plugin));

    let out = fx.run(&[]);
    assert_eq!(out.stderr, "");
    assert!(
        out.stdout.starts_with("github 1 item(s), linear 0 item(s), example 2 item(s), 1 link edge(s)\n"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("correlated into 2 task(s)"),
        "the pr and the issue it names are one task: {}",
        out.stdout
    );
    assert!(out.stdout.contains("example answered with 1 item(s) that are not its own"), "{}", out.stdout);
    let held: Vec<Vec<String>> = fx
        .env
        .store
        .list(false)
        .iter()
        .filter_map(|rec| rec.front.as_ref())
        .map(|front| front.refs.iter().map(|r| r.r#ref.clone()).collect())
        .collect();
    assert!(
        held.contains(&strings(&["github:o/r#2", "example:EX-1"]))
            || held.contains(&strings(&["example:EX-1", "github:o/r#2"])),
        "{held:?}"
    );
    assert!(held.contains(&strings(&["example:EX-7"])), "{held:?}");
    let pr_title =
        fx.env.store.list(false).iter().filter_map(|rec| rec.front.clone()).find(|f| f.refs.len() == 2).unwrap();
    assert_eq!(
        pr_title.refs.iter().find(|r| r.is_github()).unwrap().title.as_deref(),
        Some("the fix"),
        "the plugin did not rewrite github's item"
    );

    // An item that left the plugin's sweep is asked about by name.
    fx.env.plugins.loaded.lock().unwrap().clear();
    let later = tracker(Some(Scanned { items: vec![tracked("EX-1", "Tidy the shed")], ..Scanned::default() }));
    let asked = later.fetched.clone();
    fx.env.plugins.loaded.lock().unwrap().push(Box::new(later));
    assert_eq!(fx.run(&[]).stderr, "");
    assert_eq!(*asked.lock().unwrap(), ["example:EX-7"]);
    assert!(fetched.lock().unwrap().is_empty(), "the first sweep held nothing to ask about");
}

fn tracked_as(named: &str) -> Ref {
    Ref { r#ref: named.into(), kind: "pr".into(), title: Some("not mine to say".into()), ..Ref::default() }
}

#[test]
fn a_plugin_that_fails_costs_only_its_own_items() {
    let mut fx = fixture(&[("issues: search", swept(vec![issue_node(1)], vec![]))]);
    fx.env.plugins.loaded.lock().unwrap().push(Box::new(tracker(None)));
    fx.env.plugins.failed.push("the plugin in /p/broken cannot be loaded: it has no name".into());
    let out = fx.run(&[]);
    assert_eq!(out.stderr, "");
    assert!(
        out.stdout.starts_with("github 1 item(s), linear 0 item(s), example 0 item(s), 0 link edge(s)\n"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("example skipped: the tracker is down"), "{}", out.stdout);
    assert!(!out.stdout.contains("long trace"));
    assert!(out.stdout.contains("/p/broken cannot be loaded"), "{}", out.stdout);
}

//! The command line, run as a program against throwaway stores.
//!
//! Every run gets an empty environment with `HOME` and `SKBD_DIR` in a temp
//! directory, agents sent to a herdr that does not exist and `gh` likewise, so
//! nothing here can reach the real store, the settings, GitHub or a
//! multiplexer.

use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use serde_json::{Value, json};

const ISSUE: &str = "https://github.com/nrwl/nx/issues/36629";
const PR: &str = "https://github.com/nrwl/nx/pull/37730";
const TICKET: &str = "https://linear.app/acme/issue/NXC-4730/fix-it";
const NOWHERE_HERDR: (&str, &str) = ("SKBD_HERDR_BIN", "/nonexistent/herdr");
const NOWHERE_GH: (&str, &str) = ("SKBD_GH_BIN", "/nonexistent/gh");
const NX: (&str, &str) = ("SKBD_DEFAULT_REPO", "nrwl/nx");

#[cfg(unix)]
/// Write a program to run. Written from outside, because Linux will not run a
/// file that is open for writing, and a test forking meanwhile holds it open.
fn program(file: &Path, text: &str) {
    let write = r#"printf %s "$2" > "$1" && chmod 755 "$1""#;
    let done = std::process::Command::new("sh").args(["-c", write, "sh"]).arg(file).arg(text).status().unwrap();
    assert!(done.success());
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

/// One throwaway store and home.
struct Sandbox {
    root: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for dir in ["store", "home"] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        Sandbox { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn store(&self) -> PathBuf {
        self.path("store")
    }

    fn task_file(&self, id: &str) -> PathBuf {
        self.store().join("tasks").join(format!("{id}.md"))
    }

    /// Run the CLI with only these variables beside the sandbox's own.
    fn bare(&self, env: &[(&str, &str)], args: &[&str]) -> Ran {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_skbd"));
        cmd.args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.path("home"))
            .env("SKBD_DIR", self.store())
            .env("SKBD_NO_DAEMON", "1")
            .env("SKBD_CLAUDE_PROJECTS", self.path("claude"))
            .env("SKBD_CODEX_SESSIONS", self.path("codex"));
        // Without one, Windows puts temporary files in its own folder.
        #[cfg(windows)]
        cmd.env("TEMP", std::env::temp_dir());
        for (key, value) in env {
            cmd.env(key, value);
        }
        let done = cmd.output().unwrap();
        Ran {
            code: done.status.code().unwrap_or(1),
            out: String::from_utf8_lossy(&done.stdout).trim().to_string(),
            err: String::from_utf8_lossy(&done.stderr).trim().to_string(),
        }
    }

    /// Run the CLI with agents sent to herdr, whatever else is set, and with
    /// a herdr and a `gh` that do not exist unless `env` names others.
    fn run(&self, env: &[(&str, &str)], args: &[&str]) -> Ran {
        let mut all = vec![("SKBD_MUX", "herdr"), NOWHERE_HERDR, NOWHERE_GH];
        all.extend_from_slice(env);
        self.bare(&all, args)
    }

    /// Run the CLI the way most checks do, with `nrwl/nx` as the default repo.
    fn work(&self, args: &[&str]) -> Ran {
        self.run(&[NX], args)
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        serde_json::from_str(&self.work(&all).out).unwrap_or(Value::Null)
    }

    fn show(&self, id: &str) -> Value {
        self.json(&["show", id])
    }

    /// The card for a task in the app's view of the board.
    fn card(&self, id: &str) -> Value {
        let full = self.json(&["board", "--full", "--no-spawn"]);
        let groups = full["groups"].as_object().unwrap();
        groups
            .values()
            .flat_map(|lane| lane.as_array().unwrap())
            .find(|t| t["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn read(&self, file: &Path) -> String {
        std::fs::read_to_string(file).unwrap_or_default()
    }

    /// Rewrite a record by hand, as a person or a scan would.
    fn edit(&self, id: &str, change: impl Fn(String) -> String) {
        let file = self.task_file(id);
        std::fs::write(&file, change(self.read(&file))).unwrap();
    }

    /// An executable shell script in the sandbox.
    #[cfg(unix)]
    fn script(&self, name: &str, body: &str) -> String {
        let file = self.path(name);
        program(&file, &format!("#!/bin/sh\n{body}"));
        file.to_string_lossy().into_owned()
    }

    /// The task most checks work on: an issue with a pull request attached.
    fn seeded() -> Self {
        let sandbox = Sandbox::new();
        assert_eq!(sandbox.work(&["new", ISSUE, "--title", "a bug"]).code, 0);
        assert_eq!(sandbox.work(&["attach", "36629", PR]).code, 0);
        assert_eq!(sandbox.work(&["set", "36629", "pr-open"]).code, 0);
        sandbox
    }
}

fn sub(text: &str, pattern: &str, with: &str) -> String {
    Regex::new(pattern).unwrap().replace(text, regex::NoExpand(with)).into_owned()
}

/// A record with one more ref at the head of its list, written the way the store writes one.
#[cfg(unix)]
fn with_ref(original: &str, lines: &[&str]) -> String {
    let item = format!("- {}\n", lines.join("\n  "));
    original.replacen("\nrefs:\n", &format!("\nrefs:\n{item}"), 1)
}

fn ref_of<'a>(shown: &'a Value, named: &str) -> &'a Value {
    shown["refs"].as_array().unwrap().iter().find(|r| r["ref"] == named).unwrap_or(&Value::Null)
}

#[cfg(unix)]
fn lines_of(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_string).collect()
}

#[cfg(unix)]
fn logged(log: &Path) -> String {
    std::fs::read_to_string(log).unwrap_or_default()
}

#[test]
fn the_help_lists_every_command_and_an_unknown_one_is_refused() {
    let s = Sandbox::new();
    let help = s.work(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.out.starts_with("Skeinboard keeps one card for the issues, tickets and PRs that make up one job."));
    assert!(
        help.out
            .contains("  list   [--json] [--all] [--lane todo|community|active|mine|review|ready|reading|done|broken]")
    );
    assert!(help.out.ends_with("Terminal statuses are not-reproducible, done, dismissed; everything else is live."));
    assert_eq!(s.work(&["help"]).out, help.out);
    let unknown = s.work(&["nope"]);
    assert_eq!((unknown.code, unknown.err.as_str()), (1, "skbd: unknown command nope"));
    assert_eq!(unknown.out, help.out);
    assert!(s.work(&["ui", "--help"]).out.starts_with("skbd ui opens the board."));
    assert_eq!(s.work(&["scan"]).code, 1);
}

#[test]
fn asking_for_the_version_prints_it_and_opens_nothing() {
    let s = Sandbox::new();
    for flag in ["--version", "-V"] {
        let ran = s.bare(&[], &[flag]);
        assert_eq!((ran.code, ran.out.as_str()), (0, concat!("skbd ", env!("CARGO_PKG_VERSION"))), "{}", ran.err);
    }
    assert!(std::fs::read_dir(s.store()).unwrap().next().is_none(), "the store is untouched");
}

#[cfg(target_os = "linux")]
#[test]
fn the_board_is_not_opened_without_a_display() {
    let s = Sandbox::new();
    for args in [&["ui"][..], &["ui", "--detach"]] {
        let refused = s.work(args);
        assert_eq!(refused.code, 1);
        assert!(refused.err.contains("neither WAYLAND_DISPLAY nor DISPLAY is set"), "{}", refused.err);
    }
}

#[test]
fn help_on_a_command_prints_its_entry_and_runs_nothing() {
    let s = Sandbox::new();
    s.work(&["new", "https://github.com/nrwl/nx/issues/36629", "--title", "one"]);
    s.work(&["request", "36629", "work"]);
    for asked in [&["take", "--help"][..], &["take", "-h"], &["take", "36629", "--help"]] {
        let help = s.work(asked);
        assert_eq!(help.code, 0);
        assert!(help.out.trim_start().starts_with("take   [<id>] [--json]"), "{}", help.out);
        assert_eq!(help.out.lines().count(), 1, "nothing else is printed: {}", help.out);
    }
    assert!(s.work(&["requests"]).out.contains("36629"), "the request is still there to take");
    assert!(s.work(&["worktree", "--help"]).out.contains("worktree list [--json]"), "every form is shown");
}

#[test]
fn a_task_is_made_resolved_moved_and_worked() {
    let s = Sandbox::new();

    // new
    assert_eq!(s.work(&["new", ISSUE, "--title", "a bug"]).code, 0, "creates a task from an issue URL");
    assert_eq!(s.show("t-nrwl-nx-36629")["id"], "t-nrwl-nx-36629", "the id is derived from the ref");
    assert!(s.work(&["new", ISSUE]).out.contains("already holds"), "refuses a ref already held");
    assert_eq!(s.work(&["new", "https://example.com/x"]).code, 1, "rejects a non-ref URL");

    // attach
    assert_eq!(s.work(&["attach", "36629", TICKET]).code, 0, "attaches a linear ticket");
    assert_eq!(s.work(&["attach", "36629", PR]).code, 0, "attaches a pr");
    let refs = s.show("36629")["refs"].clone();
    assert_eq!(refs.as_array().unwrap().len(), 3, "all three refs on one task");
    let kinds: Vec<&str> = refs.as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["issue", "issue", "pr"], "kind comes from the url, not the number");

    // ref resolution
    assert_eq!(s.show("36629")["id"], "t-nrwl-nx-36629", "bare issue number resolves");
    assert_eq!(s.show("nrwl/nx#37730")["id"], "t-nrwl-nx-36629", "owner/repo#n resolves");
    assert_eq!(s.show(PR)["id"], "t-nrwl-nx-36629", "a pr url resolves to the issue task");
    assert_eq!(s.show("NXC-4730")["id"], "t-nrwl-nx-36629", "a linear key resolves");
    assert_eq!(s.work(&["show", "99999"]).code, 1, "an unheld ref is an error");

    // status and archival
    assert!(s.work(&["set", "36629", "running"]).out.contains("running"), "set moves the lifecycle");
    assert_eq!(s.work(&["set", "36629", "bogus"]).code, 1, "an unknown status is refused");
    assert_eq!(s.json(&["list"]).as_array().unwrap().len(), 1, "live listing finds it");
    assert!(s.work(&["set", "36629", "done"]).out.contains("archived"), "a terminal status archives");
    assert_eq!(s.json(&["list"]).as_array().unwrap().len(), 0, "and leaves the live list");
    assert_eq!(s.json(&["list", "--all"]).as_array().unwrap().len(), 1, "but --all still finds it");
    assert!(s.store().join("tasks").join(".done").join("t-nrwl-nx-36629.md").exists(), "the file actually moved");
    assert_eq!(s.work(&["set", "36629", "pr-open"]).code, 0, "reviving it moves it back");
    let file = s.task_file("t-nrwl-nx-36629");
    assert!(file.exists(), "back in the live dir");
    s.edit("t-nrwl-nx-36629", |text| sub(&text, r"(?m)^status: ", "addressing:\n  commits: []\nstatus: "));
    s.work(&["set", "36629", "running"]);
    assert!(s.read(&file).contains("addressing:"), "feedback being addressed outlasts a status that is not a report");
    s.work(&["set", "36629", "pr-open"]);
    assert!(!s.read(&file).contains("addressing:"), "and an agent reporting back ends it");

    // fields and notes
    assert_eq!(s.work(&["field", "36629", "--branch", "fix/x"]).code, 0, "field sets a known key");
    assert_eq!(s.show("36629")["branch"], "fix/x", "and it reads back");
    assert_eq!(s.work(&["field", "36629", "--nope", "x"]).code, 1, "an unknown field is refused");
    assert_eq!(s.work(&["note", "36629", "found", "the", "cause"]).code, 0, "note appends to the body");
    assert!(s.show("36629")["body"].as_str().unwrap().contains("found the cause"), "and the body carries it");

    // detach
    assert_eq!(s.work(&["detach", "36629", "linear:NXC-4730"]).code, 0, "detach drops a ref");
    assert_eq!(s.show("36629")["refs"].as_array().unwrap().len(), 2, "leaving two");
    assert_eq!(s.work(&["detach", "36629", "linear:NOPE-1"]).code, 1, "detaching an unheld ref errors");

    // lanes
    s.work(&["set", "36629", "needs-input"]);
    assert_eq!(s.show("36629")["lane"], "mine", "needs-input is yours");
    assert_eq!(s.json(&["board"])["mine"].as_array().unwrap().len(), 1, "board puts it in mine");
    assert_eq!(s.json(&["list", "--lane", "mine"]).as_array().unwrap().len(), 1, "--lane filters the list");
    assert_eq!(s.work(&["list", "--lane", "nope"]).code, 1, "an unknown lane errors");

    // start and finish
    let started = s.work(&["start", "36629", "--agent", "tab-3", "--branch", "fix/36629"]);
    assert_eq!(started.code, 0, "start claims it and records the agent");
    let shown = s.show("36629");
    assert_eq!(shown["status"], "running", "status is running");
    assert_eq!(shown["agents"][0]["name"], "tab-3", "the agent is recorded");
    assert!(shown["startedAt"].is_string(), "and when it started");
    assert_eq!(shown["lane"], "active", "a running task is in flight");
    let finished = s.work(&["finish", "36629", "--pr", "https://github.com/nrwl/nx/pull/37884"]);
    assert_eq!(finished.code, 0, "finish attaches the pr it opened");
    assert_eq!(s.show("36629")["status"], "pr-open", "and moves to pr-open");
    assert_eq!(ref_of(&s.show("36629"), "github:nrwl/nx#37884")["kind"], "pr", "the pr is now one of its refs");
    let wrong = s.work(&["finish", "36629", "--pr", "https://github.com/nrwl/nx/issues/1"]);
    assert_eq!(wrong.code, 1, "finish refuses an issue URL where a pr belongs");

    // request queue
    assert_eq!(s.work(&["requests"]).out, "no requests", "nothing is queued yet");
    assert_eq!(s.work(&["request", "36629", "work"]).code, 0, "queue work on it");
    assert_eq!(s.json(&["requests"]).as_array().unwrap().len(), 1, "it shows up");
    assert_eq!(s.json(&["requests"])[0]["request"]["action"], "work", "with the action");
    assert_eq!(s.work(&["request", "36629", "explode"]).code, 1, "an unknown action is refused");
    assert!(s.work(&["take"]).out.starts_with("work "), "take claims it");
    assert_eq!(s.work(&["requests"]).out, "no requests", "and clears it so a second drainer sees nothing");
    assert_eq!(s.work(&["take"]).code, 0, "taking an empty queue is not an error");
    s.work(&["request", "36629", "work"]);
    s.work(&["start", "36629"]);
    assert_eq!(s.work(&["requests"]).out, "no requests", "start clears a pending request");
}

#[cfg(unix)]
#[test]
fn a_draft_of_yours_is_marked_ready() {
    let s = Sandbox::seeded();
    let log = s.path("gh-calls.log");
    let bin = s.script("fake-gh", &format!("echo \"$@\" >> \"{}\"\n", log.display()));
    let original = s.read(&s.task_file("t-nrwl-nx-36629"));
    let with_pr = |extra: &[&str]| {
        let mut lines = vec!["ref: github:nrwl/nx#777", "kind: pr"];
        lines.extend_from_slice(extra);
        std::fs::write(s.task_file("t-nrwl-nx-36629"), with_ref(&original, &lines)).unwrap();
    };
    let ready = |args: &[&str]| {
        let mut all = vec!["ready", "36629"];
        all.extend_from_slice(args);
        s.run(&[NX, ("SKBD_GH_BIN", &bin)], &all)
    };

    with_pr(&["state: draft"]);
    assert_eq!(ready(&["--pr", "nrwl/nx#777"]).out, "nrwl/nx#777 marked ready for review");
    assert_eq!(logged(&log).trim(), "pr ready 777 --repo nrwl/nx", "by asking gh for exactly that pr");
    assert_eq!(ref_of(&s.show("36629"), "github:nrwl/nx#777")["state"], "open", "the record stops calling it a draft");

    std::fs::remove_file(&log).unwrap();
    with_pr(&["state: open"]);
    assert_eq!(ready(&["--pr", "nrwl/nx#777"]).code, 1, "a pr that is not a draft is refused");
    with_pr(&["state: draft", "theirs: true"]);
    assert_eq!(ready(&["--pr", "nrwl/nx#777"]).code, 1, "somebody else's draft is refused");
    with_pr(&["state: draft"]);
    assert_eq!(ready(&["--pr", "nrwl/nx#999"]).code, 1, "a pr the task does not hold is refused");
    assert_eq!(logged(&log), "", "and gh was never called for any of those");
}

#[cfg(unix)]
#[test]
fn a_ready_pr_is_squash_merged() {
    let s = Sandbox::seeded();
    let log = s.path("gh-merge.log");
    let sha = "b".repeat(40);
    // One argument per line, so a body with spaces and newlines reads back whole.
    let bin = s.script(
        "fake-gh-merge",
        &format!(
            "for a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\ncase \"$*\" in\n  \"pr view\"*) printf '%s' \"$VIEW\" ;;\nesac\n",
            log.display()
        ),
    );
    let original = s.read(&s.task_file("t-nrwl-nx-36629"));
    let with_pr = |extra: &[&str]| {
        let mut lines = vec!["ref: github:nrwl/nx#779", "kind: pr", "state: open"];
        lines.extend_from_slice(extra);
        std::fs::write(s.task_file("t-nrwl-nx-36629"), with_ref(&original, &lines)).unwrap();
    };
    let view = |over: Value| {
        let mut seen = json!({ "title": "fix(core): a thing", "body": "Line one\n\nFixes #1", "state": "OPEN", "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "headRefOid": sha });
        seen.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
        seen.to_string()
    };
    let merge_with = |gh: &str, seen: &str, args: &[&str]| {
        let mut all = vec!["merge", "36629"];
        all.extend_from_slice(args);
        s.run(&[NX, ("SKBD_GH_BIN", gh), ("VIEW", seen)], &all)
    };
    let merge = |seen: &str, args: &[&str]| merge_with(&bin, seen, args);
    let good = ["reviewDecision: APPROVED", "ci: passing", "mergeable: MERGEABLE", "mergeStateStatus: CLEAN"];
    let short = &sha[..7];

    with_pr(&good);
    assert_eq!(merge(&view(json!({})), &["--pr", "nrwl/nx#779"]).out, format!("nrwl/nx#779 squash-merged at {short}"));
    let sent = format!(
        "pr\nmerge\n779\n--repo\nnrwl/nx\n--squash\n--subject\nfix(core): a thing (#779)\n--body\nLine one\n\nFixes #1\n--match-head-commit\n{sha}\n"
    );
    assert!(
        logged(&log).contains(&sent),
        "with its title, number and body as the commit, pinned to the head that was checked"
    );
    assert_eq!(ref_of(&s.show("36629"), "github:nrwl/nx#779")["state"], "merged", "the record says merged");

    std::fs::remove_file(&log).unwrap();
    with_pr(&good);
    let unapproved = merge(&view(json!({ "reviewDecision": "REVIEW_REQUIRED" })), &["--pr", "nrwl/nx#779"]);
    assert_eq!(unapproved.code, 1, "an approval GitHub no longer has stops it");
    assert!(!logged(&log).contains("--squash"), "and nothing was merged");
    let dry = merge(&view(json!({})), &["--dry-run"]);
    assert!(dry.out.starts_with("would squash-merge nrwl/nx#779"), "a dry run shows the commit");
    assert!(!logged(&log).contains("--squash"), "and a dry run merges nothing");
    with_pr(&good);
    let gone = merge(&view(json!({ "state": "MERGED" })), &["--pr", "nrwl/nx#779"]);
    assert_eq!((gone.code, gone.out.as_str()), (0, "nrwl/nx#779 was already merged"));
    assert!(!logged(&log).contains("--squash"), "without a second merge");
    assert_eq!(ref_of(&s.show("36629"), "github:nrwl/nx#779")["state"], "merged", "and the record catches up");
    with_pr(&good);
    assert_eq!(
        merge(&view(json!({ "state": "CLOSED" })), &["--pr", "nrwl/nx#779"]).code,
        1,
        "a closed pr is still refused"
    );
    with_pr(&["reviewDecision: APPROVED", "ci: failing", "mergeable: MERGEABLE", "mergeStateStatus: CLEAN"]);
    assert_eq!(merge(&view(json!({})), &[]).code, 1, "a pr with a red check is refused before gh is asked");

    // A gh that fails after secreq let it through: the reason leads, and secreq's progress line is left out.
    let failing = s.script(
        "fake-gh-merge-fails",
        "case \"$*\" in\n  \"pr view\"*) printf '%s' \"$VIEW\" ;;\n  *) echo '[secreq 2026-12-04T18:08:28Z] waiting for approval of gh (0s elapsed)' >&2; echo 'GraphQL: Base branch was modified. (mergePullRequest)' >&2; exit 1 ;;\nesac\n",
    );
    with_pr(&good);
    let failed = merge_with(&failing, &view(json!({})), &["--pr", "nrwl/nx#779"]);
    assert_eq!(failed.code, 1);
    assert!(
        failed.err.contains("merging: GraphQL: Base branch was modified."),
        "a failed merge leads with what GitHub said"
    );
    assert!(!failed.err.contains("secreq"));
}

#[cfg(unix)]
#[test]
fn the_issue_of_a_task_found_not_reproducible_is_closed() {
    let s = Sandbox::new();
    let log = s.path("gh-close.log");
    let bin = s.script(
        "fake-gh-close",
        &format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\n", log.display()),
    );
    let close = |args: &[&str]| {
        let mut all = vec!["close-issue", "t-nrwl-nx-40002"];
        all.extend_from_slice(args);
        s.run(&[NX, ("SKBD_GH_BIN", &bin)], &all)
    };
    s.work(&["new", "https://github.com/nrwl/nx/issues/40002", "--title", "gone already"]);
    assert_eq!(close(&["--comment=fixed"]).code, 1, "an issue still being worked is not offered for closing");
    s.work(&["set", "t-nrwl-nx-40002", "not-reproducible"]);
    assert!(close(&[]).err.contains("--comment"), "a close with no comment is refused");
    assert_eq!(logged(&log), "", "and nothing was sent");
    let dry = close(&["--comment=Fixed in 24.0.x by #1", "--dry-run"]);
    assert!(dry.out.starts_with("would close nrwl/nx#40002 as completed"), "a dry run shows the comment");
    assert_eq!(close(&["--comment=Fixed in 24.0.x by #1\n\nThanks!"]).out, "nrwl/nx#40002 closed as completed");
    assert_eq!(
        logged(&log),
        "issue\nclose\n40002\n--repo\nnrwl/nx\n--reason\ncompleted\n--comment\nFixed in 24.0.x by #1\n\nThanks!\n",
        "exactly as written"
    );
    assert_eq!(s.show("t-nrwl-nx-40002")["refs"][0]["state"], "closed", "the record says closed");
    assert_eq!(close(&["--comment=again"]).code, 1, "and there is nothing left to close");
    assert_eq!(s.work(&["rm", "t-nrwl-nx-40002"]).out, "t-nrwl-nx-40002 removed");
}

#[test]
fn settings_come_from_a_variable_the_file_or_a_fallback() {
    let s = Sandbox::new();
    // No variable here, so every answer comes from the file or a fallback.
    let bare = |args: &[&str]| s.bare(&[], args);
    let setting = |key: &str| {
        let all: Value = serde_json::from_str(&bare(&["config", "--json"]).out).unwrap();
        all["settings"].as_array().unwrap().iter().find(|row| row["key"] == key).cloned().unwrap()
    };
    let store = s.store().to_string_lossy().into_owned();
    assert_eq!(setting("github.org")["from"], "unset", "nothing personal has a value until the file gives one");
    assert!(setting("github.org").get("value").is_none());
    assert_eq!(setting("ui.scan")["value"], true, "the board sweeps as it opens");
    assert_eq!(setting("ui.rescan")["value"], "5m", "and every five minutes unless told otherwise");
    assert_eq!(bare(&["config", "set", "ui.rescan", "often"]).code, 1, "a rescan that is not a duration is refused");
    assert_eq!(bare(&["config", "set", "ui.rescan", "off"]).out, "ui.rescan = \"off\"", "and it can be turned off");
    bare(&["config", "unset", "ui.rescan"]);
    assert_eq!(setting("store")["value"], store.as_str(), "the store sits beside the settings unless it is moved");
    let themes = Path::new(&store).join("themes");
    assert_eq!(setting("themesDir")["value"], themes.to_str().unwrap(), "theme packs follow the store");
    assert_eq!(setting("github.bin")["value"], "gh", "a program name falls back");
    assert_eq!(setting("github.bin")["from"], "fallback");
    assert!(
        bare(&["show", "12345"]).err.contains("github.defaultRepo"),
        "a bare number means nothing without a default repo"
    );
    assert_eq!(
        bare(&["config", "set", "github.org", "acme"]).out,
        "github.org = \"acme\"",
        "a setting is written to the file"
    );
    assert_eq!(setting("github.org")["value"], "acme", "and read back from it");
    assert_eq!(setting("github.org")["from"], "config");
    assert_eq!(setting("github.limit")["kind"], "number", "a listing says what kind a setting is");
    assert_eq!(setting("github.limit")["env"], "SKBD_SCAN_GH_LIMIT", "and what overrides it");
    assert_eq!(bare(&["config", "set", "github.limit", "25"]).out, "github.limit = 25", "a number is kept as one");
    let code = json!(s.path("home").join("code")).to_string();
    assert_eq!(
        bare(&["config", "set", "reposDir", "~/code"]).out,
        format!("reposDir = {code}"),
        "a path may start at home"
    );
    assert_eq!(
        bare(&["config", "set", "checkouts", "{\"o/r\":{\"path\":\"/x\"}}"]).out,
        "checkouts = {\"o/r\":{\"path\":\"/x\"}}",
        "checkouts take JSON"
    );
    assert_eq!(bare(&["config", "set", "github.limit", "lots"]).code, 1, "a number that is not one is refused");
    assert_eq!(bare(&["config", "set", "nope", "1"]).code, 1, "so is a setting that does not exist");
    let file = |s: &Sandbox| serde_json::from_str::<Value>(&s.read(&s.store().join("config.json"))).unwrap();
    assert_eq!(file(&s)["github"], json!({ "org": "acme", "limit": 25 }), "the file groups settings by their dots");
    let listed: Value = serde_json::from_str(&s.work(&["config", "--json"]).out).unwrap();
    let repo = listed["settings"].as_array().unwrap().iter().find(|row| row["key"] == "github.defaultRepo").unwrap();
    assert_eq!(repo["from"], "env", "a variable overrides the file for one run");
    for key in ["github.org", "github.limit", "reposDir", "checkouts"] {
        bare(&["config", "unset", key]);
    }
    assert_eq!(file(&s), json!({}), "unsetting everything leaves an empty file");
    let text = bare(&["config"]).out;
    let settings = Path::new(&store).join("config.json");
    assert!(text.starts_with(&format!("{}\n\n", settings.display())), "the text view leads with the file");
    assert!(text.contains("  github.bin           \"gh\"  [fallback]\n"));
    assert!(text.contains("  github.org           (unset)\n"));
    assert_eq!(bare(&["config", "bogus"]).err, "skbd: config takes set, unset, checkout, checkouts or base, not bogus");
}

#[cfg(unix)]
#[test]
fn held_workflow_runs_are_approved() {
    let s = Sandbox::seeded();
    let log = s.path("gh-approve.log");
    let sha = "a".repeat(40);
    // Answers the one read the command makes. A POST prints nothing.
    let bin = s.script(
        "fake-gh-approve",
        &format!(
            "echo \"$@\" >> \"{}\"\ncase \"$*\" in\n  *\"-X POST\"*) ;;\n  *graphql*) echo {sha}; [ -n \"$NO_RUNS\" ] || printf '11\\n12\\n' ;;\nesac\n",
            log.display()
        ),
    );
    let original = s.read(&s.task_file("t-nrwl-nx-36629"));
    let with_pr = |extra: &[&str]| {
        let mut lines = vec!["ref: github:nrwl/nx#778", "kind: pr", "theirs: true"];
        lines.extend_from_slice(extra);
        std::fs::write(s.task_file("t-nrwl-nx-36629"), with_ref(&original, &lines)).unwrap();
    };
    let approve = |env: &[(&str, &str)], args: &[&str]| {
        let mut vars = vec![NX, ("SKBD_GH_BIN", bin.as_str())];
        vars.extend_from_slice(env);
        let mut all = vec!["approve-ci", "36629"];
        all.extend_from_slice(args);
        s.run(&vars, &all)
    };
    let posts = |log: &Path| lines_of(log).into_iter().filter(|c| c.contains("POST")).collect::<Vec<_>>();

    with_pr(&["state: open", "ci: approval"]);
    assert_eq!(approve(&[], &["--pr", "nrwl/nx#778"]).out, "nrwl/nx#778: approved 2 workflow run(s) at aaaaaaa");
    let first = lines_of(&log)[0].clone();
    assert!(
        first.starts_with("api graphql") && first.contains("pullRequest(number: 778)"),
        "the held runs are read from the head commit's check suites"
    );
    assert_eq!(
        posts(&log),
        ["api -X POST repos/nrwl/nx/actions/runs/11/approve", "api -X POST repos/nrwl/nx/actions/runs/12/approve"],
        "and each one is approved by id"
    );
    assert_eq!(ref_of(&s.show("36629"), "github:nrwl/nx#778")["ci"], "pending", "the record stops asking for approval");

    std::fs::remove_file(&log).unwrap();
    with_pr(&["state: open", "ci: approval"]);
    assert_eq!(approve(&[("NO_RUNS", "1")], &["--pr", "nrwl/nx#778"]).code, 1, "nothing held at the head is an error");
    assert!(posts(&log).is_empty(), "and nothing was approved");
    assert_eq!(
        ref_of(&s.show("36629"), "github:nrwl/nx#778")["ci"],
        "pending",
        "a card that was out of date stops asking"
    );
    std::fs::remove_file(&log).unwrap();
    with_pr(&["state: open", "ci: failing"]);
    assert_eq!(approve(&[], &["--pr", "nrwl/nx#778"]).code, 1, "a pr that is not held is refused");
    with_pr(&["state: merged", "ci: approval"]);
    assert_eq!(approve(&[], &["--pr", "nrwl/nx#778"]).code, 1, "so is one that is no longer open");
    with_pr(&["state: open", "ci: approval"]);
    assert_eq!(approve(&[], &["--pr", "nrwl/nx#999"]).code, 1, "and one the task does not hold");
    assert!(lines_of(&log).is_empty(), "gh was never called for any of those");
}

#[test]
fn a_task_is_held_checked_out_and_rebased() {
    let s = Sandbox::seeded();

    // hold and release
    assert_eq!(s.work(&["hold", "36629", "--note", "waiting on a repro"]).code, 0, "hold parks a task");
    assert_eq!(s.show("36629")["lane"], "community", "it moves to the community lane");
    assert_eq!(s.work(&["release", "36629"]).code, 0, "release takes it back");
    assert_ne!(s.show("36629")["lane"], "community", "and it leaves that lane");
    assert_eq!(s.work(&["release", "36629"]).code, 1, "releasing something not held is an error");

    // checkout
    let repos = s.path("repos");
    let nx = repos.join("nx");
    std::fs::create_dir_all(nx.join(".git")).unwrap();
    let (repos, nx) = (repos.to_string_lossy().into_owned(), nx.to_string_lossy().into_owned());
    let checkout = |env: &[(&str, &str)]| {
        let mut vars = vec![NX];
        vars.extend_from_slice(env);
        s.run(&vars, &["checkout", "36629"])
    };
    let worktree = s.store().join("worktrees").join("nx").join("pr-37730").to_string_lossy().into_owned();
    assert_eq!(
        checkout(&[("SKBD_REPOS_DIR", &repos)]).out,
        worktree,
        "an agent starts in the task's worktree, in the repo its task belongs to"
    );
    assert!(!Path::new(&worktree).exists(), "and asking where that is makes nothing");
    let mapping = json!({ "nrwl/nx": { "path": nx } }).to_string();
    assert_eq!(
        checkout(&[("SKBD_CHECKOUTS", &mapping), ("SKBD_REPOS_DIR", "/nope")]).out,
        worktree,
        "a mapping overrides the default location"
    );
    assert_eq!(checkout(&[("SKBD_REPOS_DIR", "/nope")]).code, 1, "a repo with no checkout is an error, not a guess");
    s.work(&["new", TICKET, "--title", "a ticket"]);
    assert_eq!(
        s.run(&[NX, ("SKBD_REPOS_DIR", &repos)], &["checkout", "NXC-4730"]).out,
        nx,
        "a ticket names no repo, so its agent starts in the main checkout"
    );

    // needs-rebase
    assert_eq!(s.work(&["needs-rebase"]).out, "nothing needs a rebase", "a clean pr needs nothing");
    s.edit("t-nrwl-nx-36629", |text| {
        text.replace("- ref: github:nrwl/nx#37730", "- ref: github:nrwl/nx#37730\n  mergeStateStatus: BEHIND")
    });
    assert_eq!(s.json(&["needs-rebase"])[0]["why"], "behind", "a behind pr is reported");
    assert_eq!(s.json(&["needs-rebase"])[0]["pr"], "nrwl/nx#37730", "and names the pr");
    let text = s.work(&["needs-rebase"]).out;
    assert!(text.starts_with("nrwl/nx#37730  behind  (t-nrwl-nx-36629)"));
    assert!(text.ends_with(
        "To hand them to an agent:\n  Rebase these pull requests onto their bases and push them: nrwl/nx#37730"
    ));
    s.edit("t-nrwl-nx-36629", |text| {
        text.replace("  mergeStateStatus: BEHIND", "  mergeStateStatus: BEHIND\n  readOnly: true")
    });
    assert_eq!(
        s.json(&["needs-rebase", "--all"]).as_array().unwrap().len(),
        0,
        "a branch that takes no push is left out, even with --all"
    );
}

#[test]
fn a_spawn_is_refused_before_anything_is_claimed() {
    let s = Sandbox::seeded();
    assert_eq!(s.work(&["spawn", "36629"]).code, 1, "a bare issue number is not a task id");
    assert_eq!(s.work(&["spawn", "../../etc/passwd"]).code, 1, "a path-shaped id is refused");
    assert_eq!(s.work(&["spawn", "t-nope"]).code, 1, "an unknown task is refused");
    assert_eq!(s.work(&["spawn", "t-nrwl-nx-36629", "--action", "deploy"]).code, 1, "an unknown action is refused");
    let repos = s.path("repos");
    std::fs::create_dir_all(repos.join("nx").join(".git")).unwrap();
    let unreachable = s.run(&[NX, ("SKBD_REPOS_DIR", &repos.to_string_lossy())], &["spawn", "t-nrwl-nx-36629"]);
    assert!(unreachable.err.contains("herdr is not reachable"), "it says so when herdr is unreachable");
    assert_eq!(s.show("36629")["agents"], json!([]), "and claims nothing on the way out");
    s.work(&["new", "https://github.com/nrwl/nx/issues/40001", "--title", "clean"]);
    let rebase = s.work(&["spawn", "t-nrwl-nx-40001", "--action", "rebase"]);
    assert!(
        rebase.err.contains("no open pull request"),
        "a rebase spawn stops before herdr when no pull request is open"
    );
    assert_eq!(s.work(&["verdict", "t-x-1", "meh"]).code, 1, "a verdict that is not one of the two is refused");
}

#[test]
fn a_link_another_task_holds_merges_the_two() {
    let s = Sandbox::new();
    s.work(&["new", "https://github.com/nrwl/nx/issues/40061", "--title", "the issue"]);
    s.work(&["new", "https://github.com/nrwl/nx/pull/40062", "--title", "the fix"]);
    let (one, two) = ("t-nrwl-nx-40061", "t-nrwl-nx-40062");
    assert_eq!(
        s.work(&["link", one, "https://example.com/notes"]).out,
        format!("{one} keeps https://example.com/notes")
    );
    assert!(s.work(&["show", one]).out.contains("link https://example.com/notes"));
    s.work(&["start", two]);
    let merged = s.work(&["link", one, "https://github.com/nrwl/nx/pull/40062"]);
    assert_eq!(
        (merged.code, merged.out),
        (0, format!("{two} now holds github:nrwl/nx#40062\n{one} folded into {two}")),
        "the claimed task stays"
    );
    assert_eq!(s.show(two)["links"], json!(["https://example.com/notes"]));
    assert_eq!(s.show(one)["status"], "dismissed");
}

#[test]
fn a_ref_is_split_off_and_a_repo_gets_instructions_of_its_own() {
    let s = Sandbox::new();
    s.work(&["new", "https://github.com/nrwl/nx/pull/40041", "--title", "the fix"]);
    s.work(&[
        "attach",
        "t-nrwl-nx-40041",
        "https://linear.app/acme/issue/NXC-9041/a-follow-up",
        "--title",
        "a follow-up",
    ]);
    let split = s.work(&["split", "t-nrwl-nx-40041", "linear:NXC-9041"]);
    assert_eq!(split.code, 0, "a ref is split off onto a task of its own");
    assert_eq!(s.show("t-nxc-9041")["refs"][0]["ref"], "linear:NXC-9041");
    assert_eq!(s.show("t-nxc-9041")["title"], "a follow-up");
    let left: Vec<Value> =
        s.show("t-nrwl-nx-40041")["refs"].as_array().unwrap().iter().map(|r| r["ref"].clone()).collect();
    assert_eq!(left, [json!("github:nrwl/nx#40041")]);
    let kept: Value = serde_json::from_str(&s.read(&s.store().join("apart.json"))).unwrap();
    assert_eq!(
        kept,
        json!([["linear:NXC-9041", "github:nrwl/nx#40041"]]),
        "and the link between them is remembered for the sweep"
    );
    assert_eq!(
        s.work(&["split", "t-nxc-9041", "linear:NXC-9041"]).code,
        1,
        "the last ref of a task cannot be split off"
    );

    s.work(&["new", "https://github.com/nrwl/nx/issues/40030", "--title", "prompted"]);
    s.work(&["attach", "t-nrwl-nx-40030", "https://github.com/nrwl/nx/pull/40031"]);
    assert!(
        s.work(&["prompt"])
            .out
            .starts_with("no instructions of your own yet. Add some with skbd prompt <owner/repo|*> <all|work|")
    );
    let set = s.work(&["prompt", "nrwl/nx", "review-mine", "check", "the", "changelog"]);
    assert_eq!(
        (set.code, set.out.as_str()),
        (0, "nrwl/nx review-mine set in prompts/nrwl/nx/review-mine.md"),
        "an instruction is set from the command line"
    );
    let kept = s.store().join("prompts/nrwl/nx/review-mine.md");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "check the changelog\n", "and kept in a file");
    assert_eq!(
        s.work(&["prompt"]).out,
        "nrwl/nx            review-mine file prompts/nrwl/nx/review-mine.md",
        "and listed"
    );
    assert_eq!(s.work(&["prompt", "nrwl/nx", "reviewing", "x"]).code, 1, "a brief nobody sends is refused");
    let missing = s.work(&["prompt", "nrwl/nx", "rebase", "--file", "/nonexistent/r.md"]);
    assert_eq!(missing.code, 1, "a file that is not there is refused");
    let repos = s.path("repos");
    std::fs::create_dir_all(repos.join("nx").join(".git")).unwrap();
    let repos = repos.to_string_lossy().into_owned();
    let dry = |args: &[&str]| {
        let mut all = vec!["spawn", "t-nrwl-nx-40030", "--dry-run"];
        all.extend_from_slice(args);
        s.run(&[("SKBD_REPOS_DIR", &repos)], &all).out
    };
    assert!(
        dry(&["--action", "review"]).contains("with your instructions for review and review-mine in nrwl/nx"),
        "a dry run says the review takes it"
    );
    assert!(!dry(&["--action", "rebase"]).contains("with your instructions"), "and a rebase does not");
    // A repo's entry may stand in place of the brief, and every repo's entry is the brief's template.
    assert_eq!(
        s.work(&["prompt", "nrwl/nx", "review-mine", "--replace"]).out,
        "nrwl/nx review-mine set in prompts/nrwl/nx/review-mine.md, in place of the brief"
    );
    assert!(s.work(&["prompt"]).out.contains("review-mine replaces prompts/nrwl/nx/review-mine.md"));
    assert_eq!(s.work(&["prompt", "nrwl/nx", "fix", "--replace"]).code, 1, "there is no entry to change");
    assert_eq!(s.work(&["prompt", "*", "rebase", "--replace", "x"]).code, 1, "every repo's entry is the template");
    assert_eq!(s.work(&["prompt", "nrwl/nx", "review-mine", "--extend"]).code, 0);
    assert!(s.work(&["prompt"]).out.contains("review-mine file prompts/nrwl/nx/review-mine.md"));
    assert_eq!(s.work(&["prompt", "nrwl/nx", "review-mine", "--clear"]).out, "nrwl/nx review-mine cleared");
    assert!(!kept.exists(), "the file the board made goes with its entry");
    assert_eq!(s.work(&["prompt", "--json"]).out, "{}", "cleared, nothing is left in the settings");
}

#[test]
fn a_task_is_launched_with_no_issue_behind_it() {
    let s = Sandbox::new();
    assert_eq!(s.work(&["launch", "--no-spawn"]).code, 1, "a launch with nothing to do is refused");
    assert_eq!(
        s.work(&["launch", "do it", "--repos", "nx", "--no-spawn"]).code,
        1,
        "and so is a repo that is not owner/repo"
    );
    let made = s.work(&["launch", "Tidy the Widget!\nand its tests", "--no-spawn"]);
    assert!(made.out.starts_with("t-tidy-the-widget created"), "a launch makes a task named for what was asked");
    let shown = s.show("t-tidy-the-widget");
    assert_eq!(shown["title"], "Tidy the Widget!", "titled by its first line");
    assert_eq!(shown["refs"], json!([]), "with no refs");
    assert_eq!(shown["lane"], "todo");
    assert!(shown["body"].as_str().unwrap().contains("and its tests"), "what was asked is kept on it");
    let again = s.work(&["launch", "Tidy the widget", "--no-spawn"]);
    assert!(again.out.starts_with("t-tidy-the-widget-2 created"), "the same ask again gets a task of its own");
    let dry = s.work(&["launch", "Tidy the widget", "--dry-run"]);
    assert_eq!(dry.out, "t-tidy-the-widget-3  Tidy the widget\n  no worktree");
    let unreachable = s.work(&["launch", "Something else"]);
    assert!(
        unreachable.out.contains("herdr is not reachable, so no agent was started"),
        "with no herdr it makes the task and says so"
    );

    // A sweep can make a task for the new PR before the agent ties it to this one.
    s.work(&["new", "https://github.com/nrwl/nx/pull/40041", "--title", "tidy the widget"]);
    let taken = s.work(&["finish", "t-tidy-the-widget", "--pr", "https://github.com/nrwl/nx/pull/40041"]);
    assert_eq!(taken.code, 0, "its pr is taken over from the task a sweep made");
    assert!(taken.out.contains("t-nrwl-nx-40041 folded into t-tidy-the-widget"));
    let after = s.show("t-tidy-the-widget");
    assert_eq!(after["refs"][0]["ref"], "github:nrwl/nx#40041", "so this task holds it");
    assert_eq!(after["status"], "pr-open");
    assert_eq!(s.show("t-nrwl-nx-40041")["status"], "dismissed", "and the other is folded away");
}

#[test]
fn auto_review_reviews_a_push_after_changes_were_requested() {
    let s = Sandbox::new();
    let id = "t-nrwl-nx-40050";
    s.work(&["new", "https://github.com/nrwl/nx/issues/40050", "--title", "auto"]);
    assert_eq!(s.work(&["auto-review", id, "on"]).code, 1, "there is no pr to review");
    s.work(&["attach", id, "https://github.com/nrwl/nx/pull/40051"]);
    s.work(&["set", id, "pr-open"]);
    let push = |at: &str| {
        s.edit(id, |text| {
            let text = sub(&text, r"\n +lastCommitAt: .*", "");
            sub(&text, r"kind: pr", &format!("kind: pr\n  lastCommitAt: {at}"))
        });
    };
    push("2026-12-01T01:00:00Z");
    assert_eq!(s.work(&["auto-review", id, "on"]).out, format!("{id} auto review is on"));
    assert_eq!(s.work(&["auto-review", id, "on"]).out, format!("{id} auto review was already on"));
    s.work(&["verdict", id, "changes-needed", "--note", "no test"]);
    assert_eq!((&s.card(id)["next"], &s.card(id)["autoReview"]), (&Value::Null, &json!(true)));
    push("2026-12-01T05:00:00Z");
    assert_eq!(s.card(id)["next"], "review");

    // The review of that push ends after another one landed, which is owed a review of its own.
    s.edit(id, |text| {
        let text =
            text.replacen("autoReview: {}", "autoReview:\n  sent:\n    github:nrwl/nx#40051: 2026-12-01T05:00:00Z", 1);
        sub(&text, r"status: [\w-]+", "status: running")
    });
    push("2026-12-01T06:00:00Z");
    s.work(&["verdict", id, "changes-needed", "--note", "still no test"]);
    assert_eq!(s.show(id)["reviews"]["github:nrwl/nx#40051"]["commit"], "2026-12-01T05:00:00Z");
    assert_eq!(s.card(id)["next"], "review");
    assert_eq!(s.work(&["auto-review", id, "off"]).out, format!("{id} auto review is off"));
    assert_eq!(s.card(id)["next"], Value::Null);
}

#[test]
fn a_review_loop_follows_each_verdict() {
    let s = Sandbox::new();
    let id = "t-nrwl-nx-40020";
    s.work(&["config", "set", "work.secondReviewer", "off"]);
    s.work(&["new", "https://github.com/nrwl/nx/issues/40020", "--title", "looped"]);
    s.work(&["attach", id, "https://github.com/nrwl/nx/pull/40021"]);
    let looping = |round: u8| {
        s.edit(id, |text| {
            let text = sub(&text, r"\nloop:\n(  .*\n)+", "\n");
            let text = text.replacen(
                "\nrefs:\n",
                &format!(
                    "\nloop:\n  round: {round}\n  max: 2\n  last: review\n  sentAt: 2026-12-01T02:00:00Z\nrefs:\n"
                ),
                1,
            );
            sub(&text, r"status: [\w-]+", "status: running")
        });
    };
    looping(1);
    s.work(&["verdict", id, "changes-needed", "--note", "no test", "--draft", "/d/40021.md"]);
    let seen = s.show(id);
    assert_eq!(seen["loop"]["round"], 1, "changes needed with a round left keeps the loop going");
    assert_eq!(seen["status"], "pr-open");
    assert_eq!(seen["reviews"]["github:nrwl/nx#40021"]["draft"], "/d/40021.md");
    assert_eq!(s.card(id)["next"], "fix", "and the board owes it a fix");
    looping(2);
    s.work(&["verdict", id, "changes-needed", "--note", "still no test"]);
    assert_eq!(s.show(id)["loop"], Value::Null, "the last round allowed ends it");
    let ended = s.card(id);
    assert_eq!(
        (ended["lane"].as_str(), &ended["next"]),
        (Some("mine"), &Value::Null),
        "and the card is yours, with nothing owed"
    );
    looping(1);
    assert!(s.work(&["verdict", id, "passed"]).out.contains("review loop passed in round 1"));
    assert_eq!(s.show(id)["loop"], Value::Null, "a pass ends it too");
    // With another agent to ask, a pass is followed by its review.
    s.work(&["config", "set", "work.secondReviewer", "codex"]);
    looping(2);
    assert!(s.work(&["verdict", id, "passed"]).out.contains("review passed in round 2; codex reviews it next"));
    let seen = s.show(id);
    assert_eq!(seen["loop"]["second"], "codex", "a pass hands the pr to the other agent");
    assert_eq!(
        (seen["loop"]["round"].as_i64(), seen["loop"]["max"].as_i64()),
        (Some(0), Some(5)),
        "with the count started again"
    );
    assert_eq!(s.card(id)["next"], "review");
    let reviewed_by_second = || {
        s.edit(id, |text| {
            let text = sub(&text, r"last: \w+", "last: review");
            let text = sub(&text, r"round: \d", "round: 1");
            let text = sub(&text, r"sentAt: .*", "sentAt: 2026-01-01T00:00:00.000Z");
            sub(&text, r"status: [\w-]+", "status: running")
        });
    };
    reviewed_by_second();
    s.work(&["verdict", id, "changes-needed", "--note", "one more thing"]);
    assert_eq!(s.show(id)["loop"]["second"], "codex", "what the other agent finds goes back to be fixed");
    assert_eq!(s.card(id)["next"], "fix");
    reviewed_by_second();
    s.work(&["verdict", id, "passed"]);
    assert_eq!(s.show(id)["loop"], Value::Null, "and its pass ends the loop");
    s.work(&["config", "set", "work.secondReviewer", "claude"]);
    looping(1);
    s.work(&["verdict", id, "passed"]);
    assert_eq!(s.show(id)["loop"], Value::Null, "the agent that did the work is no second opinion");
    s.work(&["config", "unset", "work.secondReviewer"]);
    assert_eq!(s.work(&["loop", id, "off"]).out, format!("{id} has no review loop"));
    s.work(&["set", id, "pr-open"]);
    let on = s.work(&["loop", id, "on"]);
    assert_eq!(
        (on.code, on.out),
        (0, format!("{id} review loop started, up to 5 rounds")),
        "a loop is started by hand on an open pr"
    );
    assert_eq!(s.show(id)["loop"]["round"], 0, "and the board owes it a review");
    assert_eq!(s.card(id)["next"], "review");
    assert_eq!(s.work(&["loop", "t-x-1", "on"]).code, 1, "a task with no pr of yours has none to start");
    looping(1);
    let failed = s.work(&["set", id, "failed", "--note", "the review tool is missing"]);
    assert!(failed.out.contains("review loop stopped, because its agent reported failed"));
    let seen = s.show(id);
    assert_eq!(
        (seen["status"].as_str(), &seen["loop"]),
        (Some("failed"), &Value::Null),
        "an agent that reports failure ends its loop"
    );
    s.work(&["set", id, "pr-open"]);
    // An agent that stops to ask in the middle of a fix keeps its loop, which waits for it.
    looping(1);
    s.edit(id, |text| text.replacen("  last: review\n", "  last: fix\n", 1));
    let asked = s.work(&["set", id, "needs-input", "--note", "the push failed"]);
    assert!(asked.out.contains("review loop paused, and goes on when the task is pr-open again"), "{}", asked.out);
    let waiting = s.card(id);
    assert_eq!(s.show(id)["loop"]["round"], 1, "the loop is kept");
    assert_eq!((waiting["lane"].as_str(), &waiting["next"]), (Some("mine"), &Value::Null), "and owes nothing yet");
    s.work(&["set", id, "pr-open"]);
    assert_eq!(s.card(id)["next"], "review", "the fix it handed back is reviewed");
    assert_eq!(s.show(id)["note"], Value::Null, "and what it said when it stopped is gone");
    assert_eq!(s.work(&["loop", id, "off"]).out, format!("{id} review loop stopped"));
    assert_eq!(s.show(id)["loop"], Value::Null, "a loop can be stopped by hand");
}

#[test]
fn a_review_makes_a_task_for_each_link() {
    let s = Sandbox::new();
    let pr = "https://github.com/nrwl/nx/pull/40002";
    let files = format!("{pr}/files");
    let count = |s: &Sandbox| s.json(&["list"]).as_array().unwrap().len();
    let before = count(&s);
    assert_eq!(
        s.work(&["review", "https://github.com/nrwl/nx/issues/5"]).code,
        1,
        "something that is not a pr link is refused"
    );
    assert_eq!(s.work(&["review", pr, "nope"]).code, 1, "and so is the whole batch it came in");
    assert_eq!(count(&s), before, "with no task made");

    let repos = s.path("repos");
    let nx = repos.join("nx");
    std::fs::create_dir_all(nx.join(".git")).unwrap();
    let dry = s.run(&[("SKBD_REPOS_DIR", &repos.to_string_lossy())], &["review", &files, "nrwl/nx#40002", "--dry-run"]);
    let worktree = s.store().join("worktrees").join("nx").join("pr-40002");
    assert_eq!(
        dry.out,
        format!("(new task)  review\n  one tab, starting in {}\n  told: # Review {pr}", nx.display()),
        "a dry run names the main checkout and the command, once per pr, and plans no worktree"
    );
    assert_eq!(count(&s), before, "and makes no task");
    assert!(!worktree.exists(), "nor a worktree");

    let went = s.work(&["review", &files]);
    assert!(went.err.contains("herdr is not reachable"), "without herdr it says so");
    assert_eq!(
        s.show("t-nrwl-nx-40002")["refs"][0]["ref"],
        "github:nrwl/nx#40002",
        "but the task to follow the review by is there"
    );
    s.work(&["review", pr]);
    assert_eq!(count(&s), before + 1, "a second ask reuses that task");
    let queued = s.work(&["review", &files, "nrwl/nx#40003", "--queue"]);
    assert_eq!(queued.code, 0, "queued, it opens nothing and records the ask");
    let asked = s.show("t-nrwl-nx-40002")["request"].clone();
    assert_eq!(asked["action"], "review", "with the link to review");
    assert_eq!(asked["url"], pr);
    assert_eq!(asked["order"], 0);
    assert_eq!(s.show("t-nrwl-nx-40003")["request"]["order"], 1, "in the order the links were given");
    assert_eq!(s.show("t-nrwl-nx-40002")["status"], "triaged", "and the task is not claimed yet");
    s.work(&["request", "t-nrwl-nx-40002", "--clear"]);
    assert_eq!(s.show("t-nrwl-nx-40002")["request"], Value::Null, "a queued review can be taken back");

    s.work(&["set", "t-nrwl-nx-40002", "dismissed"]);
    assert_eq!(s.work(&["review", pr, "--queue"]).code, 0);
    let back = s.show("t-nrwl-nx-40002");
    assert_eq!(back["status"], "triaged", "a review asked of a finished task puts it back on the board");
    assert_eq!(back["request"]["action"], "review", "with the review queued on it");
    assert_eq!(count(&s), before + 2, "and no second task for the pr");
}

/// Run git in a throwaway repo, with nothing read from the machine's settings.
#[cfg(unix)]
fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A checkout at `repos/nx` whose `origin` is a bare repo beside it, holding
/// a contributor's pull request 7. Returns the checkout and the PR's head.
#[cfg(unix)]
fn checkout_with_a_pr(s: &Sandbox) -> (PathBuf, String) {
    let nx = s.path("repos").join("nx");
    std::fs::create_dir_all(&nx).unwrap();
    git(&nx, &["init", "-q", "-b", "master"]);
    std::fs::write(nx.join("a.txt"), "a").unwrap();
    git(&nx, &["add", "."]);
    git(&nx, &["commit", "-q", "-m", "init"]);
    let origin = s.path("origin.git");
    git(&nx, &["clone", "-q", "--bare", ".", &origin.to_string_lossy()]);
    git(&nx, &["remote", "add", "origin", &origin.to_string_lossy()]);
    git(&nx, &["checkout", "-q", "-b", "scratch"]);
    std::fs::write(nx.join("theirs.txt"), "theirs").unwrap();
    git(&nx, &["add", "."]);
    git(&nx, &["commit", "-q", "-m", "theirs"]);
    let head = git(&nx, &["rev-parse", "HEAD"]);
    git(&nx, &["push", "-q", "origin", "scratch:refs/pull/7/head"]);
    git(&nx, &["checkout", "-q", "master"]);
    git(&nx, &["branch", "-q", "-D", "scratch"]);
    (nx, head)
}

/// A checkout of a second repo, `ai-agents-config`, beside the first.
#[cfg(unix)]
fn second_checkout(s: &Sandbox) {
    let other = s.path("repos").join("ai-agents-config");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    std::fs::write(other.join("readme.md"), "config").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "init"]);
    let origin = s.path("other-origin.git");
    git(&other, &["clone", "-q", "--bare", ".", &origin.to_string_lossy()]);
    git(&other, &["remote", "add", "origin", &origin.to_string_lossy()]);
    git(&other, &["fetch", "-q", "origin"]);
}

#[cfg(unix)]
#[test]
fn work_on_a_ticket_starts_in_a_worktree_of_each_repo_picked() {
    let s = Sandbox::new();
    checkout_with_a_pr(&s);
    second_checkout(&s);
    let repos = s.path("repos").to_string_lossy().into_owned();
    let log = s.path("herdr-calls.log");
    let herdr = fake_herdr(&s, &log);
    let run = |args: &[&str]| s.run(&[("SKBD_REPOS_DIR", &repos), ("SKBD_HERDR_BIN", &herdr)], args);
    s.work(&["new", TICKET, "--title", "a ticket in two repos"]);
    let id = "t-nxc-4730";

    let refused = run(&["spawn", id, "--action", "ask", "--say", "hm", "--repos", "nrwl/nx"]);
    assert!(refused.code != 0 && refused.err.contains("--repos is for starting work"), "{}", refused.err);
    let bad = run(&["spawn", id, "--repos", "nope"]);
    assert!(bad.code != 0 && bad.err.contains("is not owner/repo"), "{}", bad.err);

    let started = run(&["spawn", id, "--repos", "nrwl/nx,nrwl/ai-agents-config", "--say", "keep the diff small"]);
    assert_eq!(started.code, 0, "{}", started.err);
    let trees = s.json(&["worktree", "list"]);
    let rows = trees.as_array().unwrap();
    let of = |at: usize, key: &str| rows[at][key].as_str().unwrap_or_default().to_string();
    assert_eq!(rows.len(), 2, "one worktree for each repo picked: {trees}");
    assert_eq!((of(0, "repo"), of(1, "repo")), ("nrwl/nx".to_string(), "nrwl/ai-agents-config".to_string()));
    assert_eq!((of(0, "branch"), of(1, "branch")), ("skbd/nxc-4730".to_string(), "skbd/nxc-4730".to_string()));
    assert!(
        logged(&log).contains(&format!("--cwd {}", of(0, "path"))),
        "its agent starts in the first: {}",
        logged(&log)
    );
    let brief = s.read(&s.store().join("briefs").join(format!("{id}.md")));
    assert!(
        brief.contains("A worktree on the branch skbd/nxc-4730 is ready")
            && brief.contains(&of(1, "path"))
            && !brief.contains("Work out which repo it belongs in"),
        "{brief}"
    );
    let said = brief.find("# Instructions for this task").map(|at| &brief[at..]);
    assert!(said.is_some_and(|said| said.contains("keep the diff small")), "what was typed is in the brief: {brief}");
}

#[cfg(unix)]
#[test]
fn work_started_with_related_tasks_merges_them_into_one() {
    let s = Sandbox::new();
    checkout_with_a_pr(&s);
    let repos = s.path("repos").to_string_lossy().into_owned();
    let log = s.path("herdr-calls.log");
    let herdr = fake_herdr(&s, &log);
    let run = |args: &[&str]| s.run(&[("SKBD_REPOS_DIR", &repos), ("SKBD_HERDR_BIN", &herdr)], args);
    let issue = |repo: &str, n: u32, title: &str| {
        s.work(&["new", &format!("https://github.com/{repo}/issues/{n}"), "--title", title]);
    };
    issue("nrwl/nx", 50, "the lead");
    issue("nrwl/nx", 20, "a lower number");
    issue("acme/api", 3, "another repo");
    s.work(&["new", TICKET, "--title", "a ticket"]);
    s.work(&["new", "https://github.com/nrwl/nx/pull/60", "--title", "has a pr"]);
    s.work(&["note", "t-nrwl-nx-20", "seen on windows"]);
    let id = "t-nrwl-nx-50";

    let refused = |args: &[&str], why: &str| {
        let out = run(args);
        assert!(out.code != 0 && out.err.contains(why), "{args:?}: {}", out.err);
    };
    refused(&["spawn", id, "--with", id], "is the task itself");
    refused(&["spawn", id, "--with", "t-nrwl-nx-60"], "nobody has started");
    refused(&["spawn", id, "--with", "t-nope"], "t-nope");
    refused(&["spawn", id, "--action", "ask", "--say", "hm", "--with", "t-nrwl-nx-20"], "--with is for starting");

    let with = "t-nrwl-nx-20,t-acme-api-3,t-nxc-4730";
    let dry = run(&["spawn", id, "--with", with, "--dry-run"]);
    assert!(dry.out.contains("merging in t-nrwl-nx-20, t-acme-api-3, t-nxc-4730"), "{} {}", dry.out, dry.err);
    assert_eq!(s.show("t-nrwl-nx-20")["status"], "triaged", "a dry run merges nothing");

    let started = run(&["spawn", id, "--with", with]);
    assert_eq!(started.code, 0, "{}", started.err);
    let held = s.show(id)["refs"].as_array().unwrap().len();
    assert_eq!(held, 4, "the task holds them all");
    assert_eq!(s.show(id)["title"], "the lead");
    let gone = s.read(&s.store().join("tasks").join(".done").join("t-nrwl-nx-20.md"));
    assert!(gone.contains("merged into t-nrwl-nx-50") && gone.contains("seen on windows"), "{gone}");
    let trees = s.json(&["worktree", "list"]);
    assert_eq!(trees.as_array().unwrap().len(), 1, "one worktree: {trees}");
    assert_eq!(
        (trees[0]["repo"].as_str(), trees[0]["branch"].as_str()),
        (Some("nrwl/nx"), Some("fix/issue-50")),
        "in the lead's repo, on the lead's branch"
    );
    let brief = s.read(&s.store().join("briefs").join(format!("{id}.md")));
    for said in [
        "issue     nrwl/nx#50: the lead",
        "Work these together",
        "`Fixes nrwl/nx#50`",
        "`Fixes nrwl/nx#20`",
        "`Fixes acme/api#3`",
        "`NXC-4730`",
        "seen on windows",
    ] {
        assert!(brief.contains(said), "{said} is missing: {brief}");
    }

    // Splitting one off again gives it a task, and the sweep no longer holds it here.
    assert_eq!(s.work(&["split", id, "github:nrwl/nx#20"]).code, 0);
    assert_eq!(s.show("t-nrwl-nx-20")["status"], "triaged");
    let left = s.read(&s.store().join("tasks").join(format!("{id}.md")));
    assert!(!left.contains("nrwl/nx#20\n") && left.contains("joined"), "{left}");
}

#[cfg(unix)]
#[test]
fn a_task_gets_a_worktree_in_another_repo_its_fix_needs() {
    let s = Sandbox::new();
    checkout_with_a_pr(&s);
    second_checkout(&s);
    let repos = s.path("repos").to_string_lossy().into_owned();
    let run = |args: &[&str]| s.run(&[("SKBD_REPOS_DIR", &repos)], args);
    let id = "t-nrwl-nx-7";
    s.work(&["new", "https://github.com/nrwl/nx/pull/7", "--title", "a fix in two repos"]);
    s.edit(id, |text| text.replace("- ref: github:nrwl/nx#7", "- ref: github:nrwl/nx#7\n  theirs: true"));
    let own = run(&["worktree", id]).out;

    let at = s.store().join("worktrees").join("ai-agents-config").join("skbd-nrwl-nx-7");
    let dry = run(&["worktree", id, "--repo", "nrwl/ai-agents-config", "--dry-run"]);
    assert!(
        dry.out.contains(&at.to_string_lossy().into_owned()) && !at.exists(),
        "a dry run makes nothing: {}",
        dry.out
    );
    let made = run(&["worktree", id, "--repo", "nrwl/ai-agents-config"]);
    assert_eq!((made.code, made.out.as_str()), (0, &*at.to_string_lossy()), "{}", made.err);
    assert_eq!(git(&at, &["rev-parse", "--abbrev-ref", "HEAD"]), "skbd/nrwl-nx-7", "on a branch of the task's name");
    assert_eq!(
        s.json(&["worktree", "list"]),
        json!([
            { "task": id, "repo": "nrwl/nx", "path": own, "branch": null, "exists": true },
            { "task": id, "repo": "nrwl/ai-agents-config", "path": at, "branch": "skbd/nrwl-nx-7", "exists": true },
        ]),
        "the task records both"
    );
    assert_eq!(
        run(&["worktree", id, "--repo", "nrwl/ai-agents-config"]).out,
        at.to_string_lossy(),
        "asked again, the same one"
    );
    assert_eq!(run(&["worktree", id]).out, own, "and its own worktree is still its own");
    let bad = run(&["worktree", id, "--repo", "nope"]);
    assert!(bad.code != 0 && bad.err.contains("is not owner/repo"), "{}", bad.err);
}

#[cfg(unix)]
#[test]
fn a_task_is_given_another_worktree() {
    let s = Sandbox::new();
    let (nx, _) = checkout_with_a_pr(&s);
    second_checkout(&s);
    let repos = s.path("repos").to_string_lossy().into_owned();
    let run = |args: &[&str]| s.run(&[("SKBD_REPOS_DIR", &repos)], args);
    let id = "t-nrwl-nx-36629";
    s.work(&["new", ISSUE, "--title", "a bug"]);
    let tree = |checkout: &Path, name: &str| {
        let at = checkout.parent().unwrap().join(format!("by-hand-{name}"));
        git(checkout, &["worktree", "add", "-q", "-b", name, &at.to_string_lossy(), "HEAD"]);
        std::fs::canonicalize(at).unwrap().to_string_lossy().into_owned()
    };
    let (first, second) = (tree(&nx, "one"), tree(&nx, "two"));
    let other = tree(&nx.parent().unwrap().join("ai-agents-config"), "three");

    assert_eq!(run(&["worktree", id, "--set", &first]).out, first);
    let dry = run(&["worktree", id, "--set", &second, "--dry-run"]);
    assert!(dry.out.contains(&format!("would use the worktree at {second}")), "{} {}", dry.out, dry.err);
    assert_eq!(s.show(id)["worktree"], first, "a dry run changes nothing");
    let set = run(&["worktree", id, "--set", &second]);
    assert_eq!((set.code, set.out.as_str()), (0, second.as_str()), "{}", set.err);
    assert_eq!((&s.show(id)["worktree"], &s.show(id)["branch"]), (&json!(second), &json!("two")));
    assert_eq!(run(&["worktree", id]).out, second, "its jobs run there");
    assert!(Path::new(&first).is_dir(), "the old one is left alone");

    // One in another repo goes beside it.
    let wrong = run(&["worktree", id, "--set", &other]);
    assert!(wrong.code != 0 && wrong.err.contains("is not a worktree of nrwl/nx"), "{}", wrong.err);
    assert_eq!(run(&["worktree", id, "--set", &other, "--repo", "nrwl/ai-agents-config"]).out, other);
    assert_eq!(run(&["worktree", id, "--set", &first]).out, first);
    let rows = s.json(&["worktree", "list"]);
    let at: Vec<&str> = rows.as_array().unwrap().iter().map(|row| row["path"].as_str().unwrap()).collect();
    assert_eq!(at, [&first, &other], "each repo has one: {rows}");
    assert_eq!(s.show(id)["branch"], "one", "the branch is the one in the task's own repo");

    for (args, why) in [
        (&["worktree", id, "--set"][..], "--set needs the path"),
        (&["worktree", id, "--set", "/nonexistent/tree"], "there is no directory at"),
    ] {
        let bad = run(args);
        assert!(bad.code != 0 && bad.err.contains(why), "{why}: {}", bad.err);
    }

    // An open PR's branch says where its jobs run.
    let pr = "- ref: github:nrwl/nx#90\n  kind: pr\n  state: open\n  headRefName: two\n- ref: github:nrwl/nx#36629";
    s.edit(id, |text| text.replace("- ref: github:nrwl/nx#36629", pr));
    let elsewhere = run(&["worktree", id, "--set", &first]);
    assert!(elsewhere.code != 0 && elsewhere.err.contains("which is checked out at"), "{}", elsewhere.err);
}

#[cfg(unix)]
#[test]
fn every_job_on_a_task_runs_in_its_one_worktree() {
    let s = Sandbox::new();
    let (nx, head) = checkout_with_a_pr(&s);
    let repos = s.path("repos").to_string_lossy().into_owned();
    let log = s.path("herdr-calls.log");
    let herdr = fake_herdr(&s, &log);
    let run = |args: &[&str]| s.run(&[("SKBD_REPOS_DIR", &repos), ("SKBD_HERDR_BIN", &herdr)], args);
    let id = "t-nrwl-nx-7";
    s.work(&["new", "https://github.com/nrwl/nx/pull/7", "--title", "a contributor's fix"]);
    s.edit(id, |text| text.replace("- ref: github:nrwl/nx#7", "- ref: github:nrwl/nx#7\n  theirs: true"));
    let worktree = s.store().join("worktrees").join("nx").join("pr-7");
    let at = worktree.to_string_lossy().into_owned();
    let would = format!("would make worktree {at}, detached at the head of pull request #7");

    let main = nx.to_string_lossy().into_owned();
    let dry = run(&["spawn", id, "--action", "review", "--dry-run"]);
    assert!(
        dry.out.starts_with(&format!("{id}  review\n  one tab, starting in {main}\n  told: ")),
        "a dry run of a review names the main checkout and plans no worktree: {}{}",
        dry.out,
        dry.err
    );
    // A review alone makes nothing: it starts in the main checkout and reads the PR through gh.
    let alone = run(&["spawn", id, "--action", "review"]);
    assert_eq!(alone.code, 0, "{}", alone.err);
    assert!(
        logged(&log).contains(&format!("--cwd {main} ")),
        "its agent starts in the main checkout: {}",
        logged(&log)
    );
    assert!(!worktree.exists(), "and no worktree is made for it");
    assert_eq!(git(&nx, &["worktree", "list"]).lines().count(), 1);
    assert_eq!(s.show(id)["worktree"], Value::Null, "or recorded");
    let brief = s.read(&s.store().join("briefs").join(format!("{id}.review.md")));
    assert!(brief.contains("Do not check it out here") && !brief.contains("already in the task's worktree"), "{brief}");
    s.edit(id, |text| sub(&sub(&text, r"\nagents:\n([- ] .*\n)+", "\n"), r"status: \w+", "status: triaged"));
    std::fs::write(&log, "").unwrap();
    let dry = run(&["spawn", id, "--dry-run"]);
    assert!(
        dry.out.contains(&format!("starting in {at}\n  {would}\n")),
        "a job that changes code plans it: {}",
        dry.out
    );
    assert_eq!(run(&["worktree", id, "--dry-run"]).out, format!("{id}  {would}"));
    assert_eq!(run(&["checkout", id]).out, at, "and so does asking where its agent starts");
    assert!(!worktree.exists(), "none of which makes it");
    assert_eq!(s.show(id)["worktree"], Value::Null, "or records it");
    assert_eq!(s.json(&["worktree", "list"]), json!([]));

    let made = run(&["worktree", id]);
    assert_eq!((made.code, made.out.as_str()), (0, at.as_str()), "the worktree is made when asked for: {}", made.err);
    assert_eq!(git(&worktree, &["rev-parse", "HEAD"]), head, "at the head of the pull request");
    assert_eq!(git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD", "detached");
    assert_eq!(git(&nx, &["rev-parse", "--abbrev-ref", "HEAD"]), "master", "with the main checkout left alone");
    let shown = s.show(id);
    assert_eq!((&shown["worktree"], &shown["branch"]), (&json!(at), &Value::Null), "and it is recorded on the task");
    assert_eq!(
        s.json(&["worktree", "list"]),
        json!([{ "task": id, "repo": "nrwl/nx", "path": at, "branch": null, "exists": true }]),
        "the list shows it"
    );
    assert!(Regex::new(&format!(r"^{id} +\(detached\) +{at}$")).unwrap().is_match(&s.work(&["worktree", "list"]).out));

    assert_eq!(run(&["worktree", id]).out, at, "asked again, it is the same one");
    let again = run(&["spawn", id, "--dry-run"]);
    assert!(
        again.out.contains(&format!("starting in {at}\n  uses the task's worktree at {at}\n")),
        "a second job on the task reuses it: {}",
        again.out
    );
    let review = run(&["spawn", id, "--action", "review"]);
    assert_eq!(review.code, 0, "{}", review.err);
    assert!(logged(&log).contains(&format!("--cwd {at}")), "its agent starts there: {}", logged(&log));
    assert_eq!(git(&nx, &["worktree", "list"]).lines().count(), 2, "and no second worktree is made");
    let brief = s.read(&s.store().join("briefs").join(format!("{id}.review.md")));
    assert!(
        !s.read(&s.store().join("briefs").join(format!("{id}.md"))).starts_with("# Review"),
        "the review's brief leaves the brief of the task's own agent alone"
    );
    assert!(
        brief.contains("You are already in the task's worktree, at the PR's head")
            && !brief.contains("git worktree add"),
        "and its brief says the worktree is ready"
    );

    // A pull request nobody can fetch is a problem that is said, and no tab opens.
    s.work(&["new", "https://github.com/nrwl/nx/pull/8", "--title", "not on origin"]);
    std::fs::write(&log, "").unwrap();
    let lost = run(&["spawn", "t-nrwl-nx-8"]);
    assert_eq!(lost.code, 1);
    assert!(lost.err.contains("t-nrwl-nx-8 has no worktree to work in: git fetch failed"), "{}", lost.err);
    assert!(!logged(&log).contains("tab create"), "so the job does not start in the wrong place");
    assert_eq!(s.show("t-nrwl-nx-8")["agents"], json!([]));

    run(&["set", id, "dismissed"]);
    let cleaned = run(&["cleanup"]);
    assert!(cleaned.out.contains(&format!("{id}  {at}  removed")), "{}{}", cleaned.out, cleaned.err);
    assert!(!worktree.exists(), "a finished task's worktree is removed");
    assert_eq!(s.json(&["worktree", "list"]), json!([]));
}

/// A herdr that lists five agents and logs every call it gets.
#[cfg(unix)]
fn fake_herdr(s: &Sandbox, log: &Path) -> String {
    let agents = json!({ "result": { "agents": [
        { "name": "t-nrwl-nx-41001", "pane_id": "w1:p1", "tab_id": "w1:t1", "agent_status": "idle" },
        { "name": "t-nrwl-nx-41002", "pane_id": "w1:p2", "tab_id": "w1:t2", "agent_status": "working" },
        { "name": "somebody-else", "pane_id": "w1:p3", "tab_id": "w1:t3", "agent_status": "idle" },
        { "name": "t-nrwl-nx-41004", "pane_id": "w1:p4", "tab_id": "w1:t4", "agent_status": "idle" },
        { "name": "t-nrwl-nx-41005", "pane_id": "w1:p5", "tab_id": "w1:t5", "agent_status": "blocked" },
    ] } });
    s.script(
        "fake-herdr",
        &format!(
            "echo \"$@\" >> \"{}\"\ncase \"$1 $2\" in\n  \"agent list\") cat <<'JSON'\n{agents}\nJSON\n;;\n  \"agent get\") echo '{{\"error\":{{\"code\":\"not_found\"}}}}'; exit 1 ;;\n  \"tab create\") echo '{{\"result\":{{\"tab\":{{\"tab_id\":\"w1:t9\"}},\"root_pane\":{{\"pane_id\":\"w1:p9\"}}}}}}' ;;\n  \"workspace list\") echo '{{\"result\":{{\"workspaces\":[{{\"label\":\"skeinboard\",\"workspace_id\":\"w1\"}}]}}}}' ;;\n  *) echo '{{\"result\":{{}}}}' ;;\nesac\n",
            log.display()
        ),
    )
}

/// One entry of a record's `agents`, for the agent the fake herdr lists in tab `w1:t<n>`.
#[cfg(unix)]
fn in_tab(n: u8, action: &str) -> String {
    format!(
        "- mux:\n    driver: herdr\n    tabId: w1:t{n}\n    paneId: w1:p{n}\n    agent: t-nrwl-nx-4100{n}\n    action: {action}\n"
    )
}

/// A task for issue `4100<n>` whose agent sits in herdr tab `w1:t<n>`.
#[cfg(unix)]
fn with_tab(s: &Sandbox, n: u8, status: &str) {
    let id = format!("t-nrwl-nx-4100{n}");
    s.work(&["new", &format!("https://github.com/nrwl/nx/issues/4100{n}"), "--title", &format!("tab {n}")]);
    let block = format!("agents:\n{}", in_tab(n, "work"));
    s.edit(&id, |text| {
        sub(&text.replacen("\nrefs:\n", &format!("\n{block}refs:\n"), 1), r"status: \w+", &format!("status: {status}"))
    });
}

#[cfg(unix)]
const IN_PANE_3: &[(&str, &str)] = &[("HERDR_ENV", "1"), ("HERDR_PANE_ID", "w1:p3"), ("HERDR_TAB_ID", "w1:t3")];
#[cfg(unix)]
const IN_PANE_1: &[(&str, &str)] = &[("HERDR_ENV", "1"), ("HERDR_PANE_ID", "w1:p1"), ("HERDR_TAB_ID", "w1:t1")];

#[cfg(unix)]
#[test]
fn the_tabs_of_finished_tasks_are_closed() {
    let s = Sandbox::new();
    let log = s.path("herdr-calls.log");
    let bin = fake_herdr(&s, &log);
    let run = |args: &[&str]| s.run(&[("SKBD_HERDR_BIN", &bin)], args);
    with_tab(&s, 1, "done");
    with_tab(&s, 2, "done");
    with_tab(&s, 3, "done");
    with_tab(&s, 4, "running");

    let dry = run(&["cleanup", "--dry-run"]).out;
    assert!(dry.contains("t-nrwl-nx-41001  herdr tab w1:t1  would close"), "a dry run only says what it would do");
    assert!(!logged(&log).contains("tab close"));
    run(&["cleanup"]);
    let closes: Vec<String> = lines_of(&log).into_iter().filter(|l| l.starts_with("tab close")).collect();
    assert_eq!(closes, ["tab close w1:t1"], "a finished task's idle tab is closed, and only that one");
    assert_eq!(s.show("t-nrwl-nx-41001")["agents"], json!([]), "and the task forgets it");
    assert_eq!(s.show("t-nrwl-nx-41002")["agents"][0]["mux"]["tabId"], "w1:t2", "an agent still working keeps its tab");
    assert_eq!(
        s.show("t-nrwl-nx-41003")["agents"],
        json!([]),
        "a pane that is now somebody else's is never closed, only forgotten"
    );
    assert_eq!(
        s.show("t-nrwl-nx-41004")["agents"][0]["mux"]["tabId"],
        "w1:t4",
        "a task that is not finished keeps its tab"
    );
    std::fs::remove_file(&log).unwrap();
    let set = run(&["set", "t-nrwl-nx-41004", "done"]).out;
    assert!(set.contains("herdr tab w1:t4  closed"), "marking a task done closes its tab");
    assert!(logged(&log).contains("tab close w1:t4"));

    // One pane serving two tasks: the finished one lets go, and the pane stays.
    let shared = format!("agents:\n{}", in_tab(1, "review"));
    for (n, status) in [(7, "triaged"), (8, "done")] {
        let id = format!("t-nrwl-nx-4100{n}");
        s.work(&["new", &format!("https://github.com/nrwl/nx/issues/4100{n}"), "--title", &format!("tab {n}")]);
        s.edit(&id, |text| {
            sub(
                &text.replacen("\nrefs:\n", &format!("\n{shared}refs:\n"), 1),
                r"status: \w+",
                &format!("status: {status}"),
            )
        });
    }
    std::fs::remove_file(&log).unwrap();
    let out = run(&["cleanup"]).out;
    assert!(!logged(&log).contains("tab close"), "a pane an unfinished task still uses is not closed");
    assert!(out.contains("still used by t-nrwl-nx-41007"), "the finished task says why and forgets it");
    assert_eq!(s.show("t-nrwl-nx-41008")["agents"], json!([]));
    assert_eq!(s.show("t-nrwl-nx-41007")["agents"][0]["mux"]["paneId"], "w1:p1", "and the unfinished one keeps it");
}

#[cfg(unix)]
#[test]
fn a_pane_opened_by_hand_is_adopted() {
    let s = Sandbox::new();
    let log = s.path("herdr-calls.log");
    let bin = fake_herdr(&s, &log);
    let in_pane = |env: &[(&str, &str)], args: &[&str]| {
        let mut vars = vec![("SKBD_HERDR_BIN", bin.as_str())];
        vars.extend_from_slice(env);
        s.run(&vars, args)
    };
    let id = "t-nrwl-nx-41005";
    s.work(&["new", "https://github.com/nrwl/nx/issues/41005", "--title", "tab 5"]);
    assert_eq!(in_pane(&[], &["adopt", id]).code, 1, "outside any multiplexer there is nothing to adopt");

    // An agent's session in no terminal the board knows is linked as it is, and reads as gone.
    let session = "0a1b2c3d-1111-4222-8333-444455556666";
    let linked = in_pane(&[("CLAUDE_CODE_SESSION_ID", session)], &["adopt", id]);
    assert!(linked.out.contains("linked to this claude session"), "{}{}", linked.out, linked.err);
    let held = s.show(id);
    assert_eq!(
        (&held["agents"][0]["session"]["id"], &held["agents"][0]["mux"], held["status"].as_str()),
        (&json!(session), &Value::Null, Some("running")),
        "the task holds the session and no terminal"
    );
    s.edit(id, |text| sub(&sub(&text, r"\nagents:\n([- ] .*\n)+", "\n"), r"status: \w+", "status: triaged"));
    let adopted = in_pane(IN_PANE_3, &["adopt", id]);
    assert_eq!(
        adopted.out,
        format!("{id} -> running  followed in herdr tab w1:t3  [idle]"),
        "inside a herdr pane the ids come from the environment"
    );
    let block = s.show(id)["agents"][0]["mux"].clone();
    assert_eq!(
        [&block["driver"], &block["paneId"], &block["agent"], &block["adopted"]],
        [&json!("herdr"), &json!("w1:p3"), &json!("somebody-else"), &json!(true)],
        "the block names the pane and its agent"
    );
    assert_eq!(s.show(id)["status"], "running", "and the task reads as in progress");
    assert_eq!(s.show(id)["lane"], "active");

    // Letting go drops the block and the claim, and closes nothing.
    let _ = std::fs::remove_file(&log);
    let let_go = in_pane(&[], &["adopt", id, "--clear"]);
    let after = s.show(id);
    assert_eq!(let_go.out, format!("{id} let go of its agent"), "letting go of an agent says so");
    assert_eq!(
        (&after["agents"], after["status"].as_str()),
        (&json!([{ "name": "somebody-else", "detached": true }]), Some("triaged")),
        "the task has no terminal and no claim after it, only the name its agent went by and that it was let go"
    );
    assert!(!logged(&log).contains("tab close"), "and the agent keeps its tab");
    assert_eq!(in_pane(&[], &["adopt", id, "--clear"]).code, 1);
    in_pane(IN_PANE_3, &["adopt", id]);
    assert_eq!(s.show(id)["agents"][0]["detached"], Value::Null, "an agent adopted again is back on the task");
    std::fs::write(&log, "").unwrap();
    in_pane(&[], &["set", id, "done"]);
    assert!(!logged(&log).contains("tab close"), "an adopted pane is never closed, only forgotten");
    assert_eq!(s.show(id)["agents"][0]["mux"], Value::Null);

    let fresh = in_pane(IN_PANE_1, &["adopt", "https://github.com/nrwl/nx/pull/41006"]);
    assert!(
        fresh.out.contains("t-nrwl-nx-41006 created  github:nrwl/nx#41006"),
        "adopting a link nothing holds makes its task first"
    );
    assert_eq!(s.show("t-nrwl-nx-41006")["agents"][0]["mux"]["paneId"], "w1:p1", "and ties this pane to it");
    let live = in_pane(&[], &["spawn", "t-nrwl-nx-41006", "--resume", "--dry-run"]);
    assert_eq!(live.code, 1, "a live agent is not resumed over");
    assert!(live.err.contains("still has a live agent in herdr tab w1:t1"));

    s.work(&["new", "https://github.com/nrwl/nx/issues/41009", "--title", "tab 9"]);
    let moved = in_pane(IN_PANE_1, &["adopt", "t-nrwl-nx-41009"]);
    let left = s.show("t-nrwl-nx-41006");
    assert!(
        moved.out.contains("t-nrwl-nx-41006 let go of this agent"),
        "adopting another task from the same pane says the first let go"
    );
    assert_eq!(
        (&left["agents"][0]["mux"], left["status"].as_str()),
        (&Value::Null, Some("pr-open")),
        "the first task has no agent and no claim, so its PR places it"
    );
    assert_eq!(s.show("t-nrwl-nx-41009")["agents"][0]["mux"]["paneId"], "w1:p1", "and the pane follows the new one");

    let focused = in_pane(&[], &["focus", "t-nrwl-nx-41009"]);
    assert_eq!(focused.out, "t-nrwl-nx-41009 focused  herdr tab w1:t1  [idle]");
    let listed = in_pane(&[], &["agents"]).out;
    assert!(listed.starts_with("idle     t-nrwl-nx-41009        work    herdr tab w1:t1"));
    assert!(listed.ends_with("blocked and idle both mean a tab needs a look. Neither says it finished."));
}

#[cfg(unix)]
#[test]
fn an_idle_agent_is_closed_and_comes_back_in_its_session() {
    let s = Sandbox::new();
    let log = s.path("herdr-calls.log");
    let bin = fake_herdr(&s, &log);
    let in_pane = |env: &[(&str, &str)], args: &[&str]| {
        let mut vars = vec![("SKBD_HERDR_BIN", bin.as_str())];
        vars.extend_from_slice(env);
        s.run(&vars, args)
    };
    let now = skbd_store::store::time(Some(&skbd_store::store::now()));
    let sid = "11111111-2222-4333-8444-555555555555";
    let project = s.path("claude").join("-tmp-proj");
    std::fs::create_dir_all(&project).unwrap();
    let line = |content: &str| {
        json!({ "type": "user", "cwd": "/tmp/proj", "message": { "role": "user", "content": content } }).to_string()
    };
    std::fs::write(
        project.join(format!("{sid}.jsonl")),
        format!("{}\n", line("Your whole brief for task t-nrwl-nx-41010.")),
    )
    .unwrap();
    std::fs::write(
        project.join("99999999-2222-4333-8444-555555555555.jsonl"),
        format!("{}\n", line("Something about another task.")),
    )
    .unwrap();
    let id = "t-nrwl-nx-41010";
    s.work(&["new", "https://github.com/nrwl/nx/issues/41010", "--title", "tab 10"]);
    let opened = skbd_store::store::stamp(now - 5000);
    let put = |extra: &str| {
        let block = format!(
            "agents:\n- mux:\n    driver: herdr\n    tabId: w1:t4\n    paneId: w1:p4\n    agent: t-nrwl-nx-41004\n    action: work\n    startedAt: {opened}\n{extra}"
        );
        s.edit(id, |text| {
            let text = sub(&text, r"\nagents:\n([- ] .*\n)+", "\n");
            sub(&text.replacen("\nrefs:\n", &format!("\n{block}refs:\n"), 1), r"status: \w+", "status: running")
        });
    };
    let tidy = |limit: &str| in_pane(&[("SKBD_IDLE_CLOSE", limit)], &["cleanup"]);

    put("");
    std::fs::write(&log, "").unwrap();
    tidy("1h");
    assert!(
        s.show(id)["agents"][0]["mux"]["idleSince"].is_string(),
        "an agent seen idle for the first time is only marked"
    );
    assert!(!logged(&log).contains("tab close"));
    let long_ago = skbd_store::store::stamp(now - 2 * 3600 * 1000);
    put(&format!("    idleSince: {long_ago}\n"));
    tidy("off");
    assert_eq!(s.show(id)["agents"][0]["mux"]["tabId"], "w1:t4", "with idle closing off it is left alone");
    put(&format!("    idleSince: {long_ago}\n    adopted: true\n"));
    tidy("1h");
    assert_eq!(s.show(id)["agents"][0]["mux"]["tabId"], "w1:t4", "an agent a person opened is never closed for idling");
    put(&format!("    idleSince: {long_ago}\n"));
    let out = tidy("1h").out;
    let after = s.show(id);
    assert!(out.contains("t-nrwl-nx-41010  herdr tab w1:t4  idle, so closed"), "one idle past the limit is closed");
    assert!(logged(&log).contains("tab close w1:t4"));
    let session = json!({ "kind": "claude", "id": sid, "cwd": "/tmp/proj" });
    assert_eq!(after["status"], "triaged", "the task drops its claim");
    assert_eq!(after["agents"], json!([{ "session": session }]), "and its lead keeps only the session it had");

    let plan = in_pane(&[], &["spawn", id, "--resume", "--dry-run"]).out;
    assert!(plan.contains(&format!("claude session {sid}")), "a resume names the session");
    assert!(plan.contains("starting in /tmp/proj"), "and where it ran");
    std::fs::write(&log, "").unwrap();
    let back = in_pane(&[], &["spawn", id, "--resume"]);
    assert!(
        logged(&log).contains(&format!("--kind claude --pane w1:p9 --timeout 120000 -- --resume {sid}")),
        "resuming starts claude on that session: {}",
        back.err
    );
    assert!(!logged(&log).contains("pane run"), "with no prompt pasted into it");
    assert!(back.out.contains(&format!("{id} resumed claude session {sid}")), "and says so");
    assert_eq!(s.show(id)["agents"][0]["mux"]["paneId"], "w1:p9", "the task follows the new tab");
    assert_eq!(s.show(id)["status"], "triaged", "and keeps its status");
    s.work(&["set", id, "dismissed"]);
    assert_eq!(s.show(id)["status"], "dismissed");
    in_pane(&[], &["spawn", id, "--resume"]);
    assert_eq!(s.show(id)["status"], "triaged", "resuming a finished task's agent puts the task back on the board");

    s.work(&["new", "https://github.com/nrwl/nx/issues/41011", "--title", "tab 11"]);
    let fresh = in_pane(&[], &["spawn", "t-nrwl-nx-41011", "--resume", "--dry-run"]).out;
    assert!(
        fresh.contains("has no agent session on record"),
        "with no session on record a fresh agent picks the task up"
    );
    let mut inside = IN_PANE_3.to_vec();
    inside.push(("CLAUDE_CODE_SESSION_ID", sid));
    let mine = in_pane(&inside, &["adopt", "t-nrwl-nx-41011"]);
    assert_eq!(mine.code, 0, "adopting from inside claude records its session");
    assert_eq!(s.show("t-nrwl-nx-41011")["agents"][0]["session"], session);

    // The same, for an agent that is Codex.
    let tid = "01a189aa-7618-7613-8918-eea75e9b9bcc";
    let day = s.path("codex").join("2026").join("12").join("03");
    std::fs::create_dir_all(&day).unwrap();
    let said = |role: &str, text: &str| {
        json!({ "type": "response_item", "payload": { "type": "message", "role": role, "content": [{ "type": "input_text", "text": text }] } }).to_string()
    };
    let meta = |id: &str, cwd: &str| json!({ "type": "session_meta", "payload": { "id": id, "cwd": cwd } }).to_string();
    std::fs::write(
        day.join(format!("rollout-2026-12-03T10-00-00-{tid}.jsonl")),
        [
            meta(tid, "/tmp/cx"),
            said("user", "# AGENTS.md"),
            said("user", "Brief for task t-nrwl-nx-41012."),
            said("assistant", "ok"),
        ]
        .join("\n"),
    )
    .unwrap();
    s.work(&["new", "https://github.com/nrwl/nx/issues/41012", "--title", "tab 12"]);
    let gone = format!(
        "agents:\n- mux:\n    driver: herdr\n    kind: codex\n    tabId: w1:tX\n    paneId: w1:pX\n    agent: t-nrwl-nx-41012\n    action: work\n    startedAt: {opened}\n"
    );
    s.edit("t-nrwl-nx-41012", |text| text.replacen("\nrefs:\n", &format!("\n{gone}refs:\n"), 1));
    let cx_plan = in_pane(&[], &["spawn", "t-nrwl-nx-41012", "--resume", "--dry-run"]).out;
    assert!(cx_plan.contains(&format!("codex session {tid}")), "a codex agent is found by its rollout");
    assert!(cx_plan.contains("starting in /tmp/cx"));
    std::fs::write(&log, "").unwrap();
    in_pane(&[], &["spawn", "t-nrwl-nx-41012", "--resume"]);
    assert!(
        logged(&log).contains(&format!("--kind codex --pane w1:p9 --timeout 120000 -- resume {tid}")),
        "and resumed with codex's own command"
    );
    let shown = s.show("t-nrwl-nx-41012");
    assert_eq!(
        (shown["agents"][0]["mux"]["kind"].as_str(), shown["agents"][0]["session"]["kind"].as_str()),
        (Some("codex"), Some("codex")),
        "the task remembers which agent it has"
    );
    s.work(&["new", "https://github.com/nrwl/nx/issues/41013", "--title", "tab 13"]);
    let mut inside = IN_PANE_3.to_vec();
    inside.push(("CODEX_THREAD_ID", tid));
    let via_codex = in_pane(&inside, &["adopt", "t-nrwl-nx-41013"]);
    assert_eq!(via_codex.code, 0, "adopting from inside codex records its thread");
    assert_eq!(
        s.show("t-nrwl-nx-41013")["agents"][0]["session"],
        json!({ "kind": "codex", "id": tid, "cwd": "/tmp/cx" })
    );

    std::fs::write(&log, "").unwrap();
    s.work(&["new", "https://github.com/nrwl/nx/issues/41014", "--title", "tab 14"]);
    let checkout = s.path("checkout");
    assert!(Command::new("git").args(["init", "-q"]).arg(&checkout).status().unwrap().success());
    let checkout = checkout.to_string_lossy().into_owned();
    let mapping = json!({ "nrwl/nx": { "path": checkout } }).to_string();
    let env = [("SKBD_CHECKOUTS", mapping.as_str())];
    let asked = in_pane(&env, &["spawn", "t-nrwl-nx-41014", "--action", "ask", "--say=hello", "--agent", "codex"]);
    assert!(logged(&log).contains("--kind codex"), "a new agent can be asked for by kind: {}", asked.err);
    assert_eq!(s.show("t-nrwl-nx-41014")["agents"][0]["mux"]["kind"], "codex");
    assert_eq!(
        in_pane(&[], &["spawn", "t-nrwl-nx-41014", "--agent", "hal", "--force"]).code,
        1,
        "an agent nobody knows is refused"
    );

    // A job for a task whose agent is gone resumes that agent and hands it the job.
    let tid14 = "01a189aa-7618-7613-8918-eea75e9b9b14";
    std::fs::write(
        day.join(format!("rollout-2026-12-03T11-00-00-{tid14}.jsonl")),
        [meta(tid14, &checkout), said("user", "Brief for task t-nrwl-nx-41014."), said("assistant", "ok")].join("\n"),
    )
    .unwrap();
    let again = ["spawn", "t-nrwl-nx-41014", "--action", "ask", "--say=again"];
    let with = |more: &[&'static str]| [&again[..], more].concat();
    let plan14 = in_pane(&env, &with(&["--dry-run"])).out;
    assert!(plan14.contains(&format!("resuming codex session {tid14}")), "a job for a gone agent plans to resume it");
    assert!(
        !in_pane(&env, &with(&["--force", "--dry-run"])).out.contains("resuming"),
        "unless a new agent is asked for"
    );
    std::fs::write(&log, "").unwrap();
    let sent = in_pane(&env, &again);
    let ran = logged(&log);
    let resumed = Regex::new(&format!(r"-- resume {tid14} Read \S+ and follow it exactly")).unwrap();
    assert!(resumed.is_match(&ran), "the job resumes the session with its prompt on the command line");
    assert!(!ran.contains("pane run"));
    assert!(sent.out.contains(&format!("resuming codex session {tid14}")), "and says which session came back");
    assert_eq!(
        s.show("t-nrwl-nx-41014")["agents"][0]["session"],
        json!({ "kind": "codex", "id": tid14, "cwd": checkout }),
        "the task keeps that session"
    );
    let lost = in_pane(&env, &["spawn", "t-nrwl-nx-41012", "--action", "ask", "--say=again", "--dry-run"]).out;
    assert!(!lost.contains("resuming"), "a session whose directory is gone is not resumed");
}

#[cfg(unix)]
#[test]
fn a_task_with_several_agents_is_focused_listed_and_sent_work() {
    let s = Sandbox::new();
    let log = s.path("herdr-calls.log");
    let bin = fake_herdr(&s, &log);
    let checkout = s.path("checkout");
    assert!(Command::new("git").args(["init", "-q"]).arg(&checkout).status().unwrap().success());
    let mapping = json!({ "nrwl/nx": { "path": checkout.to_string_lossy() } }).to_string();
    let run = |args: &[&str]| s.run(&[NX, ("SKBD_HERDR_BIN", &bin), ("SKBD_CHECKOUTS", &mapping)], args);
    let id = "t-nrwl-nx-41020";
    s.work(&["new", "https://github.com/nrwl/nx/issues/41020", "--title", "three agents"]);
    let on = |tabs: &[u8]| {
        let agents: String = tabs.iter().map(|n| in_tab(*n, "work")).collect();
        s.edit(id, |text| {
            let text = sub(&text, r"\nagents:\n([- ] .*\n)+", "\n");
            text.replacen("\nrefs:\n", &format!("\nagents:\n{agents}refs:\n"), 1)
        });
        std::fs::write(&log, "").unwrap();
    };

    // The lead is idle, the second agent is working and the third has asked something.
    on(&[1, 2, 5]);
    assert_eq!(s.card(id)["status"], "triaged", "with agents left out of the view the record stands");
    let card = run(&["board", "--full", "--json"]).out;
    let card: Value = serde_json::from_str(&card).unwrap();
    let card = card["groups"]["active"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned().unwrap();
    assert_eq!(card["status"], "running", "one agent working keeps the task in motion");
    let states: Vec<&Value> = card["agents"].as_array().unwrap().iter().map(|a| &a["status"]).collect();
    assert_eq!(states, [&json!("idle"), &json!("working"), &json!("blocked")]);

    let rows: Value = serde_json::from_str(&run(&["agents", "--json"]).out).unwrap();
    let rows: Vec<(u64, &str)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["position"].as_u64().unwrap(), r["status"].as_str().unwrap()))
        .collect();
    assert_eq!(rows, [(3, "blocked"), (1, "idle"), (2, "working")], "one row for each agent, blocked first");
    assert_eq!(run(&["agents"]).out.lines().filter(|l| l.contains(id)).count(), 3);

    assert_eq!(
        run(&["focus", id]).out,
        format!("{id} focused  herdr tab w1:t5  [blocked]"),
        "the one that asked comes up"
    );
    assert!(logged(&log).contains("agent focus t-nrwl-nx-41005"));
    assert_eq!(run(&["focus", id, "--agent", "2"]).out, format!("{id} focused  herdr tab w1:t2  [working]"));
    let none = run(&["focus", id, "--agent", "4"]);
    assert_eq!((none.code, none.err.as_str()), (1, "skbd: t-nrwl-nx-41020 has no agent 4, it lists 3"));

    // Work goes to the lead while its terminal answers.
    std::fs::write(&log, "").unwrap();
    let sent = run(&["spawn", id, "--action", "ask", "--say=hello"]);
    assert!(sent.out.contains("ask sent to t-nrwl-nx-41001 in herdr tab w1:t1"), "{}{}", sent.out, sent.err);
    assert!(logged(&log).contains("pane run w1:p1 "));
    assert!(!logged(&log).contains("tab create"), "and no new agent is opened");
    let after = s.show(id);
    assert_eq!(after["agents"][0]["mux"]["action"], "ask", "the lead's entry records the job");
    assert_eq!(after["agents"].as_array().unwrap().len(), 3);

    // Pane 6 is gone, so the next live agent takes what the lead would have.
    on(&[6, 2]);
    let sent = run(&["spawn", id, "--action", "ask", "--say=hello"]);
    assert!(sent.out.contains("ask sent to t-nrwl-nx-41002 in herdr tab w1:t2"), "{}{}", sent.out, sent.err);
    assert!(logged(&log).contains("pane run w1:p2 "));
    assert!(!logged(&log).contains("tab create"));
    let after = s.show(id);
    assert_eq!(after["agents"][0]["mux"]["tabId"], "w1:t6", "the lead keeps its place in the list");
    assert_eq!(after["agents"][1]["mux"]["action"], "ask");

    // An extra agent that has stopped is closed before the job is sent, so the job opens the lead's terminal again.
    on(&[6, 4]);
    let sent = run(&["spawn", id, "--action", "ask", "--say=hello"]);
    assert!(sent.out.contains("ask in herdr tab w1:t9"), "{}{}", sent.out, sent.err);
    assert!(logged(&log).contains("tab close w1:t4"));
    let after = s.show(id);
    let tabs: Vec<&Value> = after["agents"].as_array().unwrap().iter().map(|a| &a["mux"]["tabId"]).collect();
    assert_eq!(tabs, [&json!("w1:t9")], "and the new terminal takes the lead's place in the list");

    // A fresh agent started beside a live one joins the list and orphans nothing.
    on(&[1]);
    let forced = run(&["spawn", id, "--action", "ask", "--say=hello", "--force", "--role", "Second Look"]);
    assert!(forced.out.contains("ask in herdr tab w1:t9"), "{}{}", forced.out, forced.err);
    let after = s.show(id);
    assert_eq!(after["agents"][1]["mux"]["label"], format!("{id}-second-look"), "and it is named for its role");
    let tabs: Vec<&Value> = after["agents"].as_array().unwrap().iter().map(|a| &a["mux"]["tabId"]).collect();
    assert_eq!(tabs, [&json!("w1:t1"), &json!("w1:t9")]);
    assert!(!logged(&log).contains("tab close"));

    // The sweep closes the stopped extra agent, and leaves the blocked one and the lead.
    on(&[1, 4, 5]);
    let out = run(&["cleanup"]).out;
    assert!(out.contains(&format!("{id}  herdr tab w1:t4  its extra agent has stopped, so closed")), "{out}");
    let closes: Vec<String> = lines_of(&log).into_iter().filter(|l| l.starts_with("tab close")).collect();
    assert_eq!(closes, ["tab close w1:t4"]);
    let after = s.show(id);
    let tabs: Vec<&Value> = after["agents"].as_array().unwrap().iter().map(|a| &a["mux"]["tabId"]).collect();
    assert_eq!(tabs, [&json!("w1:t1"), &json!("w1:t5")]);

    // `adopt --clear --agent` lets one go by its place, and `move --agent` names one the same way.
    let moved = run(&["move", id, "--agent", "2", "--to", "tmux", "--dry-run"]).out;
    assert!(moved.contains(&format!("{id} agent 2  skipped: its agent is blocked")), "{moved}");
    assert_eq!(run(&["adopt", id, "--clear", "--agent", "2"]).out, format!("{id} let go of its agent"));
    assert_eq!(s.show(id)["agents"].as_array().unwrap().len(), 1, "an extra agent let go is forgotten whole");
}

#[test]
fn a_draft_shown_from_a_built_in_terminal_names_the_task_of_its_agent() {
    let s = Sandbox::new();
    s.work(&["new", "https://github.com/nrwl/nx/issues/41050", "--title", "write it"]);
    let id = "t-nrwl-nx-41050";
    let block = "agents:\n- mux:\n    driver: builtin\n    agent: t-nrwl-nx-41050\n    kind: claude\n    action: work\n    term: term-abc-1\n";
    s.edit(id, |text| text.replacen("\nrefs:\n", &format!("\n{block}refs:\n"), 1));
    let draft = s.path("body.md");
    std::fs::write(&draft, "a line\n").unwrap();
    // The draft is on file only while its agent waits, so it is read while the command runs.
    let waiting = |dir: PathBuf| {
        (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let kept = std::fs::read_dir(&dir).ok()?.flatten().next()?.path();
            serde_json::from_str::<Value>(&std::fs::read_to_string(kept).ok()?).ok()
        })
    };
    let args = ["preview", draft.to_str().unwrap(), "--wait", "3s"];
    let preview = std::thread::scope(|scope| {
        let shown = scope.spawn(|| s.bare(&[("SKBD_TERM", "term-abc-1")], &args));
        let preview = waiting(s.store().join("previews"));
        let shown = shown.join().unwrap();
        assert!(shown.out.starts_with("skbd preview: status=timeout"), "{}{}", shown.out, shown.err);
        preview.expect("the draft is on file while the agent waits")
    });
    assert_eq!(preview["task"], id, "so the board can show the draft beside that task");
    // A draft nobody decided on stays up, with the agent that asked noted on it for a later decision.
    let kept = std::fs::read_dir(s.store().join("previews")).unwrap().flatten().next().unwrap().path();
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(kept).unwrap()).unwrap();
    assert_eq!(kept["by"]["mux"]["term"], "term-abc-1");
}

#[cfg(unix)]
#[test]
fn the_push_hook_is_refused_with_advice_when_the_git_on_path_is_too_old() {
    let s = Sandbox::new();
    let fake = |dir: &str, version: &str| {
        let bin = s.path(dir);
        std::fs::create_dir_all(&bin).unwrap();
        program(&bin.join("git"), &format!("#!/bin/sh\necho 'git version {version}'\n"));
        bin.to_str().unwrap().to_string()
    };
    let (old, new) = (fake("old", "2.44.0"), fake("new", "2.56.1"));

    let refused = s.bare(&[("PATH", &old)], &["hooks", "git"]);
    assert_eq!(refused.code, 1, "{}", refused.out);
    let why = format!(
        "skbd: your global git config was left as it is. The push hook needs git 2.54 or newer, and {old}/git is 2.44.0.\nUpdate git"
    );
    assert!(refused.err.starts_with(&why), "{}", refused.err);
    assert!(!s.path("home/.gitconfig").exists());

    // A newer git that an older one stands in front of is pointed at.
    let shadowed = s.bare(&[("PATH", &format!("{old}:{new}"))], &["hooks", "git"]);
    assert!(shadowed.err.contains(&format!("{new}/git is 2.56.1. Put {new} before {old} in your PATH")));
}

#[test]
fn a_push_from_a_tasks_worktree_is_noticed_through_the_hook_in_gits_config() {
    // Git runs a hook named in its config from 2.54 on.
    let version = Command::new("git").arg("--version").output().unwrap();
    let version = String::from_utf8_lossy(&version.stdout).to_string();
    let mut parts =
        version.split_whitespace().nth(2).unwrap_or_default().split('.').map(|n| n.parse::<u32>().unwrap_or(0));
    if (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) < (2, 54) {
        return;
    }
    let s = Sandbox::new();
    let added = s.bare(&[], &["hooks", "git"]);
    assert!(added.out.starts_with("added the hook to your global git config"), "{}{}", added.out, added.err);
    assert!(s.bare(&[], &["hooks", "git"]).out.starts_with("your global git config already has the hook"));
    let config = std::fs::read_to_string(s.path("home/.gitconfig")).unwrap();
    assert!(config.contains("event = pre-push") && config.contains("hook git \\\"$@\\\" || true"), "{config}");

    // Asked alone, it lists the plugins that take a hook, and it refuses one that takes none.
    let listed = s.bare(&[], &["hooks", "--help"]);
    assert!(listed.out.trim_end().ends_with("The plugins that take one:\n  codex\n  git"), "{}", listed.out);
    let none = s.bare(&[], &["hooks", "claude"]);
    assert_eq!((none.code, none.err.trim()), (1, "skbd: claude takes no hook from the board. One of codex, git does."));

    let (remote, tree) = (s.path("remote.git"), s.path("tree"));
    let git = |dir: &Path, args: &[&str]| {
        let ran = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", s.path("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("SKBD_DIR", s.store())
            .env("SKBD_NO_DAEMON", "1")
            .output()
            .unwrap();
        assert!(ran.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ran.stderr));
    };
    git(s.root.path(), &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(s.root.path(), &["init", "-q", tree.to_str().unwrap()]);
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "one"]);

    s.work(&["new", "https://github.com/nrwl/nx/issues/41060", "--title", "push it"]);
    let id = "t-nrwl-nx-41060";
    s.edit(id, |text| text.replacen("\nrefs:\n", &format!("\nworktree: {}\nrefs:\n", tree.display()), 1));
    git(&tree, &["push", "-q", remote.to_str().unwrap(), "HEAD:refs/heads/fix-it"]);

    // The hook hands the push to a process of its own, which writes to the board's log once the push ends.
    let logged = (0..100).find_map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::read_to_string(s.store().join("board.log")).ok().filter(|log| log.contains(id))
    });
    assert!(logged.expect("the push is logged").contains(&format!("{id} was pushed")));

    // A push that concerns no task says nothing, and the hook can be taken out again.
    let none = s.bare(&[], &["hook", "pushed", "0", "/nowhere", "git@github.com:o/other.git", "main"]);
    assert_eq!((none.code, none.out.as_str()), (0, ""), "{}", none.err);
    assert_eq!(s.bare(&[], &["hooks", "git", "--remove"]).out.trim(), "took the hook out of your global git config");
    assert!(!std::fs::read_to_string(s.path("home/.gitconfig")).unwrap().contains("skeinboard"));
    assert_eq!(s.bare(&[], &["hooks", "git", "--remove"]).out.trim(), "your global git config had no hook");
}

#[test]
fn a_record_in_the_old_shape_is_read_and_written_back_as_a_list() {
    let s = Sandbox::new();
    std::fs::create_dir_all(s.store().join("tasks")).unwrap();
    let old = "---\nid: t-old\ntitle: old\nstatus: pr-open\nagent: tab-3\nagentSession:\n  kind: claude\n  id: 11111111-2222-4333-8444-555555555555\n  cwd: /w\nmux:\n  driver: herdr\n  tabId: w1:t1\n  paneId: w1:p1\n  agent: t-old\n  action: work\nreviewer:\n  driver: herdr\n  kind: codex\n  tabId: w1:t2\n  paneId: w1:p2\n  agent: t-old-review\n  action: review\nrefs: []\n---\n";
    std::fs::write(s.task_file("t-old"), old).unwrap();
    let shown = s.show("t-old");
    let agents = shown["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2, "its agent and its second reviewer are both listed");
    assert_eq!((&agents[0]["name"], &agents[0]["mux"]["tabId"]), (&json!("tab-3"), &json!("w1:t1")));
    assert_eq!(agents[0]["session"]["cwd"], "/w");
    assert_eq!((&agents[1]["mux"]["kind"], &agents[1]["mux"]["action"]), (&json!("codex"), &json!("review")));
    assert_eq!(s.json(&["agents"]).as_array().unwrap().len(), 2);

    s.work(&["note", "t-old", "seen"]);
    let text = s.read(&s.task_file("t-old"));
    assert!(text.contains("\nagents:\n- name: tab-3\n  mux:\n    driver: herdr\n"), "{text}");
    for key in ["\nmux:", "\nreviewer:", "\nagent:", "\nagentSession:"] {
        assert!(!text.contains(key), "{key} is not written back:\n{text}");
    }
    assert_eq!(s.show("t-old")["agents"], shown["agents"], "and nothing is lost on the way");
}

#[test]
fn agents_are_listed_and_a_broken_record_is_survived() {
    let s = Sandbox::seeded();

    // focus and agents
    assert!(s.work(&["agents"]).out.contains("no agents"), "nothing has an agent yet");
    assert_eq!(s.json(&["agents"]).as_array().unwrap().len(), 0, "and the json view is empty");
    assert!(s.work(&["focus", "36629"]).err.contains("has no agent"), "focus says there is no agent");
    s.edit("t-nrwl-nx-36629", |text| {
        text.replacen(
            "---\n",
            "---\nagents:\n- mux:\n    driver: herdr\n    tabId: w5:tZZ\n    paneId: w5:pZZ\n    agent: t-nrwl-nx-36629\n    action: work\n    startedAt: 2026-01-01T00:00:00Z\n",
            1,
        )
    });
    assert_eq!(s.show("36629")["agents"][0]["mux"]["tabId"], "w5:tZZ", "show carries the agent block");
    let listed = s.json(&["agents"]);
    assert_eq!(listed.as_array().unwrap().len(), 1, "agents lists it");
    assert_eq!(listed[0]["status"], Value::Null, "with no live status");
    assert_eq!(listed[0]["needsLook"], false, "which is not a needs-a-look");
    assert_eq!(listed[0]["action"], "work", "and names the action");
    assert_eq!(listed[0]["at"], "herdr tab w5:tZZ", "and says where it was");
    let keys: Vec<&str> = listed[0].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "task",
            "position",
            "title",
            "taskStatus",
            "action",
            "status",
            "needsLook",
            "driver",
            "at",
            "agent",
            "startedAt",
            "prs"
        ]
    );
    assert!(s.work(&["agents"]).out.starts_with("gone"), "the text view shows it as gone");
    assert!(s.work(&["focus", "36629"]).err.contains("is gone"), "focus says the agent is gone");

    // broken records
    std::fs::write(s.task_file("t-broken"), "---\nid: [unclosed\n---\nbody\n").unwrap();
    let board = s.work(&["board"]);
    assert_eq!(board.code, 0, "a bad record does not take the board down");
    assert!(board.out.contains("UNREADABLE RECORDS (1)\nt-broken  [null]\n  \n  no refs\n  -> unparseable record"));
    assert_eq!(s.json(&["board"])["broken"].as_array().unwrap().len(), 1, "it is reported as broken");
    assert!(s.work(&["show", "t-broken"]).err.contains("t-broken has unreadable frontmatter. Fix "));

    // rm
    assert_eq!(s.work(&["rm", "t-broken"]).code, 0, "rm removes it");
    assert_eq!(s.json(&["list", "--all"]).as_array().unwrap().len(), 1, "and it is gone");
}

#[test]
fn a_checkout_is_named_one_repo_at_a_time() {
    let s = Sandbox::new();
    let (one, two, plain) = (s.path("one"), s.path("two"), s.path("plain"));
    for dir in [&one, &two] {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
    }
    std::fs::create_dir_all(&plain).unwrap();
    let name = |slug: &str, dir: &Path| s.work(&["config", "checkout", slug, dir.to_str().unwrap()]);
    name("o/one", &one);
    assert!(name("o/two", &two).out.contains("o/two is checked out at"));
    let config = s.work(&["config", "--json"]).out;
    assert!(config.contains("o/one") && config.contains("o/two"), "naming one keeps the other: {config}");
    // A directory that is no checkout is refused, and so is a name that is no repo.
    assert!(name("o/three", &plain).err.contains("not a git checkout"));
    assert!(name("three", &one).err.contains("not <owner>/<repo>"));
}

#[test]
fn checkouts_on_this_machine_are_listed_by_the_repos_their_remotes_name() {
    let s = Sandbox::new();
    let repos = s.path("repos");
    let checkout = |name: &str, remotes: &[(&str, &str)]| {
        let dir = repos.join(name);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let config: String = remotes.iter().map(|(n, url)| format!("[remote \"{n}\"]\n\turl = {url}\n")).collect();
        std::fs::write(dir.join(".git/config"), config).unwrap();
        dir
    };
    let main =
        checkout("nx", &[("origin", "git@github.com:nrwl/nx.git"), ("someone", "git@github.com:someone/nx.git")]);
    let fork =
        checkout("nx-fork", &[("origin", "git@github.com:me/nx.git"), ("upstream", "git@github.com:nrwl/nx.git")]);
    s.work(&["config", "set", "reposDir", repos.to_str().unwrap()]);
    let rows = || serde_json::from_str::<serde_json::Value>(&s.work(&["config", "checkouts", "--json"]).out).unwrap();
    let row = |slug: &str| rows().as_array().unwrap().iter().find(|row| row["slug"] == slug).cloned().unwrap();

    // With nothing named, the repo is where `reposDir` has it, and the fork is offered beside it.
    let nx = row("nrwl/nx");
    assert_eq!((nx["from"].as_str(), nx["path"].as_str()), (Some("reposDir"), main.to_str()));
    assert_eq!(nx["found"], serde_json::json!([fork]));
    assert_eq!(row("me/nx")["found"], serde_json::json!([fork]), "a fork is found under its own repo too");
    let listed = rows().as_array().unwrap().iter().any(|row| row["slug"] == "someone/nx");
    assert!(!listed, "a remote somebody's fork was fetched from is no repo of yours");

    // Choosing the other one swaps them, and forgetting a repo is the listing's to show.
    s.work(&["config", "checkout", "nrwl/nx", fork.to_str().unwrap()]);
    let nx = row("nrwl/nx");
    assert_eq!(nx["from"], "checkouts");
    let at = |value: &Value| PathBuf::from(value.as_str().unwrap());
    assert!(at(&nx["path"]).ends_with("nx-fork") && at(&nx["found"][0]).ends_with("nx"));
    assert!(s.work(&["config", "checkouts"]).out.contains("also at"));
}

#[test]
fn a_base_ref_is_pinned_one_repo_at_a_time() {
    let s = Sandbox::new();
    let (one, two) = (s.path("one"), s.path("two"));
    for dir in [&one, &two] {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
    }
    s.work(&["config", "checkout", "o/one", one.to_str().unwrap()]);
    // A repo that is only under `reposDir` is written down with its path when it is pinned.
    s.work(&["config", "set", "reposDir", s.path("").to_str().unwrap()]);
    let pin = |slug: &str, base: &str| s.work(&["config", "base", slug, base]);
    pin("o/one", "origin/next");
    assert!(pin("o/two", "origin/release").out.contains("o/two is cut from origin/release"));
    let pins = || s.work(&["config", "--json"]).out;
    assert!(pins().contains("origin/next") && pins().contains("origin/release"), "pinning one keeps the other");
    // Taking one pin away leaves the other.
    assert!(s.work(&["config", "base", "o/one", "--unset"]).out.contains("o/one is cut from what its remote has"));
    assert!(!pins().contains("origin/next") && pins().contains("origin/release"), "{}", pins());
    // The pin is in the repo's entry beside its path, and naming the checkout again keeps it.
    s.work(&["config", "checkout", "o/two", one.to_str().unwrap()]);
    let all: serde_json::Value = serde_json::from_str(&pins()).unwrap();
    let two =
        all["settings"].as_array().unwrap().iter().find(|row| row["key"] == "checkouts").unwrap()["value"]["o/two"]
            .clone();
    assert_eq!(two["baseRef"], "origin/release");
    assert!(Path::new(two["path"].as_str().unwrap()).ends_with("one"), "{two}");
    assert!(pin("o/nowhere", "origin/next").err.contains("no checkout of o/nowhere"));
    // A name that is no repo is refused, and so is a ref with nothing in it.
    assert!(pin("three", "origin/next").err.contains("not <owner>/<repo>"));
    assert!(s.work(&["config", "base", "o/three"]).err.contains("needs a ref or --unset"));
}

#[test]
fn a_finished_task_put_back_stays_on_the_board_though_its_pr_merged() {
    let s = Sandbox::new();
    let id = "t-o-r-7";
    std::fs::create_dir_all(s.store().join("tasks")).unwrap();
    let refs = "- ref: github:o/r#7\n  kind: pr\n  state: merged\n  url: https://github.com/o/r/pull/7\n";
    std::fs::write(s.task_file(id), format!("---\nid: {id}\ntitle: x\nstatus: triaged\nrefs:\n{refs}---\n")).unwrap();
    assert_eq!(s.card(id)["lane"], "done", "a task whose only pr merged is over");
    s.work(&["request", id, "work"]);
    assert_eq!(s.card(id)["lane"], "mine", "work asked of it puts it back, whatever its status");
    s.work(&["set", id, "done"]);

    s.work(&["set", id, "dismissed"]);
    s.work(&["set", id, "triaged"]);
    let card = s.card(id);
    assert_eq!(card["lane"], "mine", "put back by hand, it is yours until you finish it again");
    let reasons = card["reasons"].as_array().unwrap();
    assert!(
        reasons.iter().any(|r| r.as_str().unwrap().contains("put back on the board")),
        "and the card says why: {reasons:?}"
    );

    s.work(&["set", id, "done"]);
    assert_eq!(s.show(id)["reopened"], Value::Null, "finishing it again ends that");
}

#[test]
fn a_running_claim_nobody_is_attached_to_gives_way_to_its_pr() {
    let s = Sandbox::new();
    let task = |id: &str, refs: &str| {
        std::fs::create_dir_all(s.store().join("tasks")).unwrap();
        std::fs::write(s.task_file(id), format!("---\nid: {id}\ntitle: x\nstatus: running\nrefs:\n{refs}---\n"))
            .unwrap();
    };
    task(
        "t-claim-1",
        "  - ref: github:o/claim#1\n    kind: pr\n    state: open\n    reviewDecision: REVIEW_REQUIRED\n    theirs: false\n",
    );
    task("t-claim-2", "  - ref: github:o/claim#2\n    kind: issue\n    state: open\n");
    let card = s.card("t-claim-1");
    assert_eq!(card["lane"], "review", "with an open pr of yours, the pr decides the column");
    // Showing the board writes the correction down, so the record and the card agree.
    assert!(std::fs::read_to_string(s.task_file("t-claim-1")).unwrap().contains("status: pr-open"));
    assert_eq!(card["status"], "pr-open");
    let journal = std::fs::read_to_string(s.store().join("events.jsonl")).unwrap();
    assert!(journal.contains("marked running, but no agent is attached"), "and the journal says why");
    assert!(std::fs::read_to_string(s.task_file("t-claim-2")).unwrap().contains("status: running"));
    assert_eq!(s.card("t-claim-2")["lane"], "active", "with no pr yet, it is still in motion");
}

#[test]
fn the_board_is_the_view_the_app_reads() {
    let s = Sandbox::seeded();
    let full = s.json(&["board", "--full", "--no-spawn"]);
    let keys: Vec<&str> = full.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "generatedAt",
            "repos",
            "defaultRepo",
            "facets",
            "dir",
            "lanes",
            "statuses",
            "actions",
            "scan",
            "rate",
            "usage",
            "mux",
            "counts",
            "groups"
        ]
    );
    assert_eq!(full["defaultRepo"], "nrwl/nx");
    let sections: Vec<&str> = full["facets"].as_array().unwrap().iter().filter_map(|f| f["key"].as_str()).collect();
    assert_eq!(sections, ["org", "repo", "team"], "the filter sections the built-in plugins declare");
    assert_eq!(full["dir"], json!(s.store().join("tasks")));
    assert_eq!(full["mux"]["available"], false);
    assert_eq!(full["mux"]["driver"], "herdr");
    assert_eq!(full["counts"]["review"], 1);
    let card = s.card("t-nrwl-nx-36629");
    let keys: Vec<&str> = card.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "id",
            "title",
            "status",
            "lane",
            "reading",
            "urgency",
            "reasons",
            "stack",
            "priority",
            "projects",
            "labels",
            "confidence",
            "note",
            "branch",
            "worktree",
            "session",
            "sessionUrl",
            "request",
            "held",
            "job",
            "feedback",
            "review",
            "autoReview",
            "loop",
            "next",
            "agents",
            "startedAt",
            "created",
            "updated",
            "issues",
            "prs",
            "links",
            "body",
            "broken",
            "file"
        ]
    );
    assert_eq!(card["prs"][0]["label"], "nrwl/nx#37730");
    assert_eq!(card["issues"][0]["title"], "a bug");
    assert_eq!(card["job"], "pr");
    // Without --no-spawn the board asks whether herdr is there, and it is not.
    assert_eq!(s.json(&["board", "--full"])["mux"]["available"], false);
}

#[test]
fn feedback_waits_until_it_is_dismissed() {
    let s = Sandbox::new();
    std::fs::create_dir_all(s.store().join("tasks")).unwrap();
    std::fs::write(
        s.task_file("t-said-1"),
        "---\nid: t-said-1\ntitle: x\nstatus: pr-open\nrefs:\n  - ref: github:o/said#1\n    kind: pr\n    state: open\n    lastCommitAt: 2026-11-10T00:00:00Z\n---\n",
    )
    .unwrap();
    std::fs::create_dir_all(s.store().join("feedback")).unwrap();
    let said = |at: &str, author: &str| json!({ "kind": "comment", "author": author, "at": at, "url": null, "body": format!("said at {at}") });
    let items = json!({ "stamp": null, "items": [said("2026-11-09T00:00:00Z", "ada"), said("2026-11-11T00:00:00Z", "ada"), said("2026-11-12T00:00:00Z", "ci-bot")] });
    std::fs::write(s.store().join("feedback").join("github-o-said-1.json"), items.to_string()).unwrap();
    let waiting = |s: &Sandbox| -> Vec<Value> {
        s.json(&["feedback", "t-said-1"]).as_array().unwrap().iter().map(|i| i["body"].clone()).collect()
    };
    assert_eq!(
        waiting(&s),
        [json!("said at 2026-11-11T00:00:00Z"), json!("said at 2026-11-12T00:00:00Z")],
        "feedback lists what was said after the last commit"
    );
    assert!(
        s.work(&["feedback", "t-said-1"])
            .out
            .starts_with("ada on github:o/said#1, 2026-11-11T00:00:00Z (comment)\n\n\nsaid at 2026-11-11T00:00:00Z"),
        "and the text view says who said it where"
    );
    assert!(
        s.json(&["board", "--full", "--no-spawn"]).to_string().contains("said at 2026-11-11T00:00:00Z"),
        "the board carries the same list"
    );
    std::fs::write(s.store().join("config.json"), json!({ "feedback": { "ignore": ["CI-Bot"] } }).to_string()).unwrap();
    assert_eq!(waiting(&s), [json!("said at 2026-11-11T00:00:00Z")], "an ignored author never counts");
    assert_eq!(
        s.work(&["feedback", "t-said-1", "--dismiss"]).out,
        "t-said-1: set aside 1 comment(s)",
        "dismissing sets it aside"
    );
    assert!(waiting(&s).is_empty(), "and nothing waits");
    assert_eq!(s.work(&["feedback", "t-said-1", "--dismiss"]).code, 1, "dismissing nothing is refused");
}

#[test]
fn records_are_watched_pruned_and_recovered() {
    let s = Sandbox::seeded();
    assert_eq!(s.work(&["watch", "--once"]).out, "");
    assert!(s.work(&["watch", "--once", "--replay"]).out.starts_with("t-nrwl-nx-36629  [pr-open]\n  a bug\n"));
    assert_eq!(s.work(&["monitor"]).out, "=== nothing is in flight");
    assert_eq!(s.work(&["recover", "--list"]).out, "live (1):\n  t-nrwl-nx-36629.md\narchived (0):\n  -");
    s.edit("t-nrwl-nx-36629", |text| text.replace("status: pr-open", "status: done"));
    assert_eq!(s.work(&["prune"]).out, "archived 1 terminal record(s)");
    assert!(s.store().join("tasks").join(".done").join("t-nrwl-nx-36629.md").exists());
    let archived = s.store().join("tasks").join(".done").join("t-nrwl-nx-36629.md");
    std::fs::write(&archived, s.read(&archived).replace("status: done", "status: pr-open")).unwrap();
    assert_eq!(s.work(&["recover"]).out, "relocated 1 record(s) to match their status");
    assert!(s.task_file("t-nrwl-nx-36629").exists());
    assert_eq!(s.work(&["theme"]).err, "skbd: theme needs: install <dir>");
    assert!(
        s.work(&["theme", "install", "/nonexistent"])
            .err
            .starts_with("skbd: not installed, 1 problem(s):\n  theme.json: ")
    );
    let mux = s.work(&["mux"]).out;
    assert!(mux.contains("* herdr    not reachable  (SKBD_MUX)"));
    assert_eq!(s.work(&["cleanup"]).out, "no finished task has a worktree or an agent");
}

#[cfg(unix)]
#[test]
fn an_agent_tells_the_agent_on_another_task() {
    let s = Sandbox::new();
    let log = s.path("herdr-calls.log");
    let bin = fake_herdr(&s, &log);
    let run = |pane: &[(&str, &str)], args: &[&str]| {
        let mut env = vec![NX, ("SKBD_HERDR_BIN", bin.as_str())];
        env.extend_from_slice(pane);
        s.run(&env, args)
    };
    for (n, status) in [(1, "running"), (2, "running"), (5, "running")] {
        with_tab(&s, n, status);
    }
    s.work(&["new", "https://github.com/nrwl/nx/issues/41030", "--title", "nobody on it"]);
    let body = |id: &str| s.show(id)["body"].as_str().unwrap_or_default().to_string();

    // From the lead's pane of one task to the working agent of another.
    let told = run(IN_PANE_1, &["tell", "41002", "I moved parse() into utils.ts"]);
    assert_eq!(told.out.trim(), "t-nrwl-nx-41002 told  herdr tab w1:t2", "{}", told.err);
    let sent = logged(&log);
    assert!(sent.contains("Message from the agent on task t-nrwl-nx-41001"), "it says who it is from: {sent}");
    assert!(sent.contains("I moved parse() into utils.ts"));
    assert!(sent.contains(r#"skbd tell t-nrwl-nx-41001 "...""#), "and how to answer");
    assert!(body("t-nrwl-nx-41002").contains("I moved parse() into utils.ts"), "the record keeps it");
    assert!(sent.contains("the board attached no answer of theirs"), "an approval it reports is only its word: {sent}");

    // The board quotes an answer the person gave the sending task, and only that task's.
    let answers = s.path("store").join("answers");
    std::fs::create_dir_all(&answers).unwrap();
    for (id, task) in [("q-1", "t-nrwl-nx-41001"), ("q-2", "t-nrwl-nx-41005")] {
        let kept = json!({ "id": id, "task": task, "askedAt": "2026-12-15T10:00:00.000Z",
            "answeredAt": "2026-12-15T10:05:00.000Z",
            "questions": [{ "question": "Reshape the host API?" }], "replies": [{ "picked": ["yes"] }] });
        std::fs::write(answers.join(format!("{id}.json")), kept.to_string()).unwrap();
    }
    let cited = run(IN_PANE_1, &["tell", "41002", "the design is approved", "--cite", "q-1"]);
    assert_eq!(cited.out.trim(), "t-nrwl-nx-41002 told  herdr tab w1:t2", "{}", cited.err);
    let note = body("t-nrwl-nx-41002");
    let (board, theirs) = (note.find("From the board").unwrap(), note.find("the design is approved").unwrap());
    assert!(board < theirs && note.contains("Q: Reshape the host API?\nA: yes"), "{note}");
    let other = run(IN_PANE_1, &["tell", "41002", "approved", "--cite", "q-2"]);
    assert!(other.err.contains("q-2 answered t-nrwl-nx-41005, and you are on t-nrwl-nx-41001"), "{}", other.err);
    assert!(run(IN_PANE_1, &["tell", "41002", "approved", "--cite", "q-9"]).err.contains("no answer q-9 is kept"));

    // An agent waiting on its person is not typed at, and neither is a task with no agent.
    std::fs::write(&log, "").unwrap();
    let waiting = run(IN_PANE_1, &["tell", "41005", "rebase when you can"]);
    assert!(waiting.out.contains("not told: its agent is waiting on an answer"), "{}", waiting.out);
    assert!(!logged(&log).contains("rebase when you can"), "nothing was typed into a terminal");
    assert!(body("t-nrwl-nx-41005").contains("rebase when you can"));

    // A task with no agent gets one to read it. Where none can start, the record still has it.
    let nowhere = run(IN_PANE_1, &["tell", "41030", "rebase when you can"]);
    assert!(nowhere.out.contains("not told: no agent is on it, and none could be started"), "{}", nowhere.out);
    assert!(body("t-nrwl-nx-41030").contains("rebase when you can"));
    let checkout = s.path("checkout");
    assert!(Command::new("git").args(["init", "-q"]).arg(&checkout).status().unwrap().success());
    let mapping = json!({ "nrwl/nx": { "path": checkout.to_string_lossy() } }).to_string();
    let placed: Vec<(&str, &str)> = IN_PANE_1.iter().copied().chain([("SKBD_CHECKOUTS", mapping.as_str())]).collect();
    let started = run(&placed, &["tell", "41030", "rebase when you can"]);
    assert_eq!(
        started.out.trim(),
        "t-nrwl-nx-41030 told  herdr tab w1:t9  (an agent was started to read it)",
        "{}",
        started.err
    );
    let brief = std::fs::read_to_string(s.path("store").join("briefs").join("t-nrwl-nx-41030.md")).unwrap();
    assert!(brief.contains("No person asked this") && brief.contains("rebase when you can"), "{brief}");
    assert!(brief.contains(r#"skbd tell t-nrwl-nx-41001 "...""#), "the new agent can answer");

    // A finished task gets no agent.
    s.work(&["new", "https://github.com/nrwl/nx/issues/41031", "--title", "finished"]);
    s.work(&["set", "41031", "done"]);
    assert!(run(&placed, &["tell", "41031", "too late"]).out.contains("not told: the task is finished"));

    // Its own task is refused, and a pane no task holds sends with no return address.
    assert!(run(IN_PANE_1, &["tell", "41001", "hello"]).err.contains("is your own task"));
    std::fs::write(&log, "").unwrap();
    assert_eq!(run(IN_PANE_3, &["tell", "41002", "hello"]).code, 0);
    let sent = logged(&log);
    assert!(sent.contains("Message from somebody at a command line") && !sent.contains("skbd tell t-"), "{sent}");
    assert!(run(IN_PANE_3, &["tell", "41002", "hello", "--from", "41001"]).out.contains("told"));
    assert!(run(IN_PANE_1, &["tell", "41002"]).err.contains("tell needs"));
}

/// A folder holding a plugin of a name, compiled or not.
fn plugin_in(dir: &Path, name: &str, built: bool, more: Value) {
    std::fs::create_dir_all(dir).unwrap();
    let mut manifest = json!({ "name": name, "version": "1.0.0", "api": 1, "capabilities": ["agent"] });
    manifest.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    let (file, body): (&str, &[u8]) = if built { ("plugin.wasm", b"\0asm\x01\0\0\0") } else { ("Cargo.toml", b"") };
    std::fs::write(dir.join(file), body).unwrap();
}

#[test]
fn a_plugin_is_turned_off_and_on_and_its_settings_are_the_boards() {
    let s = Sandbox::new();
    let settings = json!({ "settings": [
        { "key": "site", "about": "the tracker's address", "default": "tracker.example" },
        { "key": "limit", "kind": "number", "default": 50, "about": "how many to ask for", "env": "SKBD_TRACKER_LIMIT" },
    ] });
    plugin_in(&s.path("tracker"), "tracker", true, settings);
    assert_eq!(s.work(&["plugin", "add", &s.path("tracker").to_string_lossy()]).err, "");

    let setting = |key: &str| {
        let all = s.json(&["config"]);
        all["settings"].as_array().unwrap().iter().find(|row| row["key"] == key).cloned().unwrap_or(Value::Null)
    };
    let site = setting("tracker.site");
    assert_eq!(
        (&site["value"], &site["from"], &site["plugin"], &site["group"]),
        (&json!("tracker.example"), &json!("fallback"), &json!("tracker"), &json!("plugins"))
    );
    assert_eq!(setting("github.limit")["plugin"], "github", "a built-in plugin's settings are its own too");
    assert_eq!(s.work(&["config", "set", "tracker.limit", "25"]).out, "tracker.limit = 25");
    assert_eq!(setting("tracker.limit")["value"], 25);
    assert_eq!(s.work(&["config", "set", "tracker.limit", "lots"]).code, 1, "its kind is checked");
    assert!(s.work(&["config", "set", "tracker.nope", "1"]).err.starts_with("skbd: no setting tracker.nope"));
    let from_env: Value =
        serde_json::from_str(&s.run(&[NX, ("SKBD_TRACKER_LIMIT", "7")], &["config", "--json"]).out).unwrap();
    let limit = from_env["settings"].as_array().unwrap().iter().find(|row| row["key"] == "tracker.limit").unwrap();
    assert_eq!(
        (&limit["value"], &limit["from"]),
        (&json!(7), &json!("env")),
        "the variable it names overrides the file"
    );

    assert_eq!(s.work(&["plugin", "off", "tracker"]).out, "tracker is off");
    assert_eq!(s.work(&["plugin", "off", "github"]).out, "github is off");
    let listed = s.work(&["plugins"]).out;
    assert!(listed.contains("issue-actions  (off)\n") && listed.contains("installed  agent  (off)\n"), "{listed}");
    assert_eq!(setting("plugins.off")["value"], json!(["github", "tracker"]));
    assert_eq!(s.work(&["plugin", "on", "github"]).out, "github is on");
    assert_eq!(s.work(&["plugin", "off", "nope"]).err, "skbd: no plugin named nope");
    assert!(s.work(&["plugin", "remove", "github"]).err.contains("can be turned off and not removed"));

    assert_eq!(s.work(&["plugin", "remove", "tracker"]).out, "tracker removed");
    assert_eq!(setting("plugins.off")["value"], json!([]), "a plugin that is gone is not listed as off");
    assert!(s.work(&["config", "set", "tracker.limit", "1"]).err.starts_with("skbd: no setting tracker.limit"));
}

#[test]
fn plugins_are_installed_from_a_git_repository_that_holds_several() {
    let s = Sandbox::new();
    let repo = s.path("repo");
    plugin_in(&repo.join("alpha"), "alpha", true, json!({}));
    plugin_in(&repo.join("more/beta"), "beta", true, json!({}));
    plugin_in(&repo.join("gamma"), "gamma", false, json!({}));
    plugin_in(&repo.join("mine"), "github", true, json!({}));
    let git = |args: &[&str]| {
        let ran = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
        assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).trim().to_string()
    };
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "--quiet", "-m", "plugins"]);
    let commit = git(&["rev-parse", "HEAD"]);
    let url = format!("file://{}", repo.display());
    let installed = |name: &str| s.store().join("plugins").join(name).join("plugin.wasm").is_file();

    let all = s.work(&["plugin", "add", &url]);
    assert!(
        all.err.starts_with("skbd: gamma is not compiled: it holds no plugin.wasm. --build compiles it, which runs"),
        "{}",
        all.err
    );
    assert!(!installed("alpha"), "nothing is installed when one of them cannot be");

    let one = s.work(&["plugin", "add", &url, "--only", "beta"]);
    assert!(one.out.starts_with("beta 1.0.0 installed -> "), "{} {}", one.out, one.err);
    assert!(installed("beta") && !installed("alpha"));
    let source: Value =
        serde_json::from_str(&std::fs::read_to_string(s.store().join("plugins/beta/source.json")).unwrap()).unwrap();
    assert_eq!(source, json!({ "from": url, "commit": commit }));
    assert!(s.work(&["plugins"]).out.contains(&format!("from {url} at {}\n", &commit[..7])));

    let taken = s.work(&["plugin", "add", &url, "--only", "github"]).err;
    assert_eq!(taken, "skbd: github cannot be installed: the board is built with a plugin of that name");
    assert!(s.work(&["plugin", "add", &url, "--only", "nope"]).err.ends_with("It holds alpha, gamma, github, beta"));
    let gone = s.work(&["plugin", "add", "file:///nowhere/at/all"]).err;
    assert!(gone.starts_with("skbd: file:///nowhere/at/all could not be fetched: "), "{gone}");
    let odd = s.work(&["plugin", "add", "ext::sh -c true"]).err;
    assert_eq!(odd, "skbd: ext::sh -c true is neither a folder nor the address of a git repository");
}

#[test]
fn a_plugin_is_added_listed_with_what_it_may_reach_and_removed() {
    let s = Sandbox::new();
    let from = s.path("my-plugin");
    std::fs::create_dir_all(&from).unwrap();
    // The smallest WebAssembly module: the magic number and the version.
    std::fs::write(from.join("plugin.wasm"), b"\0asm\x01\0\0\0").unwrap();
    let manifest = json!({
        "name": "tracker",
        "version": "0.2.0",
        "api": 1,
        "capabilities": ["issues"],
        "permissions": { "exec": ["jira"], "hosts": ["tracker.example"] },
        "ids": { "prefix": "tracker", "written": [{ "find": "TR-\\d+" }] },
    });
    std::fs::write(from.join("plugin.json"), manifest.to_string()).unwrap();
    let from = from.to_string_lossy().into_owned();

    let built_in = s.work(&["plugins"]).out;
    assert!(built_in.starts_with("github         0.1.0    built in   changes, issues,"), "{built_in}");
    assert!(!built_in.contains("installed"), "{built_in}");
    let added = s.work(&["plugin", "add", &from]);
    assert_eq!(added.err, "");
    let installed = s.store().join("plugins").join("tracker");
    assert_eq!(
        added.out,
        format!(
            "tracker 0.2.0 installed -> {}\nprovides: issues\nruns: jira\nnetwork: tracker.example",
            installed.display()
        )
    );
    assert!(installed.join("plugin.wasm").is_file());
    assert!(s.work(&["plugin", "add", &from]).err.contains("already installed; --force replaces it"));
    assert_eq!(s.work(&["plugin", "add", &from, "--force"]).err, "");

    let listed = s.work(&["plugins"]).out;
    let row = format!(
        "tracker        0.2.0    installed  issues\n               runs: jira\n               network: tracker.example\n               from {from}\n"
    );
    assert!(listed.contains(&row), "{listed}");
    let rows = s.json(&["plugins"])["plugins"].clone();
    let names: Vec<&str> = rows.as_array().unwrap().iter().filter_map(|row| row["name"].as_str()).collect();
    assert_eq!(
        names,
        ["github", "linear", "claude", "codex", "git", "tracker"],
        "the ones the board is built with come first"
    );
    assert_eq!(rows[5]["reach"][0], json!({ "kind": "runs", "named": ["jira"] }));
    assert_eq!(
        (&rows[0]["built_in"], &rows[5]["built_in"], &rows[5]["on"]),
        (&json!(true), &json!(false), &json!(true))
    );

    std::fs::write(Path::new(&from).join("plugin.json"), manifest.to_string().replace("\"api\":1", "\"api\":7"))
        .unwrap();
    let old = s.work(&["plugin", "add", &from, "--force"]).err;
    assert!(old.contains("it speaks version 7 of the plugin contract"), "{old}");

    assert_eq!(s.work(&["plugin", "remove", "tracker"]).out, "tracker removed");
    assert!(!installed.exists());
    assert_eq!(s.work(&["plugin", "remove", "../store"]).err, "skbd: no plugin named ../store is installed");
    assert_eq!(
        s.work(&["plugin"]).err,
        "skbd: plugin needs: create <name> [--dir <path>] [--sdk <path|git url>] | add <dir|git url> [--build] [--force] [--only <name>] | remove <name> | on <name> | off <name>"
    );

    let made = s.path("made");
    let dir = made.to_string_lossy().into_owned();
    let created = s.work(&["plugin", "create", "my-tracker", "--dir", &dir]);
    assert_eq!(created.err, "");
    assert!(created.out.ends_with(&format!("install it with: skbd plugin add {dir} --build")), "{}", created.out);
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(made.join("plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["name"], "my-tracker");
    assert_eq!(manifest["permissions"]["read"], json!(["~/.skeinboard/my-tracker"]));
    assert_eq!(manifest["ids"]["written"][0]["find"], "\\bMYTRACKER-\\d+\\b");
    let source = std::fs::read_to_string(made.join("src/lib.rs")).unwrap();
    assert!(source.contains("format!(\"my-tracker:{}\", issue.id)") && !source.contains("starter"));
    assert!(std::fs::read_to_string(made.join("Cargo.toml")).unwrap().contains("name = \"skbd-plugin-my-tracker\""));
    assert!(s.work(&["plugin", "create", "my-tracker", "--dir", &dir]).err.ends_with("already holds files"));
    assert!(s.work(&["plugin", "create", "My Tracker"]).err.contains("lowercase letters, digits and dashes"));

    // With the SDK named, the plugin builds on it: a directory is a path, and a URL is a git repository.
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/sdk").canonicalize().unwrap();
    let with = |name: &str, sdk: &str| {
        let dir = s.path(name);
        let ran = s.work(&["plugin", "create", name, "--dir", &dir.to_string_lossy(), "--sdk", sdk]);
        (ran, std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default(), dir)
    };
    let (ran, cargo, dir) = with("local", &sdk.to_string_lossy());
    assert_eq!(ran.err, "");
    assert!(cargo.contains(&format!("skbd-plugin-sdk = {{ path = {:?} }}", sdk.to_string_lossy())), "{cargo}");
    let source = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    assert!(
        source.contains("skbd_plugin_sdk::read(FILE)") && source.contains("format!(\"local:{}\", issue.id)"),
        "{source}"
    );
    assert!(std::fs::read_to_string(dir.join("plugin.json")).unwrap().contains("\\\\bLOCAL-\\\\d+"));
    let (_, cargo, _) = with("remote", "https://git.example/skeinboard.git");
    assert!(cargo.contains("skbd-plugin-sdk = { git = \"https://git.example/skeinboard.git\" }"), "{cargo}");
    assert!(with("nowhere", "/no/such/sdk").0.err.contains("the SDK is not at /no/such/sdk"));
}

/// A sandbox whose task has a worktree with one commit on top of `main`, and no pull request.
#[cfg(unix)]
fn with_changes() -> (Sandbox, PathBuf) {
    let s = Sandbox::new();
    let tree = s.path("home/repos/nx");
    std::fs::create_dir_all(&tree).unwrap();
    let git = |args: &[&str]| {
        let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        all.extend_from_slice(args);
        assert!(Command::new("git").args(all).current_dir(&tree).output().unwrap().status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(tree.join("a.ts"), "one\ntwo\nthree\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    git(&["remote", "add", "origin", "https://github.com/nrwl/nx.git"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&["checkout", "-q", "-b", "fix"]);
    std::fs::write(tree.join("a.ts"), "one\nTWO\nthree\n").unwrap();
    git(&["commit", "-q", "-am", "fix"]);
    s.work(&["new", ISSUE, "--title", "a bug"]);
    assert_eq!(s.work(&["field", "36629", "--worktree", &tree.to_string_lossy()]).code, 0);
    (s, tree)
}

#[cfg(unix)]
#[test]
fn an_agent_files_findings_and_answers_comments() {
    let (s, _tree) = with_changes();
    let filed = s.work(&["comment", "36629", "a.ts:2", "This shouts.", "--blocking"]);
    assert_eq!((filed.code, filed.err.as_str()), (0, ""));
    assert_eq!(filed.out, "t-nrwl-nx-36629/c1");
    assert!(s.work(&["comment", "36629", "a.ts:9", "Past the end"]).err.contains("has 3 lines"));
    assert_eq!(s.work(&["comment", "36629", "a.ts:1"]).code, 1, "a finding says something");

    let listed = s.work(&["comments", "36629"]).out;
    assert!(listed.starts_with("t-nrwl-nx-36629/c1  a.ts:2  "), "{listed}");
    assert!(listed.contains("[blocking]") && listed.contains("  This shouts."), "{listed}");

    let answered = s.work(&["reply", "t-nrwl-nx-36629/c1", "Lowered.", "--addressed"]);
    assert_eq!((answered.code, answered.out.as_str()), (0, "t-nrwl-nx-36629/c1 marked addressed"), "{}", answered.err);
    assert!(s.work(&["comments", "36629"]).out.contains("[addressed]"));
    let had = s.json(&["comments", "36629"]);
    assert_eq!((&had[0]["replies"][0]["text"], &had[0]["blocking"]), (&json!("Lowered."), &json!(true)));
    assert_eq!(s.work(&["reply", "t-nrwl-nx-36629/c7", "What?"]).code, 1, "there is no such comment");
}

#[cfg(unix)]
#[test]
fn an_agent_proposes_the_text_of_a_pull_request() {
    let (s, _tree) = with_changes();
    let body = s.path("body.md");
    std::fs::write(&body, "Because it shouted.").unwrap();
    let body = body.to_string_lossy().into_owned();
    assert_eq!(s.work(&["propose", "36629", "--title", "Lower it", "--body", &body]).code, 0);
    let kept = s.read(&s.store().join("comments/t-nrwl-nx-36629.json"));
    assert!(kept.contains("Lower it") && kept.contains("Because it shouted."), "{kept}");
    assert_eq!(s.work(&["propose", "36629", "--title", "Lower it"]).code, 1, "a body is needed");
}

#[test]
fn a_review_that_is_queued_is_on_the_review_board() {
    let s = Sandbox::seeded();
    assert_eq!(s.work(&["board", "--review"]).out, "nothing to review");
    s.work(&["request", "36629", "review"]);
    let shown = s.work(&["board", "--review"]).out;
    assert!(shown.starts_with("QUEUED FOR REVIEW (1)\nt-nrwl-nx-36629"), "{shown}");
    assert_eq!(s.json(&["board", "--review"])["queued"].as_array().unwrap().len(), 1);
}

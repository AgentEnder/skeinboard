//! The daemon as a program: started, asked, handed tokens and stopped, in a
//! throwaway store.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use skbd_daemon_client::daemon::{self, Client, Request};

struct Store(PathBuf);

impl Store {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("skbd-daemon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Store(dir)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Ok(mut client) = Client::connect(&self.0) {
            let _ = client.request(&Request::Shutdown);
        }
        // A daemon that is on its way out still holds the program it ran from.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.0).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

/// Run `bin` on a store, with nothing of this machine's in its environment
/// but what a program needs to start.
fn run(bin: &Path, store: &Path, args: &[&str], env: &[(&str, &str)]) -> Ran {
    let kept = ["PATH", "SystemRoot", "TEMP", "TMP"];
    let done = Command::new(bin)
        .args(args)
        .env_clear()
        .envs(kept.iter().filter_map(|key| Some((key, std::env::var_os(key)?))))
        .env("HOME", store.join("home"))
        .env("SKBD_DIR", store)
        .env("SKBD_BIN", bin)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    Ran {
        ok: done.status.success(),
        out: String::from_utf8_lossy(&done.stdout).into_owned(),
        err: String::from_utf8_lossy(&done.stderr).into_owned(),
    }
}

fn skbd(store: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let ran = run(Path::new(env!("CARGO_BIN_EXE_skbd")), store, args, env);
    assert!(ran.ok, "skbd {args:?}: {}", ran.err);
    ran.out
}

fn status(store: &Path) -> Value {
    serde_json::from_str(&skbd(store, &["daemon", "--json"], &[])).unwrap()
}

#[test]
fn the_daemon_starts_answers_takes_tokens_and_stops() {
    let store = Store::new("control");
    assert_eq!(status(&store.0)["running"], false, "asking does not start it");

    assert!(skbd(&store.0, &["daemon", "start"], &[]).contains("started the daemon"));
    // The command that started it has ended, and it still answers.
    let pong = daemon::ping(&store.0).unwrap().body;
    assert_eq!((&pong["stale"], &pong["terms"]), (&Value::Bool(false), &Value::from(0)));
    assert!(skbd(&store.0, &["daemon", "start"], &[]).contains("already running"));
    assert_eq!(daemon::ping(&store.0).unwrap().body["pid"], pong["pid"], "a second start leaves the first alone");
    assert!(skbd(&store.0, &["daemon"], &[]).contains(&format!("pid {}", pong["pid"])));

    // Any command hands the daemon the tokens it was run with, and the terminals are its to list.
    skbd(&store.0, &["agents"], &[("GH_TOKEN", "gh_x")]);
    let said = status(&store.0);
    assert_eq!((&said["running"], &said["pid"]), (&Value::Bool(true), &pong["pid"]));
    assert_eq!(said["holds"], serde_json::json!(["GH_TOKEN"]));
    assert!(!said.to_string().contains("gh_x"), "names, never values");
    assert_eq!(skbd(&store.0, &["term", "list", "--json"], &[]).trim(), "[]");

    assert!(skbd(&store.0, &["daemon", "stop"], &[]).contains(&format!("stopped the daemon (pid {})", pong["pid"])));
    assert!(!daemon::is_running(&store.0));
    assert!(skbd(&store.0, &["daemon", "stop"], &[]).contains("was not running"));
}

#[cfg(windows)]
mod on_windows {
    use super::*;

    fn copies(store: &Path) -> Vec<String> {
        let dir = std::fs::read_dir(store.join("run")).unwrap();
        dir.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn the_daemon_runs_from_a_copy_and_a_new_build_replaces_it() {
        let store = Store::new("copy");
        let bin = store.0.join("bin").join("skbd.exe");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_skbd"), &bin).unwrap();
        let ours = |args: &[&str]| run(&bin, &store.0, args, &[]);

        assert!(ours(&["daemon", "start"]).ok);
        let before = daemon::ping(&store.0).unwrap().body;
        assert_eq!((&before["stale"], &before["reloadable"]), (&Value::Bool(false), &Value::Bool(false)));
        let first = copies(&store.0);
        assert_eq!(first.len(), 1, "{first:?}");

        // The program the daemon stands for is free to be written over while it runs.
        std::fs::copy(env!("CARGO_BIN_EXE_skbd"), &bin).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&bin).unwrap().set_modified(later).unwrap();
        let stale = daemon::ping(&store.0).unwrap().body;
        assert_eq!((&stale["stale"], &stale["reloadable"]), (&Value::Bool(true), &Value::Bool(true)));

        // The next command has it hand over to the new build, which runs from a copy of its own.
        assert!(ours(&["agents"]).ok);
        let after = daemon::ping(&store.0).unwrap().body;
        assert_ne!(after["pid"], before["pid"]);
        assert_eq!(after["stale"], false);
        let second = copies(&store.0);
        assert!(second.iter().any(|name| !first.contains(name)), "{second:?}");

        assert!(ours(&["daemon", "stop"]).ok);
        // Nothing runs from the copies now, so the next start clears all but its own.
        assert!(ours(&["daemon", "start"]).ok);
        assert_eq!(copies(&store.0).len(), 1);
        assert!(ours(&["daemon", "stop"]).ok);
    }

    #[test]
    fn a_batch_file_is_only_started_with_arguments_that_stay_arguments() {
        let store = Store::new("shim");
        skbd(&store.0, &["daemon", "start"], &[]);
        let shim = store.0.join("agent shim.cmd");
        std::fs::write(&shim, "@echo shim got %1\r\n@pause\r\n").unwrap();
        let open = |arg: &str| {
            let argv = vec![shim.to_string_lossy().into_owned(), arg.to_string()];
            let open = Request::Open(daemon::OpenTerm { name: "shim".into(), argv, ..Default::default() });
            Client::connect(&store.0).unwrap().request(&open)
        };

        let refused = open("fix it & format C:").unwrap_err().to_string();
        assert!(refused.contains("agent shim.cmd is a batch file") && refused.contains("native .exe"), "{refused}");
        let terms: Vec<daemon::TermInfo> = daemon::call(&store.0, &Request::List).unwrap().field("terms").unwrap();
        assert!(terms.is_empty(), "nothing was started");

        let term: daemon::TermInfo = open("safely").unwrap().field("term").unwrap();
        let attach = Request::Attach { term: term.term };
        let shown = || {
            let reply = Client::connect(&store.0).unwrap().request(&attach).unwrap();
            String::from_utf8_lossy(&daemon::decode(&reply.field::<String>("replay").unwrap())).into_owned()
        };
        let begun = std::time::Instant::now();
        while !shown().contains("shim got safely") {
            assert!(begun.elapsed() < std::time::Duration::from_secs(20), "the batch file did not run: {:?}", shown());
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        skbd(&store.0, &["daemon", "stop"], &[]);
    }

    #[test]
    fn ctrl_c_interrupts_the_program_in_a_terminal() {
        let store = Store::new("interrupt");
        skbd(&store.0, &["daemon", "start"], &[]);
        let argv = ["ping", "-n", "60", "127.0.0.1"].map(String::from).to_vec();
        let open = Request::Open(daemon::OpenTerm { name: "ping".into(), argv, ..Default::default() });
        let term: daemon::TermInfo = daemon::call(&store.0, &open).unwrap().field("term").unwrap();
        let ended = || {
            let terms: Vec<daemon::TermInfo> = daemon::call(&store.0, &Request::List).unwrap().field("terms").unwrap();
            terms.iter().any(|t| t.term == term.term && t.exited.is_some())
        };
        let begun = std::time::Instant::now();
        while !ended() {
            assert!(begun.elapsed() < std::time::Duration::from_secs(20), "ping went on after ctrl-c");
            std::thread::sleep(std::time::Duration::from_millis(500));
            let write = Request::Write { term: term.term.clone(), data: daemon::encode(b"\x03") };
            // The terminal is gone once ping is, so a late key may find nothing to go to.
            let _ = daemon::call(&store.0, &write);
        }
        skbd(&store.0, &["daemon", "stop"], &[]);
    }
}

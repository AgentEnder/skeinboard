//! The example plugin, built to WebAssembly and loaded as the board loads any plugin.

use std::path::{Path, PathBuf};
use std::process::Command;

use skbd_plugin_api::{Action, Actor, Provider, Scope};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// Build the example and lay it out as an installed plugin with this manifest.
fn installed(into: &Path, manifest: &str) -> PathBuf {
    installed_from("example", into, manifest)
}

fn installed_from(member: &str, into: &Path, manifest: &str) -> PathBuf {
    let target = repo().join("app/target/plugins");
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--quiet",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            &format!("skbd-plugin-{member}"),
        ])
        .arg("--target-dir")
        .arg(&target)
        .current_dir(repo().join("plugins"))
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "the example plugin did not build (`rustup target add wasm32-unknown-unknown` adds the target):\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let dir = into.join("plugins").join(member);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        target.join(format!("wasm32-unknown-unknown/release/skbd_plugin_{member}.wasm")),
        dir.join("plugin.wasm"),
    )
    .unwrap();
    std::fs::write(dir.join("plugin.json"), manifest).unwrap();
    dir
}

fn shipped() -> String {
    std::fs::read_to_string(repo().join("plugins/example/plugin.json")).unwrap()
}

fn home(tmp: &Path) -> PathBuf {
    let home = tmp.join("home");
    std::fs::create_dir_all(home.join(".skeinboard/example")).unwrap();
    std::fs::write(
        home.join(".skeinboard/example/issues.json"),
        r#"[
            { "id": "EX-1", "title": "Tidy the shed", "state": "open", "body": "After NXC-12." },
            { "id": "EX-2", "title": "Sold the mower", "state": "closed" },
            { "id": "EX-3", "title": "Mend the gate" }
        ]"#,
    )
    .unwrap();
    home
}

#[test]
fn a_loaded_plugin_answers_a_sweep_and_a_fetch_through_what_its_manifest_allows() {
    let tmp = tempfile::tempdir().unwrap();
    let home = home(tmp.path());
    let dir = installed(tmp.path(), &shipped());
    let mut plugin = skbd_plugins::load(&dir, &home).unwrap();
    assert_eq!(plugin.manifest.name, "example");

    let swept = plugin.sweep(&Scope { org: None, limit: 50 }).unwrap();
    let refs: Vec<&str> = swept.items.iter().map(|item| item.r#ref.as_str()).collect();
    assert_eq!(refs, ["example:EX-1", "example:EX-3"], "a sweep leaves out what is closed");
    assert_eq!(swept.items[0].title.as_deref(), Some("Tidy the shed"));
    assert_eq!(swept.texts["example:EX-1"], "After NXC-12.", "an item's text comes back for the board to read");

    let fetched = plugin.fetch(&["example:EX-2".to_string()]).unwrap();
    assert_eq!(fetched.items.len(), 1);
    assert_eq!(fetched.items[0].state.as_deref(), Some("closed"), "a fetch answers for a closed one too");

    // The optional functions are left out of the example, and the board asks for nothing.
    assert!(plugin.heard(&swept.items).unwrap().said.is_empty());

    // It declares no action, so the board does not ask it for one.
    let refused = plugin.act(&Action::Ready { r#ref: "example:EX-1".to_string() }).unwrap_err();
    assert!(refused.to_string().contains("does not declare"), "{refused}");

    let (loaded, failed) = skbd_plugins::load_all(&tmp.path().join("plugins"), &home, &Default::default());
    assert_eq!((loaded.len(), failed.len()), (1, 0), "{failed:?}");
}

#[test]
fn a_plugin_is_refused_what_its_manifest_does_not_list() {
    let tmp = tempfile::tempdir().unwrap();
    let home = home(tmp.path());
    let dir = installed(tmp.path(), &shipped().replace("~/.skeinboard/example", "~/elsewhere"));
    let mut plugin = skbd_plugins::load(&dir, &home).unwrap();
    let refused = format!("{:#}", plugin.sweep(&Scope { org: None, limit: 50 }).unwrap_err());
    assert!(refused.contains("example may not read"), "{refused}");
}

#[test]
fn a_plugin_for_another_contract_version_does_not_load() {
    let tmp = tempfile::tempdir().unwrap();
    let home = home(tmp.path());
    installed(tmp.path(), &shipped().replace("\"api\": 1", "\"api\": 99"));
    let (loaded, failed) = skbd_plugins::load_all(&tmp.path().join("plugins"), &home, &Default::default());
    assert!(loaded.is_empty());
    assert!(failed[0].contains("version 99"), "{failed:?}");
}

#[test]
fn the_starter_a_scaffold_copies_builds_and_reports_issues_from_its_file() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let manifest = std::fs::read_to_string(repo().join("plugins/starter/plugin.json")).unwrap();
    let dir = installed_from("starter", tmp.path(), &manifest);
    let mut plugin = skbd_plugins::load(&dir, &home).unwrap();

    let empty = plugin.sweep(&Scope { org: None, limit: 50 }).unwrap();
    assert!(empty.items.is_empty());
    assert!(empty.notes[0].starts_with("no issues were read: "), "a missing file is a note: {:?}", empty.notes);

    std::fs::create_dir_all(home.join(".skeinboard/starter")).unwrap();
    std::fs::write(
        home.join(".skeinboard/starter/issues.json"),
        r#"[{ "id": "STARTER-1", "title": "Tidy the shed", "body": "soon" }, { "id": "STARTER-2", "title": "Done", "state": "closed" }]"#,
    )
    .unwrap();
    let swept = plugin.sweep(&Scope { org: None, limit: 50 }).unwrap();
    assert_eq!(swept.items.len(), 1);
    assert_eq!((swept.items[0].r#ref.as_str(), swept.items[0].kind.as_str()), ("starter:STARTER-1", "issue"));
    assert_eq!(swept.texts["starter:STARTER-1"], "soon");
    assert_eq!(plugin.fetch(&["starter:STARTER-2".to_string()]).unwrap().items[0].state.as_deref(), Some("closed"));
}

/// A server that answers every request with one body and hands back what it was sent.
fn serve(answer: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}/graphql", listener.local_addr().unwrap());
    let (seen, sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            // Read until the body the headers promise has arrived.
            loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                request.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&request).to_lowercase();
                let Some(head) = text.find("\r\n\r\n") else { continue };
                let length = text[..head]
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if n == 0 || request.len() >= head + 4 + length {
                    break;
                }
            }
            seen.send(String::from_utf8_lossy(&request).into_owned()).ok();
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                answer.len()
            );
            stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(answer.as_bytes())).ok();
        }
    });
    (at, sent)
}

#[test]
fn the_built_in_linear_plugin_asks_linear_with_the_token_and_reads_its_tickets() {
    let tmp = tempfile::tempdir().unwrap();
    let (endpoint, sent) = serve(
        r#"{"data":{"viewer":{"assignedIssues":{"nodes":[{
            "identifier":"NXC-12","title":"Fix the gate","url":"https://linear.app/acme/issue/NXC-12/fix-the-gate",
            "state":{"name":"In Progress","type":"started"},"description":"It drags.",
            "attachments":{"nodes":[{"url":"https://github.com/acme/shop/pull/7","sourceType":"github"}]}
        }]}}}}"#,
    );
    // The shipped manifest reaches only Linear, so the test's copy names its own server.
    let manifest = std::fs::read_to_string(repo().join("plugins/linear/plugin.json"))
        .unwrap()
        .replace("api.linear.app", "127.0.0.1");
    let dir = installed_from("linear", tmp.path(), &manifest);
    let setup = skbd_plugins::Setup {
        config: [("endpoint".to_string(), endpoint)].into_iter().collect(),
        ..Default::default()
    };
    let mut plugin = skbd_plugins::load_with(&dir, tmp.path(), &setup).unwrap();

    // SAFETY: no other test in this file reads or writes this variable.
    unsafe { std::env::remove_var("LINEAR_TOKEN") };
    let absent = plugin.sweep(&Scope { org: None, limit: 50 }).unwrap_err();
    assert_eq!(format!("{absent:#}"), "LINEAR_TOKEN not set, so tickets are missing");

    unsafe { std::env::set_var("LINEAR_TOKEN", "lin_api_secret") };
    let swept = plugin.sweep(&Scope { org: None, limit: 50 }).unwrap();
    assert_eq!(swept.items[0].r#ref, "linear:NXC-12");
    assert_eq!(swept.items[0].state_type.as_deref(), Some("started"));
    assert_eq!(swept.edges, [("linear:NXC-12".to_string(), "github:acme/shop#7".to_string())]);
    assert_eq!(swept.texts["linear:NXC-12"], "It drags.");
    let request = sent.recv().unwrap().to_lowercase();
    assert!(request.contains("authorization: lin_api_secret"), "{request}");
    assert!(request.contains("assignedissues") && request.contains("\"n\":50"), "{request}");

    // The board holds the built-in copy, which reaches only Linear's own host.
    let built_in = skbd_plugins::built_in(tmp.path(), &Default::default()).unwrap();
    let linear = built_in.iter().find(|plugin| plugin.manifest.name == "linear").unwrap();
    assert_eq!(linear.manifest.permissions.hosts, ["api.linear.app"]);
}

#[cfg(unix)]
#[test]
fn the_built_in_github_plugin_runs_the_gh_the_settings_choose_and_counts_what_it_cost() {
    let tmp = tempfile::tempdir().unwrap();
    // The first call fails as a gateway does, and the plugin waits and tries again.
    let (count, calls) = (tmp.path().join("count"), tmp.path().join("calls"));
    let answer = r#"{"data":{"rateLimit":{"cost":3,"remaining":4000,"limit":5000,"resetAt":"2099-01-01T00:00:00Z"},"viewer":{"login":"me"},"prs":{"pageInfo":{"hasNextPage":false},"nodes":[{"url":"https://github.com/acme/shop/pull/7","title":"the fix","state":"OPEN","author":{"login":"me"}}]}}}"#;
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{calls}'\necho x >> '{count}'\n\
         if [ $(wc -l < '{count}') -lt 2 ]; then echo 'gh: HTTP 502' >&2; exit 1; fi\n\
         case \"$*\" in *'prs: search'*) cat <<'JSON'\n{answer}\nJSON\n;; *) echo '{{\"data\":{{}}}}';; esac\n",
        calls = calls.display(),
        count = count.display(),
    );
    let fake = tmp.path().join("fake-gh");
    // Written from outside, because Linux will not run a file that is open for
    // writing, and a test forking meanwhile holds it open.
    let write = r#"printf %s "$2" > "$1" && chmod 755 "$1""#;
    assert!(
        std::process::Command::new("sh").args(["-c", write, "sh"]).arg(&fake).arg(script).status().unwrap().success()
    );

    // The plugin's own `bin` setting says which file `gh` is.
    let bin = [("bin".to_string(), fake.to_string_lossy().into_owned())].into_iter().collect();
    let setup = skbd_plugins::Setup {
        config: [("retry".to_string(), "1".to_string())].into_iter().collect(),
        values: [("github".to_string(), bin)].into_iter().collect(),
        ..Default::default()
    };
    let mut built_in = skbd_plugins::built_in(tmp.path(), &setup).unwrap();
    let github = built_in.iter_mut().find(|plugin| plugin.manifest.name == "github").unwrap();
    assert_eq!(github.manifest.permissions.exec, ["gh"], "the manifest names the program, and the settings place it");

    let swept = github.sweep(&Scope { org: Some("acme".into()), limit: 50 }).unwrap();
    assert_eq!(swept.items.iter().map(|item| item.r#ref.as_str()).collect::<Vec<_>>(), ["github:acme/shop#7"]);
    let asked = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 4, "three searches and one retry");
    assert!(asked.contains("org:acme") && asked.contains("rateLimit"), "{asked}");

    // The cost is kept between calls and handed over once.
    let spent = github.spent();
    assert_eq!(spent.steps, [("github sweep".to_string(), 3)]);
    assert_eq!(spent.left.len(), 1);
    assert_eq!(github.spent().steps, [], "what was handed over is not counted twice");

    // A failure that is not a gateway's stops the sweep, with what gh said under it.
    std::fs::write(&fake, "#!/bin/sh\necho 'gh: Bad credentials (HTTP 401)' >&2\nexit 1\n").unwrap();
    let err = github.sweep(&Scope { org: None, limit: 50 }).unwrap_err();
    let failure = err.downcast_ref::<skbd_plugin_api::Failure>().expect("a failure that stops the sweep");
    assert_eq!((failure.step.as_str(), failure.message.as_str()), ("github sweep", "gh: Bad credentials (HTTP 401)"));
    assert!(failure.detail[0].starts_with("gh exit 1, stdout 0 byte(s)"), "{:?}", failure.detail);
}

#[test]
fn the_built_in_claude_plugin_reads_sessions_only_where_the_board_says_they_are() {
    use skbd_plugin_api::agent::{Activity, Adapter, ArgOpts};

    let tmp = tempfile::tempdir().unwrap();
    let id = "11111111-2222-4333-8444-555555555555";
    let sessions = tmp.path().join("sessions");
    std::fs::create_dir_all(sessions.join("-w")).unwrap();
    let file = sessions.join("-w").join(format!("{id}.jsonl"));
    let lines = [
        serde_json::json!({ "type": "user", "cwd": "/w", "timestamp": "t1", "message": { "content": "Brief for t-a." } }),
        serde_json::json!({ "type": "tool", "output": "x".repeat(4096) }),
        serde_json::json!({ "type": "assistant", "timestamp": "t2",
            "message": { "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Done." }] } }),
    ];
    std::fs::write(&file, lines.map(|line| line.to_string()).join("\n")).unwrap();
    let outside = tmp.path().join("outside.jsonl");
    std::fs::copy(&file, &outside).unwrap();

    let mut setup = skbd_plugins::Setup::default();
    setup.places.insert("~/.claude/projects".into(), sessions.clone());
    let plugins = tmp.path().join("plugins");
    let claude = skbd_plugins::agent(&plugins, &tmp.path().join("home"), &setup, "claude").unwrap();

    assert_eq!(
        (claude.name(), claude.title(), claude.bin(), claude.takes_settings()),
        ("claude", "Claude", "claude", true)
    );
    let opts = ArgOpts { settings: Some("{}"), prompt: None };
    assert_eq!(claude.resume_args(id, &opts), ["--settings", "{}", "--resume", id]);
    let found = claude.transcripts();
    assert_eq!(found.iter().map(|t| (t.id.as_str(), t.file.as_path())).collect::<Vec<_>>(), [(id, file.as_path())]);
    assert_eq!(claude.opening(&file).cwd.as_deref(), Some("/w"));
    let said: Vec<String> = claude.said(&file).into_iter().map(|said| said.text).collect();
    assert_eq!(said, ["Brief for t-a.", "Done."]);
    assert_eq!(claude.activity(&file), Some(Activity::Idle));
    assert_eq!(claude.state(&file), None, "Claude reports its state through hooks");

    assert!(claude.said(&outside).is_empty(), "a file outside the listed directory is not read");
    assert_eq!(claude.activity(&outside), None);

    assert_eq!(skbd_plugins::agents(&plugins), ["claude", "codex"]);
    let unknown = skbd_plugins::agent(&plugins, tmp.path(), &setup, "github").err().unwrap();
    assert_eq!(unknown.to_string(), "no plugin adds an agent named github");
}

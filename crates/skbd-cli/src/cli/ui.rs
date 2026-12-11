//! `skbd ui`: open the board, which is a native app built from `app/`.

use std::io::{IsTerminal, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Result, bail};
use skbd_config::config;
use skbd_config::logfmt;

use super::{Flags, pad};
use crate::sys;
use skbd_ops::Ops;

/// The app's source directory, which its builds sit under.
fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("app")
}

/// The built app. A `skbd` inside a bundle opens that bundle's board, which is
/// the only one an installed copy has. From a checkout the bundle comes first,
/// so the board has its own name and Dock icon. The bare builds are what a
/// plain `cargo build` leaves behind.
fn built_app() -> Option<PathBuf> {
    let beside = config::bundle_dir().map(|contents| contents.join("MacOS").join("skeinboard"));
    if let Some(board) = beside.filter(|bin| bin.exists()) {
        return Some(board);
    }
    let target = app_dir().join("target");
    [
        Path::new("Skeinboard.app").join("Contents").join("MacOS").join("skeinboard"),
        Path::new("release").join("skeinboard"),
        Path::new("debug").join("skeinboard"),
    ]
    .into_iter()
    .map(|rel| target.join(rel))
    .find(|bin| bin.exists())
}

const HELP: &str = "skbd ui — open the board.

  --theme <id>   start on this theme pack
  --rescan 10m   sweep GitHub and Linear this often instead (60s at least)
  --no-rescan    sweep only when asked
  --no-scan      do not sweep as it opens
  --no-spawn     never open agents; cards queue their jobs instead
  --detach       open the board and return, without following its log

It stays attached and prints each scan and action as the board logs it, until
the board closes. Ctrl-C closes the board.

It sweeps as it opens and every 5m after, unless `ui.scan` and `ui.rescan` in
the settings say otherwise. LINEAR_TOKEN in the environment adds Linear to the sweeps.";

/// The board's log, read from where the last look stopped.
struct Follow {
    log: PathBuf,
    at: u64,
    partial: String,
    columns: usize,
    color: bool,
}

impl Follow {
    fn size(&self) -> Option<u64> {
        std::fs::metadata(&self.log).ok().map(|m| m.len())
    }

    /// Print the lines the log gained since the last look.
    fn look(&mut self) {
        let Some(size) = self.size() else { return };
        if size < self.at {
            self.at = 0;
        }
        if size == self.at {
            return;
        }
        let mut chunk = Vec::new();
        let read = std::fs::File::open(&self.log).and_then(|mut file| {
            file.seek(SeekFrom::Start(self.at))?;
            file.take(size - self.at).read_to_end(&mut chunk)
        });
        if read.is_err() {
            return;
        }
        self.at = size;
        let text = format!("{}{}", self.partial, String::from_utf8_lossy(&chunk));
        let mut lines: Vec<&str> = text.split('\n').collect();
        let rest = lines.pop().unwrap_or_default().to_string();
        for line in lines {
            println!("{}", logfmt::log_lines(line, self.columns, self.color).join("\n"));
        }
        self.partial = rest;
    }
}

/// Open the board.
///
/// It inherits this environment. Run under a secreq wrap, that hands it the
/// Linear token. Attached, it follows the board's log until the board closes
/// and ends with the board's exit status.
pub(super) fn ui(ctx: &Ops, argv: &[String]) -> Result<i32> {
    let f = Flags::parse(argv);
    if f.on("help") || f.on("h") {
        println!("{HELP}");
        return Ok(0);
    }
    if !sys::HAS_BOARD {
        bail!("the board is a macOS app. `skbd help` lists the commands that work here.");
    }
    let Some(built) = built_app() else {
        bail!("the app is not built yet — run: {}", app_dir().join("bundle").display());
    };
    let mut app = Command::new(&built);
    if let Some(theme) = f.text("theme") {
        app.env("SKBD_THEME", theme);
    }
    // The flags answer for one launch. The settings answer the rest of the time.
    let rescan = if f.on("no-rescan") {
        "off".to_string()
    } else {
        f.text("rescan").map(|r| r.trim().to_string()).or_else(|| config::text("ui.rescan")).unwrap_or_default()
    };
    let mut secs = 0u64;
    if rescan == "off" {
        app.env_remove("SKBD_RESCAN_SECS");
    } else {
        let Some(asked) = config::seconds(&rescan) else { bail!("{rescan} is not a duration; try 5m, 90s or 1h") };
        // A floor, so a typo cannot hammer the GitHub API in a loop.
        secs = (asked.round() as u64).max(60);
        app.env("SKBD_RESCAN_SECS", secs.to_string());
        if asked < 60.0 {
            println!("a rescan every {rescan} is under the 60s floor, using 60s");
        }
    }
    let scan_now = if f.on("no-scan") {
        false
    } else {
        f.on("scan") || config::get("ui.scan").is_some_and(|v| v.as_bool().unwrap_or(false))
    };
    if scan_now {
        app.env("SKBD_SCAN_ON_START", "1");
    } else {
        app.env_remove("SKBD_SCAN_ON_START");
    }
    if f.on("no-spawn") {
        app.env("SKBD_NO_SPAWN", "1");
    }
    if f.on("detach") {
        app.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        detach(&mut app);
        app.spawn()?;
        println!("opened the board ({})", built.strip_prefix(app_dir()).unwrap_or(&built).display());
        return Ok(0);
    }

    let log = ctx.store.dir.join("board.log");
    let tty = std::io::stdout().is_terminal();
    let columns = std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(logfmt::COLUMNS);
    let mut follow = Follow { at: 0, log, partial: String::new(), columns, color: tty };
    follow.at = follow.size().unwrap_or(0);
    let mut child = app.stdin(Stdio::null()).spawn()?;

    let dim = |text: &str| if tty { format!("\x1b[2m{text}\x1b[0m") } else { text.to_string() };
    let home = config::home_dir().to_string_lossy().into_owned();
    let tilde = |file: &Path| file.to_string_lossy().replacen(&home, "~", 1);
    let row = |key: &str, value: String| println!("  {} {value}", dim(&pad(key, 8)));
    let every = match secs {
        s if s % 3600 == 0 => format!("{}h", s / 3600),
        s if s % 60 == 0 => format!("{}m", s / 60),
        s => format!("{s}s"),
    };
    println!("\n{}  {}\n", if tty { "\x1b[1mskeinboard\x1b[0m" } else { "skeinboard" }, tilde(&built));
    row("tasks", tilde(&ctx.store.tasks()));
    let how_often = if secs > 0 { format!("every {every}") } else { "only when asked".to_string() };
    row("scans", if scan_now { format!("{how_often}, and once now") } else { how_often });
    let linear = std::env::var_os("LINEAR_TOKEN").is_some_and(|t| !t.is_empty());
    row("linear", if linear { "on" } else { "off, no LINEAR_TOKEN" }.to_string());
    let agents = if f.on("no-spawn") {
        "off, --no-spawn".to_string()
    } else {
        format!("{}, {}", ctx.mux.chosen(), if ctx.mux.available() { "on" } else { "not reachable" })
    };
    row("agents", agents);
    row(
        "theme",
        f.text("theme")
            .map(str::to_string)
            .or_else(|| std::env::var("SKBD_THEME").ok())
            .unwrap_or_else(|| "as the board last had it".to_string()),
    );
    row("journal", tilde(&ctx.store.events()));
    row("log", tilde(&follow.log));
    println!("{}", dim("\n  ctrl-c closes the board. Scans and board actions are logged below.\n"));

    loop {
        if let Some(exit) = child.try_wait()? {
            follow.look();
            return Ok(exit.code().unwrap_or(0));
        }
        follow.look();
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Start the app in a process group of its own, so closing this terminal does not close it.
#[cfg(unix)]
fn detach(app: &mut Command) {
    use std::os::unix::process::CommandExt;
    app.process_group(0);
}

#[cfg(not(unix))]
fn detach(_app: &mut Command) {}

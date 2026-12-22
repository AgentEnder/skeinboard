//! Every read and write goes through the library the `skbd` CLI is built
//! on, so the app, the CLI and the agents share one set of rules.

use anyhow::{Context, Result, bail};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use skbd_ops::{Note, Ops, view};

use crate::model::{Board, Talk, ThreadLine};
use crate::theme::Pack;

/// The kind of a failure, for the ones the board offers a way out of.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Other,
    /// A repo has no checkout on this machine, and one can be named.
    NoCheckout { slug: String },
}

/// Why an action failed: the words to show, and what kind of failure it was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failure {
    pub text: String,
    pub kind: Kind,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Failure {}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Failure { text, kind: Kind::Other }
    }
}

impl From<&str> for Failure {
    fn from(text: &str) -> Self {
        Failure::from(text.to_string())
    }
}

impl From<skbd_ops::Error> for Failure {
    fn from(err: skbd_ops::Error) -> Self {
        let kind = match err.missing_checkout() {
            Some(slug) => Kind::NoCheckout { slug: slug.to_string() },
            None => Kind::Other,
        };
        // Every cause is kept, as the CLI prints them.
        Failure { text: format!("{:#}", anyhow::Error::from(err)), kind }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(err: anyhow::Error) -> Self {
        match err.downcast::<Failure>() {
            Ok(failure) => failure,
            // A library error that travelled as `anyhow` keeps its kind.
            Err(err) => Failure::from(skbd_ops::Error::from(err)),
        }
    }
}

/// How an action ended.
pub type Done<T = ()> = Result<T, Failure>;

/// Run a job, with a panic in it turned into a failure, so one action
/// going wrong cannot take the window down.
pub fn guarded<T>(job: impl FnOnce() -> Done<T>) -> Done<T> {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|panic| {
        let said = panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str));
        Err(Failure::from(format!("the action panicked: {}", said.unwrap_or("no reason given"))))
    })
}

/// Run one operation on the store the settings name now. A failure keeps
/// the warnings given on the way to it, above the error itself.
pub fn run<T>(job: impl FnOnce(&Ops) -> skbd_ops::Result<T>) -> Done<T> {
    guarded(|| on(&Ops::open(), job))
}

/// Run one operation on a store.
pub fn on<T>(ops: &Ops, job: impl FnOnce(&Ops) -> skbd_ops::Result<T>) -> Done<T> {
    job(ops).map_err(|err| {
        let failure = Failure::from(err);
        let mut lines: Vec<String> = ops
            .take_notes()
            .into_iter()
            .filter_map(|note| match note {
                Note::Warned(what) => Some(what),
                Note::Did(_) => None,
            })
            .collect();
        lines.push(failure.text);
        Failure { text: lines.join("\n"), kind: failure.kind }
    })
}

/// Name the directory a repo is checked out in.
pub fn name_checkout(slug: &str, dir: &Path) -> Done {
    run(|_| view::set_checkout(slug, &dir.to_string_lossy())).map(drop)
}

/// A sweep, or a refetch of one task, run by the daemon. The Linear token
/// goes to the daemon for its sweeps and to nothing else the app starts.
pub fn scan(task: Option<&str>, linear_token: Option<&str>) -> Result<String> {
    use skbd_daemon_client::daemon::{Request, call};
    if std::env::var_os("SKBD_NO_DAEMON").is_some() {
        bail!("sweeps are run by the daemon, and SKBD_NO_DAEMON switches it off");
    }
    let request =
        Request::Scan { task: task.map(str::to_string), linear_token: linear_token.map(str::to_string), wait: true };
    // The daemon runs one sweep at a time, whoever asks, and answers when this one is done.
    let reply = call(&skbd_config::config::store_dir(), &request).map_err(|err| {
        let text = format!("{err:#}");
        anyhow::anyhow!("{}", text.trim_start_matches("skbd scan: ").trim_start_matches("skbd: "))
    })?;
    reply.field::<String>("output")
}

pub fn board() -> Result<Board> {
    // `SKBD_NO_SPAWN` keeps the board from offering agent tabs at all.
    let agents = std::env::var_os("SKBD_NO_SPAWN").is_none();
    let view = run(|ops| Ok(view::board_view(ops, agents)))?;
    let mut board: Board = serde_json::from_value(view).context("the board view is not what the app reads")?;
    board.fill_reading();
    board.talks = talks(&board);
    Ok(board)
}

/// What is said in the review pane of each task on the board.
fn talks(board: &Board) -> std::collections::HashMap<String, Talk> {
    use skbd_ops::comments;
    let store = store_dir();
    let tasks = crate::model::OPEN.iter().chain(&["done"]).flat_map(|lane| board.lane(lane));
    tasks
        .filter_map(|task| {
            // One that cannot be read is said by the pane that shows it.
            let book = comments::read(&store, &task.id).ok().filter(|book| !book.comments.is_empty())?;
            let told = |c: &&comments::Comment| c.thread.is_none() || !c.replies.is_empty() || c.asked.is_some();
            let threads = book.comments.iter().filter(told).map(|comment| ThreadLine {
                id: comment.id.clone(),
                at: comment.last_at().to_string(),
                place: comments::place_text(&comment.place),
                text: crate::derive::plain_line(&comment.text),
                replies: comment.replies.len(),
                needs_you: comment.needs_you(),
                unread: comment.unread(),
            });
            let waits = !book.agent_off && book.comments.iter().any(comments::Comment::waits_to_send);
            Some((task.id.clone(), Talk { threads: threads.collect(), waits }))
        })
        .collect()
}

/// Every pack on disk, including the ones that fail validation. The picker
/// lists those with the reason, and they are never chosen.
pub fn themes() -> Result<Vec<Pack>> {
    let packs = serde_json::to_value(guarded(|| Ok(view::themes()))?)?;
    serde_json::from_value(packs).context("a theme pack is not what the app reads")
}

/// Where the store is, read from the settings now, as the CLI reads it.
pub fn store_dir() -> PathBuf {
    skbd_config::config::store_dir()
}

#[cfg(not(any(test, feature = "pictures")))]
/// The directory task records live in, which is what the app watches.
pub fn tasks_dir() -> PathBuf {
    store_dir().join("tasks")
}

/// One line in the board's log, with the lines of detail beneath it.
///
/// The log is where a failed scan's evidence goes, since a toast holds one line.
pub fn log(what: &str, detail: &str) {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    // A new log is its user's alone. On Windows the user's folder already is.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let Ok(mut file) = options.open(store_dir().join("board.log")) else {
        return;
    };
    let mut lines = detail.lines();
    let stamp = crate::derive::clock(crate::derive::now());
    let _ = writeln!(file, "{stamp}  {what:<9} {}", lines.next().unwrap_or(""));
    for line in lines {
        let _ = writeln!(file, "{:20}{}", "", line.trim());
    }
}

pub fn settings_file() -> PathBuf {
    store_dir().join("app-settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_an_action_is_a_failure_and_not_a_crash() {
        let failed = guarded(|| -> Done { panic!("the record was half written") }).unwrap_err();
        assert_eq!(failed.text, "the action panicked: the record was half written");
        assert_eq!(failed.kind, Kind::Other);
    }

    #[test]
    fn a_missing_checkout_keeps_its_kind_through_anyhow() {
        let lost = skbd_worktrees::worktrees::Error::NoCheckout { slug: "o/r".into(), looked_at: None };
        let failed = Failure::from(anyhow::Error::from(lost).context("could not make the worktree"));
        assert_eq!(failed.kind, Kind::NoCheckout { slug: "o/r".into() });
        assert!(failed.text.starts_with("could not make the worktree: no checkout is configured for o/r"));
    }
}

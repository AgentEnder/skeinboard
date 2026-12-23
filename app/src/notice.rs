//! Notifications for tasks that start waiting on you, shown by the system the board runs on.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::model::Task;

#[cfg_attr(target_os = "macos", path = "notice/macos.rs")]
#[cfg_attr(windows, path = "notice/windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "notice/linux.rs")]
mod system;

pub use system::{SETTINGS, ask, bring_forward};

/// How many tasks a notification names before it counts the rest.
const NAMED: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub struct Notice {
    /// A later notice with the same id replaces this one.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    /// What a click on it opens.
    pub opens: Opens,
}

/// What the board opens when a notification is clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    /// The board alone, for a notice about several things.
    Board,
    Task(String),
    Draft(String),
}

impl Opens {
    /// The key and value it is kept under in a notification, where macOS holds it until the click.
    #[cfg(target_os = "macos")]
    fn kept(&self) -> Option<(&'static str, &str)> {
        match self {
            Opens::Board => None,
            Opens::Task(id) => Some(("task", id)),
            Opens::Draft(id) => Some(("draft", id)),
        }
    }
}

type Clicks = (UnboundedSender<Opens>, Mutex<Option<UnboundedReceiver<Opens>>>);

/// The clicks the system reports, which wait here until the board listens.
static CLICKS: LazyLock<Clicks> = LazyLock::new(|| {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    (tx, Mutex::new(Some(rx)))
});

/// The clicks on the board's notifications, for the one listener that takes them.
pub fn clicks() -> Option<UnboundedReceiver<Opens>> {
    CLICKS.1.lock().ok()?.take()
}

/// What to say about the tasks that wait on you now and did not at the last
/// look. `before` holds the ids that waited then.
pub fn of(before: &HashSet<String>, mine: &[Task]) -> Option<Notice> {
    let arrived: Vec<&Task> = mine.iter().filter(|t| !before.contains(&t.id)).collect();
    match arrived.as_slice() {
        [] => None,
        [t] => Some(Notice {
            id: t.id.clone(),
            title: "Your move".into(),
            subtitle: t.title.clone(),
            body: t.reasons.first().or(t.note.as_ref()).cloned().unwrap_or_default(),
            opens: Opens::Task(t.id.clone()),
        }),
        many => {
            let mut lines: Vec<String> = many.iter().take(NAMED).map(|t| t.title.clone()).collect();
            if many.len() > NAMED {
                lines.push(format!("and {} more", many.len() - NAMED));
            }
            Some(Notice {
                id: "several".into(),
                title: "Your move".into(),
                subtitle: format!("{} tasks are waiting on you", many.len()),
                body: lines.join("\n"),
                opens: Opens::Board,
            })
        }
    }
}

/// The system turned down the last request to notify.
static REFUSED: AtomicBool = AtomicBool::new(false);

pub fn refused() -> bool {
    REFUSED.load(Ordering::Relaxed)
}

/// Say the system refused, for a picture of the header.
#[cfg(feature = "pictures")]
pub fn pretend_refused() {
    REFUSED.store(true, Ordering::Relaxed);
}

/// Stop saying the system refused, once the person has been sent to turn notifications on.
pub fn forget_refusal() {
    REFUSED.store(false, Ordering::Relaxed);
}

/// Log why the system does not show notifications, and have the header say so.
fn refuse(why: &str) {
    crate::cli::log("notice", &format!("{} does not let Skeinboard show notifications: {why}", system::NAME));
    REFUSED.store(true, Ordering::Relaxed);
}

/// Show a notification. `quiet` leaves out its sound.
pub fn post(notice: &Notice, quiet: bool) {
    if !cfg!(test) {
        system::post(notice, quiet);
    }
}

/// What the header says while the system blocks notifications.
pub fn blocked_tip() -> String {
    match SETTINGS {
        Some(_) => format!("{} is blocking them; open its Notifications settings", system::NAME),
        None => format!("{} could not show one; board.log has the reason", system::NAME),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, reason: &str) -> Task {
        Task { id: id.into(), title: format!("title of {id}"), reasons: vec![reason.into()], ..Task::default() }
    }

    #[test]
    fn a_task_that_starts_waiting_on_you_is_announced_once() {
        let before: HashSet<String> = ["a".to_string()].into();
        let mine = [task("a", "checks failing"), task("b", "asked a question")];
        let notice = of(&before, &mine).unwrap();
        assert_eq!((notice.id.as_str(), notice.subtitle.as_str()), ("b", "title of b"));
        assert_eq!(notice.body, "asked a question");
        assert_eq!(notice.opens, Opens::Task("b".into()));

        let both: HashSet<String> = ["a".to_string(), "b".to_string()].into();
        assert_eq!(of(&both, &mine), None);
    }

    #[test]
    fn several_arrivals_share_one_notice() {
        let mine: Vec<Task> = ["a", "b", "c", "d", "e"].iter().map(|id| task(id, "")).collect();
        let notice = of(&HashSet::new(), &mine).unwrap();
        assert_eq!(notice.subtitle, "5 tasks are waiting on you");
        assert_eq!(notice.opens, Opens::Board, "a click on several opens no one of them");
        assert_eq!(notice.body, "title of a\ntitle of b\ntitle of c\nand 2 more");
    }
}

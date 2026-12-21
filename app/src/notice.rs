//! macOS notifications for tasks that start waiting on you.

use std::collections::HashSet;

use block::ConcreteBlock;
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use objc::declare::ClassDecl;
use objc::runtime::{BOOL, NO, Object, Sel};
use objc::{class, msg_send, sel, sel_impl};

use crate::model::Task;

type Id = *mut Object;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

const SOUND: usize = 1 << 1;
const ALERT: usize = 1 << 2;
const LIST: usize = 1 << 3;
const BANNER: usize = 1 << 4;

/// How many tasks a notification names before it counts the rest.
const NAMED: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub struct Notice {
    /// A later notice with the same id replaces this one.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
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
            })
        }
    }
}

/// The notification centre, which only an app in a bundle has.
fn center() -> Option<Id> {
    if cfg!(test) {
        return None;
    }
    unsafe {
        let bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let name: Id = msg_send![bundle, bundleIdentifier];
        if name.is_null() {
            return None;
        }
        Some(msg_send![class!(UNUserNotificationCenter), currentNotificationCenter])
    }
}

/// macOS turned down the last request to notify.
static REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The pane of System Settings where notifications are turned on for the board.
pub const SETTINGS: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.skeinboard.app";

pub fn refused() -> bool {
    REFUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Stop saying macOS refused, once the person has been sent to turn notifications on.
pub fn forget_refusal() {
    REFUSED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Ask macOS to let the board notify. It asks the person once and remembers.
pub fn ask() {
    let Some(center) = center() else { return };
    let answered = ConcreteBlock::new(|granted: BOOL, error: Id| {
        if granted == NO {
            // With no error the person turned them off in System Settings. An error is macOS refusing the app itself.
            let why = if error.is_null() {
                "they are turned off for it in System Settings > Notifications".to_string()
            } else {
                unsafe {
                    let code: isize = msg_send![error, code];
                    format!("{} (code {code})", described(error))
                }
            };
            crate::cli::log("notice", &format!("macOS does not let Skeinboard show notifications: {why}"));
            REFUSED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    })
    .copy();
    unsafe {
        let _: () = msg_send![center, setDelegate: delegate()];
        let _: () = msg_send![center, requestAuthorizationWithOptions: ALERT | SOUND completionHandler: &*answered];
    }
}

/// Show a notification. `quiet` leaves out its sound.
pub fn post(notice: &Notice, quiet: bool) {
    let Some(center) = center() else { return };
    let text = |s: &str| CFString::new(s);
    let (id, title, subtitle, body) =
        (text(&notice.id), text(&notice.title), text(&notice.subtitle), text(&notice.body));
    let failed = ConcreteBlock::new(|error: Id| {
        if !error.is_null() {
            crate::cli::log("notice", &format!("not shown: {}", unsafe { described(error) }));
        }
    })
    .copy();
    unsafe {
        let content: Id = msg_send![class!(UNMutableNotificationContent), new];
        let _: () = msg_send![content, setTitle: title.as_concrete_TypeRef() as Id];
        let _: () = msg_send![content, setSubtitle: subtitle.as_concrete_TypeRef() as Id];
        let _: () = msg_send![content, setBody: body.as_concrete_TypeRef() as Id];
        if !quiet {
            let sound: Id = msg_send![class!(UNNotificationSound), defaultSound];
            let _: () = msg_send![content, setSound: sound];
        }
        let none: Id = std::ptr::null_mut();
        let request: Id = msg_send![class!(UNNotificationRequest),
            requestWithIdentifier: id.as_concrete_TypeRef() as Id content: content trigger: none];
        let _: () = msg_send![center, addNotificationRequest: request withCompletionHandler: &*failed];
        let _: () = msg_send![content, release];
    }
}

unsafe fn described(error: Id) -> String {
    unsafe {
        let text: Id = msg_send![error, localizedDescription];
        let bytes: *const std::ffi::c_char = msg_send![text, UTF8String];
        if bytes.is_null() { String::new() } else { std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned() }
    }
}

/// The object macOS asks whether to show a notification while the board is in
/// front. It lives as long as the app does.
fn delegate() -> Id {
    let mut class = ClassDecl::new("SkeinboardNotices", class!(NSObject)).expect("the delegate class is declared once");
    unsafe {
        class.add_method(
            sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
            show_in_front as extern "C" fn(&Object, Sel, Id, Id, Id),
        );
        msg_send![class.register(), new]
    }
}

/// macOS hides a notification from the app in front unless told otherwise.
/// A terminal pane can cover the board, so it is shown.
extern "C" fn show_in_front(_: &Object, _: Sel, _center: Id, _notification: Id, done: Id) {
    let done = done as *const block::Block<(usize,), ()>;
    unsafe { (*done).call((BANNER | LIST | SOUND,)) };
}

/// Put the app's windows in front of every other app's, whether or not macOS made this app the active one.
pub fn bring_forward() {
    if cfg!(test) {
        return;
    }
    unsafe {
        let app: Id = msg_send![class!(NSApplication), sharedApplication];
        let windows: Id = msg_send![app, windows];
        let count: usize = msg_send![windows, count];
        for at in 0..count {
            let window: Id = msg_send![windows, objectAtIndex: at];
            let _: () = msg_send![window, orderFrontRegardless];
        }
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

        let both: HashSet<String> = ["a".to_string(), "b".to_string()].into();
        assert_eq!(of(&both, &mine), None);
    }

    #[test]
    fn several_arrivals_share_one_notice() {
        let mine: Vec<Task> = ["a", "b", "c", "d", "e"].iter().map(|id| task(id, "")).collect();
        let notice = of(&HashSet::new(), &mine).unwrap();
        assert_eq!(notice.subtitle, "5 tasks are waiting on you");
        assert_eq!(notice.body, "title of a\ntitle of b\ntitle of c\nand 2 more");
    }
}

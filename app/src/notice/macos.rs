//! Notifications through macOS's UserNotifications.

use block::ConcreteBlock;
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use objc::declare::ClassDecl;
use objc::runtime::{BOOL, NO, Object, Sel};
use objc::{class, msg_send, sel, sel_impl};

use super::{CLICKS, Notice, Opens};

type Id = *mut Object;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

const SOUND: usize = 1 << 1;
const ALERT: usize = 1 << 2;
const LIST: usize = 1 << 3;
const BANNER: usize = 1 << 4;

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

/// The pane of System Settings where notifications are turned on for the board.
pub const SETTINGS: Option<&str> =
    Some("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.skeinboard.app");

pub const NAME: &str = "macOS";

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
            super::refuse(&why);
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
        if let Some((key, value)) = notice.opens.kept() {
            let (key, value) = (text(key), text(value));
            let info: Id = msg_send![class!(NSDictionary),
                dictionaryWithObject: value.as_concrete_TypeRef() as Id forKey: key.as_concrete_TypeRef() as Id];
            let _: () = msg_send![content, setUserInfo: info];
        }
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
/// front, and tells of a click on one. It lives as long as the app does.
fn delegate() -> Id {
    let mut class = ClassDecl::new("SkeinboardNotices", class!(NSObject)).expect("the delegate class is declared once");
    unsafe {
        class.add_method(
            sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
            show_in_front as extern "C" fn(&Object, Sel, Id, Id, Id),
        );
        class.add_method(
            sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
            clicked as extern "C" fn(&Object, Sel, Id, Id, Id),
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

/// macOS activates the app for a click. The board is told what the notification was about.
extern "C" fn clicked(_: &Object, _: Sel, _center: Id, response: Id, done: Id) {
    unsafe {
        let notification: Id = msg_send![response, notification];
        let request: Id = msg_send![notification, request];
        let content: Id = msg_send![request, content];
        let info: Id = msg_send![content, userInfo];
        let kept = |key: &str| {
            let value: Id = msg_send![info, objectForKey: CFString::new(key).as_concrete_TypeRef() as Id];
            if value.is_null() {
                return None;
            }
            let bytes: *const std::ffi::c_char = msg_send![value, UTF8String];
            (!bytes.is_null()).then(|| std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned())
        };
        let opens = kept("task").map(Opens::Task).or_else(|| kept("draft").map(Opens::Draft)).unwrap_or(Opens::Board);
        let _ = CLICKS.0.unbounded_send(opens);
        let done = done as *const block::Block<(), ()>;
        (*done).call(());
    }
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

//! Notifications through the desktop's own service, over D-Bus.

use notify_rust::{Hint, Notification};

use super::{CLICKS, Notice};

pub const NAME: &str = "The desktop";

/// Each desktop has its own settings, and none answers to a shared address.
pub const SETTINGS: Option<&str> = None;

/// No desktop asks for permission first.
pub fn ask() {}

/// The desktop moves the window that was asked to activate.
pub fn bring_forward() {}

/// A body may hold markup, so a title's own `<` is written as text.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The number the service knows a notice by, which is the same each time so that a later one replaces it.
fn number(id: &str) -> u32 {
    id.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)) | 1
}

pub fn post(notice: &Notice, quiet: bool) {
    let mut shown = Notification::new();
    shown
        .appname("Skeinboard")
        .icon("dev.skeinboard.app")
        .hint(Hint::DesktopEntry("dev.skeinboard.app".into()))
        .id(number(&notice.id))
        .summary(&format!("{}: {}", notice.title, notice.subtitle))
        .body(&plain(&notice.body))
        .action("default", "Open");
    if quiet {
        shown.hint(Hint::SuppressSound(true));
    }
    let opens = notice.opens.clone();
    // The service says a notice was clicked only to whoever is still listening for it.
    std::thread::spawn(move || match shown.show() {
        Ok(handle) => handle.wait_for_action(|action| {
            if action == "default" {
                let _ = CLICKS.0.unbounded_send(opens);
            }
        }),
        Err(err) => super::refuse(&err.to_string()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_keeps_its_number_and_a_title_cannot_add_markup() {
        assert_eq!(number("t-o-r-1"), number("t-o-r-1"));
        assert_ne!(number("t-o-r-1"), number("t-o-r-2"));
        assert_eq!(plain("a <b> & c"), "a &lt;b&gt; &amp; c");
    }
}

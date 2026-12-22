//! Notifications as Windows toasts.

use tauri_winrt_notification::{Sound, Toast};

use super::{CLICKS, Notice};

pub const NAME: &str = "Windows";

/// The page of Settings where notifications are turned on for each app.
pub const SETTINGS: Option<&str> = Some("ms-settings:notifications");

/// What Windows knows the board by.
const APP: &str = "dev.skeinboard.app";

/// Windows shows a toast only for an app it knows, so the board gives its name and icon to the registry.
pub fn ask() {
    let named =
        windows_registry::CURRENT_USER.create(format!("Software\\Classes\\AppUserModelId\\{APP}")).and_then(|key| {
            key.set_string("DisplayName", "Skeinboard")?;
            let icon =
                crate::PROGRAM.as_ref().map(|program| program.with_file_name("icon.png")).filter(|icon| icon.is_file());
            icon.map_or(Ok(()), |icon| key.set_string("IconUri", icon.to_string_lossy()))
        });
    if let Err(err) = named {
        super::refuse(&err.to_string());
    }
}

/// Windows activates the window that asks for it.
pub fn bring_forward() {}

pub fn post(notice: &Notice, quiet: bool) {
    let opens = notice.opens.clone();
    let shown = Toast::new(APP)
        .title(&format!("{}: {}", notice.title, notice.subtitle))
        .text1(&notice.body)
        .sound((!quiet).then_some(Sound::Default))
        .on_activated(move |_| {
            let _ = CLICKS.0.unbounded_send(opens.clone());
            Ok(())
        })
        .show();
    if let Err(err) = shown {
        super::refuse(&err.to_string());
    }
}

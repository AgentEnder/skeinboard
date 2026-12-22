//! The fonts the board is drawn in.

use gpui::App;

/// The fixed-width font, which macOS and Windows both have.
#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
#[cfg(windows)]
pub const MONO: &str = "Consolas";
#[cfg(not(any(target_os = "macos", windows)))]
pub const MONO: &str = "JetBrains Mono NL";

/// No font is on every Linux system, so the board brings the two it is drawn
/// in. IBM Plex Sans is the one gpui asks for as the system's.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn load(cx: &mut App) {
    use std::borrow::Cow;

    let fonts = [
        &include_bytes!("../fonts/IBMPlexSans-Regular.ttf")[..],
        include_bytes!("../fonts/IBMPlexSans-Medium.ttf"),
        include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
        include_bytes!("../fonts/IBMPlexSans-Bold.ttf"),
        include_bytes!("../fonts/JetBrainsMonoNL-Regular.ttf"),
        include_bytes!("../fonts/JetBrainsMonoNL-Bold.ttf"),
    ];
    cx.text_system().add_fonts(fonts.map(Cow::Borrowed).to_vec()).expect("the bundled fonts load");
}

#[cfg(any(target_os = "macos", windows))]
pub fn load(_: &mut App) {}

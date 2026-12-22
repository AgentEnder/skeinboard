// A release build is a windowed program on Windows, with no console behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    skeinboard::run()
}

//! What hosting consoles takes from the system. Only Windows has a host.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

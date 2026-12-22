//! The controlling terminal, through termios.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command};

/// Start a program in a process group of its own, so closing this terminal does not close it.
pub fn spawn_apart(command: &mut Command) -> io::Result<()> {
    command.process_group(0).spawn().map(drop)
}

/// Holds a program to this one's life. Here the terminal does that, by sending ctrl-c to both.
pub struct Tie;

/// Start a program that ends when this one does.
pub fn spawn_tied(command: &mut Command) -> io::Result<(Child, Tie)> {
    Ok((command.spawn()?, Tie))
}

/// A terminal's settings from before it was put into raw mode.
#[derive(Clone, Copy)]
pub struct Saved(Option<libc::termios>);

impl Saved {
    pub fn restore(self) {
        if let Some(was) = self.0 {
            // SAFETY: puts back the settings `raw_mode` read.
            unsafe { libc::tcsetattr(0, libc::TCSANOW, &was) };
        }
    }
}

/// The terminal this process is on, in raw mode until dropped.
pub struct Raw(Saved);

impl Raw {
    /// What puts the terminal back, for a thread that exits the process itself.
    pub fn saved(&self) -> Saved {
        self.0
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.0.restore();
    }
}

/// Put the terminal this process is on into raw mode, when it is on one.
pub fn raw_mode() -> Raw {
    // SAFETY: plain libc calls on stdin with a zeroed struct they fill in.
    unsafe {
        let mut was: libc::termios = std::mem::zeroed();
        if libc::isatty(0) != 1 || libc::tcgetattr(0, &mut was) != 0 {
            return Raw(Saved(None));
        }
        let mut raw = was;
        libc::cfmakeraw(&mut raw);
        libc::tcsetattr(0, libc::TCSANOW, &raw);
        Raw(Saved(Some(was)))
    }
}

/// How big this terminal's window is, in columns and rows, when it is one.
pub fn size() -> Option<(u16, u16)> {
    // SAFETY: TIOCGWINSZ fills the zeroed struct it is given.
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        (libc::ioctl(1, libc::TIOCGWINSZ, &mut size) == 0 && size.ws_col > 0).then_some((size.ws_col, size.ws_row))
    }
}

/// Standard output, for a terminal's bytes as they arrive.
pub fn screen() -> std::io::Stdout {
    std::io::stdout()
}

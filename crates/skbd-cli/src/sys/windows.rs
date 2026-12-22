//! The console this process is on.

use std::io::{self, Write};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::process::{Child, Command};

use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetConsoleOutputCP,
    GetConsoleScreenBufferInfo, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode, SetConsoleOutputCP,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};

/// Start a program that has no part in this console, so closing it does not close the program.
pub fn spawn_apart(command: &mut Command) -> io::Result<()> {
    skbd_daemon_client::sys::spawn_detached(command).map(drop)
}

/// A job that ends the programs in it when this handle closes, which Windows
/// does however this process ends. A window hears no ctrl-c of its own.
pub struct Tie(OwnedHandle);

/// Start a program that ends when this one does.
pub fn spawn_tied(command: &mut Command) -> io::Result<(Child, Tie)> {
    // SAFETY: no name and no security attributes, and the handle is owned from here on.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `job` is a handle this process was just given.
    let tie = Tie(unsafe { OwnedHandle::from_raw_handle(job) });
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // The daemon the board starts asks to leave the job, and outlives it.
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    let size = size_of_val(&limits) as u32;
    // SAFETY: `limits` is the structure this class names, and is `size` bytes long.
    if unsafe { SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let child = command.spawn()?;
    // SAFETY: both handles are open.
    if unsafe { AssignProcessToJobObject(tie.0.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((child, tie))
}

const UTF8: u32 = 65001;

/// A console's settings from before it was put into raw mode. Each is `None`
/// when that side of this process is not a console.
#[derive(Clone, Copy)]
pub struct Saved {
    input: Option<u32>,
    output: Option<u32>,
    code_page: Option<u32>,
}

impl Saved {
    pub fn restore(self) {
        // SAFETY: plain console calls on this process's own handles, which
        // put back the settings `raw_mode` read.
        unsafe {
            if let Some(was) = self.input {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), was);
            }
            if let Some(was) = self.output {
                SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), was);
            }
            if let Some(was) = self.code_page {
                SetConsoleOutputCP(was);
            }
        }
    }
}

/// The console this process is on, in raw mode until dropped.
pub struct Raw(Saved);

impl Raw {
    /// What puts the console back, for a thread that exits the process itself.
    pub fn saved(&self) -> Saved {
        self.0
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.0.restore();
    }
}

/// A console handle's mode, when it is a console.
fn mode_of(std_handle: u32) -> Option<u32> {
    let mut mode = 0;
    // SAFETY: `mode` is a valid place for the answer, and a handle that is no console fails the call.
    (unsafe { GetConsoleMode(GetStdHandle(std_handle), &mut mode) } != 0).then_some(mode)
}

/// Put the console this process is on into raw mode, when it is on one. Keys
/// arrive as they are typed, and both directions carry terminal sequences in UTF-8.
pub fn raw_mode() -> Raw {
    let (input, output) = (mode_of(STD_INPUT_HANDLE), mode_of(STD_OUTPUT_HANDLE));
    let mut code_page = None;
    // SAFETY: plain console calls on this process's own handles.
    unsafe {
        if let Some(was) = input {
            let cooked = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
            SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), (was & !cooked) | ENABLE_VIRTUAL_TERMINAL_INPUT);
        }
        if let Some(was) = output {
            SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), was | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            code_page = Some(GetConsoleOutputCP());
            SetConsoleOutputCP(UTF8);
        }
    }
    Raw(Saved { input, output, code_page })
}

/// How big this console's window is, in columns and rows, when it is one.
pub fn size() -> Option<(u16, u16)> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: `info` is a valid place for the answer.
    if unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) } == 0 {
        return None;
    }
    let cols = info.srWindow.Right - info.srWindow.Left + 1;
    let rows = info.srWindow.Bottom - info.srWindow.Top + 1;
    (cols > 0 && rows > 0).then_some((cols as u16, rows as u16))
}

/// What a console made for a terminal emulator asks of whoever shows it:
/// to send each key as a record, or to stop. The `h` or `l` that ends it follows.
const KEYS_AS_RECORDS: &[u8] = b"\x1b[?9001";

/// `bytes` without any request to send keys as records, across however many
/// calls one arrives in. `held` is the start of what may be one.
///
/// A console that honoured the request would send the detach key as a
/// record too, and it is looked for as the byte it is typed as.
fn as_typed(held: &mut Vec<u8>, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for byte in bytes {
        if held.len() == KEYS_AS_RECORDS.len() && matches!(byte, b'h' | b'l') {
            held.clear();
        } else if KEYS_AS_RECORDS.get(held.len()) == Some(byte) {
            held.push(*byte);
        } else {
            out.append(held);
            // Only the first byte of a request can begin another.
            if *byte == KEYS_AS_RECORDS[0] { held.push(*byte) } else { out.push(*byte) }
        }
    }
    out
}

/// Standard output, written as the bytes are given. A terminal's output
/// arrives in chunks that may end inside a character, which the standard
/// library's console writer refuses.
#[derive(Default)]
pub struct Screen {
    held: Vec<u8>,
}

pub fn screen() -> Screen {
    Screen::default()
}

impl Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let shown = as_typed(&mut self.held, bytes);
        let mut rest = shown.as_slice();
        while !rest.is_empty() {
            let mut written = 0;
            let len = u32::try_from(rest.len()).unwrap_or(u32::MAX);
            // SAFETY: `rest` is valid for `len` bytes, and `written` is a valid place for the count.
            let wrote = unsafe {
                WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), rest.as_ptr(), len, &mut written, std::ptr::null_mut())
            };
            if wrote == 0 {
                return Err(io::Error::last_os_error());
            }
            rest = &rest[written as usize..];
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_send_keys_as_records_is_not_shown() {
        let mut held = Vec::new();
        assert_eq!(as_typed(&mut held, b"\x1b[?9001h\x1b[?1004hhi\x1b[?9001l!"), b"\x1b[?1004hhi!");
        assert!(held.is_empty());
    }

    #[test]
    fn a_request_split_across_writes_is_still_taken_out() {
        let mut held = Vec::new();
        let mut shown = as_typed(&mut held, b"a\x1b[?90");
        assert_eq!(shown, b"a");
        shown.extend(as_typed(&mut held, b"01"));
        shown.extend(as_typed(&mut held, b"hb"));
        assert_eq!(shown, b"ab");
    }

    #[test]
    fn what_only_begins_like_a_request_is_shown_whole() {
        let mut held = Vec::new();
        let mut shown = as_typed(&mut held, b"\x1b[?9001");
        shown.extend(as_typed(&mut held, b"0h\x1b[?25l\x1b\x1b[?9001h\x1b[?9"));
        assert_eq!(shown, b"\x1b[?90010h\x1b[?25l\x1b");
        assert_eq!(held, b"\x1b[?9");
    }
}

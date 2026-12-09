//! What the daemon and the terminal host say to each other: one JSON object
//! per line in each direction, with bytes as base64.
//!
//! A connection asks and is answered, in order. `attach` turns it into one
//! terminal's stream: from then on the host writes events and reads nothing.

use std::io::{self, Read};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// The shape of everything here. A daemon only talks to a host of its own version.
pub const VERSION: u32 = 1;

/// A process to start on a new console.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Open {
    /// The terminal's name from here on. The daemon chooses it.
    pub id: String,
    /// The program's file.
    pub exe: String,
    /// The whole command line, quoted as the program will read it.
    pub line: String,
    /// The whole environment.
    pub env: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// The console's creation flags, passed to the system as they are.
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    /// What the host is and what it hosts.
    Hello,
    Open(Open),
    /// Type into a terminal. `data` is base64.
    Write {
        id: String,
        data: String,
    },
    Resize {
        id: String,
        cols: u16,
        rows: u16,
    },
    /// Stream a terminal's output from the offset `from`, in place of whoever
    /// was streaming it before.
    Attach {
        id: String,
        from: u64,
    },
    /// Hang up on a terminal, end whatever is still running `grace`
    /// milliseconds later, and forget it.
    Close {
        id: String,
        grace: u64,
    },
    /// End every terminal and exit.
    Shutdown,
}

/// One terminal the host has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hosted {
    pub id: String,
    pub pid: u32,
    /// Its exit code once its process has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited: Option<i32>,
}

/// The host's answer to one request. Each field is there for the requests that fill it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `hello`: the protocol the host speaks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// `hello`: the host's pid. `open`: the pid of the process it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// `hello`: every terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<Vec<Hosted>>,
    /// `attach`: the offset the stream begins at, which is later than the one
    /// asked for when that is no longer kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

impl Reply {
    pub fn ok() -> Self {
        Reply { ok: true, ..Reply::default() }
    }

    pub fn fail(error: impl Into<String>) -> Self {
        Reply { error: Some(error.into()), ..Reply::default() }
    }
}

/// What the host writes on a stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    /// The next bytes the terminal wrote, base64.
    Out { data: String },
    /// The process has ended and everything it wrote has been sent.
    Exit { code: i32 },
}

/// Bytes as the protocol carries them.
pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Bytes from the protocol's text. Text that is not base64 reads as empty.
pub fn decode(text: &str) -> Vec<u8> {
    STANDARD.decode(text).unwrap_or_default()
}

/// One line as it goes on the wire.
pub fn line(message: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    Ok(line)
}

/// The lines of a connection. A read that fails, as one that runs out of
/// time does, loses nothing: the next call carries on from the same place.
pub struct Lines<R> {
    from: R,
    read: Vec<u8>,
}

impl<R: Read> Lines<R> {
    pub fn new(from: R) -> Self {
        Lines { from, read: Vec::new() }
    }

    /// The next line without its end, or `None` once the other side has hung up.
    pub fn next_line(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(end) = self.read.iter().position(|b| *b == b'\n') {
                let mut line: Vec<u8> = self.read.drain(..=end).collect();
                line.pop();
                return Ok(Some(line));
            }
            let mut chunk = [0u8; 16 * 1024];
            match self.from.read(&mut chunk)? {
                0 => return Ok(None),
                n => self.read.extend_from_slice(&chunk[..n]),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_reads_back_as_it_was_written() {
        let open = Request::Open(Open {
            id: "term-1".into(),
            exe: r"C:\Windows\System32\cmd.exe".into(),
            line: r#""cmd.exe" /c "echo hi""#.into(),
            env: vec![("PATH".into(), r"C:\Windows".into())],
            cwd: None,
            cols: 120,
            rows: 40,
            flags: 7,
        });
        let text = String::from_utf8(line(&open).unwrap()).unwrap();
        assert!(text.starts_with(r#"{"op":"open","id":"term-1""#) && text.ends_with('\n'), "{text}");
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), open);

        let attach = serde_json::from_str::<Request>(r#"{"op":"attach","id":"a","from":42}"#).unwrap();
        assert_eq!(attach, Request::Attach { id: "a".into(), from: 42 });
        assert_eq!(serde_json::from_str::<Request>(r#"{"op":"hello"}"#).unwrap(), Request::Hello);
        assert!(serde_json::from_str::<Request>(r#"{"op":"ping"}"#).is_err());
    }

    #[test]
    fn an_answer_says_only_what_its_request_asked_for() {
        assert_eq!(serde_json::to_string(&Reply::ok()).unwrap(), r#"{"ok":true}"#);
        assert_eq!(serde_json::to_string(&Reply::fail("no")).unwrap(), r#"{"ok":false,"error":"no"}"#);
        let hello = Reply {
            version: Some(VERSION),
            pid: Some(7),
            terms: Some(vec![Hosted { id: "a".into(), pid: 9, exited: Some(3) }]),
            ..Reply::ok()
        };
        let text = serde_json::to_string(&hello).unwrap();
        assert_eq!(text, r#"{"ok":true,"version":1,"pid":7,"terms":[{"id":"a","pid":9,"exited":3}]}"#);
        assert_eq!(serde_json::from_str::<Reply>(&text).unwrap(), hello);
    }

    #[test]
    fn an_event_carries_bytes_or_the_end() {
        let out = Event::Out { data: encode(&[0, 27, b'[', 255, b'\n']) };
        let text = serde_json::to_string(&out).unwrap();
        assert_eq!(text, r#"{"event":"out","data":"ABtb/wo="}"#);
        let Event::Out { data } = serde_json::from_str::<Event>(&text).unwrap() else { panic!("not output") };
        assert_eq!(decode(&data), [0, 27, b'[', 255, b'\n']);
        assert_eq!(serde_json::from_str::<Event>(r#"{"event":"exit","code":-1}"#).unwrap(), Event::Exit { code: -1 });
        assert!(decode("not base64!").is_empty());
    }

    /// Gives what it holds a few bytes at a time, and fails once on the way.
    struct Halting {
        left: &'static [u8],
        failed: bool,
    }

    impl Read for Halting {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left.len() <= 6 && !self.failed {
                self.failed = true;
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = self.left.len().min(4).min(buf.len());
            buf[..n].copy_from_slice(&self.left[..n]);
            self.left = &self.left[n..];
            Ok(n)
        }
    }

    #[test]
    fn a_read_that_runs_out_of_time_loses_no_part_of_a_line() {
        let mut lines = Lines::new(Halting { left: b"first\nsecond line\nlast", failed: false });
        assert_eq!(lines.next_line().unwrap().unwrap(), b"first");
        assert_eq!(lines.next_line().unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(lines.next_line().unwrap().unwrap(), b"second line");
        assert!(lines.next_line().unwrap().is_none(), "a last line with no end is not one");
    }
}

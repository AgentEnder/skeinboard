//! Reading the JSONL sessions an agent keeps, through whatever reads files
//! for it. A plugin reads through the board, and a test reads the disk.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How much of a session's start says how it began.
const HEAD: u64 = 1024 * 1024;
/// How much of a session is read at a time when all of it is.
const CHUNK: u64 = 4 * 1024 * 1024;

/// One `.jsonl` file under a directory.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub file: String,
    /// The file's name without `.jsonl`.
    pub name: String,
    /// When the file was made, in milliseconds.
    pub born: f64,
    /// When it was last written, in milliseconds.
    pub touched: f64,
}

/// What to read of a file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reading {
    pub path: String,
    /// Where to start. A negative number counts back from the end.
    pub offset: i64,
    pub length: Option<u64>,
    /// Read on to the end of the last line begun, so no line is cut.
    pub lines: bool,
    /// Keep only the lines that hold one of these. Most of a session is tool
    /// output, so a reader that wants a few kinds of line names them.
    pub holding: Vec<String>,
}

/// Part of a file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub text: String,
    /// How long the whole file is.
    pub size: u64,
    /// Where the read began.
    pub from: u64,
    /// How many bytes it covered, whether or not their lines were kept.
    pub read: u64,
}

/// What an agent plugin reaches the machine through.
pub trait Machine: Send + Sync {
    /// Every `.jsonl` under a directory, `depth` levels down.
    fn list(&self, dir: &str, depth: usize) -> Vec<Found>;
    fn read(&self, reading: &Reading) -> Option<Part>;
    fn env(&self, _name: &str) -> Option<String> {
        None
    }
    /// What a program printed, when it ran.
    fn run(&self, _program: &str, _args: &[&str]) -> Option<String> {
        None
    }
    /// Write a file the manifest lists under `write`, or say why not.
    fn write(&self, _path: &str, _text: &str) -> Result<(), String> {
        Err("nothing here writes files".to_string())
    }
    /// `run` in an empty directory, ended after that many milliseconds.
    fn run_within(&self, _program: &str, _args: &[&str], _milliseconds: u64) -> Option<String> {
        None
    }
}

/// The machine itself, with nothing asked of the board.
pub struct Disk;

impl Machine for Disk {
    fn list(&self, dir: &str, depth: usize) -> Vec<Found> {
        walk(Path::new(dir), depth)
    }

    fn read(&self, reading: &Reading) -> Option<Part> {
        read_at(Path::new(&reading.path), reading, u64::MAX).ok()
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        if let Some(dir) = Path::new(path).parent() {
            std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
        }
        std::fs::write(path, text).map_err(|err| err.to_string())
    }
}

/// Every `.jsonl` under a directory, `depth` levels down, with when it began.
pub fn walk(dir: &Path, depth: usize) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let at = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            out.extend(walk(&at, depth - 1));
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".jsonl") else { continue };
        if !kind.is_file() {
            continue;
        }
        // A session removed mid-read is not one to resume.
        let Ok(meta) = std::fs::metadata(&at) else { continue };
        let Ok(made) = meta.created().or_else(|_| meta.modified()) else { continue };
        let ms =
            |when: std::time::SystemTime| when.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        let touched = meta.modified().map_or(0.0, ms);
        out.push(Found { file: at.to_string_lossy().into_owned(), name: stem.to_string(), born: ms(made), touched });
    }
    out
}

/// Read part of a file, at most `most` bytes before the line it ends in.
pub fn read_at(file: &Path, reading: &Reading, most: u64) -> std::io::Result<Part> {
    let mut file = std::fs::File::open(file)?;
    let size = file.metadata()?.len();
    let from = match reading.offset {
        back if back < 0 => size.saturating_sub(back.unsigned_abs()),
        on => (on as u64).min(size),
    };
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.by_ref().take(reading.length.unwrap_or(most).min(most)).read_to_end(&mut bytes)?;
    if reading.lines && !bytes.ends_with(b"\n") {
        BufReader::new(&mut file).read_until(b'\n', &mut bytes)?;
    }
    let read = bytes.len() as u64;
    let text = String::from_utf8_lossy(&bytes);
    let text = match reading.holding.as_slice() {
        [] => text.into_owned(),
        wanted => {
            let kept = text.lines().filter(|line| wanted.iter().any(|w| line.contains(w.as_str())));
            kept.flat_map(|line| [line, "\n"]).collect()
        }
    };
    Ok(Part { text, size, from, read })
}

/// The start of a session, as its parsed lines.
pub fn head(machine: &dyn Machine, file: &str) -> Vec<Value> {
    let reading = Reading { path: file.to_string(), length: Some(HEAD), ..Reading::default() };
    let Some(part) = machine.read(&reading) else { return Vec::new() };
    // The last line of the read is usually cut short, so it does not parse.
    part.text.split('\n').filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// The last `most` bytes of a session, from the first whole line in them.
pub fn tail(machine: &dyn Machine, file: &str, most: u64) -> String {
    let reading = Reading { path: file.to_string(), offset: -(most as i64), ..Reading::default() };
    let Some(part) = machine.read(&reading) else { return String::new() };
    // A read that began mid-file began mid-line.
    let from = if part.from > 0 { part.text.find('\n').map_or(part.text.len(), |at| at + 1) } else { 0 };
    part.text[from..].to_string()
}

/// Every line of a session that holds one of `holding`, oldest first.
pub fn lines(machine: &dyn Machine, file: &str, holding: &[&str], mut each: impl FnMut(&str)) {
    let mut reading = Reading {
        path: file.to_string(),
        length: Some(CHUNK),
        lines: true,
        holding: holding.iter().map(|held| held.to_string()).collect(),
        ..Reading::default()
    };
    loop {
        let Some(part) = machine.read(&reading) else { return };
        part.text.lines().for_each(&mut each);
        reading.offset += part.read as i64;
        if part.read == 0 || reading.offset as u64 >= part.size {
            return;
        }
    }
}

/// A message's content as plain text, whether it is a string or blocks.
pub fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "\"\"".to_string(),
        Some(other) => other.to_string(),
    }
}

/// Whether JavaScript would take a value for true.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Whether text is the id agents give a session.
pub fn is_id(text: &str) -> bool {
    let dashes = [8, 13, 18, 23];
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match dashes.contains(&at) {
            true => byte == b'-',
            false => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_read_a_line_at_a_time_and_only_the_lines_asked_for() {
        let tmp = std::env::temp_dir().join(format!("skbd-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("s.jsonl");
        std::fs::write(&file, "one a\ntwo b\nthree a\nfour").unwrap();
        let path = file.to_string_lossy().into_owned();

        let cut = Reading { path: path.clone(), length: Some(2), lines: true, ..Reading::default() };
        let part = read_at(&file, &cut, u64::MAX).unwrap();
        assert_eq!((part.text.as_str(), part.read, part.size), ("one a\n", 6, 24), "a read ends on a whole line");

        let mut kept = Vec::new();
        lines(&Disk, &path, &[" a", "four"], |line| kept.push(line.to_string()));
        assert_eq!(kept, ["one a", "three a", "four"]);

        assert_eq!(tail(&Disk, &path, 9), "four", "a tail begins at a whole line");
        assert_eq!(tail(&Disk, &path, 100), "one a\ntwo b\nthree a\nfour");
        assert_eq!(walk(&tmp, 0).iter().map(|found| found.name.as_str()).collect::<Vec<_>>(), ["s"]);
        std::fs::remove_dir_all(&tmp).unwrap();

        assert!(is_id("11111111-2222-4333-8444-555555555555"));
        assert!(!is_id("11111111-2222-4333-8444-55555555555g"));
    }
}

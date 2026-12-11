//! Reading the JSONL transcripts agents keep of their sessions.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

const HEAD: u64 = 256 * 1024;

/// One `.jsonl` file found by [`walk`].
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub file: PathBuf,
    /// The file's name without `.jsonl`.
    pub name: String,
    /// When the file was made, in milliseconds.
    pub born: f64,
}

/// The start of a JSONL transcript, as its parsed lines.
pub fn head(file: &Path) -> Vec<Value> {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(file).and_then(|f| f.take(HEAD).read_to_end(&mut bytes));
    if read.is_err() {
        return Vec::new();
    }
    // The last line of the read is usually cut short, so it does not parse.
    String::from_utf8_lossy(&bytes).split('\n').filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// The last `most` bytes of a transcript, from the first whole line in them.
pub fn tail(file: &Path, most: u64) -> String {
    use std::io::{Seek, SeekFrom};
    let mut bytes = Vec::new();
    let read = std::fs::File::open(file).and_then(|mut f| {
        let size = f.metadata()?.len();
        f.seek(SeekFrom::Start(size.saturating_sub(most)))?;
        f.read_to_end(&mut bytes).map(|_| size > most)
    });
    let Ok(cut) = read else { return String::new() };
    let text = String::from_utf8_lossy(&bytes);
    // A read that began mid-file began mid-line.
    let from = if cut { text.find('\n').map_or(text.len(), |at| at + 1) } else { 0 };
    text[from..].to_string()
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
        // A transcript removed mid-read is not one to resume.
        let Ok(meta) = std::fs::metadata(&at) else { continue };
        let Ok(made) = meta.created().or_else(|_| meta.modified()) else { continue };
        let born = made.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        out.push(Found { file: at, name: stem.to_string(), born });
    }
    out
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
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

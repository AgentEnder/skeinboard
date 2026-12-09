//! The board's log as a terminal shows it.
//!
//! The file keeps one entry per line, stamped in UTC, with detail lines
//! indented beneath. A terminal gets the local time of day, each line wrapped
//! to its width under the message column, and colour for what failed.

use std::sync::LazyLock;

use chrono::{DateTime, Local};
use regex::Regex;

const INDENT: usize = 20;

/// The width a log line is wrapped to when the terminal gives none.
pub const COLUMNS: usize = 100;

static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]{4}-[0-9]{2}-[0-9]{2}) ([0-9]{2}:[0-9]{2}:[0-9]{2})Z  (\S+)\s+(.*)$").expect("a valid pattern")
});
static FAILED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|\s)FAILED: ").expect("a valid pattern"));

/// Break text at spaces into lines no wider than `width`. A longer word is cut.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut size = 0;
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        while word.len() > width {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            lines.push(word.drain(..width).collect());
            size = 0;
        }
        if !line.is_empty() && size + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
            size = 0;
        }
        if !line.is_empty() {
            line.push(' ');
            size += 1;
        }
        line.extend(&word);
        size += word.len();
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn paint(on: bool, code: &str, text: &str) -> String {
    if on && !text.is_empty() { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_string() }
}

/// A UTC date and time of day as the local time of day.
fn local_time(date: &str, time: &str) -> String {
    match DateTime::parse_from_rfc3339(&format!("{date}T{time}Z")) {
        Ok(at) => at.with_timezone(&Local).format("%H:%M:%S").to_string(),
        Err(_) => "Invalid ".to_string(),
    }
}

/// One line of the log file as the lines to print.
pub fn log_lines(line: &str, columns: usize, color: bool) -> Vec<String> {
    let c = |code: &str, text: &str| paint(color, code, text);
    let width = columns.saturating_sub(INDENT + 1).max(30);
    let pad = " ".repeat(INDENT);
    let Some(entry) = ENTRY.captures(line) else {
        // A detail line is quieter, and sits under the message it belongs to.
        return wrap(line.trim(), width).iter().map(|part| format!("{pad}{}", c("2", part))).collect();
    };
    let time = local_time(&entry[1], &entry[2]);
    let kind = &entry[3];
    let failed = FAILED.is_match(&entry[4]);
    let message = FAILED.replace(&entry[4], "${1}\u{2715} ");
    let tone = if failed {
        "31"
    } else if kind == "quota" {
        "2"
    } else {
        "0"
    };
    let kind_tone = if failed {
        "31"
    } else if kind == "scan" {
        "36"
    } else if kind == "quota" {
        "2"
    } else {
        "1"
    };
    wrap(&message, width)
        .iter()
        .enumerate()
        .map(|(n, part)| {
            if n == 0 {
                format!("{}  {} {}", c("2", &time), c(kind_tone, &format!("{kind:<9}")), c(tone, part))
            } else {
                format!("{pad}{}", c(tone, part))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_wraps_at_spaces() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("", 9), [""]);
    }

    #[test]
    fn a_word_too_long_for_a_line_is_cut() {
        assert_eq!(wrap("ab abcdefgh", 4), ["ab", "abcd", "efgh"]);
    }

    #[test]
    fn an_entry_keeps_its_kind_and_marks_a_failure() {
        let line = "2026-12-02 20:41:20Z  scan      timer   FAILED: github sweep: gh said no and then kept talking for a while";
        let shown = log_lines(line, 60, false);
        let first = Regex::new(r"^\d\d:\d\d:\d\d  scan      timer \x{2715} github sweep: gh said no and$").unwrap();
        assert!(first.is_match(&shown[0]), "{}", shown[0]);
        // And wraps under its message.
        assert_eq!(shown[1..], [format!("{}then kept talking for a while", " ".repeat(20))]);
    }

    #[test]
    fn a_detail_line_sits_under_the_message_too() {
        let detail = format!("{}gh exit 1", " ".repeat(20));
        assert_eq!(log_lines(&detail, 60, false), [detail]);
    }

    #[test]
    fn colour_is_only_for_a_terminal() {
        let line = "2026-12-02 20:41:20Z  action    FAILED: x";
        assert!(log_lines(line, COLUMNS, true)[0].contains("\x1b[31m"));
        assert!(!log_lines(line, COLUMNS, false)[0].contains('\x1b'));
    }
}

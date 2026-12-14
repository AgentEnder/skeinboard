//! A task's record read as a conversation: each dated note is a message, with
//! who it is from worked out from how it begins.

use serde::Serialize;

/// How a note sent to the task's agent by another agent begins.
const FROM_PEER: &str = "Message from the agent on task ";
/// How a note the person sent from a command line or the board begins.
const FROM_YOU: &str = "Message from somebody at a command line:";
/// How the record of a question the agent asked, with its answer, begins.
pub const ASKED: &str = "Asked the person:";
/// How the record of a draft the agent showed, with the verdict, begins.
pub const SHOWED: &str = "Showed the person a draft:";

/// Who a message is from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum From {
    /// The task's own agent, noting what it found or did.
    Agent,
    /// The agent on another task.
    Peer(String),
    You,
    /// What an agent ended a turn with, read from its session: the agent as a
    /// record names it and as a person does, and the session's name when it has one.
    Reply {
        kind: String,
        title: String,
        session: Option<String>,
    },
    /// A review or a comment somebody left on the task's PR, issue or ticket, and its page.
    Feedback {
        author: String,
        kind: String,
        url: Option<String>,
    },
    /// A question the agent asked and what you answered.
    Asked,
    /// A draft the agent showed and what you decided.
    Showed,
    /// The record itself: what the task was opened with, or a section with no date.
    Record,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// When it was written. A section with no date has none.
    pub at: Option<String>,
    pub from: From,
    pub text: String,
}

fn dated(heading: &str) -> bool {
    let bytes = heading.as_bytes();
    heading.len() >= 20
        && heading.ends_with('Z')
        && bytes[4] == b'-'
        && bytes[10] == b'T'
        && bytes[..4].iter().all(u8::is_ascii_digit)
}

fn entry(heading: Option<&str>, text: &str) -> Option<Entry> {
    let text = text.trim();
    let at = heading.filter(|h| dated(h)).map(str::to_string);
    let body = |rest: &str| rest.trim().to_string();
    let (from, text) = if let Some(rest) = text.strip_prefix(FROM_PEER) {
        let (task, said) = rest.split_once(':').unwrap_or((rest, ""));
        (From::Peer(task.trim().to_string()), body(said))
    } else if let Some(rest) = text.strip_prefix(FROM_YOU) {
        (From::You, body(rest))
    } else if let Some(rest) = text.strip_prefix(ASKED) {
        (From::Asked, body(rest))
    } else if let Some(rest) = text.strip_prefix(SHOWED) {
        (From::Showed, body(rest))
    } else if at.is_some() {
        (From::Agent, text.to_string())
    } else {
        // A section headed with words keeps its heading as its first line.
        let headed = heading.map(|h| format!("{h}\n\n{text}")).unwrap_or_else(|| text.to_string());
        (From::Record, headed.trim().to_string())
    };
    (!text.is_empty()).then_some(Entry { at, from, text })
}

/// The messages in a record's body, in the order they were written.
pub fn of(body: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut heading: Option<&str> = None;
    let mut text = String::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        match line.strip_prefix("## ").filter(|_| !fenced) {
            Some(next) => {
                out.extend(entry(heading, &text));
                heading = Some(next.trim());
                text.clear();
            }
            None => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    out.extend(entry(heading, &text));
    out
}

/// When a record was last written to, by its newest dated message.
pub fn last_at(entries: &[Entry]) -> Option<&str> {
    entries.iter().filter_map(|entry| entry.at.as_deref()).max()
}

/// How the store ends the reason it gives for a draft whose checks passed.
const MARK_READY: &str = "mark it ready for review";

/// Whether everything a task waits on you for is a reminder that can keep:
/// a draft with green checks is yours to mark ready, and nothing is stuck until you do.
pub fn nudge(reasons: &[String]) -> bool {
    !reasons.is_empty() && reasons.iter().all(|reason| reason.ends_with(MARK_READY))
}

/// Where a thread sits in the inbox, lowest first: what waits on an answer
/// from you, then your move, then what you have not read, then your move that
/// is only a reminder, then the rest by lane.
pub fn rank(lane: &str, asking: bool, showing: bool, unread: bool, nudge: bool) -> u8 {
    match (asking, showing, lane, unread) {
        (true, ..) => 0,
        (_, true, ..) => 1,
        (_, _, "mine", _) if !nudge => 2,
        (_, _, "done", true) => 9,
        (_, _, "done", false) => 10,
        (.., true) => 3,
        (_, _, "mine", _) => 4,
        (_, _, "ready", _) => 5,
        (_, _, "active", _) => 6,
        (_, _, "review", _) => 7,
        _ => 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_as_who_said_what_and_when() {
        let body = "Opened from the issue.\n\n## 2026-12-09T05:31:36.025Z\n\nRebased onto main.\n\n```md\n## not a heading\n```\n\n\
                    ## 2026-12-09T06:00:00.000Z\n\nMessage from the agent on task t-b:\n\nYour base moved.\n\n\
                    ## 2026-12-09T07:00:00.000Z\n\nMessage from somebody at a command line:\n\nKeep the diff small.\n\n\
                    ## 2026-12-09T08:00:00.000Z\n\nAsked the person:\n\nQ: Which base?\nA: master\n\n\
                    ## merged t-old\n\nIts notes.\n";
        let thread = of(body);
        let read: Vec<(&From, &str)> = thread.iter().map(|e| (&e.from, e.text.as_str())).collect();
        assert_eq!(
            read,
            [
                (&From::Record, "Opened from the issue."),
                (&From::Agent, "Rebased onto main.\n\n```md\n## not a heading\n```"),
                (&From::Peer("t-b".into()), "Your base moved."),
                (&From::You, "Keep the diff small."),
                (&From::Asked, "Q: Which base?\nA: master"),
                (&From::Record, "merged t-old\n\nIts notes."),
            ]
        );
        assert_eq!(thread[0].at, None);
        assert_eq!(last_at(&thread), Some("2026-12-09T08:00:00.000Z"));
        assert!(of("").is_empty());
    }

    #[test]
    fn what_waits_on_you_comes_first() {
        let order = [
            rank("active", true, false, false, false),
            rank("review", false, true, false, false),
            rank("mine", false, false, false, false),
            rank("active", false, false, true, false),
            rank("mine", false, false, false, true),
            rank("ready", false, false, false, false),
            rank("active", false, false, false, false),
            rank("review", false, false, false, false),
            rank("todo", false, false, false, false),
            rank("done", false, false, true, false),
            rank("done", false, false, false, false),
        ];
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    }

    #[test]
    fn a_green_draft_alone_is_a_reminder() {
        let draft = "o/r#7 is a draft with green CI: mark it ready for review".to_string();
        assert!(nudge(std::slice::from_ref(&draft)));
        assert!(!nudge(&[draft, "o/r#7 review found changes needed".to_string()]));
        assert!(!nudge(&[]));
    }
}

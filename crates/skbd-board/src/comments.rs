//! The comments on a task's changes: what each says, where it points, who it
//! is for, and what became of it.
//!
//! A task's comments are one JSON file in `<store>/comments`. The board and
//! the agents' commands both change it, so every change is made under a lock.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use similar::{ChangeTag, DiffOp};
use skbd_store::model::Asker;
use skbd_store::store;

/// Which side of a comparison a line is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    #[default]
    New,
}

/// What a comment points at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Place {
    /// A file, or a folder when `folder` says so.
    pub path: String,
    #[serde(skip_serializing_if = "is_false")]
    pub folder: bool,
    pub side: Side,
    /// The first and last line, counted from 1. The whole file when there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// Where the words picked begin in the first line and end in the last, in
    /// bytes, when they are less than whole lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<(usize, usize)>,
    /// The commit that was on screen.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
    /// The name git keeps the file's text under, as it was when the comment was written.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub blob: String,
    /// The lines as they were when the comment was written.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quote: String,
}

fn is_false(on: &bool) -> bool {
    !on
}

/// Who wrote a comment or a reply.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "name")]
pub enum By {
    #[default]
    You,
    /// An agent, by the name a person knows it by.
    Agent(String),
    /// Somebody on GitHub, by their login.
    Github(String),
}

/// That a message is for an agent, and whether it has got it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Asked {
    /// The agent's place in the task's list, when one was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Why the last try to send it did not go through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Reply {
    pub id: String,
    pub by: By,
    pub at: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<Asked>,
    /// It is held for the pull request. Only a reply to a GitHub thread can be.
    #[serde(skip_serializing_if = "is_false")]
    pub in_review: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub posted_at: Option<String>,
    /// GitHub's id of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    /// The agent needs an answer from the person to go on.
    #[serde(skip_serializing_if = "is_false")]
    pub needs_you: bool,
}

impl Reply {
    /// Whether GitHub has it, posted from here or read from there.
    pub fn on_github(&self) -> bool {
        self.github.is_some() || self.posted_at.is_some()
    }
}

/// The thread a comment is on GitHub.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub url: Option<String>,
    pub outdated: bool,
    /// The pull request it is on.
    pub pr: String,
}

/// What an agent says it did about a comment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Addressed {
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub by: By,
    pub at: String,
    /// The repository its file is in, as `owner/repo`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The pull request it was written on. One written before there was any has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    pub place: Place,
    pub text: String,
    /// What the lines would be instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// A reviewing agent wrote it.
    #[serde(skip_serializing_if = "is_false")]
    pub finding: bool,
    /// The finding has to be dealt with before the pull request merges.
    #[serde(skip_serializing_if = "is_false")]
    pub blocking: bool,
    /// The agent that wrote it, so a reply finds it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<Asker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<Asked>,
    /// It is in the pending review.
    #[serde(skip_serializing_if = "is_false")]
    pub in_review: bool,
    /// What the pull request is told, when that is not the comment's own text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub posted_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<Thread>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addressed: Option<Addressed>,
    /// The commits made for it, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
}

impl Comment {
    pub fn resolved(&self) -> bool {
        self.resolved_at.is_some()
    }

    /// When something was last said in it.
    pub fn last_at(&self) -> &str {
        self.replies.last().map_or(&self.at, |reply| &reply.at)
    }

    /// Whether something somebody else said in it has not been read.
    pub fn unread(&self) -> bool {
        let (by, at) = self.replies.last().map_or((&self.by, &self.at), |reply| (&reply.by, &reply.at));
        *by != By::You && self.seen_at.as_ref().is_none_or(|seen| seen < at)
    }

    /// Whether an agent waits on an answer here before it can go on.
    pub fn needs_you(&self) -> bool {
        !self.resolved() && self.replies.last().is_some_and(|reply| reply.needs_you)
    }

    /// Whether GitHub has the comment itself.
    pub fn on_github(&self) -> bool {
        self.thread.is_some() || self.posted_at.is_some()
    }

    /// Whether anything in it still has to reach an agent.
    pub fn waits_to_send(&self) -> bool {
        let waits = |asked: &Option<Asked>| asked.as_ref().is_some_and(|asked| asked.sent_at.is_none());
        waits(&self.asked) || self.replies.iter().any(|reply| waits(&reply.asked))
    }

    /// Whether it, or a reply in it, goes out with the pending review.
    pub fn pending(&self) -> bool {
        self.goes_out() || self.replies.iter().any(|reply| reply.in_review && reply.posted_at.is_none())
    }

    /// Whether the comment itself goes out with the pending review.
    pub fn goes_out(&self) -> bool {
        self.in_review && self.posted_at.is_none()
    }

    /// What the pull request is told.
    pub fn posted_text(&self) -> String {
        let text = self.review_text.as_deref().unwrap_or(&self.text).trim();
        match &self.suggestion {
            Some(new) => {
                // The fence is longer than any run of backticks in the code it holds.
                let longest = new.split(|c| c != '`').map(str::len).max().unwrap_or(0);
                let fence = "`".repeat(longest.max(2) + 1);
                let end = if new.is_empty() || new.ends_with('\n') { "" } else { "\n" };
                format!("{text}\n\n{fence}suggestion\n{new}{end}{fence}").trim().to_string()
            }
            None => text.to_string(),
        }
    }
}

/// Every comment on one task, and how its review pane was left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Book {
    pub task: String,
    /// How many ids have been given out.
    pub given: u32,
    /// Nothing is sent to an agent while this is on.
    #[serde(skip_serializing_if = "is_false")]
    pub agent_off: bool,
    pub comments: Vec<Comment>,
    /// The pending review's own text.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// Every commit made for a comment, those that undo one included.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    /// The title and body an agent wrote for a pull request that is not open yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    /// The hunks the person has read, for each subject and file, by their marks.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// What the review pane comes back to when it is opened again.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub pane: Value,
}

/// The text of a pull request that is not open yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proposal {
    pub title: String,
    pub body: String,
    pub at: String,
}

impl Book {
    /// The next id, which is never given out twice.
    pub fn next_id(&mut self) -> String {
        self.given += 1;
        format!("c{}", self.given)
    }

    pub fn find(&self, id: &str) -> Option<&Comment> {
        self.comments.iter().find(|comment| comment.id == id)
    }

    /// A comment by its id, or by the id of a reply in it.
    pub fn find_mut(&mut self, id: &str) -> Option<&mut Comment> {
        self.comments.iter_mut().find(|comment| comment.id == id || comment.replies.iter().any(|reply| reply.id == id))
    }

    /// The comments that go out with the pending review, or hold a reply that does.
    pub fn pending(&self) -> impl Iterator<Item = &Comment> {
        self.comments.iter().filter(|comment| comment.pending())
    }
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("comments")
}

fn file_of(store_dir: &Path, task: &str) -> PathBuf {
    dir(store_dir).join(format!("{task}.json"))
}

/// A task's comments. A task nobody commented on has an empty book, and a file that
/// cannot be read is an error, so nothing writes over it.
pub fn read(store_dir: &Path, task: &str) -> Result<Book> {
    let file = file_of(store_dir, task);
    match std::fs::read_to_string(&file) {
        Ok(text) => {
            serde_json::from_str(&text).with_context(|| format!("{} does not read as comments", file.display()))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(Book { task: task.to_string(), ..Book::default() })
        }
        Err(err) => Err(err).with_context(|| format!("cannot read {}", file.display())),
    }
}

/// Hold a named lock of a task's comments until the file returned is dropped.
pub fn lock(store_dir: &Path, task: &str, what: &str) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir(store_dir))?;
    let file = std::fs::File::create(dir(store_dir).join(format!("{task}.{what}")))?;
    file.lock()?;
    Ok(file)
}

/// Change a task's comments. Nobody else's change is lost, and a change that
/// changes nothing writes nothing.
pub fn change<T>(store_dir: &Path, task: &str, with: impl FnOnce(&mut Book) -> Result<T>) -> Result<T> {
    let _held = lock(store_dir, task, "lock")?;
    let mut book = read(store_dir, task)?;
    let had = book.clone();
    let made = with(&mut book)?;
    if book != had {
        let file = file_of(store_dir, task);
        // Written beside and moved into place, so a reader never sees half a file.
        let part = file.with_extension("part");
        std::fs::write(&part, serde_json::to_string_pretty(&book)?)?;
        std::fs::rename(&part, &file)?;
    }
    Ok(made)
}

/// Move every comment on one task to another, and what was read of its changes.
///
/// `ahead` is how many agents the task that takes them had, because a comment
/// names the agent it is for by place and the ones that come along go after those.
pub fn hand_over(store_dir: &Path, from: &str, to: &str, ahead: usize) -> Result<()> {
    let theirs = read(store_dir, from)?;
    if theirs == (Book { task: theirs.task.clone(), ..Book::default() }) {
        return Ok(());
    }
    change(store_dir, to, |book| {
        let after = |asked: &mut Option<Asked>| {
            if let Some(who) = asked.as_mut().and_then(|asked| asked.who.as_mut()) {
                *who += ahead;
            }
        };
        for mut comment in theirs.comments {
            comment.id = book.next_id();
            after(&mut comment.asked);
            for reply in &mut comment.replies {
                reply.id = book.next_id();
                after(&mut reply.asked);
            }
            book.comments.push(comment);
        }
        if !theirs.summary.is_empty() {
            book.summary = format!("{}\n\n{}", book.summary, theirs.summary).trim().to_string();
        }
        book.commits.extend(theirs.commits);
        book.proposal = book.proposal.take().or(theirs.proposal);
        for (subject, files) in theirs.read {
            for (file, marks) in files {
                book.read.entry(subject.clone()).or_default().entry(file).or_default().extend(marks);
            }
        }
        Ok(())
    })?;
    // The ids stay given out, so an old one never names another comment.
    change(store_dir, from, |book| {
        *book = Book { task: std::mem::take(&mut book.task), given: book.given, ..Book::default() };
        Ok(())
    })
}

/// The time now, for something said just now.
pub fn now() -> String {
    store::now()
}

/// Where a comment's lines are in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// The lines are there as they were, perhaps further up or down.
    Same { lines: (usize, usize) },
    /// The lines changed, and these stand where they were.
    Changed { lines: (usize, usize) },
    /// Nothing is left of the lines.
    Gone,
    /// It is on the whole file.
    File,
}

/// Find a comment's lines in `now`. `then` is the file as it was when the
/// comment was written, when git still has it.
pub fn locate(place: &Place, then: Option<&str>, now: &str) -> Spot {
    let Some((first, last)) = place.lines else { return Spot::File };
    if then == Some(now) {
        return Spot::Same { lines: (first, last) };
    }
    match then {
        Some(then) => moved(then, now, (first, last)),
        None => quoted(&place.quote, now, first),
    }
}

/// Follow lines from one text to another through what differs between them.
fn moved(then: &str, now: &str, (first, last): (usize, usize)) -> Spot {
    let (old, new): (Vec<&str>, Vec<&str>) = (then.lines().collect(), now.lines().collect());
    // The lines above and below that both share are most of the file, and are matched for free.
    let diff = similar::capture_diff_slices(similar::Algorithm::Myers, &old, &new);
    let wanted = first.saturating_sub(1)..last;
    let mut at: Option<(usize, usize)> = None;
    let mut same = true;
    let mut take = |from: usize, to: usize| {
        at = Some(at.map_or((from, to), |(start, end)| (start.min(from), end.max(to))));
    };
    for op in &diff {
        let (had, has) = (op.old_range(), op.new_range());
        match op {
            DiffOp::Equal { .. } => {
                let (start, end) = (had.start.max(wanted.start), had.end.min(wanted.end));
                if start < end {
                    let shift = |line: usize| has.start + (line - had.start);
                    take(shift(start), shift(end));
                }
            }
            DiffOp::Insert { .. } => {
                // Lines put between two of the comment's own are part of it now.
                if had.start > wanted.start && had.start < wanted.end {
                    same = false;
                    take(has.start, has.end);
                }
            }
            DiffOp::Delete { .. } | DiffOp::Replace { .. } => {
                if had.start < wanted.end && wanted.start < had.end {
                    same = false;
                    if op.tag() != similar::DiffTag::Delete {
                        // One changed line among several is matched by where it stands.
                        let (start, end) = if had.len() == has.len() {
                            let (from, to) = (had.start.max(wanted.start), had.end.min(wanted.end));
                            (has.start + (from - had.start), has.start + (to - had.start))
                        } else {
                            (has.start, has.end)
                        };
                        take(start, end);
                    }
                }
            }
        }
    }
    match at {
        Some((start, end)) if same => Spot::Same { lines: (start + 1, end) },
        Some((start, end)) => Spot::Changed { lines: (start + 1, end) },
        None => Spot::Gone,
    }
}

/// Find the quoted lines nearest to where they were.
fn quoted(quote: &str, now: &str, first: usize) -> Spot {
    let (want, lines): (Vec<&str>, Vec<&str>) = (quote.lines().collect(), now.lines().collect());
    if want.is_empty() || want.len() > lines.len() {
        return Spot::Gone;
    }
    (0..=lines.len() - want.len())
        .filter(|at| lines[*at..*at + want.len()] == want[..])
        .min_by_key(|at| (at + 1).abs_diff(first))
        .map_or(Spot::Gone, |at| Spot::Same { lines: (at + 1, at + want.len()) })
}

/// Some lines of a text, counted from 1.
pub fn lines_of(text: &str, (first, last): (usize, usize)) -> String {
    let count = (last + 1).saturating_sub(first);
    text.lines().skip(first.saturating_sub(1)).take(count).collect::<Vec<_>>().join("\n")
}

/// A text with some of its lines replaced. The file's own line endings are kept.
pub fn with_lines(text: &str, (first, last): (usize, usize), new: &str) -> String {
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let had: Vec<&str> = text.split_inclusive('\n').collect();
    let (from, to) = (first.saturating_sub(1).min(had.len()), last.min(had.len()));
    let mut out: String = had[..from].concat();
    for line in new.lines() {
        out.push_str(line);
        out.push_str(ending);
    }
    out.push_str(&had[to.max(from)..].concat());
    // A last line with no newline stays without one.
    if to >= had.len() && !text.ends_with('\n') && !new.is_empty() {
        out.truncate(out.len() - ending.len());
    }
    out
}

/// The lines between an old text and a new one, each marked as kept, taken out or put in.
pub fn between(then: &str, now: &str) -> Vec<(ChangeTag, String)> {
    similar::TextDiff::from_lines(then, now)
        .iter_all_changes()
        .map(|change| (change.tag(), change.value().trim_end_matches(['\r', '\n']).to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(lines: (usize, usize), text: &str) -> Place {
        Place { path: "a.rs".into(), lines: Some(lines), quote: lines_of(text, lines), ..Place::default() }
    }

    const THEN: &str = "one\ntwo\nthree\nfour\nfive\n";

    #[test]
    fn a_comment_moves_with_its_lines() {
        let place = on((2, 3), THEN);
        assert_eq!(locate(&place, Some(THEN), THEN), Spot::Same { lines: (2, 3) });
        assert_eq!(locate(&place, Some(THEN), "zero\none\ntwo\nthree\nfour\n"), Spot::Same { lines: (3, 4) });
        assert_eq!(locate(&place, Some(THEN), "two\nthree\nfour\nfive\n"), Spot::Same { lines: (1, 2) });
        assert_eq!(locate(&Place { lines: None, ..place }, Some(THEN), "x"), Spot::File);
    }

    #[test]
    fn a_comment_whose_lines_changed_stays_on_what_stands_there() {
        let place = on((2, 3), THEN);
        assert_eq!(locate(&place, Some(THEN), "one\ntwo\n3\nfour\nfive\n"), Spot::Changed { lines: (2, 3) });
        assert_eq!(locate(&place, Some(THEN), "one\ntwo\nnew\nthree\nfour\n"), Spot::Changed { lines: (2, 4) });
        assert_eq!(locate(&place, Some(THEN), "one\ntwo\nfour\nfive\n"), Spot::Changed { lines: (2, 2) });
        assert_eq!(locate(&place, Some(THEN), "one\nnew\nfour\nfive\n"), Spot::Changed { lines: (2, 2) });
        // A change beside it is not a change to it.
        assert_eq!(locate(&place, Some(THEN), "ONE\ntwo\nthree\nFOUR\nfive\n"), Spot::Same { lines: (2, 3) });
    }

    #[test]
    fn a_comment_whose_lines_were_deleted_has_no_lines() {
        assert_eq!(locate(&on((2, 3), THEN), Some(THEN), "one\nfour\nfive\n"), Spot::Gone);
        assert_eq!(locate(&on((1, 5), THEN), Some(THEN), ""), Spot::Gone);
    }

    #[test]
    fn a_comment_whose_file_git_forgot_is_found_by_its_quote() {
        let place = on((4, 4), THEN);
        assert_eq!(locate(&place, None, "four\nx\nx\nfour\nx\n"), Spot::Same { lines: (4, 4) });
        assert_eq!(locate(&place, None, "nothing\n"), Spot::Gone);
    }

    #[test]
    fn an_edit_replaces_its_lines_and_keeps_the_files_endings() {
        assert_eq!(with_lines(THEN, (2, 3), "2\n2b\n3"), "one\n2\n2b\n3\nfour\nfive\n");
        assert_eq!(with_lines(THEN, (2, 3), ""), "one\nfour\nfive\n");
        assert_eq!(with_lines("a\r\nb\r\n", (2, 2), "c"), "a\r\nc\r\n");
        assert_eq!(with_lines("a\nb", (2, 2), "c"), "a\nc");
        assert_eq!(with_lines("a\nb", (1, 1), "c"), "c\nb");
    }

    #[test]
    fn changes_made_at_once_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for n in 0..8 {
                let dir = dir.path();
                scope.spawn(move || {
                    change(dir, "t-1", |book| {
                        let id = book.next_id();
                        book.comments.push(Comment { id, text: format!("{n}"), ..Comment::default() });
                        Ok(())
                    })
                    .unwrap();
                });
            }
        });
        let book = read(dir.path(), "t-1").unwrap();
        let mut ids: Vec<&str> = book.comments.iter().map(|comment| comment.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"]);
    }

    #[test]
    fn a_file_that_does_not_read_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(super::dir(dir.path())).unwrap();
        std::fs::write(file_of(dir.path(), "t-1"), "{ half").unwrap();
        assert!(change(dir.path(), "t-1", |book| Ok(book.next_id())).is_err());
        assert_eq!(std::fs::read_to_string(file_of(dir.path(), "t-1")).unwrap(), "{ half");
    }

    #[test]
    fn a_suggestion_is_posted_in_a_fence_its_code_cannot_close() {
        let said = Comment { text: "Try this.".into(), suggestion: Some("let a = 1;".into()), ..Comment::default() };
        assert_eq!(said.posted_text(), "Try this.\n\n```suggestion\nlet a = 1;\n```");
        let said = Comment { suggestion: Some("```js\n```\n".into()), ..Comment::default() };
        assert_eq!(said.posted_text(), "````suggestion\n```js\n```\n````");
    }

    #[test]
    fn a_reply_from_an_agent_is_unread_until_it_is_seen() {
        let mut said = Comment { at: "2026-01-01".into(), ..Comment::default() };
        assert!(!said.unread(), "your own comment is read");
        let by = By::Agent("Claude Code".into());
        said.replies.push(Reply { at: "2026-01-02".into(), by, needs_you: true, ..Reply::default() });
        assert!(said.unread() && said.needs_you());
        said.seen_at = Some("2026-01-03".into());
        assert!(!said.unread() && said.needs_you(), "reading a question does not answer it");
        said.replies.push(Reply { at: "2026-01-04".into(), ..Reply::default() });
        assert!(!said.needs_you());
    }
}

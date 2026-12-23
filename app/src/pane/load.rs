//! What the review pane reads from git and the store. All of it runs off the UI thread.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::component::diff::DiffFile;
use skbd_ops::changes::{self, Subject};
use skbd_ops::comments::{self, Book, Comment, Side, Spot};
use skbd_ops::posting::{Files, is_on};
use skbd_ops::{Ops, said, thread};
use skbd_worktrees::changes::{Change, Changed, Span, Standing, Version};

use super::mention::Names;
use crate::cli::{self, Done};

/// A file with more text than this is not shown whole.
const MOST_TEXT: usize = 4 * 1024 * 1024;

/// What to read. What is not picked yet is decided by the reading.
#[derive(Clone, Debug, Default)]
pub struct Want {
    /// How often something was marked as read, so a reading from before the last time is told apart.
    pub marked: usize,
    /// The changes of the reading before, which stand while no file has changed.
    pub had: Option<Arc<Changes>>,
    pub task: String,
    pub subject: Option<String>,
    pub version: Option<Version>,
}

/// The runs of changed lines in every file, and what they were read from.
#[derive(Debug)]
pub struct Changes {
    base: String,
    files: Vec<Changed>,
    pub by_path: HashMap<String, Vec<Change>>,
}

/// One comparison, and where each comment is in it.
pub struct Look {
    pub span: Arc<Span>,
    pub files: Vec<Changed>,
    pub changes: Arc<Changes>,
    /// For each comment of this subject, the path it shows under and its place there.
    pub spots: HashMap<String, (String, Spot)>,
    /// What the words of a comment can name.
    pub names: Arc<Names>,
}

pub struct Reading {
    pub subjects: Vec<Subject>,
    pub at: usize,
    pub version: Version,
    pub standing: Standing,
    pub look: Option<Look>,
    /// Why there is nothing to look at.
    pub problem: Option<String>,
    pub book: Book,
    /// When a sweep last read GitHub.
    pub swept: Option<SystemTime>,
}

impl Reading {
    pub fn subject(&self) -> &Subject {
        &self.subjects[self.at]
    }

    /// The comments on what is being read, in the order they were made.
    pub fn comments(&self) -> impl Iterator<Item = &Comment> {
        self.book.comments.iter().filter(|comment| is_on(self.subject(), comment))
    }

    pub fn files(&self) -> &[Changed] {
        self.look.as_ref().map_or(&[], |look| &look.files)
    }

    pub fn file(&self, path: &str) -> Option<&Changed> {
        self.files().iter().find(|file| file.path == path)
    }
}

pub fn read(want: &Want) -> Done<Reading> {
    cli::run(|ops| {
        let front = ops.must_read(Some(&want.task))?.front;
        let subjects = changes::subjects(&front, &want.task)?;
        if subjects.is_empty() {
            return Err(anyhow::anyhow!("{} has no open pull request and no worktree to read", want.task).into());
        }
        let is = |subject: &Subject| Some(subject.key()) == want.subject;
        // The pull request a worktree has just been given takes the place of its repository.
        let grew = |subject: &Subject| want.subject.as_deref() == Some(subject.repo.as_str());
        let at = subjects.iter().position(is).or_else(|| subjects.iter().position(grew)).unwrap_or(0);
        let subject = &subjects[at];
        let standing = subject.place.standing();
        let version = want.version.unwrap_or_else(|| match &standing {
            Ok(standing) => subject.opens_on(standing),
            Err(_) => subject.read_version(),
        });
        let book = comments::read(&ops.store.dir, &want.task)?;
        let (look, problem) = match look(subject, version, &book, want.had.as_ref()) {
            Ok(look) => (Some(look), None),
            Err(err) => (None, Some(err.to_string())),
        };
        let swept = std::fs::metadata(ops.store.dir.join("cache/rate.json")).and_then(|meta| meta.modified()).ok();
        let standing = standing.unwrap_or_default();
        Ok(Reading { at, version, standing, look, problem, book, swept, subjects })
    })
}

fn look(subject: &Subject, version: Version, book: &Book, had: Option<&Arc<Changes>>) -> skbd_ops::Result<Look> {
    let span = subject.span(version)?;
    let files = span.files()?;
    let within = Files::new(&span, &files);
    let spots =
        book.comments.iter().filter(|comment| is_on(subject, comment) && !comment.place.folder).map(|comment| {
            let place = &comment.place;
            let path = within.file(place).map_or(&place.path, |file| &file.path).clone();
            (comment.id.clone(), (path, within.spot(place)))
        });
    let spots = spots.collect();
    let place = &subject.place;
    let roots = place.worktree.iter().chain([&place.checkout]).cloned().collect();
    let names = Arc::new(Names::new(roots, span.paths()?, &files));
    let stands = had.filter(|had| had.base == span.base && had.files == files).cloned();
    let changes = match stands {
        Some(changes) => changes,
        None => {
            let by_path = span.changes(&files)?;
            Arc::new(Changes { base: span.base.clone(), files: files.clone(), by_path })
        }
    };
    Ok(Look { spots, names, changes, span: Arc::new(span), files })
}

/// Bring what GitHub has up to date here: the pull request's commits and its threads.
pub fn refresh(ops: &Ops, subject: &Subject) -> skbd_ops::Result<()> {
    if subject.pr.is_none() {
        return Ok(());
    }
    subject.fetch_if_stale()?;
    skbd_ops::posting::sync(ops, subject)
}

/// One file as the source pane shows it.
pub struct Page {
    pub path: String,
    /// The stamp of the change it was read from. Empty for a file nobody changed.
    pub stamp: String,
    /// The file, or why it cannot be shown.
    pub file: Result<DiffFile, &'static str>,
    /// The whole text on each side.
    pub old: Arc<str>,
    pub new: Arc<str>,
}

impl Page {
    pub fn text(&self, side: Side) -> &str {
        match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        }
    }
}

pub fn page(span: &Span, changed: Option<&Changed>, path: &str) -> Done<Page> {
    cli::guarded(|| {
        let stamp = changed.map(|file| file.stamp.clone()).unwrap_or_default();
        let blank =
            |why| Page { path: path.to_string(), stamp: stamp.clone(), file: Err(why), old: "".into(), new: "".into() };
        if changed.is_some_and(|file| file.binary) {
            return Ok(blank("a binary file"));
        }
        let was = changed.and_then(|file| file.old_path.as_deref()).unwrap_or(path);
        let new = span.text(path);
        let old = changed.and_then(|_| span.base_text(was));
        if new.is_none() && old.is_none() {
            return Ok(blank("this version does not have the file"));
        }
        let parsed = match changed {
            Some(file) => {
                let patch = span.patch(file).map_err(|err| cli::Failure::from(err.to_string()))?;
                let parsed = DiffFile::parse(&patch).map_err(|err| cli::Failure::from(err.to_string()))?;
                // A file that was only renamed has no changed lines, and is shown whole.
                let only_renamed = |parsed: &DiffFile| {
                    file.old_path.is_some()
                        && parsed.additions() + parsed.deletions() == 0
                        && !parsed.extended_headers().iter().any(|header| header.contains(" mode "))
                };
                parsed.into_iter().next().filter(|parsed| parsed.has_changes() && !only_renamed(parsed))
            }
            None => None,
        };
        let whole = new.as_deref().unwrap_or_default();
        let file = match parsed {
            Some(file) => file,
            None if whole.len() > MOST_TEXT => return Ok(blank("a file too large to show")),
            None => DiffFile::unchanged(path.to_string(), whole),
        };
        // A renamed or copied file is told by its new name.
        let old = old.unwrap_or_default();
        Ok(Page { path: path.to_string(), stamp, file: Ok(file), old: old.into(), new: whole.into() })
    })
}

/// What was said on the task outside any comment, oldest first.
pub fn general(task: &str, whole: bool) -> Vec<thread::Entry> {
    let store = skbd_ops::Store::at(cli::store_dir());
    let spoken = if whole { said::of(&store, task) } else { said::last_read(&store.dir, task) };
    let mut entries: Vec<thread::Entry> = spoken.into_iter().map(crate::inbox::entry_of).collect();
    let body = store.read(task).map(|record| record.body).unwrap_or_default();
    entries.extend(thread::of(&body).into_iter().filter(|entry| entry.at.is_some()));
    entries.sort_by(|a, b| a.at.cmp(&b.at));
    entries
}

/// Where a line went when a text changed. A line that is gone lands on the one that follows it.
pub fn moved(then: &str, now: &str, line: usize) -> usize {
    use similar::ChangeTag;
    let (mut old, mut new) = (0, 0);
    for (tag, _) in comments::between(then, now) {
        match tag {
            ChangeTag::Equal => (old, new) = (old + 1, new + 1),
            ChangeTag::Delete => old += 1,
            ChangeTag::Insert => new += 1,
        }
        if old >= line {
            return if tag == ChangeTag::Delete { new + 1 } else { new };
        }
    }
    line
}

/// The line to put at the top so that `line` shows a little below it. Lines
/// of the other side between the two take up room as well, and a long run of
/// them would push `line` off the screen.
pub fn lead(page: &Page, side: Side, line: usize) -> usize {
    use similar::ChangeTag;
    const ABOVE: usize = 3;
    let other = if side == Side::New { ChangeTag::Delete } else { ChangeTag::Insert };
    let (mut at, mut rows) = (0, Vec::new());
    for (row, (tag, _)) in comments::between(&page.old, &page.new).into_iter().enumerate() {
        if tag == other {
            continue;
        }
        at += 1;
        if at + ABOVE >= line {
            rows.push((at, row));
        }
        if at >= line {
            break;
        }
    }
    let last = rows.last().map_or(0, |(_, row)| *row);
    rows.iter().find(|(_, row)| row + ABOVE >= last).map_or(line, |(at, _)| *at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_above_are_left_out_when_removed_ones_would_fill_the_screen() {
        let page = |old: &str, new: &str| Page {
            path: "a".into(),
            stamp: String::new(),
            file: Err(""),
            old: old.into(),
            new: new.into(),
        };
        let same = "1\n2\n3\n4\n5\n6\n";
        assert_eq!(lead(&page(same, same), Side::New, 5), 2);
        assert_eq!(lead(&page(same, same), Side::New, 1), 1);
        let long: String = (0..80).map(|at| format!("gone {at}\n")).collect();
        let cut = page(&format!("1\n2\n3\n{long}4\n"), "1\n2\n3\nnew\n4\n");
        assert_eq!(lead(&cut, Side::New, 4), 4);
        assert_eq!(lead(&cut, Side::Old, 4), 1);
    }

    #[test]
    fn a_line_is_found_again_after_an_edit_above_it() {
        assert_eq!(moved("a\nb\nc\nd\n", "a\nnew\nb\nc\nd\n", 3), 4);
        assert_eq!(moved("a\nb\nc\nd\n", "a\nc\nd\n", 3), 2);
        assert_eq!(moved("a\nb\nc\nd\n", "a\nc\nd\n", 2), 2);
        assert_eq!(moved("a\n", "a\n", 9), 9);
    }
}

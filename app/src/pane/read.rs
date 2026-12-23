//! What the person has read: a hunk, a file or a whole folder.
//!
//! A hunk is known by its changed lines. One that a later commit alters is a
//! hunk nobody has read, and one that only moved is still read.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use gpui::assets::IconName;
use gpui::component::diff::{DiffDecoration, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide};
use gpui::{AnyElement, Context, SharedString, prelude::*, px};
use skbd_ops::comments::{self, Book};
use skbd_worktrees::changes::Change;

use super::ReviewPane;
use super::load::Reading;
use crate::cli;
use crate::overlay::tip;
use crate::theme::{CLEAR, mix};

/// The marks of the hunks to change, by file.
type Which = BTreeMap<String, BTreeSet<String>>;

impl Reading {
    /// What a book files the marks under. Those made before a pull request was
    /// opened are under its repository.
    fn shelves(&self) -> [String; 2] {
        [self.subject().key(), self.subject().repo.clone()]
    }

    fn changes(&self, path: &str) -> &[Change] {
        self.look.as_ref().and_then(|look| look.changes.by_path.get(path)).map_or(&[], Vec::as_slice)
    }

    fn has_read(&self, path: &str, change: &Change) -> bool {
        let on = |shelf| self.book.read.get(shelf)?.get(path);
        self.shelves().iter().filter_map(on).any(|marks| marks.contains(&change.mark))
    }

    pub fn file_is_read(&self, path: &str) -> bool {
        let changes = self.changes(path);
        !changes.is_empty() && changes.iter().all(|change| self.has_read(path, change))
    }

    /// The files with no hunk left to read.
    pub fn read_files(&self) -> HashSet<String> {
        self.files().iter().map(|file| &file.path).filter(|path| self.file_is_read(path)).cloned().collect()
    }
}

fn set(book: &mut Book, shelves: &[String; 2], which: &Which, on: bool) {
    if on {
        let shelf = book.read.entry(shelves[0].clone()).or_default();
        for (path, marks) in which {
            shelf.entry(path.clone()).or_default().extend(marks.iter().cloned());
        }
        return;
    }
    for shelf in shelves {
        let Some(files) = book.read.get_mut(shelf) else { continue };
        for (path, marks) in which {
            if let Some(had) = files.get_mut(path) {
                had.retain(|mark| !marks.contains(mark));
            }
        }
        files.retain(|_, marks| !marks.is_empty());
    }
    book.read.retain(|_, files| !files.is_empty());
}

impl ReviewPane {
    /// Mark a file, or every changed file in a folder.
    pub(super) fn mark_read(&mut self, path: &str, on: bool, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let under = format!("{path}/");
        let files = reading.files().iter().map(|file| &file.path);
        let which = files
            .filter(|file| *file == path || file.starts_with(&under))
            .map(|file| (file.clone(), reading.changes(file).iter().map(|change| change.mark.clone()).collect()))
            .collect();
        self.keep_read(which, on, cx);
    }

    /// Mark the file on screen, or take its mark off.
    pub(super) fn turn_read(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.here.path.clone() else { return };
        let read = self.read.contains(&path);
        self.mark_read(&path, !read, cx);
    }

    /// The tree and the source show it at once, and a reading under way that does not know of it is dropped.
    fn keep_read(&mut self, which: Which, on: bool, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else { return };
        let shelves = reading.shelves();
        set(&mut reading.book, &shelves, &which, on);
        self.marked += 1;
        let kept = comments::change(&cli::store_dir(), &self.task, |book| {
            set(book, &shelves, &which, on);
            Ok(())
        });
        if let Err(err) = kept {
            self.failure = Some(format!("{err:#}"));
        }
        self.lay_tree();
        cx.notify();
    }

    #[cfg(feature = "pictures")]
    pub(super) fn read_first_hunk(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(reading)) = (self.here.path.clone(), &self.reading) else { return };
        let marks = reading.changes(&path).iter().take(1).map(|change| change.mark.clone()).collect();
        self.keep_read(Which::from([(path, marks)]), true, cx);
    }

    /// The box that marks something read, or takes the mark off.
    pub(super) fn read_box(&self, name: &str, what: &str, key: &str, read: bool) -> gpui::base::Button {
        let icon = if read { IconName::SquareCheck } else { IconName::Square };
        let about = format!("mark {what} as {}{key}", if read { "unread" } else { "read" });
        self.sign(name, icon).tooltip(tip(about))
    }

    /// A place for a tick on every line of each hunk, and a veil over the hunks that are read.
    pub(super) fn hunk_marks(&self, path: &str, name: &SharedString) -> (Vec<DiffGutterMarker>, Vec<DiffDecoration>) {
        let (mut ticks, mut veils) = (Vec::new(), Vec::new());
        let Some(reading) = &self.reading else { return (ticks, veils) };
        for change in reading.changes(path) {
            let read = reading.has_read(path, change);
            let sides = [(DiffSide::Original, change.old), (DiffSide::Modified, change.new)];
            for (side, (first, last)) in sides.into_iter().filter_map(|(side, lines)| Some((side, lines?))) {
                for line in first..=last {
                    ticks.push(DiffGutterMarker::new(ticks.len(), DiffLinePosition::new(name.clone(), side, line)));
                }
                if read {
                    let range = DiffLineRange::new(name.clone(), side, first, last);
                    veils.push(DiffDecoration::new(range).with_background(mix(self.palette.bg, CLEAR, 0.6)));
                }
            }
        }
        (ticks, veils)
    }

    /// The tick on a line of a hunk, which marks the whole hunk. A hunk that is
    /// read keeps the one on its first line. The rest show under the pointer.
    pub(super) fn hunk_tick(&self, at: &DiffLinePosition, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (path, reading) = (self.here.path.clone()?, self.reading.as_ref()?);
        let old = at.side() == DiffSide::Original;
        let on = |change: &&Change| {
            let lines = if old { change.old } else { change.new };
            lines.is_some_and(|(first, last)| (first..=last).contains(&at.line()))
        };
        let nth = reading.changes(&path).iter().position(|change| on(&change))?;
        let change = &reading.changes(&path)[nth];
        let (read, mark) = (reading.has_read(&path, change), change.mark.clone());
        let top = if old { change.old } else { change.new.filter(|_| change.old.is_none()) };
        let leads = top.is_some_and(|(first, _)| first == at.line());
        let press = cx.listener(move |pane, _, _, cx| {
            let which = Which::from([(path.clone(), BTreeSet::from([mark.clone()]))]);
            pane.keep_read(which, !read, cx);
        });
        let p = self.palette;
        let name = match (leads, old) {
            (true, _) => format!("pane-hunk-{nth}"),
            (_, true) => format!("pane-hunk-{nth}-old-{}", at.line()),
            (_, false) => format!("pane-hunk-{nth}-new-{}", at.line()),
        };
        let selector = name.clone();
        Some(
            crate::kit::button(SharedString::from(name))
                .debug_selector(move || selector.clone())
                .size_full()
                .flex()
                .items_center()
                // Clear of the plus or minus that follows.
                .pl(px(2.))
                .cursor_pointer()
                .text_color(p.ink_faint)
                .when(!(read && leads), |tick| tick.opacity(0.).group_hover("diff-line", |tick| tick.opacity(1.)))
                .hover(|tick| tick.text_color(p.ink))
                .tooltip(tip(format!("mark hunk as {}", if read { "unread" } else { "read" })))
                .child(crate::kit::sign(IconName::Check, 11.))
                .on_click(press)
                .into_any_element(),
        )
    }
}

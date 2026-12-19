//! A draft put in front of the person for a read: the text, where each of
//! their notes points, the edits they suggest, and whether they approved it.
//!
//! A preview is one JSON file in `<store>/previews`. `skbd preview` writes it
//! and waits. The board shows it, and writes the verdict and the notes into the
//! same file. A file that goes away while the command waits was discarded.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use skbd_store::store;

use crate::{Ops, Result};

/// The verdicts a board can give.
pub const VERDICTS: &[&str] = &["approved", "changes", "rejected"];

/// One note on a draft. With no lines it is about the whole draft.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// The first and last line it points at, counted from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// The words selected, when they are less than whole lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    pub text: String,
}

/// An edit the person made to the draft, as the lines it changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    /// The first and last line of the draft it replaces, counted from 1.
    pub lines: (usize, usize),
    /// Those lines as the draft has them.
    pub old: String,
    /// What the person would have there. Empty when the lines are to go.
    pub new: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preview {
    pub id: String,
    /// The task of the agent that asked, when it runs in one of the board's agents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The built-in terminal that agent runs in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    /// The agent that asked, which the decision is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<skbd_store::model::Asker>,
    pub title: String,
    /// The draft's file name, which the notes are reported against.
    pub file: String,
    /// Where the draft is on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// What approving lets the agent do, in the agent's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_accept: Option<String>,
    pub text: String,
    pub asked_at: String,
    /// One of [`VERDICTS`], once the person has decided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    pub notes: Vec<Note>,
    pub edits: Vec<Edit>,
    /// The draft with every edit made, when there are edits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested: Option<String>,
}

/// What the person made of a draft.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub notes: Vec<Note>,
    pub edits: Vec<Edit>,
    pub suggested: Option<String>,
}

/// What a wait for a verdict ended with.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Answered(Box<Preview>),
    /// The board discarded the preview without a verdict.
    Cancelled,
    /// Nobody decided in time. The preview is taken down.
    TimedOut,
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("previews")
}

fn file_of(store_dir: &Path, id: &str) -> PathBuf {
    dir(store_dir).join(format!("{id}.json"))
}

fn write(store_dir: &Path, preview: &Preview) -> Result<()> {
    std::fs::create_dir_all(dir(store_dir)).map_err(anyhow::Error::from)?;
    let file = file_of(store_dir, &preview.id);
    // Written beside and moved into place, so a reader never sees half a file.
    let part = file.with_extension("part");
    let json = serde_json::to_string_pretty(preview).map_err(anyhow::Error::from)?;
    std::fs::write(&part, json).map_err(anyhow::Error::from)?;
    std::fs::rename(&part, &file).map_err(anyhow::Error::from)?;
    Ok(())
}

pub fn read(store_dir: &Path, id: &str) -> Option<Preview> {
    serde_json::from_str(&std::fs::read_to_string(file_of(store_dir, id)).ok()?).ok()
}

/// The previews nobody has decided on yet, oldest first.
pub fn waiting(store_dir: &Path) -> Vec<Preview> {
    let Ok(listed) = std::fs::read_dir(dir(store_dir)) else { return Vec::new() };
    let mut found: Vec<Preview> = listed
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| serde_json::from_str(&std::fs::read_to_string(entry.path()).ok()?).ok())
        .filter(|preview: &Preview| preview.verdict.is_none() && !preview.id.is_empty())
        .collect();
    found.sort_by(|a, b| a.asked_at.cmp(&b.asked_at).then(a.id.cmp(&b.id)));
    found
}

/// Put a draft up for a read. `task` is the task of the agent asking.
pub fn ask(ops: &Ops, source: &Path, title: Option<&str>, on_accept: Option<&str>) -> Result<Preview> {
    let Ok(text) = std::fs::read_to_string(source) else { bail!("cannot read the draft {}", source.display()) };
    if text.trim().is_empty() {
        bail!("the draft {} is empty", source.display());
    }
    let file = source.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "draft".into());
    let stamp = store::time(Some(&store::now()));
    let preview = Preview {
        id: format!("p-{stamp}-{}", std::process::id()),
        task: crate::agents::task_here(ops),
        term: std::env::var(skbd_agents::mux::builtin::TERM_VAR).ok().filter(|term| !term.is_empty()),
        by: None,
        from: std::fs::canonicalize(source).ok().map(|path| path.to_string_lossy().into_owned()),
        title: title.map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&file).to_string(),
        file,
        on_accept: on_accept.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string),
        // The notes point at lines, so the line endings are settled once here.
        text: text.replace("\r\n", "\n"),
        asked_at: store::now(),
        ..Preview::default()
    };
    write(&ops.store.dir, &preview)?;
    Ok(preview)
}

/// Note the agent that asked on a preview that is up. Finding it takes a moment, so the
/// draft is put up first. One already taken down is left alone.
pub fn note_asker(store_dir: &Path, id: &str, by: skbd_store::model::Asker) -> Result<()> {
    let Some(preview) = read(store_dir, id) else { return Ok(()) };
    write(store_dir, &Preview { by: Some(by), ..preview })
}

/// Record the person's decision. Notes with nothing written are dropped.
pub fn answer(store_dir: &Path, id: &str, verdict: &str, said: Answer) -> Result<Preview> {
    if !VERDICTS.contains(&verdict) {
        bail!("{verdict} is not a verdict: one of {}", VERDICTS.join(", "));
    }
    let Some(mut preview) = read(store_dir, id) else {
        bail!("the preview {id} is gone, so its agent stopped waiting")
    };
    preview.verdict = Some(verdict.to_string());
    preview.notes = said.notes.into_iter().filter(|note| !note.text.trim().is_empty()).collect();
    preview.suggested = said.suggested.filter(|_| !said.edits.is_empty());
    preview.edits = said.edits;
    write(store_dir, &preview)?;
    Ok(preview)
}

/// Take a preview down.
pub fn discard(store_dir: &Path, id: &str) {
    let _ = std::fs::remove_file(file_of(store_dir, id));
}

/// Wait for the verdict on a preview, and take the preview down once it is known.
/// A preview nobody decided on in time stays up, and a later verdict goes to the agent as a message.
pub fn wait(store_dir: &Path, id: &str, limit: Duration) -> Outcome {
    let began = Instant::now();
    loop {
        match read(store_dir, id) {
            None if !file_of(store_dir, id).exists() => return Outcome::Cancelled,
            Some(preview) if preview.verdict.is_some() => {
                discard(store_dir, id);
                return Outcome::Answered(Box::new(preview));
            }
            _ => {}
        }
        if began.elapsed() >= limit {
            return Outcome::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// What an agent whose wait ran out is told about the draft it left behind.
const LATER: &str = "The draft stays on the board. A decision made later is sent to you as a message.";

/// Leave the draft with every edit made beside the draft, which is not touched.
pub fn leave_suggested(told: &Preview, draft: &str) -> Option<PathBuf> {
    let text = told.suggested.as_ref()?;
    let beside = PathBuf::from(format!("{draft}.suggested"));
    std::fs::write(&beside, text).ok().map(|()| beside)
}

/// What the agent is told. The first line is the outcome. Each note follows
/// under the lines of the draft it points at, and each edit under the lines it
/// replaces. `applied` is the file holding the draft with every edit made.
pub fn report(outcome: &Outcome, applied: Option<&Path>) -> String {
    let preview = match outcome {
        Outcome::Cancelled => return "skbd preview: status=cancelled".to_string(),
        Outcome::TimedOut => return format!("skbd preview: status=timeout\n{LATER}"),
        Outcome::Answered(preview) => preview,
    };
    let verdict = preview.verdict.as_deref().unwrap_or_default();
    let mut out =
        vec![format!("skbd preview: status={verdict} notes={} edits={}", preview.notes.len(), preview.edits.len())];
    if let Some(file) = applied.filter(|_| !preview.edits.is_empty()) {
        out.push(format!("the draft with every edit made: {}", file.display()));
    }
    for note in &preview.notes {
        out.push(String::new());
        out.push(match note.lines {
            None => "review".to_string(),
            Some((first, last)) if first == last => format!("{}:{first}", preview.file),
            Some((first, last)) => format!("{}:{first}-{last}", preview.file),
        });
        if let Some(quote) = &note.quote {
            out.extend(quote.lines().map(|line| format!("    > {line}")));
        }
        out.extend(note.text.trim().lines().map(|line| format!("    {line}")));
    }
    for edit in &preview.edits {
        out.push(String::new());
        let (first, last) = edit.lines;
        let lines = if first == last { first.to_string() } else { format!("{first}-{last}") };
        out.push(format!("{}:{lines} edit", preview.file));
        out.extend(edit.old.lines().map(|line| format!("    - {line}")));
        out.extend(edit.new.lines().map(|line| format!("    + {line}")));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(dir: &Path) -> Preview {
        let preview = Preview {
            id: "p-1".into(),
            title: "PR body".into(),
            file: "draft.md".into(),
            text: "one\ntwo\nthree\n".into(),
            asked_at: "2026-12-11T00:00:00.000Z".into(),
            ..Preview::default()
        };
        write(dir, &preview).unwrap();
        preview
    }

    #[test]
    fn a_verdict_and_its_notes_reach_whoever_waits() {
        let tmp = tempfile::tempdir().unwrap();
        asked(tmp.path());
        assert_eq!(waiting(tmp.path()).len(), 1);

        let notes = vec![
            Note { text: "close, tighten the end".into(), ..Note::default() },
            Note { lines: Some((2, 2)), quote: Some("tw".into()), text: "which two?".into() },
            Note { lines: Some((1, 3)), text: "  ".into(), ..Note::default() },
        ];
        assert!(answer(tmp.path(), "p-1", "maybe", Answer::default()).is_err());
        let edits = vec![Edit { lines: (3, 3), old: "three".into(), new: "3\nand four".into() }];
        let said = Answer { notes, edits, suggested: Some("one\ntwo\n3\nand four\n".into()) };
        answer(tmp.path(), "p-1", "changes", said).unwrap();
        assert!(waiting(tmp.path()).is_empty(), "a decided preview no longer waits");

        let outcome = wait(tmp.path(), "p-1", Duration::from_secs(5));
        assert_eq!(
            report(&outcome, Some(Path::new("/tmp/draft.md.suggested"))),
            [
                "skbd preview: status=changes notes=2 edits=1",
                "the draft with every edit made: /tmp/draft.md.suggested",
                "",
                "review",
                "    close, tighten the end",
                "",
                "draft.md:2",
                "    > tw",
                "    which two?",
                "",
                "draft.md:3 edit",
                "    - three",
                "    + 3",
                "    + and four",
            ]
            .join("\n")
        );
        assert!(read(tmp.path(), "p-1").is_none(), "and it is taken down once read");
    }

    #[test]
    fn a_preview_that_is_discarded_or_left_too_long_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        asked(tmp.path());
        let late = report(&wait(tmp.path(), "p-1", Duration::ZERO), None);
        assert_eq!(late.lines().next(), Some("skbd preview: status=timeout"));
        assert_eq!(waiting(tmp.path()).len(), 1, "the draft outlives the wait, so it can still be decided on");
        discard(tmp.path(), "p-1");
        assert_eq!(report(&wait(tmp.path(), "p-1", Duration::from_secs(5)), None), "skbd preview: status=cancelled");
        assert!(answer(tmp.path(), "p-1", "approved", Answer::default()).is_err());
    }
}

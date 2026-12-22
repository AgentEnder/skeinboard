//! The commands an agent uses to read and answer the comments on a task's changes.

use anyhow::Result;
use skbd_ops::Ops;
use skbd_ops::comments::{self, Answer, By, Comment, Finding};
use skbd_ops::posting;

use super::{Flags, owned, word};

/// The text of a message, which a bare flag before it may have been given instead.
fn text_after(f: &Flags, at: usize, flags: &[&str]) -> String {
    let taken = || flags.iter().find_map(|flag| f.text(flag));
    f.word(at).or_else(taken).unwrap_or_default().to_string()
}

pub(super) fn comment(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let suggestion = match f.text("suggest") {
        Some(file) => match std::fs::read_to_string(file) {
            Ok(text) => Some(text),
            Err(err) => anyhow::bail!("cannot read the suggestion in {file}: {err}"),
        },
        None => None,
    };
    let finding = Finding {
        task: word(&f, 0).to_string(),
        at: word(&f, 1).to_string(),
        text: text_after(&f, 2, &["blocking", "old", "local"]),
        blocking: f.on("blocking"),
        old: f.on("old"),
        suggestion,
        pr: owned(f.text("pr")),
        local: f.on("local"),
    };
    println!("{}", comments::find(ops, &finding)?);
    Ok(())
}

pub(super) fn reply(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let answer = Answer {
        to: word(&f, 0).to_string(),
        text: text_after(&f, 1, &["addressed", "needs-you"]),
        addressed: f.on("addressed"),
        needs_you: f.on("needs-you"),
        commit: owned(f.text("commit")),
        task: owned(f.text("task")),
    };
    let name = comments::answer(ops, &answer)?;
    println!("{name} {}", if answer.addressed { "marked addressed" } else { "answered" });
    Ok(())
}

pub(super) fn propose(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let body = match f.text("body") {
        Some(file) => match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(err) => anyhow::bail!("cannot read the body in {file}: {err}"),
        },
        None => anyhow::bail!("propose needs --body <file>"),
    };
    let task = posting::propose(ops, word(&f, 0), f.text("title").unwrap_or_default(), &body)?;
    println!("{task} has the text of its pull request");
    Ok(())
}

fn who(by: &By) -> &str {
    match by {
        By::You => "the person",
        By::Agent(name) | By::Github(name) => name,
    }
}

/// One comment as an agent reads it.
fn shown(task: &str, comment: &Comment) -> String {
    let mut marks = Vec::new();
    if comment.blocking {
        marks.push("blocking");
    }
    if comment.resolved() {
        marks.push("resolved");
    } else if comment.addressed.is_some() {
        marks.push("addressed");
    }
    let marks = marks.iter().map(|mark| format!("  [{mark}]")).collect::<String>();
    let mut out =
        vec![format!("{task}/{}  {}  {}{marks}", comment.id, comments::place_text(&comment.place), who(&comment.by))];
    out.extend(comment.text.lines().map(|line| format!("  {line}")));
    for reply in &comment.replies {
        out.push(format!("  - {}: {}", who(&reply.by), reply.text.replace('\n', "\n    ")));
    }
    out.join("\n")
}

pub(super) fn list(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let task = ops.must_read(Some(word(&f, 0)))?.id;
    let book = comments::read(&ops.store.dir, &task)?;
    let listed: Vec<&Comment> = book.comments.iter().filter(|comment| f.on("all") || !comment.resolved()).collect();
    if f.on("json") {
        println!("{}", serde_json::to_string_pretty(&listed)?);
        return Ok(());
    }
    if listed.is_empty() {
        println!("{task} has no open comments");
    }
    let texts: Vec<String> = listed.iter().map(|comment| shown(&task, comment)).collect();
    println!("{}", texts.join("\n\n"));
    Ok(())
}

//! The commands that change a record and reach nothing outside the store.

use anyhow::{Result, bail};
use skbd_board::jobs;
use skbd_ops::Ops;
use skbd_ops::edit::{
    self, Attach, FIELDS, Finish, LoopSet, LoopTurn, New, NewTask, PromptChange, RUN_FIELDS, SetStatus, Verdict,
};
use skbd_ops::link::{self, Linked};

use super::view::pretty;
use super::{Flags, owned, pad, told, word};

/// The named fields a command line gives, in the order the names are listed.
fn given(f: &Flags, names: &[&str]) -> Vec<(String, String)> {
    names.iter().filter_map(|key| f.given(key).map(|value| (key.to_string(), value.to_string()))).collect()
}

pub(super) fn new(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = New {
        url: word(&f, 0).to_string(),
        title: owned(f.given("title")),
        state: f.on("state").then(|| f.shown("state")),
        status: owned(f.given("status")),
        confidence: owned(f.given("confidence")),
        fix_location: owned(f.given("fixLocation")),
        rationale: owned(f.given("rationale")),
    };
    match edit::new(ops, &args)? {
        NewTask::Held { id, r#ref } => println!("{id} already holds {}", r#ref),
        NewTask::Created { id, r#ref, file } => println!("{id} created  {}  -> {}", r#ref, file.display()),
    }
    Ok(())
}

pub(super) fn set(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = SetStatus { id: word(&f, 0).to_string(), status: word(&f, 1).to_string(), note: owned(f.text("note")) };
    let set = edit::set_status(ops, &args)?;
    if set.loop_stopped {
        println!("{} review loop stopped, because its agent reported {}", set.id, set.status);
    }
    if set.loop_paused {
        println!("{} review loop paused, and goes on when the task is pr-open again", set.id);
    }
    println!("{} -> {}{}", set.id, set.status, if set.archived { " (archived)" } else { "" });
    for t in &set.closed {
        println!("{}  {}  closed", t.id, t.at);
    }
    Ok(())
}

pub(super) fn verdict(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Verdict {
        id: word(&f, 0).to_string(),
        verdict: word(&f, 1).to_string(),
        pr: owned(f.text("pr")),
        note: owned(f.text("note")),
        draft: owned(f.text("draft")),
    };
    let given = edit::verdict(ops, &args)?;
    let id = &given.id;
    match &given.turn {
        Some(LoopTurn::Second { reviewer, round }) => {
            println!("{id} review passed in round {round}; {reviewer} reviews it next");
        }
        Some(LoopTurn::Passed { round }) => println!("{id} review loop passed in round {round}"),
        Some(LoopTurn::Stopped { rounds }) => println!("{id} review loop stopped after {rounds} rounds"),
        None => {}
    }
    println!("{id} review {}  {}", given.verdict, given.r#ref);
    Ok(())
}

pub(super) fn field(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let set = edit::set_fields(ops, word(&f, 0), &given(&f, FIELDS))?;
    println!("{} updated {} field(s)", set.id, set.count);
    Ok(())
}

pub(super) fn attach(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Attach {
        id: word(&f, 0).to_string(),
        url: word(&f, 1).to_string(),
        state: owned(f.text("state")),
        title: owned(f.text("title")),
    };
    let held = edit::attach(ops, &args)?;
    println!("{} now holds {} ref(s): {} attached", held.id, held.refs, held.r#ref);
    Ok(())
}

pub(super) fn link(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    match link::link(ops, word(&f, 0), word(&f, 1))? {
        Linked::Kept { id, link } => println!("{id} keeps {link}"),
        // The line about the task that was folded away follows this one.
        Linked::Added { id, r#ref } | Linked::Merged { id, r#ref, .. } => println!("{id} now holds {ref}"),
    }
    Ok(())
}

pub(super) fn detach(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let dropped = edit::detach(ops, word(&f, 0), word(&f, 1))?;
    println!("{} dropped {}", dropped.id, dropped.r#ref);
    Ok(())
}

pub(super) fn split(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let made = edit::split(ops, word(&f, 0), word(&f, 1))?;
    println!("{} created for {}, which {} no longer holds", made.id, made.r#ref, made.from);
    Ok(())
}

pub(super) fn note(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let text = f.words.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
    let noted = edit::note(ops, word(&f, 0), &text)?;
    println!("{} note appended", noted.id);
    Ok(())
}

pub(super) fn start(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let claimed = edit::start(ops, word(&f, 0), &given(&f, RUN_FIELDS))?;
    println!("{} -> running", claimed.id);
    Ok(())
}

pub(super) fn finish(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Finish {
        id: word(&f, 0).to_string(),
        pr: owned(f.text("pr")),
        // A PR, even one not named, means the work is out for review.
        status: owned(f.text("status").or(f.on("pr").then_some("pr-open"))),
        note: owned(f.text("note")),
    };
    let done = told(ops, edit::finish(ops, &args))?;
    println!("{} -> {}{}", done.id, done.status, if done.archived { " (archived)" } else { "" });
    Ok(())
}

pub(super) fn request(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if f.on("clear") {
        let cleared = edit::clear_request(ops, word(&f, 0))?;
        println!("{} request cleared", cleared.id);
        return Ok(());
    }
    let asked = edit::request(ops, word(&f, 0), word(&f, 1), f.text("by").unwrap_or("cli"))?;
    println!("{} requested {}", asked.id, asked.action);
    Ok(())
}

pub(super) fn take(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    match edit::take(ops, f.word(0))? {
        None => println!("{}", if f.on("json") { "null" } else { "no requests" }),
        Some(taken) if f.on("json") => pretty(&taken)?,
        Some(taken) => println!("{} {}", taken.action, taken.summary.id),
    }
    Ok(())
}

pub(super) fn review_loop(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let (Some(id), Some(word)) = (f.word(0), f.word(1).filter(|w| ["on", "off"].contains(w))) else {
        bail!("loop needs <id> on or off");
    };
    match edit::review_loop(ops, id, word == "on")? {
        LoopSet::Started { id, max } => println!("{id} review loop started, up to {max} rounds"),
        LoopSet::Absent { id } => println!("{id} has no review loop"),
        LoopSet::Stopped { id } => println!("{id} review loop stopped"),
    }
    Ok(())
}

pub(super) fn auto_review(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let (Some(id), Some(word)) = (f.word(0), f.word(1).filter(|w| ["on", "off"].contains(w))) else {
        bail!("auto-review needs <id> on or off");
    };
    let changed = edit::auto_review(ops, id, word == "on")?;
    println!("{id} auto review {} {word}", if changed { "is" } else { "was already" });
    Ok(())
}

/// Show or change your own instructions for a repo's briefs.
///
///     skbd prompt                                  list them
///     skbd prompt nrwl/nx review "text"            write one into its file
///     skbd prompt nrwl/nx review --file ~/r.md     keep one in a file of your own
///     skbd prompt nrwl/nx review --replace         use it in place of the brief
///     skbd prompt nrwl/nx review --extend          add it to the brief, as a new one is
///     skbd prompt '*' rebase "text"                write the template every repo's rebase uses
///     skbd prompt nrwl/nx review --clear           drop one
pub(super) fn prompt(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let Some(repo) = f.word(0) else {
        let all = edit::prompts()?;
        if f.on("json") {
            return pretty(&all);
        }
        let mut listed = false;
        for (name, entry) in &all {
            for (key, value) in entry.as_object().into_iter().flatten() {
                let mode = if value["replace"] == true { "replaces" } else { "file" };
                println!("{} {} {mode} {}", pad(name, 18), pad(key, 8), value["file"].as_str().unwrap_or("undefined"));
                listed = true;
            }
        }
        if !listed {
            println!(
                "no instructions of your own yet. Add some with skbd prompt <owner/repo|*> <{}> \"text\"",
                jobs::PROMPT_KEYS.join("|")
            );
        }
        return Ok(());
    };
    let change = if f.on("clear") {
        Some(PromptChange::Clear)
    } else if let Some(file) = f.text("file") {
        Some(PromptChange::File(file.to_string()))
    } else if f.words.len() > 2 {
        Some(PromptChange::Text(f.words[2..].join(" ")))
    } else {
        None
    };
    let replace = if f.on("replace") { Some(true) } else { f.on("extend").then_some(false) };
    let set = edit::set_prompt(repo, word(&f, 1), change.as_ref(), replace)?;
    match &set.file {
        Some(file) if set.replace => println!("{} {} set in {file}, in place of the brief", set.repo, set.brief),
        Some(file) => println!("{} {} set in {file}", set.repo, set.brief),
        None => println!("{} {} cleared", set.repo, set.brief),
    }
    Ok(())
}

pub(super) fn hold(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let held = edit::hold(ops, word(&f, 0), f.text("note"))?;
    println!("{} held: waiting on the community", held.id);
    Ok(())
}

pub(super) fn release(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let released = edit::release(ops, word(&f, 0))?;
    println!("{} released", released.id);
    Ok(())
}

pub(super) fn rm(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let removed = edit::rm(ops, word(&f, 0))?;
    println!("{} removed", removed.id);
    Ok(())
}

pub(super) fn prune(ops: &Ops) -> Result<()> {
    println!("archived {} terminal record(s)", edit::prune(ops)?);
    Ok(())
}

pub(super) fn recover(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if f.on("list") {
        let files = edit::files(ops);
        let listed = |names: &[String]| if names.is_empty() { "-".to_string() } else { names.join("\n  ") };
        println!("live ({}):\n  {}", files.live.len(), listed(&files.live));
        println!("archived ({}):\n  {}", files.archived.len(), listed(&files.archived));
        return Ok(());
    }
    println!("relocated {} record(s) to match their status", edit::recover(ops)?);
    Ok(())
}

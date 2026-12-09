//! The commands that write to GitHub.

use anyhow::Result;
use skbd_ops::Ops;
use skbd_ops::github::{self, CloseIssue, Closed, Merge, Merged};

use super::{Flags, owned, word};

pub(super) fn ready(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let pr = github::ready(ops, word(&f, 0), f.text("pr"))?;
    println!("{}#{} marked ready for review", pr.repo, pr.number);
    Ok(())
}

pub(super) fn approve_ci(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let done = github::approve_ci(ops, word(&f, 0), f.text("pr"))?;
    println!("{}#{}: approved {} workflow run(s) at {}", done.repo, done.number, done.runs, done.commit);
    Ok(())
}

pub(super) fn merge(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Merge { id: word(&f, 0).to_string(), pr: owned(f.text("pr")), dry_run: f.on("dry-run") };
    match github::merge(ops, &args)? {
        Merged::Already { repo, number } => println!("{repo}#{number} was already merged"),
        Merged::Would { repo, number, commit, subject, body } => {
            println!("would squash-merge {repo}#{number} at {commit} as:\n\n{subject}\n\n{body}");
        }
        Merged::Done { repo, number, commit } => println!("{repo}#{number} squash-merged at {commit}"),
    }
    Ok(())
}

pub(super) fn close_issue(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = CloseIssue {
        id: word(&f, 0).to_string(),
        issue: owned(f.text("issue")),
        comment: f.text("comment").unwrap_or_default().to_string(),
        reason: owned(f.text("reason")),
        dry_run: f.on("dry-run"),
    };
    match github::close_issue(ops, &args)? {
        Closed::Would { repo, number, reason, comment } => {
            println!("would close {repo}#{number} as {reason} with:\n\n{comment}");
        }
        Closed::Done { repo, number, reason } => println!("{repo}#{number} closed as {reason}"),
    }
    Ok(())
}

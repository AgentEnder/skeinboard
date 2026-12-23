//! The pending review: what it would post, posting it, and the threads
//! GitHub already has on the pull request.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::Value;
use skbd_board::said::FROM_THE_PANE;
use skbd_config::config;
use skbd_plugin_api::Action;
use skbd_plugin_api::review::{Discussion, NewReply, NewThread};
pub use skbd_plugin_api::review::{Event, Thread as Heard};
use skbd_store::store;
use skbd_worktrees::changes::{self as git, Changed, Hunk, Kind, Span, Version};

use crate::changes::{Subject, discussion, push};
use crate::comments::{Book, By, Comment, Place, Reply, Side, Spot, Thread, change, locate, now, place_text, read};
use crate::{Ops, Result};

/// How one comment of the pending review goes out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// On its lines, or on its file when it has none.
    Inline { path: String, lines: Option<(usize, usize)>, old_side: bool },
    /// In the review's summary, because its place is not in the pull request's diff.
    Summary,
    /// Not at all yet, because it is on code that is not pushed.
    Held,
}

/// One comment of the pending review.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub comment: Comment,
    pub way: Way,
}

/// What a review of a subject would post.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The commit the pull request is at.
    pub commit: String,
    pub comments: Vec<Outgoing>,
    /// Each reply to a GitHub thread, with the comment it is in.
    pub replies: Vec<(Comment, Reply)>,
    /// The findings nobody dealt with that are not in the review.
    pub left_out: Vec<Comment>,
    /// The findings that are resolved.
    pub resolved: Vec<Comment>,
}

impl Plan {
    /// How many comments and replies go out with it now.
    pub fn count(&self) -> usize {
        self.comments.iter().filter(|out| out.way != Way::Held).count() + self.replies.len()
    }
}

/// Whether a comment is about this subject.
pub fn is_on(subject: &Subject, comment: &Comment) -> bool {
    let repo = comment.repo.as_deref().is_none_or(|repo| repo.eq_ignore_ascii_case(&subject.repo));
    let pr = match (&comment.pr, &subject.pr) {
        (Some(on), Some(pr)) => on.eq_ignore_ascii_case(&pr.r#ref),
        _ => true,
    };
    repo && pr
}

/// The files of a version, by the path they had and the path they have.
pub struct Files<'a> {
    span: &'a Span,
    files: &'a [Changed],
    /// Where each file that is not here by its name has gone, by that name and
    /// the commit it was seen in.
    moved: RefCell<HashMap<(String, String), Option<String>>>,
}

impl<'a> Files<'a> {
    pub fn new(span: &'a Span, files: &'a [Changed]) -> Self {
        Files { span, files, moved: RefCell::default() }
    }

    /// The path a place's file has here. One renamed since is found by the path it had.
    pub fn path(&self, place: &Place) -> String {
        let named = |file: &&Changed| file.path == place.path;
        let was = |file: &&Changed| file.old_path.as_deref() == Some(place.path.as_str());
        if let Some(file) = self.files.iter().find(named).or_else(|| self.files.iter().find(was)) {
            return file.path.clone();
        }
        let key = (place.path.clone(), place.commit.clone());
        let look = || (!self.span.has(&place.path)).then(|| self.span.moved_to(&place.path, &place.commit)).flatten();
        let to = if place.folder { None } else { self.moved.borrow_mut().entry(key).or_insert_with(look).clone() };
        to.unwrap_or_else(|| place.path.clone())
    }

    /// The changed file a place is in.
    pub fn file(&self, place: &Place) -> Option<&'a Changed> {
        let path = self.path(place);
        self.files.iter().find(|file| file.path == path)
    }

    /// Where a comment's lines are in this version.
    pub fn spot(&self, place: &Place) -> Spot {
        if place.folder || place.lines.is_none() {
            return Spot::File;
        }
        let path = self.path(place);
        let old = self.files.iter().find(|file| file.path == path).and_then(|file| file.old_path.as_deref());
        let text = match place.side {
            Side::New => self.span.text(&path),
            Side::Old => self.span.base_text(old.unwrap_or(&path)),
        };
        match text {
            Some(text) => locate(place, git::kept(&self.span.dir, &place.blob).as_deref(), &text),
            None => Spot::Gone,
        }
    }
}

/// Whether GitHub takes a comment on these lines.
fn inside(hunks: &[Hunk], old_side: bool, (first, last): (usize, usize)) -> bool {
    hunks.iter().any(|hunk| {
        let on = if old_side { hunk.old } else { hunk.new };
        on.is_some_and(|(start, end)| start <= first && last <= end)
    })
}

/// How a comment goes out, given the pushed files and whether its lines are in the worktree.
fn way_of(files: &Files, place: &Place, local: Option<&Files>) -> Result<Way> {
    if place.folder {
        return Ok(Way::Summary);
    }
    let old_side = place.side == Side::Old;
    let lines = match files.spot(place) {
        Spot::File => None,
        Spot::Same { lines } => Some(lines),
        // Lines the pull request does not have as they were commented on are
        // held while the worktree has them, because a push brings them.
        Spot::Changed { .. } | Spot::Gone => {
            let here = local.is_some_and(|local| matches!(local.spot(place), Spot::Same { .. }));
            return Ok(if here { Way::Held } else { Way::Summary });
        }
    };
    let Some(file) = files.file(place) else {
        let new_here = local.and_then(|local| local.file(place)).is_some_and(|file| file.kind == Kind::Added);
        return Ok(if lines.is_none() && new_here { Way::Held } else { Way::Summary });
    };
    let taken = match lines {
        None => !file.binary,
        Some(lines) => inside(&files.span.hunks(file)?, old_side, lines),
    };
    Ok(if taken { Way::Inline { path: file.path.clone(), lines, old_side } } else { Way::Summary })
}

/// What a review of `subject` would post now.
pub fn plan(ops: &Ops, subject: &Subject) -> Result<Plan> {
    let book = read(&ops.store.dir, &subject.task)?;
    let span = subject.span(Version::Pushed)?;
    let pushed = span.files()?;
    let files = Files::new(&span, &pushed);
    let local = subject.span(Version::Local).ok().and_then(|span| Some((span.files().ok()?, span)));
    let local = local.as_ref().map(|(files, span)| Files::new(span, files));
    let mut plan = Plan { commit: span.commit.clone(), ..Plan::default() };
    for comment in book.comments.iter().filter(|comment| is_on(subject, comment)) {
        if comment.goes_out() {
            let way = way_of(&files, &comment.place, local.as_ref())?;
            plan.comments.push(Outgoing { comment: comment.clone(), way });
        } else if comment.finding && comment.posted_at.is_none() {
            let list = if comment.resolved() { &mut plan.resolved } else { &mut plan.left_out };
            list.push(comment.clone());
        }
        let held = comment.replies.iter().filter(|reply| reply.in_review && reply.posted_at.is_none());
        plan.replies.extend(held.map(|reply| (comment.clone(), reply.clone())));
    }
    Ok(plan)
}

/// The review's own text: the summary, and each comment GitHub takes no thread for.
fn body_of(summary: &str, plan: &Plan) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !summary.trim().is_empty() {
        parts.push(summary.trim().to_string());
    }
    for out in plan.comments.iter().filter(|out| out.way == Way::Summary) {
        let Comment { place, text, review_text, suggestion, .. } = &out.comment;
        let mut part = format!("**`{}`**\n\n{}", place_text(place), review_text.as_deref().unwrap_or(text).trim());
        // GitHub applies a suggestion only on a line of the diff, so here it is plain code.
        if let Some(new) = suggestion {
            part.push_str(&format!("\n\n```\n{}\n```", new.trim_end_matches('\n')));
        }
        parts.push(part);
    }
    parts.join("\n\n")
}

/// What posting a review came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Posted {
    pub url: String,
    pub count: usize,
    /// How many comments stay in the pending review because their code is not pushed.
    pub held: usize,
}

/// Post the pending review as one review, then mark what went out as posted.
pub fn post(ops: &Ops, subject: &Subject, event: Event, summary: &str) -> Result<Posted> {
    let Some(pr) = &subject.pr else { bail!("{} has no pull request to post on", subject.task) };
    if !pr.theirs && event != Event::Comment {
        bail!("GitHub takes only a comment from you on your own pull request");
    }
    let plan = plan(ops, subject)?;
    let body = body_of(summary, &plan);
    if body.is_empty() && plan.count() == 0 && event == Event::Comment {
        bail!("there is nothing to post");
    }
    if body.is_empty() && plan.count() == 0 && event == Event::RequestChanges {
        bail!("say what has to change");
    }
    let mut ids: Vec<&str> = Vec::new();
    let mut threads: Vec<NewThread> = Vec::new();
    for out in &plan.comments {
        if let Way::Inline { path, lines, old_side } = &out.way {
            ids.push(&out.comment.id);
            threads.push(NewThread {
                path: path.clone(),
                lines: *lines,
                old_side: *old_side,
                body: out.comment.posted_text(),
            });
        }
    }
    let answer = |(comment, reply): &(Comment, Reply)| {
        let thread = comment.thread.as_ref()?.id.clone();
        Some(NewReply { thread, body: reply.text.clone() })
    };
    let action = Action::Review {
        r#ref: pr.r#ref.clone(),
        commit: plan.commit.clone(),
        event,
        body,
        threads,
        replies: plan.replies.iter().filter_map(answer).collect(),
    };
    let done = crate::github::act(&action)?;
    let made: Vec<String> =
        done.facts.get("threads").cloned().and_then(|ids| serde_json::from_value(ids).ok()).unwrap_or_default();
    let made: HashMap<&str, String> = ids.into_iter().zip(made).collect();
    change(&ops.store.dir, &subject.task, |book| {
        let at = now();
        for out in plan.comments.iter().filter(|out| out.way != Way::Held) {
            let Some(comment) = book.find_mut(&out.comment.id) else { continue };
            comment.posted_at = Some(at.clone());
            comment.thread = made.get(out.comment.id.as_str()).map(|id| Thread {
                id: id.clone(),
                pr: pr.r#ref.clone(),
                ..Thread::default()
            });
        }
        for (comment, reply) in &plan.replies {
            let held = book.find_mut(&comment.id).and_then(|had| had.replies.iter_mut().find(|had| had.id == reply.id));
            if let Some(held) = held {
                held.posted_at = Some(at.clone());
            }
        }
        book.summary.clear();
        Ok(())
    })?;
    // The next sweep reads the same from GitHub. Until then the board knows the review is out.
    let mut task = ops.must_read(Some(&subject.task))?;
    if let Some(held) = task.front.refs.iter_mut().find(|r| r.r#ref == pr.r#ref) {
        held.my_review_at = Some(store::now());
        ops.save(&mut task)?;
    }
    let held = plan.comments.iter().filter(|out| out.way == Way::Held).count();
    Ok(Posted { url: done.fact("url"), count: plan.count(), held })
}

/// Read GitHub's threads into the task's comments.
pub fn sync(ops: &Ops, subject: &Subject) -> Result<()> {
    let Some(pr) = &subject.pr else { return Ok(()) };
    let found = discussion(subject)?;
    let ignored: Vec<String> =
        config::get("feedback.ignore").and_then(|names| serde_json::from_value(names).ok()).unwrap_or_default();
    let known: HashMap<String, String> = {
        let book = read(&ops.store.dir, &subject.task)?;
        let on =
            |comment: &Comment| comment.thread.as_ref().map(|thread| (thread.id.clone(), comment.place.commit.clone()));
        book.comments.iter().filter_map(on).collect()
    };
    // Only a thread that is new, or whose lines GitHub counts in another commit, is read from git again.
    let mut places: HashMap<String, Place> = HashMap::new();
    for thread in &found.threads {
        if known.get(&thread.id).is_none_or(|commit| *commit != thread.commit) {
            places.insert(thread.id.clone(), place_of(subject, thread));
        }
    }
    Ok(change(&ops.store.dir, &subject.task, |book| {
        merge(book, &found, &places, &ignored, &pr.r#ref, &subject.repo);
        Ok(())
    })?)
}

/// Where a GitHub thread is, tied to the text its lines are counted in when git has it here.
fn place_of(subject: &Subject, thread: &Heard) -> Place {
    let mut place = Place {
        path: thread.path.clone(),
        side: if thread.old_side { Side::Old } else { Side::New },
        lines: thread.lines,
        commit: thread.commit.clone(),
        ..Place::default()
    };
    let at = if thread.old_side { subject.span(Version::Pushed).ok().map(|span| span.base) } else { None };
    let commit = at.unwrap_or_else(|| thread.commit.clone());
    if let Some((blob, text)) = git::blob_at(&subject.place.checkout, &commit, &thread.path) {
        place.quote = thread.lines.map(|lines| crate::comments::lines_of(&text, lines)).unwrap_or_default();
        place.blob = blob;
    }
    place
}

/// Bring a task's comments in line with what GitHub has.
fn merge(
    book: &mut Book,
    found: &Discussion,
    places: &HashMap<String, Place>,
    ignored: &[String],
    pr: &str,
    repo: &str,
) {
    let hidden = |login: &str| ignored.iter().any(|name| name.eq_ignore_ascii_case(login));
    let by = |login: &str| if login == found.viewer { By::You } else { By::Github(login.to_string()) };
    let there: HashSet<&str> = found.threads.iter().map(|thread| thread.id.as_str()).collect();
    // A thread that is gone from GitHub is gone here, unless the person began it here.
    book.comments.retain(|comment| match &comment.thread {
        Some(thread) if thread.pr == pr && comment.posted_at.is_none() => there.contains(thread.id.as_str()),
        _ => true,
    });
    for thread in &found.threads {
        let Some(first) = thread.said.first().filter(|first| !hidden(&first.author)) else { continue };
        let at = book.comments.iter().position(|had| had.thread.as_ref().is_some_and(|had| had.id == thread.id));
        let at = at.unwrap_or_else(|| {
            let comment = Comment {
                id: book.next_id(),
                by: by(&first.author),
                at: first.at.clone(),
                repo: Some(repo.to_string()),
                pr: Some(pr.to_string()),
                ..Comment::default()
            };
            book.comments.push(comment);
            book.comments.len() - 1
        });
        let mut given = book.given;
        let comment = &mut book.comments[at];
        // What the person wrote here keeps its own words and place.
        if comment.posted_at.is_none() {
            comment.text = first.body.clone();
            if let Some(place) = places.get(&thread.id) {
                comment.place = place.clone();
            }
        }
        comment.thread = Some(Thread {
            id: thread.id.clone(),
            url: thread.url.clone(),
            outdated: thread.outdated,
            pr: pr.to_string(),
        });
        match (thread.resolved, comment.resolved()) {
            (true, false) => comment.resolved_at = Some(now()),
            (false, true) => comment.resolved_at = None,
            _ => {}
        }
        for said in thread.said.iter().skip(1).filter(|said| !hidden(&said.author)) {
            if let Some(had) = comment.replies.iter_mut().find(|had| had.github.as_deref() == Some(&said.id)) {
                had.text = said.body.clone();
                continue;
            }
            // A reply that was posted from here comes back with GitHub's id on it.
            let sent = |had: &&mut Reply| {
                had.github.is_none() && had.posted_at.is_some() && had.text.trim() == said.body.trim()
            };
            if let Some(had) = comment.replies.iter_mut().find(sent).filter(|_| said.author == found.viewer) {
                had.github = Some(said.id.clone());
                continue;
            }
            given += 1;
            comment.replies.push(Reply {
                id: format!("c{given}"),
                by: by(&said.author),
                at: said.at.clone(),
                text: said.body.clone(),
                github: Some(said.id.clone()),
                ..Reply::default()
            });
        }
        comment.replies.sort_by_key(|reply| store::time(Some(&reply.at)));
        book.given = given;
    }
}

/// The text of a new pull request: what the agent wrote, else the commits and the repo's template.
pub fn proposed(ops: &Ops, subject: &Subject) -> Result<(String, String)> {
    let book = read(&ops.store.dir, &subject.task)?;
    match book.proposal {
        Some(proposal) => Ok((proposal.title, proposal.body)),
        None => Ok(git::proposed(&subject.place)?),
    }
}

/// What the agent is asked when a pull request is to be opened.
pub fn ask_for_text(ops: &Ops, subject: &Subject) -> Result<()> {
    change(&ops.store.dir, &subject.task, |book| {
        book.proposal = None;
        Ok(())
    })?;
    let place = subject.place.worktree.as_ref().map(|dir| dir.display().to_string()).unwrap_or_default();
    let text = format!(
        "[{0}] A request for a pull request's text, {FROM_THE_PANE}\n\nThe person is about to open a pull request for the work in {place}. Write its title and body for them, from the repository's pull request template when it has one. Save the body to a file outside the repository and run `skbd propose {0} --title \"...\" --body <file>`. Do not push and do not open the pull request.",
        subject.task
    );
    match crate::agents::say(ops, &subject.task, &text, None)? {
        crate::agents::Told::Noted { why, .. } => bail!("{why}"),
        _ => Ok(()),
    }
}

/// Keep the text an agent wrote for a pull request.
pub fn propose(ops: &Ops, task: &str, title: &str, body: &str) -> Result<String> {
    let task = ops.must_read(Some(task))?.id;
    if title.trim().is_empty() {
        bail!("propose needs --title");
    }
    let proposal = crate::comments::Proposal { title: title.trim().into(), body: body.trim().into(), at: now() };
    change(&ops.store.dir, &task, |book| {
        book.proposal = Some(proposal);
        Ok(())
    })?;
    Ok(task)
}

/// Push the branch, open a pull request from it and tie that to the task.
pub fn create_pr(ops: &Ops, subject: &Subject, title: &str, body: &str, draft: bool) -> Result<String> {
    if subject.pr.is_some() {
        bail!("{} has a pull request already", subject.task);
    }
    if title.trim().is_empty() {
        bail!("the pull request needs a title");
    }
    let Some(branch) = subject.place.worktree.as_deref().and_then(skbd_worktrees::worktrees::branch_in) else {
        bail!("the worktree is on no branch");
    };
    let base = subject.place.cut_from.strip_prefix("origin/").unwrap_or(&subject.place.cut_from).to_string();
    if branch == base {
        bail!("the worktree is on {base}, and a pull request needs a branch of its own");
    }
    push(ops, subject)?;
    let action = Action::Open {
        r#in: format!("github:{}", subject.repo),
        head: branch.clone(),
        base: base.clone(),
        title: title.trim().to_string(),
        body: body.trim().to_string(),
        draft,
    };
    let url = crate::github::act(&action)?.facts.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
    let state = if draft { "draft" } else { "open" };
    crate::edit::attach(
        ops,
        &crate::edit::Attach {
            id: subject.task.clone(),
            url: url.clone(),
            state: Some(state.to_string()),
            title: Some(title.trim().to_string()),
        },
    )?;
    // The next sweep fills in the rest. These two are what a review pane reads at once.
    let mut task = ops.must_read(Some(&subject.task))?;
    if let Some(pr) = task.front.refs.iter_mut().find(|r| r.url.as_deref() == Some(&url)) {
        pr.head_ref_name = Some(branch);
        pr.base_ref_name = Some(base);
    }
    if task.front.status == "running" && !crate::comments::busy(ops, &subject.task)? {
        task.front.status = "pr-open".to_string();
    }
    ops.save(&mut task)?;
    change(&ops.store.dir, &subject.task, |book| {
        book.proposal = None;
        Ok(())
    })?;
    Ok(url)
}

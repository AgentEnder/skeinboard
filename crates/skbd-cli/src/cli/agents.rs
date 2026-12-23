//! The commands that put an agent on a task, find it again and tidy up
//! after it.

use anyhow::Result;
use skbd_ops::Ops;
use skbd_ops::agents::{
    self, Adopt, Adopted, Launch, LaunchAgent, Launched, Move, Planned, Review, Reviewed, Spawn, Spawned, TaskTree,
    Tell, Told,
};

use super::view::pretty;
use super::{Flags, clip, owned, pad, told, word};

fn or_undefined(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or("undefined")
}

/// What a dry run of a job says.
fn plan_of(plan: &Planned) -> String {
    let Planned { id, job, starting, .. } = plan;
    let mut lines = vec![format!("{id}  {job}\n  one tab, starting in {starting}")];
    if let Some(back) = &plan.resuming {
        lines.push(format!("  resuming {} session {}", back.kind, back.id));
    }
    if let Some(tree) = &plan.tree {
        lines.push(format!("  {tree}"));
    }
    if !plan.joining.is_empty() {
        lines.push(format!("  merging in {}", plan.joining.join(", ")));
    }
    lines.push(format!("  told: {}", plan.told));
    if let Some(own) = &plan.own {
        lines.push(format!("  with your instructions for {} in {}", own.briefs.join(" and "), or_undefined(&own.repo)));
    }
    lines.join("\n")
}

/// What putting an agent on a task did, as one command says it.
fn said(spawned: &Spawned) -> String {
    match spawned {
        Spawned::Would(plan) => plan_of(plan),
        Spawned::WouldResume { id, cwd, session } => {
            format!("{id}  resume\n  one tab, starting in {cwd}\n  {} session {}", session.kind, session.id)
        }
        Spawned::Resumed { id, session, at, agent } => {
            format!("{id} resumed {} session {} in {at} as {}", session.kind, session.id, or_undefined(agent))
        }
        Spawned::Second { id, status, at, reviewer } => {
            format!("{id} -> {status}  second review in {at} as {reviewer}")
        }
        Spawned::Sent { id, status, action, agent, at } => {
            format!("{id} -> {status}  {action} sent to {} in {at}", or_undefined(agent))
        }
        Spawned::Started { id, status, action, at, agent, resumed } => {
            let how = resumed.as_ref().map(|s| format!(", resuming {} session {}", s.kind, s.id)).unwrap_or_default();
            format!("{id} -> {status}  {action} in {at} as {}{how}", or_undefined(agent))
        }
    }
}

pub(super) fn checkout(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    println!("{}", agents::checkout(ops, word(&f, 0))?.dir);
    Ok(())
}

/// Print a task's worktree, making it when there is none, or list every task's.
///
///     skbd worktree <id> [--dry-run]
///     skbd worktree <id> --set <path> [--repo <owner>/<repo>] [--dry-run]
///     skbd worktree list [--json]
pub(super) fn worktree(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if f.word(0) == Some("list") {
        return worktree_list(ops, &f);
    }
    if f.on("set") && f.text("set").is_none() {
        anyhow::bail!("--set needs the path of a worktree");
    }
    let tree = match (f.text("set"), f.text("repo")) {
        (Some(path), repo) => agents::set_worktree(ops, word(&f, 0), path, repo, f.on("dry-run"))?,
        (None, Some(repo)) => agents::worktree_in(ops, word(&f, 0), repo, f.on("dry-run"))?,
        (None, None) => agents::worktree(ops, word(&f, 0), f.on("dry-run"))?,
    };
    match tree {
        TaskTree::Would { id, plan } => println!("{id}  {plan}"),
        TaskTree::Ready { dir } => println!("{dir}"),
    }
    Ok(())
}

fn worktree_list(ops: &Ops, f: &Flags) -> Result<()> {
    let rows = agents::worktrees(ops);
    if f.on("json") {
        return pretty(&rows);
    }
    if rows.is_empty() {
        println!("no task has a worktree");
        return Ok(());
    }
    for row in &rows {
        let branch = match (row.exists, row.branch.as_deref()) {
            (false, _) => "(gone)",
            (true, Some(branch)) => branch,
            (true, None) => "(detached)",
        };
        println!("{} {} {}", pad(&row.task, 22), pad(branch, 28), row.path);
    }
    Ok(())
}

/// Start a task that has no issue, ticket or PR behind it, and an agent on it.
///
///     skbd launch "what to do" [--repos owner/a,owner/b] [--title "..."] [--no-spawn] [--dry-run]
pub(super) fn launch(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Launch {
        say: f.text("say").map(str::to_string).unwrap_or_else(|| f.words.join(" ")),
        title: owned(f.text("title")),
        repos: f.text("repos").unwrap_or_default().split(',').map(str::to_string).collect(),
        agent: owned(f.text("agent")),
        focus: f.on("focus"),
        no_spawn: f.on("no-spawn"),
        dry_run: f.on("dry-run"),
    };
    match told(ops, agents::launch(ops, &args))? {
        Launched::Would { id, title, plans } => {
            println!("{id}  {title}");
            for plan in &plans {
                println!("  {plan}");
            }
            if plans.is_empty() {
                println!("  no worktree");
            }
        }
        Launched::Created { agent: LaunchAgent::Skipped, .. } => {}
        Launched::Created { id, agent: LaunchAgent::Unreachable { driver }, .. } => println!(
            "{driver} is not reachable, so no agent was started. `skbd spawn {id} --action start --say \"...\"` starts one"
        ),
        Launched::Created { agent: LaunchAgent::Started(started), .. } => println!("{}", said(&started)),
    }
    Ok(())
}

pub(super) fn spawn(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Spawn {
        id: word(&f, 0).to_string(),
        action: owned(f.text("action")),
        agent: owned(f.text("agent")),
        say: owned(f.text("say")),
        url: owned(f.text("url")),
        resume: f.on("resume"),
        who: None,
        mux: None,
        focus: f.on("focus"),
        force: f.on("force"),
        role: owned(f.text("role")),
        dry_run: f.on("dry-run"),
        plain: false,
        repos: f.text("repos").map(|repos| repos.split(',').map(str::to_string).collect()),
        related: f.text("with").map(|ids| ids.split(',').map(str::to_string).collect()).unwrap_or_default(),
    };
    println!("{}", said(&told(ops, agents::spawn(ops, &args))?));
    Ok(())
}

/// Review pull requests: a task and an agent for each link.
pub(super) fn review(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Review { queue: f.on("queue"), focus: f.on("focus"), force: f.on("force"), dry_run: f.on("dry-run") };
    for (order, url) in agents::review_targets(&f.words)?.iter().enumerate() {
        match told(ops, agents::review(ops, url, order, &args))? {
            Reviewed::Would { id, dir, tree, url } => {
                println!("{}  review\n  one tab, starting in {dir}", id.as_deref().unwrap_or("(new task)"));
                if let Some(tree) = tree {
                    println!("  {tree}");
                }
                println!("  told: # Review {url}");
            }
            Reviewed::Queued { id } => println!("{id} queued for review"),
            Reviewed::Started(started) => println!("{}", said(&started)),
        }
    }
    Ok(())
}

pub(super) fn adopt(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Adopt {
        target: f.words.first().cloned(),
        driver: owned(f.text("driver")),
        force: f.on("force"),
        clear: f.on("clear"),
        agent: owned(f.given("agent")),
    };
    match told(ops, agents::adopt(ops, &args))? {
        Adopted::LetGo { id } => println!("{id} let go of its agent"),
        Adopted::Linked { id, status, kind } => {
            println!("{id} -> {status}  linked to this {kind} session, which has no terminal the board knows  [gone]");
        }
        Adopted::Followed { id, status, at, live } => {
            println!("{id} -> {status}  followed in {at}  [{}]", live.as_deref().unwrap_or("gone"));
        }
    }
    Ok(())
}

/// Say which multiplexer hosts new agents, or choose one.
pub(super) fn mux(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if let Some(name) = f.word(0) {
        agents::choose_mux(ops, if name == "auto" { None } else { Some(name) })?;
    }
    let muxes = agents::muxes(ops);
    for row in &muxes.rows {
        let mark = if row.chosen { "*" } else { " " };
        let reason = if row.chosen { format!("  ({})", muxes.why) } else { String::new() };
        let up = if row.reachable { "reachable" } else { "not reachable" };
        println!("{mark} {} {up}{reason}", pad(&row.name, 8));
    }
    Ok(())
}

pub(super) fn focus(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let front = agents::focus(ops, word(&f, 0), f.given("agent"))?;
    println!("{} focused  {}  [{}]", front.id, front.at, front.status);
    Ok(())
}

/// Send the agent on another task a message.
///
///     skbd tell <id|url|owner/repo#N> "message" [--file <path>] [--from <id>]
pub(super) fn tell(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let text = match f.text("file") {
        Some(file) => std::fs::read_to_string(file)?,
        None => f.words.iter().skip(1).cloned().collect::<Vec<_>>().join(" "),
    };
    let args = Tell { to: word(&f, 0).to_string(), text, from: owned(f.text("from")), cite: owned(f.text("cite")) };
    match agents::tell(ops, &args)? {
        Told::Sent { to, at, .. } => println!("{to} told  {at}"),
        Told::Started { to, at, resumed, .. } => {
            let how = if resumed {
                "its agent came back in its session to read it"
            } else {
                "an agent was started to read it"
            };
            println!("{to} told  {at}  ({how})");
        }
        Told::Noted { to, why, .. } => println!("{to} not told: {why}. The message is kept in its record"),
    }
    Ok(())
}

/// Put a draft in front of the person and wait for what they make of it.
///
///     skbd preview <file> [--title "..."] [--on-accept "..."] [--wait 4h]
///
/// The outcome is the first line printed, and the notes and edits follow it. A preview
/// that was read ends with success whatever was decided.
pub(super) fn preview(ops: &Ops, argv: &[String]) -> Result<()> {
    use skbd_ops::preview;
    let f = Flags::parse(argv);
    let Some(file) = f.word(0) else { anyhow::bail!("preview needs the draft's file") };
    let wait = f.text("wait").unwrap_or("4h");
    let Some(limit) = skbd_config::config::seconds(wait) else {
        anyhow::bail!("{wait} is not a duration; try 30m, 4h or 900s")
    };
    let asked = preview::ask(ops, std::path::Path::new(file), f.text("title"), f.text("on-accept"))?;
    if let Some(by) = agents::asker_here(ops) {
        preview::note_asker(&ops.store.dir, &asked.id, by)?;
    }
    eprintln!("skbd preview: waiting id={}  the board shows it under \"drafts to read\"", asked.id);
    let outcome = preview::wait(&ops.store.dir, &asked.id, std::time::Duration::from_secs_f64(limit));
    // The draft with the person's edits made is left beside the draft, which is not touched.
    let applied = match &outcome {
        preview::Outcome::Answered(told) => preview::leave_suggested(told, file),
        _ => None,
    };
    println!("{}", preview::report(&outcome, applied.as_deref()));
    Ok(())
}

/// `skbd ask-user`: put questions to the person in the board and wait for the answers.
/// The outcome is the first line printed, and each question follows with its answer.
pub(super) fn ask_user(ops: &Ops, argv: &[String]) -> Result<()> {
    use skbd_board::asks::{self, Choice, Question};
    let f = Flags::parse(argv);
    let wait = f.text("wait").unwrap_or("4h");
    let Some(limit) = skbd_config::config::seconds(wait) else {
        anyhow::bail!("{wait} is not a duration; try 30m, 4h or 900s")
    };
    let questions = match (f.text("json"), f.word(0)) {
        (Some(file), _) => {
            let Ok(text) = std::fs::read_to_string(file) else { anyhow::bail!("cannot read the questions in {file}") };
            asks::parse(&text)?
        }
        (None, Some(question)) => {
            // Each --option is a choice, as "label" or "label: what it means".
            let given = argv.windows(2).filter(|pair| pair[0] == "--option").map(|pair| pair[1].as_str());
            let options = given
                .map(|option| match option.split_once(": ") {
                    Some((label, about)) => {
                        Choice { label: label.trim().into(), description: Some(about.trim().into()) }
                    }
                    None => Choice { label: option.trim().into(), description: None },
                })
                .collect();
            let header = f.text("header").map(str::to_string);
            vec![Question { question: question.to_string(), header, options, multi_select: f.on("multi") }]
        }
        (None, None) => anyhow::bail!("ask-user needs a question, or --json <file> with several"),
    };
    let term = std::env::var(skbd_agents::mux::builtin::TERM_VAR).ok();
    let task = term.as_deref().and_then(|term| asks::task_of_term(&ops.store, term)).or_else(|| agents::task_here(ops));
    let Some(task) = task else {
        anyhow::bail!("ask-user is for a task's agent, and no task's agent runs in this terminal. Ask in the terminal.")
    };
    let asked = asks::put(&ops.store.dir, &task, term.as_deref(), questions)?;
    if let Some(by) = agents::asker_here(ops) {
        asks::note_asker(&ops.store.dir, &asked.id, by)?;
    }
    eprintln!("skbd ask-user: waiting id={}  the board shows it on {task}", asked.id);
    let outcome = asks::wait(&ops.store.dir, &asked.id, std::time::Duration::from_secs_f64(limit));
    println!("{}", asks::report(&outcome));
    if let asks::Outcome::Answered(ask) = &outcome {
        println!("\n{}", asks::cite(&ask.id));
    }
    Ok(())
}

pub(super) fn agents(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let rows = agents::agents(ops)?;
    if f.on("json") {
        return pretty(&rows);
    }
    if rows.is_empty() {
        println!("no agents");
        return Ok(());
    }
    for r in &rows {
        println!(
            "{} {} {} {} {}{}",
            pad(r.status.as_deref().unwrap_or("gone"), 8),
            pad(&r.task, 22),
            pad(r.action.as_deref().unwrap_or("-"), 7),
            pad(&r.at, 22),
            clip(&r.title, 50),
            if r.prs.is_empty() { String::new() } else { format!("  [{}]", r.prs.join(" ")) }
        );
    }
    if rows.iter().any(|r| r.needs_look) {
        println!("\nblocked and idle both mean a tab needs a look. Neither says it finished.");
    }
    Ok(())
}

pub(super) fn r#move(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let args = Move {
        ids: (0..).map_while(|at| f.word(at)).map(str::to_string).collect(),
        agent: owned(f.given("agent")),
        to: owned(f.text("to")),
        force: f.on("force"),
        dry_run: f.on("dry-run"),
    };
    let moved = told(ops, agents::r#move(ops, &args))?;
    if !moved.dry_run {
        println!("{} of {} moved to {}", moved.moved, moved.asked, moved.to);
    }
    Ok(())
}

pub(super) fn cleanup(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let done = agents::cleanup(ops, f.on("dry-run"))?;
    if f.on("json") {
        return pretty(&done);
    }
    for t in &done.tabs {
        println!("{}  {}  {}", t.id, t.at, t.why);
    }
    if done.worktrees.is_empty() {
        println!("{}", if done.tabs.is_empty() { "no finished task has a worktree or an agent" } else { "" });
        return Ok(());
    }
    for r in &done.worktrees {
        let why = r.why.as_deref().filter(|why| !why.is_empty());
        let what = match (r.removed, why) {
            (true, Some(why)) => why.to_string(),
            (true, None) => format!("removed{}", r.branch.map(|b| format!(", branch {b}")).unwrap_or_default()),
            (false, _) => format!("kept: {}", why.unwrap_or("undefined")),
        };
        println!("{}  {}  {what}", r.id, r.worktree.as_deref().unwrap_or("undefined"));
    }
    Ok(())
}

/// `skbd hooks [<plugin> [--remove]]`.
pub(super) fn hooks(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let known = crate::hooks::names();
    let Some(name) = argv.first().filter(|name| !name.starts_with('-')) else {
        println!(
            "skbd hooks <plugin> [--remove]\n\nPut the board's hook into another program, or take it out. The plugins that take one:"
        );
        for name in &known {
            println!("  {name}");
        }
        return Ok(());
    };
    if !known.contains(name) {
        anyhow::bail!("{name} takes no hook from the board. One of {} does.", known.join(", "));
    }
    // An agent's hook reports its state, and its plugin knows where the agent's own files are.
    let done = if skbd_agents::agents::names().contains(name) {
        let skbd = skbd_daemon_client::daemon::skbd_bin();
        // Forward slashes, which every shell that runs the hook reads as a path.
        let path = skbd.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        let command = format!("{} hook {name}-state", serde_json::Value::String(path));
        let adapter = skbd_agents::agents::named(name)?;
        let Some(done) = adapter.set_hooks((!f.on("remove")).then_some(command.as_str())) else {
            anyhow::bail!("the {name} plugin keeps no hook for the board");
        };
        done
    } else {
        crate::hooks::set(name, f.on("remove"))?
    };
    if let Some(problem) = done.problem {
        anyhow::bail!("{} was left as it is. {problem}", done.file);
    }
    match (f.on("remove"), done.changed) {
        (true, true) => println!("took the hook out of {}", done.file),
        (true, false) => println!("{} had no hook", done.file),
        (false, true) => println!("added the hook to {}", done.file),
        (false, false) => println!("{} already has the hook", done.file),
    }
    for note in &done.notes {
        println!("{note}");
    }
    Ok(())
}

//! The commands that put an agent on a task, find it again and tidy up
//! after it.

use anyhow::Result;
use skbd_ops::Ops;
use skbd_ops::agents::{
    self, Adopt, Adopted, Launch, LaunchAgent, Launched, Move, Planned, Review, Reviewed, Spawn, Spawned, TaskTree,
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
///     skbd worktree list [--json]
pub(super) fn worktree(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if f.word(0) == Some("list") {
        return worktree_list(ops, &f);
    }
    match agents::worktree(ops, word(&f, 0), f.on("dry-run"))? {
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
            "{driver} is not reachable, so no agent was started — `skbd spawn {id} --action start --say \"...\"` starts one"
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
        focus: f.on("focus"),
        force: f.on("force"),
        dry_run: f.on("dry-run"),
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
            "{} {} {} {} {}",
            pad(r.status.as_deref().unwrap_or("gone"), 8),
            pad(&r.task, 22),
            pad(r.action.as_deref().unwrap_or("-"), 7),
            pad(&r.at, 22),
            clip(&r.title, 50)
        );
    }
    if rows.iter().any(|r| r.needs_look) {
        println!("\nblocked and idle both mean a tab needs a look — neither says it finished.");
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

/// `skbd hooks codex [--remove]`.
pub(super) fn hooks(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if argv.first().map(String::as_str) != Some("codex") {
        anyhow::bail!("hooks wants codex. Claude takes its hooks from the board each time it starts.");
    }
    let file = skbd_agents::agents::codex::hooks_file();
    let skbd = skbd_daemon_client::daemon::skbd_bin();
    let changed = skbd_agents::agents::codex::set_hooks(&file, (!f.on("remove")).then_some(skbd.as_path()))?;
    match (f.on("remove"), changed) {
        (true, true) => println!("took the state hook out of {}", file.display()),
        (true, false) => println!("{} had no state hook", file.display()),
        (false, true) => {
            println!("added the state hook to {}", file.display());
            println!("Codex skips a hook it has not been told to trust. Run /hooks in Codex once and trust it.");
        }
        (false, false) => println!("{} already has the state hook", file.display()),
    }
    Ok(())
}

//! The operations that put an agent on a task, find it again and tidy up
//! after it.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use skbd_agents::agents::{self, ArgOpts};
use skbd_agents::mux::{self, ByHand, OpenRequest, Swept};
use skbd_board::jobs::{self, Ask};
use skbd_config::config;
use skbd_store::model::{Agent, AgentSession, Front, Loop, MuxBlock, Ref, Request};
use skbd_store::reconcile::merge_refs;
use skbd_store::refs;
use skbd_store::store;
use skbd_worktrees::worktrees::{self, Cleaned, Plan};

use crate::edit::{Changed, absorb, agent_kind, claim, read_prompt_file};
use crate::{Error, Ops, Result, SLUG, Task, clip, strip_github};

/// The brief an issue worker is given, with its placeholders still in it.
fn worker_prompt() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("skills")
        .join("work-assigned-issues")
        .join("references")
        .join("worker-prompt.md")
}

static BRIEF_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---\n[\s\S]*?\n---\n").unwrap());
static NOT_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static PR_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)/pull/([0-9]+)(?:[/?#].*)?$").unwrap()
});
static PR_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)#([0-9]+)$").unwrap());

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn filled(field: &Option<String>) -> Option<&str> {
    field.as_deref().filter(|text| !text.is_empty())
}

/// The main checkout of a task's repo, or the reason there is none.
fn checkout_of(front: &Front) -> Result<String> {
    Ok(text(&worktrees::checkout_of(Some(front)).found()?))
}

/// A directory an agent starts in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dir {
    pub dir: String,
}

/// The directory a task's agent starts in. Nothing is made.
pub fn checkout(ops: &Ops, id: &str) -> Result<Dir> {
    Ok(Dir { dir: place_of(&ops.must_read(Some(id))?.front, "work", None)?.dir })
}

/// The directory a repo's worktrees are made in.
fn tree_root(slug: &str) -> PathBuf {
    match std::env::var_os("ISSUE_WORKTREE_ROOT").filter(|root| !root.is_empty()) {
        Some(root) => PathBuf::from(root),
        None => worktree_root().join(slug.split('/').nth(1).unwrap_or_default()),
    }
}

/// A task's worktree in the repo a job is about, with that repo, as a plan.
/// `None` when the task names nothing to work on there. Nothing is made.
fn tree_of(front: &Front, url: Option<&str>) -> Result<Option<(String, Plan)>> {
    // A review of a PR in another repo than the task's first ref runs in the PR's repo.
    let named = url.and_then(refs::ref_of_url).filter(Ref::is_pr);
    let named = named.as_ref().and_then(|pr| strip_github(&pr.r#ref).split('#').next());
    let mut found = match named {
        Some(slug) => worktrees::checkout_for(Some(slug)),
        None => worktrees::checkout_of(Some(front)),
    };
    let slug = found.slug.take().unwrap_or_default();
    let checkout = found.found()?;
    let Some(target) = worktrees::target_of(front, &slug, url) else { return Ok(None) };
    // A checkout git cannot list has no worktree to reuse. Making one there says what is wrong.
    let standing = worktrees::standing(&checkout).unwrap_or_default();
    let plan = worktrees::plan(front, &slug, &checkout, &tree_root(&slug), target, &standing);
    Ok(Some((slug, plan)))
}

/// Where a job on a task runs.
struct Place {
    /// The directory the agent starts in.
    dir: String,
    /// The task's worktree there and its repo, for a job that runs in one.
    tree: Option<(String, Plan)>,
}

impl Place {
    fn plain(dir: String) -> Self {
        Place { dir, tree: None }
    }

    /// The record as it reads once the worktree is the task's, for the brief to name.
    fn noted_on(&self, front: &Front) -> Front {
        let mut front = front.clone();
        if let Some((slug, plan)) = &self.tree {
            worktrees::record(&mut front, slug, plan);
        }
        front
    }
}

/// Where a job on a task runs. Nothing is made.
///
/// Every job that changes code in a repo runs in the task's worktree there,
/// which is made when it is missing. A task started from the board with no
/// repo, and a Linear ticket, which names no repo, are the two that do not. A
/// review and a question use the worktree the task has and make none. With
/// none they run in the repo's main checkout.
fn place_of(front: &Front, action: &str, url: Option<&str>) -> Result<Place> {
    if action == "start" && front.repos.is_empty() && !front.refs.iter().any(Ref::is_github) {
        return Ok(Place::plain(front.worktree.clone().unwrap_or_else(|| text(&config::home_dir()))));
    }
    let job = if action == "work" { jobs::job_for(front) } else { action };
    if job == "ticket" {
        return Ok(Place::plain(checkout_of(front)?));
    }
    let Some((slug, plan)) = tree_of(front, url)? else { return Ok(Place::plain(checkout_of(front)?)) };
    if !plan.serves(action) {
        return Ok(Place::plain(text(&plan.checkout)));
    }
    Ok(Place { dir: text(&plan.path), tree: Some((slug, plan)) })
}

/// Whether git or what is on disk refused a worktree, as against the attempt itself breaking.
fn refused(problem: &worktrees::Error) -> bool {
    use worktrees::Error::{Fetch, InTheWay, WorktreeAdd};
    matches!(problem, Fetch(_) | WorktreeAdd(_) | InTheWay(_))
}

/// Make the worktree a job runs in when it is not there, and note it on the task.
///
/// The record is written here, so a worktree is never left behind unrecorded
/// when the tab that was to open in it does not.
fn settle(ops: &Ops, task: &mut Task, place: &Place) -> Result<()> {
    let Some((_, plan)) = &place.tree else { return Ok(()) };
    worktrees::ensure(plan).map_err(|source| match refused(&source) {
        true => Error::NoWorktree { id: task.id.clone(), source },
        false => source.into(),
    })?;
    let noted = place.noted_on(&task.front);
    if noted != task.front {
        task.front = noted;
        ops.save(task)?;
    }
    Ok(())
}

/// A task's worktree, or what a dry run would make of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum TaskTree {
    /// A dry run, with the plan in words.
    Would {
        id: String,
        plan: String,
    },
    Ready {
        dir: String,
    },
}

/// A task's worktree, made when there is none. A dry run says what it would make.
pub fn worktree(ops: &Ops, id: &str, dry_run: bool) -> Result<TaskTree> {
    let mut task = ops.must_read(Some(id))?;
    let Some((slug, plan)) = tree_of(&task.front, None)? else {
        bail!("{} names no pull request, issue or branch to make a worktree for", task.id);
    };
    if dry_run {
        return Ok(TaskTree::Would { id: task.id, plan: plan.says() });
    }
    let place = Place { dir: text(&plan.path), tree: Some((slug, plan)) };
    settle(ops, &mut task, &place)?;
    Ok(TaskTree::Ready { dir: place.dir })
}

/// One worktree a task records.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TreeRow {
    pub task: String,
    pub repo: Option<String>,
    pub path: String,
    /// The branch it is on. `None` when it is detached, or gone and no branch was recorded.
    pub branch: Option<String>,
    pub exists: bool,
}

/// Every task's worktree, with its branch and whether it is still there.
pub fn worktrees(ops: &Ops) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for rec in ops.store.list(true) {
        let Some(front) = &rec.front else { continue };
        for tree in worktrees::trees_of(Some(front)) {
            let dir = Path::new(&tree.path);
            let exists = dir.is_dir();
            // The branch is read from the directory while it is there, because an agent can move it.
            let branch = if exists { worktrees::branch_in(dir) } else { front.branch.clone() };
            let repo = tree.repo.or_else(|| worktrees::checkout_of(Some(front)).slug);
            rows.push(TreeRow { task: rec.id.clone(), repo, path: tree.path, branch, exists });
        }
    }
    rows
}

/// The PRs a rebase of this task covers, as `owner/repo#N`: every open one whose branch takes a push.
fn rebase_prs(front: &Front) -> Vec<String> {
    front.open_prs().filter(|r| !r.read_only).map(|r| strip_github(&r.r#ref).to_string()).collect()
}

fn where_of(ops: &Ops, block: &MuxBlock) -> Result<String> {
    Ok(ops.mux.where_(block)?)
}

fn worktree_root() -> PathBuf {
    config::path("worktreeRoot").unwrap_or_default()
}

/// A task to start with no issue, ticket or PR behind it.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// What to do. It is the agent's whole brief, and its first line is the title unless one is given.
    pub say: String,
    pub title: Option<String>,
    /// The repos to work in, each as `owner/repo`.
    pub repos: Vec<String>,
    pub agent: Option<String>,
    pub focus: bool,
    /// Make the task and its worktrees, and start no agent.
    pub no_spawn: bool,
    pub dry_run: bool,
}

/// What became of the agent a new task was to get.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "agent", rename_all = "camelCase")]
pub enum LaunchAgent {
    /// None was asked for.
    Skipped,
    /// The chosen multiplexer does not answer, so none was started.
    Unreachable {
        driver: String,
    },
    Started(Spawned),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Launched {
    /// A dry run: the task it would make, and each worktree plan in words.
    Would {
        id: String,
        title: String,
        plans: Vec<String>,
    },
    Created {
        id: String,
        worktrees: Vec<String>,
        agent: LaunchAgent,
    },
}

/// Start a task that has no issue, ticket or PR behind it, and an agent on it.
///
/// Each repo named gets a worktree on one new branch, cut from that repo's
/// default branch. What was asked is the agent's whole brief and is kept on
/// the task.
pub fn launch(ops: &Ops, args: &Launch) -> Result<Launched> {
    let say = args.say.trim().to_string();
    if say.is_empty() {
        bail!("launch needs what to do — skbd launch \"what to do\" [--repos owner/a,owner/b]");
    }
    let title = clip(args.title.as_deref().unwrap_or_else(|| say.split('\n').next().unwrap_or_default()).trim(), 90);
    let slug = NOT_SLUG.replace_all(&title.to_lowercase(), "-").trim_matches('-').to_string();
    let slug = clip(&slug, 40).trim_end_matches('-').to_string();
    let slug = if slug.is_empty() { "task".to_string() } else { slug };
    let mut id = format!("t-{slug}");
    let mut n = 2;
    while ops.store.read(&id).is_some() {
        id = format!("t-{slug}-{n}");
        n += 1;
    }
    let name = id[2..].to_string();
    let branch = format!("skbd/{name}");

    let mut repos: Vec<String> = Vec::new();
    for repo in args.repos.iter().map(|repo| repo.trim()).filter(|r| !r.is_empty()) {
        if !repos.iter().any(|had| had == repo) {
            repos.push(repo.to_string());
        }
    }
    if let Some(bad) = repos.iter().find(|r| !SLUG.is_match(r)) {
        bail!("{bad} is not owner/repo");
    }
    // Every checkout is found before anything is made, so a typo leaves nothing behind.
    let naming = Front { branch: Some(branch.clone()), repos: repos.clone(), ..Front::default() };
    let mut plans: Vec<(String, Plan)> = Vec::new();
    for repo in &repos {
        let Some((slug, plan)) = tree_of(&Front { repos: vec![repo.clone()], ..naming.clone() }, None)? else {
            bail!("{branch} is not a branch name");
        };
        plans.push((slug, plan));
    }

    if args.dry_run {
        return Ok(Launched::Would { id, title, plans: plans.iter().map(|(_, plan)| plan.says()).collect() });
    }

    for (repo, plan) in &plans {
        worktrees::ensure(plan).map_err(|source| match refused(&source) {
            true => Error::Repo { repo: repo.clone(), source },
            false => source.into(),
        })?;
    }
    let made: Vec<String> = plans.iter().map(|(_, plan)| text(&plan.path)).collect();
    let front = Front {
        id: id.clone(),
        title,
        status: "triaged".to_string(),
        created: Some(store::now()),
        updated: Some(store::now()),
        adhoc: true,
        repos,
        branch: (!made.is_empty()).then(|| branch.clone()),
        worktree: made.first().cloned(),
        worktrees: plans.iter().map(|(repo, plan)| json!({ "repo": repo, "path": text(&plan.path) })).collect(),
        ..Front::default()
    };
    ops.store.write(&id, &front, &format!("## Asked\n\n{say}\n"))?;
    ops.did(format!("{id} created{}", if made.is_empty() { String::new() } else { format!("  {}", made.join("  ")) }));
    let created = |agent: LaunchAgent| Launched::Created { id: id.clone(), worktrees: made.clone(), agent };
    if args.no_spawn || std::env::var_os("SKBD_NO_SPAWN").is_some_and(|v| !v.is_empty()) {
        return Ok(created(LaunchAgent::Skipped));
    }
    if !ops.mux.available() {
        return Ok(created(LaunchAgent::Unreachable { driver: ops.mux.chosen() }));
    }
    let started = spawn(
        ops,
        &Spawn {
            id: id.clone(),
            action: Some("start".to_string()),
            say: Some(say),
            agent: args.agent.clone(),
            focus: args.focus,
            ..Spawn::default()
        },
    )?;
    Ok(created(LaunchAgent::Started(started)))
}

fn read_brief(file: &Path, id: &str) -> String {
    format!("Read {} and follow it exactly. It is your whole brief for task {id}.", file.display())
}

fn write_brief(ops: &Ops, id: &str, brief: &str) -> Result<PathBuf> {
    let dir = ops.store.dir.join("briefs");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{id}.md"));
    std::fs::write(&file, format!("{}\n", brief.trim_end()))?;
    Ok(file)
}

fn context_of(ops: &Ops, task: &Task) -> String {
    jobs::context_of(&task.front, &task.body, |key| ops.store.read_ticket_text(key))
}

/// The lowest GitHub issue a task holds, which is the one its worker is briefed on.
fn issue_of(task: &Task) -> Result<u64> {
    let issue = task
        .front
        .issues()
        .filter_map(|r| r.r#ref.strip_prefix("github:")?.split('#').nth(1)?.parse::<u64>().ok())
        .min();
    match issue {
        Some(issue) => Ok(issue),
        None => bail!("{} holds no GitHub issue to work", task.id),
    }
}

/// The prompt an issue worker starts with, once its worktree is there.
///
/// One task picked on the board needs one agent, so the tab that opens is
/// the worker itself. The brief is written to a file and the agent is told
/// to read it, because a one-line prompt submits reliably and a pasted page
/// of markdown may not.
fn prepare_issue_worker(ops: &Ops, task: &Task, issue: u64, plan: &Plan, own: &str) -> Result<String> {
    let template = worker_prompt();
    if !template.exists() {
        bail!("missing {}", template.display());
    }
    let brief = BRIEF_HEAD
        .replace(&std::fs::read_to_string(&template)?, "")
        .replace("{{ISSUE}}", &issue.to_string())
        .replace("{{TITLE}}", &task.front.title)
        .replace("{{BRANCH}}", plan.target.branch().unwrap_or_default())
        .replace("{{WORKTREE}}", &text(&plan.path))
        .replace("{{BASE_REF}}", &worktrees::base_of(&plan.checkout, &plan.slug))
        .trim()
        .to_string();
    let context = context_of(ops, task);
    let file = write_brief(
        ops,
        &task.id,
        &format!("{brief}{own}\n\n# What this task already holds\n\nRead this before step 2.\n\n{context}"),
    )?;
    Ok(read_brief(&file, &task.id))
}

/// The brief for a task that holds only Linear tickets.
///
/// The instructions are the fixed template. What the task holds follows them,
/// so the agent starts with the ticket's text and anything already linked.
fn prepare_ticket_worker(ops: &Ops, task: &Task, instructions: &str) -> Result<String> {
    let context = context_of(ops, task);
    let file = write_brief(
        ops,
        &task.id,
        &format!("# {}\n\n{instructions}\n\n# What this task already holds\n\n{context}", task.id),
    )?;
    Ok(read_brief(&file, &task.id))
}

/// Your instructions for this task's repo and this brief, as a section to add, or nothing.
fn own_instructions(front: &Front, action: &str, url: Option<&str>) -> Result<String> {
    let keys = jobs::prompt_keys(action, front, url);
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let prompts = config::resolve("prompts")?.value.unwrap_or(Value::Null);
    let said =
        jobs::repo_prompt(&prompts, worktrees::checkout_of(Some(front)).slug.as_deref(), &keys, read_prompt_file)?;
    if said.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "\n\n# Your instructions for this repo\n\nThese come from the person you are working for. Follow them along with the brief. Where they differ from it, they win, except that you still record the result on the task as the brief says.\n\n{said}"
    ))
}

fn session_parts(session: &AgentSession) -> (&str, &str, &str) {
    (
        session.kind.as_deref().unwrap_or_default(),
        session.id.as_deref().unwrap_or_default(),
        session.cwd.as_deref().unwrap_or_default(),
    )
}

/// An agent's session, by the agent's kind and the session's id.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionRef {
    pub kind: String,
    pub id: String,
}

impl SessionRef {
    fn of(session: &AgentSession) -> Self {
        let (kind, id, _) = session_parts(session);
        SessionRef { kind: kind.to_string(), id: id.to_string() }
    }
}

/// The agent `n` names, as its place in the task's list. `n` counts from 1.
fn agent_at(n: Option<&str>, task: &Task) -> Result<Option<usize>> {
    let Some(n) = n else { return Ok(None) };
    match n.parse::<usize>() {
        Ok(at) if (1..=task.front.agents.len()).contains(&at) => Ok(Some(at - 1)),
        _ => bail!("{} has no agent {n}, it lists {}", task.id, task.front.agents.len()),
    }
}

/// Call an agent what its terminal calls it, when the terminal says.
fn name_after(agent: &mut Agent, name: Option<&str>) {
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        agent.name = Some(name.to_string());
    }
}

/// Bring a task's lead agent back in its own session, with everything it had
/// read and done. With no session to find, the error is `mux::Error::NoSession`.
fn resume_agent(ops: &Ops, task: &mut Task, args: &Spawn) -> Result<Spawned> {
    let lead = task.front.lead().cloned().unwrap_or_default();
    if ops.status_of(lead.terminal()).is_some() {
        let at = lead.terminal().map(|block| where_of(ops, block)).transpose()?.unwrap_or_default();
        return Err(mux::Error::AgentAlive { task: task.id.clone(), at }.into());
    }
    let Some(session) = agents::session_of(&task.front, &lead)? else {
        return Err(mux::Error::NoSession { task: task.id.clone() }.into());
    };
    let (kind, id, cwd) = session_parts(&session);
    if args.dry_run {
        return Ok(Spawned::WouldResume {
            id: task.id.clone(),
            cwd: cwd.to_string(),
            session: SessionRef::of(&session),
        });
    }
    if !ops.mux.available() {
        let agent = agents::named(kind)?;
        let mut by_hand = vec![agent.bin().to_string()];
        by_hand.extend(agent.resume_args(id, &ArgOpts::default()));
        let by_hand = ByHand { command: by_hand.join(" "), cwd: cwd.to_string() };
        return Err(mux::Error::NotReachable { driver: ops.mux.chosen(), by_hand: Some(by_hand) }.into());
    }
    let spawned = ops.mux.open(&OpenRequest {
        label: &task.id,
        cwd,
        prompt: None,
        name: &task.id,
        agent: Some(kind),
        resume: Some(id),
    })?;
    let action = lead.mux.as_ref().and_then(|m| m.action.clone()).unwrap_or_else(|| "work".to_string());
    let agent = spawned.agent.clone();
    let label = Some(task.id.clone());
    let entry = task.front.lead_mut();
    entry.session = Some(session.clone());
    entry.mux = Some(MuxBlock { action: Some(action), label, started_at: Some(store::now()), ..spawned.clone() });
    name_after(entry, agent.as_deref());
    // A resumed agent waits to be told what is next, so the status is left alone.
    claim(&mut task.front, &[], true);
    ops.save(task)?;
    if args.focus {
        ops.mux.focus(&spawned)?;
    }
    Ok(Spawned::Resumed { id: task.id.clone(), session: SessionRef::of(&session), at: where_of(ops, &spawned)?, agent })
}

/// Why an agent stays where it is, or `None` when it can be moved to `to`.
fn stays(block: &MuxBlock, status: Option<&str>, here: Option<&MuxBlock>, to: &str, force: bool) -> Option<String> {
    if block.driver.as_deref() == Some(to) {
        return Some(format!("it is already in {to}"));
    }
    if here.is_some_and(|here| mux::same_agent(here, block)) {
        return Some("it is the terminal this command is running in".to_string());
    }
    match status {
        Some(busy @ ("working" | "blocked")) if !force => {
            Some(format!("its agent is {busy}, and moving it would interrupt that (--force moves it anyway)"))
        }
        _ => None,
    }
}

/// Which agents to move, and where.
#[derive(Clone, Debug, Default)]
pub struct Move {
    /// The tasks whose agents move. Every task with an agent when none is named.
    pub ids: Vec<String>,
    /// One of a task's agents, by its place in the list, counted from 1.
    pub agent: Option<String>,
    /// The multiplexer to move to. The chosen one when none is named.
    pub to: Option<String>,
    /// Move an agent that is working or blocked too.
    pub force: bool,
    pub dry_run: bool,
}

/// How many agents moved, of how many were asked about. Each agent's own
/// story is in the notes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Moved {
    pub moved: usize,
    pub asked: usize,
    pub to: String,
    pub dry_run: bool,
}

/// Move agents to another multiplexer. A running program cannot change the
/// terminal it is in, so a move ends the agent where it is and resumes its
/// session, with everything it had read and done, in the new place.
///
/// Every agent a task lists is moved, or the one `agent` names.
pub fn r#move(ops: &Ops, args: &Move) -> Result<Moved> {
    let to = args.to.clone().unwrap_or_else(|| ops.mux.chosen());
    ops.mux.driver(&to)?;
    let held = |r: &store::Record| r.front.as_ref().is_some_and(|front| front.blocks().next().is_some());
    let ids: Vec<String> = match args.ids.is_empty() {
        false => args.ids.iter().map(|token| ops.resolve_id(Some(token))).collect::<Result<_>>()?,
        true => ops.store.list(false).into_iter().filter(held).map(|r| r.id).collect(),
    };
    let here = ops.mux.here(None).ok();
    let target = mux::Registry::at(ops.store.clone()).with_chosen(&to);
    let (mut moved, mut asked) = (0, 0);
    for id in &ids {
        let mut task = ops.task_of(id)?;
        let only = agent_at(args.agent.as_deref(), &task)?;
        let picked: Vec<usize> = (0..task.front.agents.len())
            .filter(|at| task.front.agents[*at].mux.is_some() && only.is_none_or(|only| only == *at))
            .collect();
        if picked.is_empty() {
            asked += 1;
            ops.did(format!("{id}  skipped: it has no agent"));
            continue;
        }
        let sessions = agents::sessions_of(&task.front)?;
        for at in picked {
            asked += 1;
            // The lead goes by the task's id, and an extra agent by its place in the list too.
            let who = if at == 0 { id.clone() } else { format!("{id} agent {}", at + 1) };
            let Some(block) = task.front.agents[at].mux.clone() else { continue };
            let status = ops.status_of(Some(&block));
            if let Some(why) = stays(&block, status.as_deref(), here.as_ref(), &to, args.force) {
                ops.did(format!("{who}  skipped: {why}"));
                continue;
            }
            let Some(session) = sessions[at].clone() else {
                ops.did(format!("{who}  skipped: no session of its agent was found to resume"));
                continue;
            };
            let (kind, session_id, cwd) = session_parts(&session);
            let from = where_of(ops, &block).unwrap_or_default();
            if args.dry_run {
                ops.did(format!("{who}  would move {kind} session {session_id} from {from} to {to}"));
                continue;
            }
            // Ended first: two programs must not write to one session.
            if status.is_some() {
                ops.mux.close(&block)?;
            }
            let name = if at == 0 { id.as_str() } else { filled(&block.agent).unwrap_or(id) };
            let label = if at == 0 { id.as_str() } else { filled(&block.label).unwrap_or(name) };
            let request = OpenRequest { label, cwd, prompt: None, name, agent: Some(kind), resume: Some(session_id) };
            let spawned = match target.open(&request) {
                Ok(spawned) => spawned,
                Err(err) => {
                    ops.did(format!("{who}  closed in {from}, but could not be resumed in {to}: {err:#}"));
                    continue;
                }
            };
            let entry = &mut task.front.agents[at];
            entry.session = Some(session.clone());
            entry.mux = Some(MuxBlock {
                action: block.action.clone(),
                label: Some(label.to_string()),
                started_at: Some(store::now()),
                ..spawned.clone()
            });
            ops.save(&mut task)?;
            ops.did(format!("{who}  moved {kind} session {session_id} from {from} to {}", target.where_(&spawned)?));
            moved += 1;
        }
    }
    Ok(Moved { moved, asked, to, dry_run: args.dry_run })
}

/// The session a job should come back in, when every agent of the task is
/// gone. It is the lead's. A review is a fresh read, `force` asks for a new agent, and a session
/// whose directory is gone has nowhere to run.
fn session_to_resume(task: &Task, action: &str, force: bool) -> Result<Option<AgentSession>> {
    if force || action == "review" {
        return Ok(None);
    }
    if action == "work" && jobs::job_for(&task.front) == "review" {
        return Ok(None);
    }
    let Some(lead) = task.front.lead() else { return Ok(None) };
    let session = agents::session_of(&task.front, lead)?;
    Ok(session.filter(|s| filled(&s.cwd).is_some_and(|cwd| Path::new(cwd).exists())))
}

/// The agent a new tab runs: the one asked for, else the kind the task's lead last had, else the setting.
fn agent_for(asked: Option<&str>, front: &Front) -> Result<String> {
    let name = match asked {
        Some(name) => name.to_string(),
        None => front.lead_block().and_then(|m| filled(&m.kind)).map(str::to_string).unwrap_or_else(agents::chosen),
    };
    Ok(agents::named(&name)?.name().to_string())
}

/// Keep the task's review loop in step with the job its agent is given.
///
/// Work that ends in a new PR starts the loop. A review or a fix inside it is
/// recorded, so the next step can tell which one the agent just came back from.
fn follow_loop(front: &mut Front, action: &str) {
    let max = config::num("work.reviewRounds").unwrap_or(0.0) as i64;
    let now = Some(store::now());
    if action == "start" || (action == "work" && ["issue", "ticket"].contains(&jobs::job_for(front))) {
        front.r#loop =
            (max > 0).then(|| Loop { round: 0, max, last: Some("work".to_string()), sent_at: now, ..Loop::default() });
        return;
    }
    let Some(active) = front.r#loop.clone() else { return };
    if action == "review" {
        // The count belongs to one reviewer. When a different agent takes the
        // review over it starts again, with the limit as it is set now.
        let by = filled(&active.second).map(str::to_string).unwrap_or_else(|| agent_kind(front));
        let same = filled(&active.by).is_none_or(|had| had == by);
        front.r#loop = Some(Loop {
            round: if same { active.round + 1 } else { 1 },
            max: if same { active.max } else { (if max != 0 { max } else { active.max }).max(1) },
            by: Some(by),
            last: Some("review".to_string()),
            sent_at: now,
            ..active
        });
    } else if action == "fix" {
        front.r#loop = Some(Loop { last: Some("fix".to_string()), sent_at: now, ..active });
    }
}

/// A job to put an agent on.
#[derive(Clone, Debug, Default)]
pub struct Spawn {
    /// The task's id, and nothing looser: it lands in a prompt, a tab label and an agent name.
    pub id: String,
    /// One of [`jobs::ACTIONS`]. `work` when none is given, or the lead's last job on a resume.
    pub action: Option<String>,
    /// The agent a new tab runs, `claude` or `codex`.
    pub agent: Option<String>,
    /// What to tell the agent, for the jobs that take words.
    pub say: Option<String>,
    /// The link a review is about.
    pub url: Option<String>,
    /// Reopen the lead agent in the session it had.
    pub resume: bool,
    pub focus: bool,
    /// Start a fresh agent beside a live one.
    pub force: bool,
    pub dry_run: bool,
}

/// Your own instructions that a brief carries, and the repo they are for.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OwnBriefs {
    pub briefs: Vec<String>,
    pub repo: Option<String>,
}

/// What a dry run of a job would do.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Planned {
    pub id: String,
    pub job: String,
    /// The directory the tab would start in.
    pub starting: String,
    pub resuming: Option<SessionRef>,
    /// The worktree plan in words, for a job that runs in one.
    pub tree: Option<String>,
    /// The first line of what the agent would be told.
    pub told: String,
    pub own: Option<OwnBriefs>,
}

/// What putting an agent on a task did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Spawned {
    Would(Planned),
    WouldResume {
        id: String,
        cwd: String,
        session: SessionRef,
    },
    /// The lead is back in its session, waiting to be told what is next.
    Resumed {
        id: String,
        session: SessionRef,
        at: String,
        agent: Option<String>,
    },
    /// Another agent reviews it, in a tab of its own.
    Second {
        id: String,
        status: String,
        at: String,
        reviewer: String,
    },
    /// The job went to an agent that was still there.
    Sent {
        id: String,
        status: String,
        action: String,
        agent: Option<String>,
        at: String,
    },
    Started {
        id: String,
        status: String,
        action: String,
        at: String,
        agent: Option<String>,
        /// The session the lead came back in, when it did.
        resumed: Option<SessionRef>,
    },
}

/// Put an agent on this task, in a tab or session of its own.
///
/// The prompt comes from the action and never from the caller, because the
/// board reaches this too. Everything that crosses into the session
/// is either a fixed template or a ref already on the record.
pub fn spawn(ops: &Ops, args: &Spawn) -> Result<Spawned> {
    let mut task = ops.must_read_task_id(Some(&args.id))?;
    let id = task.id.clone();
    if args.resume {
        match resume_agent(ops, &mut task, args) {
            Err(Error::Mux(mux::Error::NoSession { .. })) => {
                ops.did(format!("{id} has no agent session on record, so a fresh agent picks it up"));
            }
            resumed => return resumed,
        }
    }
    let last_action = || task.front.lead_block().and_then(|m| filled(&m.action)).unwrap_or("work").to_string();
    let action = match filled(&args.action) {
        Some(action) => action.to_string(),
        None if args.resume => last_action(),
        None => "work".to_string(),
    };
    let action = action.as_str();

    // A queued review carries the link it was asked about.
    let url: Option<String> = filled(&args.url)
        .map(str::to_string)
        .or_else(|| task.front.request.as_ref().and_then(|q| q.url.clone()))
        .or_else(|| task.front.r#loop.as_ref().and_then(|_| jobs::loop_pr(&task.front)).and_then(|pr| pr.url.clone()));
    let url = url.as_deref();
    let job_of = |front: &Front| if action == "work" { Some(jobs::job_for(front)) } else { None };
    let issue = if job_of(&task.front) == Some("issue") { Some(issue_of(&task)?) } else { None };
    // The brief names the task's worktree, so where the job runs is settled first.
    let place = place_of(&task.front, action, url);
    let mut briefed = place.as_ref().map_or_else(|_| task.front.clone(), |place| place.noted_on(&task.front));
    // A review in the main checkout is told to read the PR through gh, whatever worktree the record names.
    if action == "review" && place.as_ref().is_ok_and(|place| place.tree.is_none()) {
        briefed.worktree = None;
    }
    let comments_of = |key: &str| ops.store.read_ticket_comments(key);
    let mut prompt = jobs::prompt_for(
        action,
        &Ask {
            id: &id,
            prs: &rebase_prs(&task.front),
            front: Some(&briefed),
            url,
            say: filled(&args.say).unwrap_or_default(),
            comments_of: Some(&comments_of),
            waiting: &ops.store.feedback_of(&task.front),
        },
    )?;
    let own = own_instructions(&task.front, action, url)?;

    // Say what would happen without making a worktree or opening a tab.
    if args.dry_run {
        let place = place?;
        let job = job_of(&task.front).unwrap_or(action);
        let told = match (issue, &place.tree) {
            (Some(issue), Some((_, plan))) => {
                format!("(the brief for issue {issue}, cut from {})", worktrees::base_of(&plan.checkout, &plan.slug))
            }
            _ => prompt,
        };
        let back = match mux::acting_lead(&ops.statuses(&task.front)) {
            Some(_) => None,
            None => session_to_resume(&task, action, args.force)?,
        };
        let starting = back.as_ref().and_then(|s| filled(&s.cwd)).unwrap_or(&place.dir);
        return Ok(Spawned::Would(Planned {
            job: job.to_string(),
            starting: starting.to_string(),
            resuming: back.as_ref().map(SessionRef::of),
            tree: place.tree.as_ref().map(|(_, plan)| plan.says()),
            told: clip(told.split('\n').next().unwrap_or_default(), 160),
            own: (!own.is_empty()).then(|| OwnBriefs {
                briefs: jobs::prompt_keys(action, &task.front, url),
                repo: worktrees::checkout_of(Some(&task.front)).slug,
            }),
            id,
        }));
    }

    ops.mux.reachable()?;

    // A blocked agent is sitting on a question, and a paste would answer it.
    let statuses = ops.statuses(&task.front);
    let asked = mux::acting_lead(&statuses).filter(|at| statuses[*at].as_deref() == Some("blocked"));
    if let Some(block) = asked.and_then(|at| task.front.agents[at].mux.as_ref()).filter(|_| !args.force) {
        return Err(Error::AgentWaiting { at: where_of(ops, block)?, id });
    }

    // A job the brief refuses, or one with no multiplexer to run in, says so before a missing checkout does.
    let place = place?;
    settle(ops, &mut task, &place)?;
    follow_loop(&mut task.front, action);
    if action == "address" {
        store::note_addressing(&mut task.front, &store::now());
    }
    if job_of(&task.front) == Some("ci") {
        jobs::note_ci_fix(&mut task.front, &store::now());
    }
    // An extra agent that has stopped has nothing left in its tab.
    // One still finishing its last message is left for the next sweep.
    if task.front.agents.len() > 1 {
        ops.mux.sweep_extras(false, Some(&id))?;
        if let Some(swept) = ops.store.read(&id).and_then(|rec| rec.front) {
            task.front.agents = swept.agents;
        }
    }

    // One tab per task, named for the task, whatever it is asked to do next.
    let label = id.as_str();
    let cwd = place.dir.clone();
    let job = job_of(&task.front);
    if let (Some(issue), Some((_, plan))) = (issue, &place.tree) {
        prompt = prepare_issue_worker(ops, &task, issue, plan, &own)?;
    }
    if job == Some("ticket") || action == "ask" {
        // What was asked comes first, then everything the task already holds.
        prompt = prepare_ticket_worker(ops, &task, &format!("{prompt}{own}"))?;
    } else if ["rebase", "address", "review", "fix", "start"].contains(&action)
        || job == Some("review")
        || (!own.is_empty() && job != Some("issue"))
    {
        // A long brief, or one with your instructions added, is read from a file.
        prompt = read_brief(&write_brief(ops, &id, &format!("{prompt}{own}"))?, &id);
    }

    // A second opinion is another agent's, in a tab of its own. It joins the
    // list after the lead, because the fixes that follow are the lead's to make.
    let second = task.front.r#loop.as_ref().and_then(|l| filled(&l.second)).filter(|_| action == "review");
    if let Some(second) = second.map(str::to_string) {
        // The last round's reviewer makes way for this one.
        let last_round = |agent: &Agent| {
            let reviews = |b: &MuxBlock| b.action.as_deref() == Some("review") && b.kind.as_deref() == Some(&second);
            agent.mux.as_ref().is_some_and(reviews)
        };
        for at in (1..task.front.agents.len()).rev() {
            if !last_round(&task.front.agents[at]) {
                continue;
            }
            if let Some(block) = task.front.agents.remove(at).terminal() {
                ops.mux.close(block)?;
            }
        }
        let name = format!("{id}-review");
        let spawned = ops.mux.open(&OpenRequest {
            label: &name,
            cwd: &cwd,
            prompt: Some(&prompt),
            name: &name,
            agent: Some(&second),
            resume: None,
        })?;
        let block = MuxBlock { action: Some("review".to_string()), started_at: Some(store::now()), ..spawned.clone() };
        task.front.agents.push(Agent { name: spawned.agent.clone(), ..Agent::in_terminal(block) });
        claim(&mut task.front, &[], false);
        ops.save(&mut task)?;
        if args.focus {
            ops.mux.focus(&spawned)?;
        }
        return Ok(Spawned::Second { id, status: task.front.status, at: where_of(ops, &spawned)?, reviewer: second });
    }

    // An agent of the task is still there, so the job goes to it and not to
    // another agent that knows nothing of what the first one did. That is the
    // lead, or the next live agent when the lead's terminal is gone.
    let statuses = ops.statuses(&task.front);
    let target = mux::acting_lead(&statuses).filter(|_| !args.force);
    if let Some((at, block)) = target.and_then(|at| Some((at, task.front.agents[at].mux.clone()?))) {
        ops.mux.send(&block, &prompt)?;
        if block.label.as_deref() != Some(label) {
            ops.mux.rename(&block, label)?;
        }
        let entry = &mut task.front.agents[at];
        entry.mux = Some(MuxBlock {
            action: Some(action.to_string()),
            label: Some(label.to_string()),
            opened_at: block.opened_at.clone().or_else(|| block.started_at.clone()),
            started_at: Some(store::now()),
            ..block.clone()
        });
        name_after(entry, block.agent.as_deref());
        claim(&mut task.front, &[], action == "ask");
        ops.save(&mut task)?;
        if args.focus {
            ops.mux.focus(&block)?;
        }
        return Ok(Spawned::Sent {
            status: task.front.status,
            action: action.to_string(),
            agent: block.agent.clone(),
            at: where_of(ops, &block)?,
            id,
        });
    }

    // With every agent gone, the lead comes back in its own session and is told the job there.
    let session = session_to_resume(&task, action, args.force)?;
    if session.is_some() && prompt.contains('\n') {
        // The prompt rides on a command line, so a long one is read from a file.
        prompt = read_brief(&write_brief(ops, &id, &prompt)?, &id);
    }

    let spawned = match &session {
        Some(session) => {
            let (kind, resume, dir) = session_parts(session);
            ops.mux.open(&OpenRequest {
                label,
                cwd: dir,
                prompt: Some(&prompt),
                name: &id,
                agent: Some(kind),
                resume: Some(resume),
            })?
        }
        None => {
            let agent = agent_for(filled(&args.agent), &task.front)?;
            ops.mux.open(&OpenRequest {
                label,
                cwd: &cwd,
                prompt: Some(&prompt),
                name: &id,
                agent: Some(&agent),
                resume: None,
            })?
        }
    };

    let block = MuxBlock {
        action: Some(action.to_string()),
        label: Some(label.to_string()),
        started_at: Some(store::now()),
        ..spawned.clone()
    };
    // `force` beside a live agent adds one to the list and leaves the live
    // one its terminal. With every agent gone the new terminal is the lead's.
    if statuses.iter().any(Option::is_some) {
        task.front.agents.push(Agent { name: spawned.agent.clone(), ..Agent::in_terminal(block) });
    } else {
        let lead = task.front.lead_mut();
        lead.mux = Some(block);
        if let Some(session) = &session {
            lead.session = Some(session.clone());
        }
        name_after(lead, spawned.agent.as_deref());
    }
    claim(&mut task.front, &[], action == "ask");
    ops.save(&mut task)?;
    if args.focus {
        ops.mux.focus(&spawned)?;
    }
    Ok(Spawned::Started {
        status: task.front.status,
        action: action.to_string(),
        at: where_of(ops, &spawned)?,
        agent: spawned.agent.clone(),
        resumed: session.as_ref().map(SessionRef::of),
        id,
    })
}

/// The task that holds a GitHub or Linear link, made if there is none.
///
/// A task made from a bare link is only a number, so a GitHub one is read
/// straight away to give the card its title, author and CI state. Whatever
/// asked for the task goes ahead without them if that read fails.
fn task_for(ops: &Ops, url: &str) -> Result<Task> {
    let Some(parsed) = refs::ref_of_url(url) else { bail!("not a GitHub issue/PR or Linear URL: {url}") };
    let named = parsed.r#ref.clone();
    let id = match ops.store.find_by_refs(std::slice::from_ref(&named)).first() {
        Some(rec) => rec.id.clone(),
        None => {
            let open = Ref { state: Some("open".to_string()), ..parsed };
            let Some(front) = store::blank_task(vec![open], "", None) else { bail!("{named} cannot name a task") };
            ops.store.write(&front.id, &front, "")?;
            ops.did(format!("{} created  {named}", front.id));
            front.id
        }
    };
    let task = ops.must_read(Some(&id))?;
    if task.front.title.is_empty() && named.starts_with("github:") {
        let read = crate::scan::run_quietly(&ops.store, &["--task".to_string(), id.clone()]);
        if read.code != 0 {
            let said = read.stderr.lines().next().unwrap_or_default().trim();
            ops.warned(format!(
                "{id}: could not read it from GitHub: {}",
                if said.is_empty() { "no reason given" } else { said }
            ));
        }
        return ops.must_read(Some(&id));
    }
    Ok(task)
}

/// The pull requests some links name, each as its URL, once each and in the order given.
pub fn review_targets(links: &[String]) -> Result<Vec<String>> {
    if links.is_empty() {
        bail!("review needs one or more GitHub pull request links");
    }
    let mut targets: Vec<String> = Vec::new();
    for given in links {
        let Some(m) = PR_URL.captures(given).or_else(|| PR_REF.captures(given)) else {
            bail!("not a GitHub pull request link: {given}");
        };
        let url = format!("https://github.com/{}/{}/pull/{}", &m[1], &m[2], &m[3]);
        if !targets.contains(&url) {
            targets.push(url);
        }
    }
    Ok(targets)
}

/// How to review pull requests.
#[derive(Clone, Debug, Default)]
pub struct Review {
    /// Leave opening the tab to the board, which opens three at a time.
    pub queue: bool,
    pub focus: bool,
    pub force: bool,
    pub dry_run: bool,
}

/// What asking for a review of one pull request did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Reviewed {
    /// A dry run. `id` is `None` when the review would make the task.
    Would {
        id: Option<String>,
        dir: String,
        tree: Option<String>,
        url: String,
    },
    Queued {
        id: String,
    },
    Started(Spawned),
}

/// Review one pull request, by its URL from [`review_targets`]: a task for
/// it and an agent on the task. `order` is its place among the links asked for.
///
/// The tab opens in the task's worktree, on the PR's head, and runs
/// `/review-pr` on the link. The task is what the board follows the review
/// by, so it is made first and stays even when no tab could be opened.
pub fn review(ops: &Ops, url: &str, order: usize, args: &Review) -> Result<Reviewed> {
    if args.dry_run {
        let Some(parsed) = refs::ref_of_url(url) else { bail!("not a GitHub pull request link: {url}") };
        let held = ops.store.find_by_refs(std::slice::from_ref(&parsed.r#ref)).into_iter().next();
        let front = held
            .as_ref()
            .and_then(|rec| rec.front.clone())
            .unwrap_or_else(|| Front { refs: vec![parsed], ..Front::default() });
        let place = place_of(&front, "review", Some(url))?;
        return Ok(Reviewed::Would {
            id: held.map(|rec| rec.id),
            dir: place.dir,
            tree: place.tree.as_ref().map(|(_, plan)| plan.says()),
            url: url.to_string(),
        });
    }
    let mut task = task_for(ops, url)?;
    // Queued, the board opens the tab when fewer than three reviews are working.
    if args.queue {
        task.front.request = Some(Request {
            action: "review".to_string(),
            at: Some(store::now()),
            by: Some("board".to_string()),
            url: Some(url.to_string()),
            order: Some(order as i64),
            ..Request::default()
        });
        ops.save(&mut task)?;
        return Ok(Reviewed::Queued { id: task.id });
    }
    let started = spawn(
        ops,
        &Spawn {
            id: task.id.clone(),
            action: Some("review".to_string()),
            url: Some(url.to_string()),
            focus: args.focus,
            force: args.force,
            ..Spawn::default()
        },
    )?;
    Ok(Reviewed::Started(started))
}

/// The board-started task whose agent is in this pane, with a PR it just
/// opened tied to it. An agent told to adopt its PR would otherwise make a
/// second task for it and leave the one it is working for with nothing.
fn started_here(ops: &Ops, url: &str) -> Result<Option<Task>> {
    let Some(parsed) = refs::ref_of_url(url).filter(Ref::is_pr) else { return Ok(None) };
    let Ok(here) = ops.mux.here(None) else { return Ok(None) };
    let found =
        ops.store.list(false).into_iter().find(|t| {
            t.front.as_ref().is_some_and(|f| f.adhoc && f.blocks().any(|block| mux::same_agent(block, &here)))
        });
    let Some(found) = found else { return Ok(None) };
    let mut task = ops.must_read(Some(&found.id))?;
    let named = parsed.r#ref.clone();
    let owner = ops.store.find_by_refs(std::slice::from_ref(&named)).into_iter().find(|t| t.id != task.id);
    if let Some(owner) = owner
        && !absorb(ops, &mut task, &owner)?
    {
        return Ok(None);
    }
    task.front.refs = merge_refs(&task.front.refs, &[Ref { state: Some("open".to_string()), ..parsed }]);
    task.front.status = "pr-open".to_string();
    ops.save(&mut task)?;
    ops.did(format!("{} now holds {named}", task.id));
    Ok(Some(ops.must_read(Some(&task.id))?))
}

/// The terminal to tie to a task, or to let go of.
#[derive(Clone, Debug, Default)]
pub struct Adopt {
    /// A task, by any name it answers to, or a link. A link nothing holds gets a task first.
    pub target: Option<String>,
    /// The multiplexer this terminal is in, when the surroundings do not say.
    pub driver: Option<String>,
    /// Point the task here even though it has a live agent elsewhere.
    pub force: bool,
    /// Let the task's agent go and leave its tab open.
    pub clear: bool,
    /// With `clear`, which agent, by its place in the list, counted from 1.
    pub agent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Adopted {
    LetGo {
        id: String,
    },
    /// The task follows the agent in this terminal. `live` is the agent's status, or `None` when it is gone.
    Followed {
        id: String,
        status: String,
        at: String,
        live: Option<String>,
    },
}

/// Tie the terminal this is run in to a task, so the board can show the
/// agent's status and bring it up. Nothing is started. The task is marked
/// running, since an agent is on it.
///
/// Given a link that no task holds, it makes the task first. An agent follows
/// one task, so every other task tied to this pane lets go. Run by an agent,
/// it records the session too, so the agent can be resumed.
pub fn adopt(ops: &Ops, args: &Adopt) -> Result<Adopted> {
    let token = args.target.as_deref();
    // A link nothing holds yet gets a task, so a PR can be adopted as it is opened.
    let link = token.filter(|t| refs::ref_of_url(t).is_some() && !args.clear);
    let mut task = match link {
        Some(url) => match started_here(ops, url)? {
            Some(task) => task,
            None => task_for(ops, url)?,
        },
        None => ops.must_read(token)?,
    };
    let id = task.id.clone();
    if args.clear {
        let at = agent_at(args.agent.as_deref(), &task)?.unwrap_or(0);
        if task.front.agents.get(at).is_none_or(|agent| agent.mux.is_none()) {
            bail!("{id} has no agent to let go of");
        }
        ops.mux.let_go(&mut task.front, at)?;
        ops.save(&mut task)?;
        return Ok(Adopted::LetGo { id });
    }
    let block = ops.mux.here(args.driver.as_deref())?;
    // A terminal the task already lists keeps its place. Any other becomes the lead's.
    let tied = |agent: &Agent| agent.mux.as_ref().is_some_and(|had| mux::same_agent(had, &block));
    let at = task.front.agents.iter().position(tied).unwrap_or(0);
    let had = task.front.agents.get(at).and_then(|agent| agent.mux.clone());
    if ops.status_of(had.as_ref()).is_some() && !args.force {
        let at = had.as_ref().map(|had| where_of(ops, had)).transpose()?.unwrap_or_default();
        bail!("{id} already has a live agent in {at} — pass --force to point it here instead");
    }
    let action = had.and_then(|m| m.action).unwrap_or_else(|| "work".to_string());
    let mut next =
        MuxBlock { action: Some(action), label: Some(id.clone()), started_at: Some(store::now()), ..block.clone() };
    let session = agents::here();
    if let Some(session) = &session {
        next.kind = session.kind.clone();
    }
    // Somebody is on it now, so it reads as in progress. A finished task stays finished.
    let live = !store::is_terminal(&task.front.status);
    if task.front.agents.is_empty() {
        task.front.agents.push(Agent::default());
    }
    let entry = &mut task.front.agents[at];
    entry.mux = Some(next.clone());
    if session.is_some() {
        entry.session = session;
    }
    if live {
        name_after(entry, block.agent.as_deref());
        claim(&mut task.front, &[], false);
    }
    ops.save(&mut task)?;
    for other in ops.store.list(false) {
        let Some(front) = other.front.as_ref().filter(|_| other.id != id) else { continue };
        let theirs = |at: &usize| front.agents[*at].mux.as_ref().is_some_and(|theirs| mux::same_agent(theirs, &next));
        let tied: Vec<usize> = (0..front.agents.len()).rev().filter(theirs).collect();
        if tied.is_empty() {
            continue;
        }
        let mut front = front.clone();
        for at in tied {
            ops.mux.let_go(&mut front, at)?;
        }
        front.updated = Some(store::now());
        ops.store.write(&other.id, &front, &other.body)?;
        ops.did(format!("{} let go of this agent", other.id));
    }
    Ok(Adopted::Followed { id, status: task.front.status, at: where_of(ops, &next)?, live: ops.status_of(Some(&next)) })
}

/// One multiplexer the board can host agents in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MuxRow {
    pub name: String,
    pub chosen: bool,
    pub reachable: bool,
}

/// The multiplexers, and why the chosen one is chosen: `SKBD_MUX`, `chosen`,
/// `where this was run` or `the fallback`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Muxes {
    pub rows: Vec<MuxRow>,
    pub why: &'static str,
}

/// Choose the multiplexer that hosts new agents. `None` forgets the choice,
/// so the surroundings decide again.
pub fn choose_mux(ops: &Ops, name: Option<&str>) -> Result<()> {
    Ok(ops.mux.choose(name)?)
}

/// Which multiplexer hosts new agents, among the ones there are.
pub fn muxes(ops: &Ops) -> Muxes {
    let why = if std::env::var_os("SKBD_MUX").is_some_and(|v| !v.is_empty()) {
        "SKBD_MUX"
    } else if mux::saved().is_some() {
        "chosen"
    } else if mux::detected().is_some() {
        "where this was run"
    } else {
        "the fallback"
    };
    let chosen = ops.mux.chosen();
    let rows = ops
        .mux
        .names()
        .into_iter()
        .map(|name| MuxRow {
            // A driver that will not load is shown as unreachable.
            reachable: ops.mux.driver(&name).is_ok_and(|driver| driver.available()),
            chosen: name == chosen,
            name,
        })
        .collect();
    Muxes { rows, why }
}

/// An agent that was brought to the front.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Focused {
    pub id: String,
    pub at: String,
    pub status: String,
}

/// Bring one of a task's agents to the front.
///
/// With several, the one that needs a person comes up: a blocked one, then an
/// idle one, then a working one. `agent` names one by its place in the list.
pub fn focus(ops: &Ops, id: &str, agent: Option<&str>) -> Result<Focused> {
    let task = ops.must_read(Some(id))?;
    let id = &task.id;
    let agents = &task.front.agents;
    let Some(first) = agents.iter().position(|agent| agent.terminal().is_some()) else {
        bail!("{id} has no agent — start one with `skbd spawn {id}`");
    };
    let at = match agent_at(agent, &task)? {
        Some(at) => at,
        None => mux::needing(&ops.statuses(&task.front)).unwrap_or(first),
    };
    let Some(block) = agents[at].terminal() else {
        bail!("{id}'s agent {} has no terminal to bring up", at + 1);
    };
    let Some(status) = ops.status_of(Some(block)) else {
        bail!("{id}'s agent in {} is gone — `skbd spawn {id} --force` starts a new one", where_of(ops, block)?);
    };
    if !ops.mux.focus(block)? {
        bail!(
            "{} would not bring up {} — open it by hand",
            block.driver.as_deref().unwrap_or_default(),
            where_of(ops, block)?
        );
    }
    Ok(Focused { id: id.clone(), at: where_of(ops, block)?, status })
}

/// One agent of one task, with its live status.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRow {
    pub task: String,
    /// The agent's place in the task's list, counted from 1.
    pub position: usize,
    pub title: String,
    pub task_status: Option<String>,
    pub action: Option<String>,
    /// `None` when the agent's terminal is gone.
    pub status: Option<String>,
    pub needs_look: bool,
    pub driver: Option<String>,
    pub at: String,
    pub agent: Option<String>,
    pub started_at: Option<String>,
}

/// Every agent of every task, joined with live status, blocked first.
///
/// `blocked` and `idle` lead because both mean a tab needs a look. Neither can
/// tell a finished agent from one parked on a question, so this view never
/// claims a task is done. The record's own status is the only thing that does.
/// A task with several agents has a row for each.
pub fn agents(ops: &Ops) -> Result<Vec<AgentRow>> {
    let live = ops.mux.live();
    let mut rows: Vec<AgentRow> = Vec::new();
    for r in ops.store.list(true) {
        let Some(front) = &r.front else { continue };
        for (position, agent) in front.agents.iter().enumerate() {
            let Some(block) = agent.terminal() else { continue };
            let status = ops.mux.status_of(Some(block), &live).filter(|s| !s.is_empty());
            rows.push(AgentRow {
                task: r.id.clone(),
                position: position + 1,
                title: front.title.clone(),
                task_status: (!front.status.is_empty()).then(|| front.status.clone()),
                action: block.action.clone(),
                needs_look: status.as_deref().is_some_and(|s| mux::NEEDS_LOOK.contains(&s)),
                status,
                driver: block.driver.clone(),
                at: where_of(ops, block)?,
                agent: block.agent.clone(),
                started_at: block.started_at.clone(),
            });
        }
    }
    let started = |row: &AgentRow| row.started_at.clone().unwrap_or_else(|| "null".to_string());
    rows.sort_by(|a, b| {
        mux::rank_status(a.status.as_deref())
            .cmp(&mux::rank_status(b.status.as_deref()))
            .then_with(|| started(a).cmp(&started(b)))
    });
    Ok(rows)
}

/// What a cleanup closed and removed, or would.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cleanup {
    pub worktrees: Vec<Cleaned>,
    pub tabs: Vec<Swept>,
}

/// Close the agent tabs and remove the worktrees of finished tasks.
///
/// A worktree with work left in it is never removed. It is listed with the
/// reason so it can be dealt with by hand.
pub fn cleanup(ops: &Ops, dry_run: bool) -> Result<Cleanup> {
    // Tabs first, so no agent is left sitting in a removed worktree.
    let mut tabs = ops.mux.sweep(dry_run)?;
    tabs.extend(ops.mux.sweep_idle(dry_run, None)?);
    tabs.extend(ops.mux.sweep_extras(dry_run, None)?);
    let worktrees = worktrees::sweep(&ops.store, dry_run)?;
    Ok(Cleanup { worktrees, tabs })
}

/// Let a task's lead agent go, or the one `agent` names, and leave its tab open.
pub fn let_go(ops: &Ops, id: &str, agent: Option<&str>) -> Result<Changed> {
    let args =
        Adopt { target: Some(id.to_string()), clear: true, agent: agent.map(str::to_string), ..Adopt::default() };
    match adopt(ops, &args)? {
        Adopted::LetGo { id } | Adopted::Followed { id, .. } => Ok(Changed { id }),
    }
}

#[cfg(test)]
mod move_tests {
    use super::*;

    fn block(driver: &str, pane: &str) -> MuxBlock {
        let mut block = MuxBlock { driver: Some(driver.into()), ..MuxBlock::default() };
        block.set_field("paneId", pane);
        block
    }

    #[test]
    fn an_agent_moves_unless_it_is_busy_already_there_or_this_one() {
        let orca = block("orca", "p1");
        assert_eq!(stays(&orca, Some("idle"), None, "builtin", false), None);
        // A tab that is gone has only its session left, and that can be resumed.
        assert_eq!(stays(&orca, None, None, "builtin", false), None);
        assert!(stays(&orca, Some("working"), None, "builtin", false).unwrap().contains("working"));
        assert!(stays(&orca, Some("blocked"), None, "builtin", false).unwrap().contains("blocked"));
        assert_eq!(stays(&orca, Some("working"), None, "builtin", true), None);
        assert_eq!(stays(&orca, Some("idle"), None, "orca", false).as_deref(), Some("it is already in orca"));
        // The terminal the command runs in would end the command with it.
        let here = MuxBlock { adopted: true, ..block("orca", "p1") };
        assert!(stays(&orca, Some("idle"), Some(&here), "builtin", true).unwrap().contains("this command"));
        assert_eq!(stays(&orca, Some("idle"), Some(&block("orca", "p2")), "builtin", false), None);
    }
}

//! `skbd scan` pulls my open work from GitHub and Linear, correlates it, and
//! folds the result into the task store.
//!
//! Two providers, one network round trip each. The correlation edges come only
//! from records the providers keep, which are GitHub's
//! `closingIssuesReferences` and Linear's attachments. A regex over a body is
//! never used, because a wrong edge silently fuses two unrelated jobs into one
//! row.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Map, Value, json};

use skbd_config::config;
use skbd_store::model::{Front, Ref};
use skbd_store::rate;
use skbd_store::reconcile::{Plan, plan, release_refs};
use skbd_store::refs::group_work;
use skbd_store::store::{self, Record, Store, blank_task, is_terminal, kept_apart, unclosed};
use skbd_store::usage;
use skbd_worktrees::worktrees::{self, Repos};

use gh::first_line;

pub mod apply;
pub mod feedback;
pub mod gh;
pub mod github;
pub mod linear;
pub mod links;
pub mod providers;

pub use apply::{
    agent_outlived, carry_claim, changed_front, follow_moves, implied_status, let_go, merge_scanned, named,
    rebase_landed, reclaim, refetch_task, title_of,
};
pub use feedback::{feedback_query, github_feedback, linear_feedback, refresh_feedback};
pub use gh::{Allowance, Failed, Failure, Gh, Output, evidence, failure, parse_answer, priced};
pub use github::{
    CI_STATE, Ci, ReviewTiming, awaits_approval, ci_of, failed_already, fetch_refs, fold_refetch, mark_asks, mark_held,
    mark_optional, mark_threads, my_review_at, only_replaced, open_threads, optional_failures, parse_github, pr_item,
    refetch_query, review_timing, scan_github, strays, threads_resolved,
};
pub use linear::{
    LINEAR_QUERY, LinearScan, LinearToken, Rechecked, authorization, comments_text, fold_tickets, linear_for_task,
    linear_graphql, linear_graphql_at, linear_recheck_query, linear_strays, linear_task_query, linear_token,
    only_related, parse_linear, recheck_linear, scan_linear,
};
pub use providers::{Github, Linear};
pub use skbd_plugin_api::{Capability, Manifest, Provider, Scanned, Scope};

/// One GraphQL call to Linear. It takes the token, the query and its variables.
pub type LinearCall = Box<dyn Fn(&str, &str, &Value) -> Result<Value>>;

/// Ends the agents of finished tasks in a store and answers with notes for the report.
pub type AgentSweep = Box<dyn Fn(&Store) -> Vec<String>>;

/// What a scan leaves to the multiplexer.
pub struct Hooks {
    pub sweep_agents: AgentSweep,
}

impl Hooks {
    /// Hooks that leave every agent alone.
    pub fn none() -> Self {
        Hooks { sweep_agents: Box::new(|_| Vec::new()) }
    }
}

/// Everything a scan reads from its surroundings.
pub struct Env {
    pub store: Store,
    pub gh_bin: String,
    pub claude_bin: String,
    /// The one org a sweep covers.
    pub org: Option<String>,
    pub gh_limit: i64,
    pub linear_limit: i64,
    /// The value of `LINEAR_TOKEN`, as the environment gave it.
    pub linear_token: Option<String>,
    pub linear: LinearCall,
    /// Where repos are checked out. `None` reads the settings when worktrees are swept.
    pub repos: Option<Repos>,
    /// How long the first retry of a gateway error waits.
    pub retry: Duration,
    pub hooks: Hooks,
    pub plugins: Plugins,
}

/// The providers that plugins supply, and why any other plugin would not load.
#[derive(Default)]
pub struct Plugins {
    pub loaded: Mutex<Vec<Box<dyn Provider + Send>>>,
    pub failed: Vec<String>,
}

impl Plugins {
    /// Every installed plugin that reports items. They sit in `plugins` beside the settings file.
    pub fn installed() -> Self {
        let (loaded, mut failed) = skbd_plugins::load_all(&config::dir().join("plugins"), &config::home_dir());
        let reports = |manifest: &Manifest| manifest.can(Capability::Changes) || manifest.can(Capability::Issues);
        // Two providers under one prefix could each rewrite what the other said.
        let prefix_of =
            |manifest: &Manifest| manifest.ids.as_ref().map(|ids| ids.prefix.to_lowercase()).unwrap_or_default();
        let mut taken: Vec<String> = providers::manifests().into_iter().map(prefix_of).collect();
        let mut kept: Vec<Box<dyn Provider + Send>> = Vec::new();
        for plugin in loaded.into_iter().filter(|plugin| reports(&plugin.manifest)) {
            let prefix = prefix_of(&plugin.manifest);
            if taken.contains(&prefix) {
                let name = &plugin.manifest.name;
                failed.push(format!(
                    "the {name} plugin is left out: another provider already answers for `{prefix}:` ids"
                ));
                continue;
            }
            taken.push(prefix);
            kept.push(Box::new(plugin));
        }
        Plugins { loaded: Mutex::new(kept), failed }
    }
}

impl Env {
    /// The settings and the environment as they are.
    pub fn from_config(hooks: Hooks) -> Self {
        let limit = |key: &str| config::num(key).map_or(100, |n| n as i64);
        Env {
            store: Store::open(),
            gh_bin: config::text("github.bin").unwrap_or_else(|| "gh".to_string()),
            claude_bin: config::text("claude.bin").unwrap_or_else(|| "claude".to_string()),
            org: config::text("github.org").filter(|org| !org.is_empty()),
            gh_limit: limit("github.limit"),
            linear_limit: limit("linear.limit"),
            linear_token: std::env::var("LINEAR_TOKEN").ok(),
            linear: Box::new(linear_graphql),
            repos: None,
            retry: Duration::from_secs(3),
            hooks,
            plugins: Plugins::installed(),
        }
    }
}

/// What a run printed and exited with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// A flag's value, which is bare or has text after it.
#[derive(Clone, Debug, PartialEq)]
enum Flag {
    On,
    Text(String),
}

/// The flags of a command line and what is left of it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Flags {
    named: Vec<(String, Flag)>,
    rest: Vec<String>,
}

impl Flags {
    fn parse(argv: &[String]) -> Self {
        let mut out = Flags::default();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            i += 1;
            let Some(name) = a.strip_prefix("--") else {
                out.rest.push(a.clone());
                continue;
            };
            let (key, value) = match name.split_once('=') {
                Some((key, value)) => (key, Flag::Text(value.to_string())),
                None => match argv.get(i).filter(|next| !next.starts_with("--")) {
                    Some(next) => {
                        i += 1;
                        (name, Flag::Text(next.clone()))
                    }
                    None => (name, Flag::On),
                },
            };
            out.named.retain(|(had, _)| had != key);
            out.named.push((key.to_string(), value));
        }
        out
    }

    fn get(&self, key: &str) -> Option<&Flag> {
        self.named.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }

    /// Whether a flag was given with anything but an empty value.
    fn on(&self, key: &str) -> bool {
        match self.get(key) {
            Some(Flag::On) => true,
            Some(Flag::Text(text)) => !text.is_empty(),
            None => false,
        }
    }

    /// The text given after a flag.
    fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Flag::Text(text)) if !text.is_empty() => Some(text),
            _ => None,
        }
    }
}

fn help(org: Option<&str>) -> String {
    let scope = org.map_or_else(|| "everything of yours".to_string(), |org| format!("org:{org}"));
    format!(
        "skbd scan — refresh the task store from GitHub and Linear.

  --dry-run      report what would change, write nothing
  --json         machine-readable summary
  --no-linear    skip Linear even when a token is present
  --task <id>    refetch one task from GitHub and Linear instead of sweeping
  --no-cleanup   leave finished tasks' worktrees in place

Scope: {scope} (`skbd config set github.org <org>`). Linear needs
LINEAR_TOKEN in the environment; without it the sweep covers GitHub only and says so.
"
    )
}

/// What a sweep found and did, for its report.
struct Summary {
    github: usize,
    linear: usize,
    plugins: usize,
    edges: usize,
    tasks: usize,
    notes: Vec<String>,
    dry_run: bool,
    written: Option<usize>,
}

fn report(summary: &Summary, actions: &Plan, as_json: bool) -> String {
    let (create, update, merge) = (actions.create.len(), actions.update.len(), actions.merge.len());
    if as_json {
        let mut out = Map::new();
        out.insert(
            "scanned".into(),
            json!({ "github": summary.github, "linear": summary.linear, "edges": summary.edges }),
        );
        if summary.plugins > 0 {
            out["scanned"]["plugins"] = json!(summary.plugins);
        }
        out.insert("tasks".into(), json!(summary.tasks));
        out.insert("create".into(), json!(create));
        out.insert("update".into(), json!(update));
        out.insert("merge".into(), json!(merge));
        out.insert("notes".into(), json!(summary.notes));
        if summary.dry_run {
            out.insert("dryRun".into(), json!(true));
        }
        if let Some(written) = summary.written {
            out.insert("written".into(), json!(written));
        }
        return format!("{}\n", serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default());
    }
    let plugins = if summary.plugins > 0 { format!("plugins {} item(s), ", summary.plugins) } else { String::new() };
    let mut lines = vec![
        format!(
            "github {} item(s), linear {} item(s), {plugins}{} link edge(s)",
            summary.github, summary.linear, summary.edges
        ),
        format!("correlated into {} task(s)", summary.tasks),
        format!(
            "  new {create}   updated {update}   merged {merge}{}",
            summary.written.map(|n| format!("   files written {n}")).unwrap_or_default()
        ),
    ];
    for c in actions.create.iter().take(20) {
        lines.push(format!("  + {}  {}", c.id, c.refs.iter().map(|r| r.r#ref.as_str()).collect::<Vec<_>>().join(" ")));
    }
    for m in &actions.merge {
        lines.push(format!("  = {} folded into {}", m.from, m.into));
    }
    lines.extend(summary.notes.iter().map(|n| format!("  ! {n}")));
    if summary.dry_run {
        lines.push("(dry run, nothing written)".to_string());
    }
    format!("{}\n", lines.join("\n"))
}

fn keys(items: &[Ref]) -> Vec<String> {
    items.iter().map(|i| i.r#ref.clone()).collect()
}

/// What Linear says is yours, with the tickets that left its sweep looked up by name.
fn sweep_linear(env: &Env, no_linear: bool, notes: &mut Vec<String>) -> Result<Scanned> {
    if no_linear {
        notes.push("linear skipped (--no-linear)".to_string());
        return Ok(Scanned::default());
    }
    let token = match linear_token(env.linear_token.as_deref()) {
        LinearToken::Present(token) => token,
        // Never route around this. A broken wrap that silently degrades stays
        // broken for weeks, and the board looks complete the whole time.
        LinearToken::Unresolved => bail!(linear::UNRESOLVED),
        LinearToken::Absent => {
            notes.push("linear skipped: LINEAR_TOKEN not set, so tickets are missing".to_string());
            return Ok(Scanned::default());
        }
    };
    // A Linear outage or a rejected token should not cost the GitHub half of
    // the sweep. It is reported on every run until it works.
    let mut linear = Linear { env, token: &token };
    let scope = Scope { org: None, limit: env.linear_limit };
    let swept = match linear.sweep(&scope) {
        Ok(swept) => swept,
        Err(err) => {
            notes.push(format!("linear skipped: {err}"));
            return Ok(Scanned::default());
        }
    };
    // Only a sweep that answered can say which tickets it left out.
    let left = linear_strays(&env.store.list(false), &keys(&swept.items));
    match linear.fetch(&left) {
        Ok(mut caught) => {
            if !left.is_empty() {
                let unread: String = caught.notes.drain(..).map(|note| format!(", {note}")).collect();
                notes.push(format!("rechecked {} linear ticket(s) that left the sweep's scope{unread}", left.len()));
            }
            // The sweep's own answer wins where both saw a ticket.
            caught.items.extend(swept.items);
            caught.edges.extend(swept.edges);
            caught.texts.extend(swept.texts);
            Ok(caught)
        }
        Err(err) => {
            notes.push(format!("linear recheck skipped: {err}"));
            Ok(swept)
        }
    }
}

/// What each plugin says is yours, with what left its sweep looked up by name.
///
/// A plugin answers only for its own ids. An item under another provider's
/// prefix is dropped, so a plugin cannot rewrite what GitHub or Linear said.
/// A plugin that fails costs its own items and nothing else.
fn sweep_plugins(env: &Env, live: &[Record], notes: &mut Vec<String>) -> (Scanned, Vec<Manifest>) {
    notes.extend(env.plugins.failed.iter().cloned());
    let (mut all, mut manifests) = (Scanned::default(), Vec::new());
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let manifest = plugin.manifest().clone();
        let name = &manifest.name;
        let Some(prefix) = manifest.ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase())) else { continue };
        let own = |r: &str| r.to_lowercase().starts_with(&prefix);
        let mut swept = match plugin.sweep(&Scope { org: None, limit: env.gh_limit }) {
            Ok(swept) => swept,
            Err(err) => {
                notes.push(format!("{name} skipped: {}", first_line(&format!("{err:#}"))));
                continue;
            }
        };
        let seen: HashSet<String> = swept.items.iter().map(|item| item.r#ref.to_lowercase()).collect();
        let mut left: Vec<String> = Vec::new();
        for r in live.iter().filter_map(|rec| rec.front.as_ref()).flat_map(|front| &front.refs) {
            if own(&r.r#ref) && !seen.contains(&r.r#ref.to_lowercase()) && !left.contains(&r.r#ref) {
                left.push(r.r#ref.clone());
            }
        }
        if !left.is_empty() {
            match plugin.fetch(&left) {
                // The sweep's own answer wins where both saw an item.
                Ok(mut caught) => {
                    caught.absorb(swept);
                    swept = caught;
                }
                Err(err) => notes.push(format!("{name} recheck skipped: {}", first_line(&format!("{err:#}")))),
            }
        }
        let had = swept.items.len();
        swept.items.retain(|item| own(&item.r#ref));
        if swept.items.len() < had {
            notes.push(format!(
                "{name} answered with {} item(s) that are not its own, which were dropped",
                had - swept.items.len()
            ));
        }
        swept.edges.retain(|(a, b)| own(a) || own(b));
        swept.texts.retain(|r, _| own(r));
        notes.extend(swept.notes.drain(..).map(|note| format!("{name}: {note}")));
        all.absorb(swept);
        manifests.push(manifest);
    }
    (all, manifests)
}

/// Sweep everything of yours and fold it into the store.
fn sweep(env: &Env, gh: &mut Gh, f: &Flags) -> Result<String> {
    let dry_run = f.on("dry-run");
    let no_linear = f.on("no-linear");
    let mut notes: Vec<String> = Vec::new();
    let scope = Scope { org: env.org.clone(), limit: env.gh_limit };
    let github = Github::on(gh).sweep(&scope)?;
    let lin = sweep_linear(env, no_linear, &mut notes)?;

    // Catch up anything that left the sweep's scope since it was last seen.
    // A task found not reproducible stays yours until its issue closes, so its
    // issue is asked about too once it leaves the sweep.
    let live: Vec<Record> = env
        .store
        .list(true)
        .into_iter()
        .filter(|rec| rec.front.as_ref().is_none_or(|front| !is_terminal(&front.status) || !unclosed(front).is_empty()))
        .collect();
    let left = strays(&live, &keys(&github.items));
    let caught = Github::on(gh).asked("recheck of refs that left the sweep").fetch(&left)?;
    if !left.is_empty() {
        notes.push(format!("rechecked {} ref(s) that left the sweep's scope", left.len()));
    }

    let (extra, plugin_manifests) = sweep_plugins(env, &live, &mut notes);

    let (github_count, linear_count, plugin_count) = (github.items.len(), lin.items.len(), extra.items.len());
    // A link you split by hand is not followed again.
    let split = env.store.apart();
    let mut edges: Vec<(String, String)> = caught
        .edges
        .into_iter()
        .chain(github.edges)
        .chain(lin.edges.iter().cloned())
        .chain(extra.edges)
        .filter(|(a, b)| !kept_apart(&split, a, b))
        .collect();
    let mut texts = caught.texts;
    texts.extend(github.texts);
    texts.extend(extra.texts);

    // Later entries win, so the sweep's own answer replaces a recheck's.
    let mut by_ref: Vec<Ref> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    for it in caught.items.into_iter().chain(github.items).chain(lin.items.iter().cloned()).chain(extra.items) {
        match place.get(&it.r#ref.to_lowercase()) {
            Some(at) => by_ref[*at] = it,
            None => {
                place.insert(it.r#ref.to_lowercase(), by_ref.len());
                by_ref.push(it);
            }
        }
    }
    let mut scanned_refs: HashSet<String> = place.keys().cloned().collect();

    // A change that names another provider's item in its text is work on that
    // item. No provider records such a link, so the board reads for it. Both
    // ends must be in this sweep, so a pattern that matches something that is
    // not an item links nothing.
    texts.retain(|r, _| place.get(&r.to_lowercase()).is_some_and(|at| by_ref[*at].is_pr()));
    let known: Vec<&Manifest> = providers::manifests().into_iter().chain(&plugin_manifests).collect();
    for (from, to) in links::candidates(&texts, &known) {
        let Some(to) = place.get(&to.to_lowercase()).map(|at| by_ref[*at].r#ref.clone()) else { continue };
        let had = edges.iter().any(|(a, b)| (*a == from && *b == to) || (*a == to && *b == from));
        if !had && !kept_apart(&split, &from, &to) {
            edges.push((from, to));
        }
    }

    // Refs the edges name that the sweep did not fetch, such as an issue assigned
    // to somebody else that one of my PRs closes. One lookup says whether each
    // is an issue or a PR and gives it a link. A ref stored as unresolved by an
    // earlier sweep is looked up too, whether or not this sweep's edges still
    // name it.
    let stale: Vec<String> = env
        .store
        .list(false)
        .iter()
        .filter_map(|rec| rec.front.as_ref())
        .flat_map(|front| front.refs.iter().filter(|r| r.unresolved).map(|r| r.r#ref.clone()))
        .collect();
    let mut named_refs: Vec<String> = Vec::new();
    for r in edges.iter().flat_map(|(a, b)| [a, b]).chain(&stale) {
        let key = r.to_lowercase();
        if key.starts_with("github:") && !place.contains_key(&key) && !named_refs.contains(&key) {
            named_refs.push(key);
        }
    }
    let beyond = Github::on(gh).asked("lookup of linked refs").fetch(&named_refs)?.items;
    scanned_refs.extend(beyond.iter().map(|it| it.r#ref.to_lowercase()));

    let own = by_ref.len();
    by_ref.extend(beyond);
    Github::on(gh).detail(&mut by_ref)?;
    let beyond = by_ref.split_off(own);
    let beyond_of: HashMap<String, &Ref> = beyond.iter().map(|it| (it.r#ref.to_lowercase(), it)).collect();
    let resolved = |r: Ref| match beyond_of.get(&r.r#ref.to_lowercase()) {
        Some(known) if r.unresolved => Ref { beyond: true, ..(*known).clone() },
        _ => r,
    };
    let components = group_work(&by_ref, &edges, &beyond);

    let mut existing = env.store.list(true);
    for rec in &mut existing {
        let Some(front) = rec.front.as_ref().and_then(|front| follow_moves(front, &lin.items)) else { continue };
        if !dry_run {
            env.store.write(&rec.id, &front, &rec.body)?;
        }
        notes.push(format!("{} follows a linear ticket that moved teams", rec.id));
        rec.front = Some(front);
    }
    let actions = plan(&components, &existing);

    let mut summary = Summary {
        github: github_count,
        linear: linear_count,
        plugins: plugin_count,
        edges: edges.len(),
        tasks: components.len(),
        notes,
        dry_run,
        written: None,
    };
    if dry_run {
        return Ok(report(&summary, &actions, f.on("json")));
    }

    // What a worker's brief quotes. Written only when the text changed.
    for (named, text) in &lin.texts {
        env.store.write_ticket_text(&linear::ticket_key(named), text)?;
    }

    let mut written = 0;
    for c in &actions.create {
        let refs = merge_scanned(&[], c.refs);
        let status = implied_status(None, &refs);
        let Some(mut front) = blank_task(refs, &title_of(c.refs), Some(&status)) else { continue };
        // The plan chose the id, because a second PR on one issue cannot share the name.
        front.id.clone_from(&c.id);
        if env.store.write(&c.id, &front, "")?.changed {
            written += 1;
        }
    }
    for u in &actions.update {
        // A scan must never overwrite a lifecycle an agent owns, or a running
        // worker reads as triaged again. `implied_status` is the one exception,
        // and it only moves records no agent has claimed.
        let Some(before) = u.existing.front.as_ref() else { continue };
        let mut front = before.clone();
        // Another PR that was only looked up does not stay on a PR's task.
        let own_pr = u.refs.iter().any(|r| r.is_pr() && !r.beyond && !r.unresolved);
        let kept: Vec<Ref> = release_refs(&front.refs, u.refs, &scanned_refs)
            .into_iter()
            .map(&resolved)
            .filter(|r| !(own_pr && r.beyond && r.is_pr()))
            .collect();
        front.refs = reclaim(merge_scanned(&kept, u.refs), u.refs);
        if front.title.is_empty() {
            front.title = title_of(u.refs);
        }
        // A record an earlier sweep folded away is live work again.
        if u.revive {
            front.note = None;
            front.status = implied_status(None, &front.refs);
        } else {
            front.status = implied_status(Some(before), &front.refs);
        }
        let_go(&mut front);

        // `updated` is stamped only when something actually moved. Bumping it on
        // every sweep would change the bytes of every record, defeating the
        // store's write-only-on-change guard and waking the board's watcher each
        // time.
        if !changed_front(before, &front) {
            continue;
        }
        front.updated = Some(store::now());
        if env.store.write(&u.id, &front, &u.existing.body)?.changed {
            written += 1;
        }
    }
    // A task whose last PR or issue closed is in no query's scope any more, so
    // the loop above never reaches it. It is released from what the store holds.
    for rec in env.store.list(false) {
        let Some(before) = rec.front.as_ref().filter(|front| agent_outlived(front, &front.refs)) else { continue };
        let front =
            Front { status: implied_status(Some(before), &before.refs), updated: Some(store::now()), ..before.clone() };
        if env.store.write(&rec.id, &front, &rec.body)?.changed {
            written += 1;
        }
    }
    for m in &actions.merge {
        let (Some(keep), Some(lost)) = (env.store.read(&m.into), m.loser.front.as_ref()) else { continue };
        let Some(mut front) = keep.front else { continue };
        carry_claim(&mut front, lost);
        let has: HashSet<String> = front.refs.iter().map(|r| r.r#ref.to_lowercase()).collect();
        front.refs.extend(m.carry.iter().filter(|r| !has.contains(&r.r#ref.to_lowercase())).map(|r| (*r).clone()));
        front.updated = Some(store::now());
        let folded = format!("{}\n\n## merged {}\n\n{}\n", keep.body.trim_end(), m.from, m.loser.body.trim());
        env.store.write(&m.into, &front, &folded)?;
        let gone = Front {
            status: "dismissed".to_string(),
            note: Some(format!("merged into {}", m.into)),
            updated: Some(store::now()),
            ..lost.clone()
        };
        env.store.write(&m.from, &gone, &m.loser.body)?;
        written += 1;
    }
    summary.written = Some(written);

    let seen: HashMap<String, Option<String>> =
        by_ref.iter().chain(&beyond).map(|i| (i.r#ref.to_lowercase(), i.updated_at.clone())).collect();
    let live = env.store.list(false);
    let fronts: Vec<&Front> = live.iter().filter_map(|rec| rec.front.as_ref()).collect();
    summary.notes.extend(refresh_feedback(env, gh, &fronts, &seen, no_linear));

    // A task that just finished no longer needs its worktree. Doing this here
    // means it happens on the board's own schedule, with nobody remembering to.
    if !f.on("no-cleanup") {
        // Tabs go first, so no agent is left sitting in a removed worktree.
        summary.notes.extend((env.hooks.sweep_agents)(&env.store));
        let cleaned = match &env.repos {
            Some(repos) => worktrees::sweep_in(repos, &env.store, false),
            None => worktrees::sweep(&env.store, false),
        };
        match cleaned {
            Ok(cleaned) => {
                let removed = cleaned.iter().filter(|r| r.removed).count();
                if removed > 0 {
                    summary.notes.push(format!("removed {removed} finished worktree(s)"));
                }
                for k in cleaned.iter().filter(|r| !r.removed) {
                    let why = k.why.as_deref().unwrap_or("undefined");
                    summary.notes.push(format!("worktree kept for {}: {why}", k.id));
                }
            }
            Err(err) => summary.notes.push(format!("worktree cleanup skipped: {err}")),
        }
    }
    Ok(report(&summary, &actions, f.on("json")))
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// What is left of the GraphQL allowance, read from a GraphQL response's own
/// headers, which a refused query still carries.
fn graphql_allowance(bin: &str) -> Option<Allowance> {
    static HEADER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?im)^x-ratelimit-(limit|remaining|reset):\s*(\d+)").expect("a valid pattern"));
    let args = strings(&["api", "graphql", "-i", "-f", "query={ rateLimit { remaining } }"]);
    let out = match gh::run(bin, &args) {
        Ok(res) => res.stdout,
        Err(err) => err.output.stdout,
    };
    let head = |name: &str| {
        HEADER.captures_iter(&out).find(|m| m[1].eq_ignore_ascii_case(name)).and_then(|m| m[2].parse::<i64>().ok())
    };
    Some(Allowance { limit: head("limit")?, remaining: head("remaining")?, reset: head("reset")? as f64 })
}

/// Record GitHub's allowance for the board and log what this run spent of it.
/// It is asked last, so a spent limit still gets recorded.
fn note_rate(env: &Env, gh: &Gh, args: &[String]) {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--dry-run") || has("--help") {
        return;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let before = rate::read(&env.store);
    // The board keeps its last reading when GitHub gives none.
    let Ok(res) = gh::run(&env.gh_bin, &strings(&["api", "rate_limit"])) else { return };
    let Ok(mut answer) = serde_json::from_str::<Value>(&res.stdout) else { return };
    if !answer["resources"].is_object() {
        return;
    }
    // GitHub keeps more than one counter for the same token, each with its own
    // reset time, and an answer reports whichever it landed on. The lowest one
    // still running is the one that refuses queries.
    let limit = |a: &Allowance| json!({ "limit": a.limit, "remaining": a.remaining, "reset": a.reset });
    let kept = before.as_ref().and_then(|b| b.graphql.as_ref()).map(|g| Allowance {
        limit: g.limit,
        remaining: g.remaining,
        reset: rate::parse_ms(&g.reset_at).map_or(f64::NAN, |ms| ms as f64 / 1000.0),
    });
    let own = Some(answer["resources"]["graphql"].clone()).filter(Value::is_object);
    let seen: Vec<Value> = own
        .into_iter()
        .chain(graphql_allowance(&env.gh_bin).as_ref().map(limit))
        .chain(gh.left.iter().map(limit))
        .chain(kept.as_ref().map(limit))
        .filter(|r| r["reset"].as_f64().is_some_and(|reset| reset * 1000.0 > now as f64))
        .collect();
    let remaining = |r: &Value| r["remaining"].as_f64().unwrap_or(f64::NAN);
    if let Some(lowest) = seen.into_iter().reduce(|a, b| if remaining(&b) < remaining(&a) { b } else { a }) {
        answer["resources"]["graphql"] = lowest;
    }
    rate::record(&env.store, &answer, now);

    // A whole sweep also asks what is left of the Copilot and Claude plans. One
    // that gives no answer keeps its last reading, or shows no chip at all.
    if !has("--task") {
        let (store, gh_bin, claude_bin) = (&env.store, env.gh_bin.as_str(), env.claude_bin.as_str());
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let Ok(res) = gh::run(gh_bin, &strings(&["api", "copilot_internal/user"])) else { return };
                if let Ok(answer) = serde_json::from_str::<Value>(&res.stdout) {
                    usage::record_copilot(store, &answer, now);
                }
            });
            // `/usage` is answered by Claude Code itself, so no model is asked.
            scope.spawn(move || {
                let args = strings(&["-p", "/usage", "--no-session-persistence"]);
                if let Ok(res) = gh::run_within(claude_bin, &args, &std::env::temp_dir(), Duration::from_secs(60)) {
                    usage::record_claude(store, &res.stdout, now);
                }
            });
        });
    }
    let what = match args.iter().position(|a| a == "--task") {
        Some(at) => format!("refetch {}", args.get(at + 1).map_or("undefined", String::as_str)),
        None => "sweep".to_string(),
    };
    rate::log(&env.store, &what, &gh.spent, before.as_ref(), rate::read(&env.store).as_ref());
}

/// `skbd scan <args>` against the given surroundings, with what it printed kept.
pub fn run_in(env: &Env, args: &[String]) -> Outcome {
    let f = Flags::parse(args);
    let mut gh = Gh { retry: env.retry, ..Gh::new(env.gh_bin.clone()) };
    let done = if f.on("help") || f.on("h") {
        Ok(help(env.org.as_deref()))
    } else if let Some(id) = f.text("task") {
        refetch_task(env, &mut gh, id, f.on("no-linear")).map(|told| format!("{told}\n"))
    } else {
        sweep(env, &mut gh, &f)
    };
    note_rate(env, &gh, args);
    match done {
        Ok(stdout) => Outcome { code: 0, stdout, stderr: String::new() },
        Err(err) => {
            let failed = err.downcast_ref::<Failure>();
            let step = failed.map(|f| format!("{}: ", f.step)).unwrap_or_default();
            let mut stderr = format!("skbd scan: {step}{err}\n");
            for line in failed.map(|f| f.detail.as_slice()).unwrap_or_default() {
                stderr.push_str(&format!("  {}\n", line.trim()));
            }
            Outcome { code: 1, stdout: String::new(), stderr }
        }
    }
}

/// `skbd scan <args>` with the multiplexer's cleanup wired in.
pub fn run_with(args: &[String], hooks: Hooks) -> Result<i32> {
    let out = run_in(&Env::from_config(hooks), args);
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    Ok(out.code)
}

/// `skbd scan <args>`, leaving every agent alone.
pub fn run(args: &[String]) -> Result<i32> {
    run_with(args, Hooks::none())
}

#[cfg(all(test, unix))]
mod tests;

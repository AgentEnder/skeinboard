//! `skbd scan` pulls my open work from GitHub and Linear, correlates it, and
//! folds the result into the task store.
//!
//! Two providers, one network round trip each. The correlation edges come only
//! from records the providers keep, which are GitHub's
//! `closingIssuesReferences` and Linear's attachments. A regex over a body is
//! never used, because a wrong edge silently fuses two unrelated jobs into one
//! row.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use anyhow::Result;
use serde_json::{Map, Value, json};

use skbd_config::config;
use skbd_store::model::{Front, Ref};
use skbd_store::rate;
use skbd_store::reconcile::{Plan, plan, release_refs};
use skbd_store::refs::{group_work, join_work};
use skbd_store::store::{self, Record, Store, blank_task, is_terminal, kept_apart, unclosed};
use skbd_store::usage;
use skbd_worktrees::worktrees::{self, Repos};

use gh::first_line;

pub mod apply;
pub mod feedback;
pub mod gh;
pub mod linear;
pub mod links;
pub mod strays;

pub use apply::{
    agent_outlived, carry_claim, changed_front, follow_moves, implied_status, let_go, merge_scanned, named,
    rebase_landed, reclaim, refetch_task, title_of,
};
pub use feedback::refresh_feedback;
pub use gh::{Failed, Output};
pub use skbd_plugin_api::{Allowance, Capability, Failure, Manifest, Provider, Scanned, Scope, Spent, failure};
pub use strays::strays_of;

/// Ends the agents of finished tasks in a store and answers with notes for the report.
pub type AgentSweep = Box<dyn Fn(&Store) -> Vec<String>>;

/// What a scan leaves to the multiplexer.
pub struct Hooks {
    pub sweep_agents: AgentSweep,
    /// What is left of the plans the agents run on.
    pub plans: Box<dyn Fn() -> Vec<skbd_plugin_api::Plan>>,
}

impl Hooks {
    /// Hooks that leave every agent alone.
    pub fn none() -> Self {
        Hooks { sweep_agents: Box::new(|_| Vec::new()), plans: Box::new(Vec::new) }
    }
}

/// Everything a scan reads from its surroundings.
pub struct Env {
    pub store: Store,
    pub gh_bin: String,
    /// The one org a sweep covers.
    pub org: Option<String>,
    pub gh_limit: i64,
    pub linear_limit: i64,
    /// Where repos are checked out. `None` reads the settings when worktrees are swept.
    pub repos: Option<Repos>,
    pub hooks: Hooks,
    pub plugins: Plugins,
    /// What the providers' calls cost so far in this run.
    pub spent: Mutex<Spent>,
}

/// The providers that plugins supply, and why any other plugin would not load.
#[derive(Default)]
pub struct Plugins {
    pub loaded: Mutex<Vec<Box<dyn Provider + Send>>>,
    pub failed: Vec<String>,
}

impl Plugins {
    /// Every plugin that reports items: the ones the board is built with, then
    /// the installed ones, which sit in `plugins` beside the settings file.
    /// `gh` is the program the settings choose for a plugin that runs `gh`.
    pub fn installed(gh: &str) -> Self {
        let home = config::home_dir();
        let mut setup = config::plugin_setup();
        setup.programs.insert("gh".to_string(), gh.to_string());
        let (mut loaded, mut failed) = (Vec::new(), Vec::new());
        match skbd_plugins::built_in(&home, &setup) {
            Ok(built_in) => loaded.extend(built_in),
            Err(err) => failed.push(format!("{err:#}")),
        }
        let (installed, broken) = skbd_plugins::load_all(&config::plugins_dir(), &home, &setup);
        loaded.extend(installed);
        failed.extend(broken);
        let reports = |manifest: &Manifest| manifest.can(Capability::Changes) || manifest.can(Capability::Issues);
        // Two providers under one prefix could each rewrite what the other said.
        let prefix_of =
            |manifest: &Manifest| manifest.ids.as_ref().map(|ids| ids.prefix.to_lowercase()).unwrap_or_default();
        let mut taken: Vec<String> = Vec::new();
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
        let gh_bin = config::text("github.bin").unwrap_or_else(|| "gh".to_string());
        Env {
            store: Store::open(),
            gh_bin: gh_bin.clone(),
            org: config::text("github.org").filter(|org| !org.is_empty()),
            gh_limit: limit("github.limit"),
            linear_limit: limit("linear.limit"),
            repos: None,
            hooks,
            plugins: Plugins::installed(&gh_bin),
            spent: Mutex::default(),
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
        "skbd scan refreshes the task store from every provider.

  --dry-run      report what would change, write nothing
  --json         machine-readable summary
  --no-<name>    leave one provider out of this run, as --no-linear does
  --task <id>    refetch one task from its providers instead of sweeping
  --no-cleanup   leave finished tasks' worktrees in place

Scope: {scope} (`skbd config set github.org <org>`). Linear needs
LINEAR_TOKEN in the environment; without it the sweep covers GitHub only and says so.
"
    )
}

/// What a sweep found and did, for its report.
struct Summary {
    /// How many items each provider reported, in the order they were asked.
    scanned: Vec<(String, usize)>,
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
        let mut scanned: Map<String, Value> =
            summary.scanned.iter().map(|(name, count)| (name.clone(), json!(count))).collect();
        scanned.insert("edges".into(), json!(summary.edges));
        out.insert("scanned".into(), Value::Object(scanned));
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
    let scanned: String = summary.scanned.iter().map(|(name, count)| format!("{name} {count} item(s), ")).collect();
    let mut lines = vec![
        format!("{scanned}{} link edge(s)", summary.edges),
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

/// A provider's prefix as it starts a ref.
fn prefix_of(manifest: &Manifest) -> Option<String> {
    manifest.ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase()))
}

type Asked<'a> = &'a mut (dyn Provider + Send);

/// Count what a provider's calls cost since it was last asked. With a
/// label, the whole cost goes under it.
fn charge(env: &Env, plugin: Asked, label: Option<&str>) {
    let Spent { steps, left } = plugin.spent();
    let mut spent = env.spent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (step, cost) in steps {
        let step = label.map_or(step, str::to_string);
        match spent.steps.iter_mut().find(|(name, _)| *name == step) {
            Some((_, total)) => *total += cost,
            None => spent.steps.push((step, cost)),
        }
    }
    spent.left.extend(left);
}

/// Ask a provider one thing the board has its own name for, and log the cost
/// under that name. A lookup costs the same whatever it is for, and the log
/// is read to find out what a run spent its allowance on.
pub(crate) fn asking<T>(env: &Env, plugin: Asked, label: &str, ask: impl FnOnce(Asked) -> Result<T>) -> Result<T> {
    charge(env, plugin, None);
    let answer = ask(plugin);
    charge(env, plugin, Some(label));
    answer
}

/// Take a provider's error. A [`Failure`] stops the run. Anything else costs
/// only what was asked and becomes a note.
fn noted(err: anyhow::Error, what: &str, notes: &mut Vec<String>) -> Result<()> {
    if err.is::<Failure>() {
        return Err(err);
    }
    notes.push(format!("{what}: {}", first_line(&format!("{err:#}"))));
    Ok(())
}

impl Env {
    /// The scope one provider sweeps, from the settings under its name.
    fn scope(&self, name: &str) -> Scope {
        match name {
            "github" => Scope { org: self.org.clone(), limit: self.gh_limit },
            "linear" => Scope { org: None, limit: self.linear_limit },
            _ => Scope {
                org: config::text(&format!("{name}.org")).filter(|org| !org.is_empty()),
                limit: config::num(&format!("{name}.limit")).map_or(100, |n| n as i64),
            },
        }
    }
}

/// What each provider says is yours, with what left its sweep looked up by name.
///
/// A provider answers only for its own ids. An item under another provider's
/// prefix is dropped, so one cannot rewrite what another said. A provider
/// that fails costs its own items and nothing else, and it is reported on
/// every run until it works. A [`Failure`] is the exception and stops the
/// sweep, because going on would leave a broken setup broken for weeks while
/// the board looks complete.
fn sweep_providers(
    env: &Env,
    live: &[Record],
    skip: &dyn Fn(&str) -> bool,
    notes: &mut Vec<String>,
) -> Result<(Scanned, Vec<Manifest>)> {
    notes.extend(env.plugins.failed.iter().cloned());
    let (mut all, mut manifests) = (Scanned::default(), Vec::new());
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let manifest = plugin.manifest().clone();
        manifests.push(manifest.clone());
        let name = &manifest.name;
        let Some(prefix) = prefix_of(&manifest) else { continue };
        let own = |r: &str| r.to_lowercase().starts_with(&prefix);
        if skip(name) {
            notes.push(format!("{name} skipped (--no-{name})"));
            continue;
        }
        let mut swept = match plugin.sweep(&env.scope(name)) {
            Ok(swept) => swept,
            Err(err) => {
                noted(err, &format!("{name} skipped"), notes)?;
                continue;
            }
        };
        // Only a sweep that answered can say which items it left out.
        let left = strays_of(live, &keys(&swept.items), &prefix);
        if !left.is_empty() {
            let rechecked = asking(env, plugin.as_mut(), "recheck of refs that left the sweep", |p| p.fetch(&left));
            match rechecked {
                // The sweep's own answer wins where both saw an item.
                Ok(mut caught) => {
                    let unread: String = caught.notes.drain(..).map(|note| format!(", {note}")).collect();
                    notes.push(format!("rechecked {} {name} item(s) that left the sweep's scope{unread}", left.len()));
                    caught.absorb(swept);
                    swept = caught;
                }
                Err(err) => noted(err, &format!("{name} recheck skipped"), notes)?,
            }
        }
        let had = swept.items.len();
        swept.items.retain(|item| own(&item.r#ref));
        if swept.items.len() < had {
            let dropped = had - swept.items.len();
            notes.push(format!("{name} answered with {dropped} item(s) that are not its own, which were dropped"));
        }
        swept.edges.retain(|(a, b)| own(a) || own(b));
        swept.texts.retain(|r, _| own(r));
        notes.extend(swept.notes.drain(..).map(|note| format!("{name}: {note}")));
        all.absorb(swept);
    }
    Ok((all, manifests))
}

/// Look refs up by name, each from the provider that owns it. A ref no
/// provider owns is left out.
fn fetch_named(env: &Env, refs: &[String], notes: &mut Vec<String>) -> Result<Vec<Ref>> {
    let mut found = Vec::new();
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let Some(prefix) = prefix_of(plugin.manifest()) else { continue };
        let own: Vec<String> = refs.iter().filter(|r| r.to_lowercase().starts_with(&prefix)).cloned().collect();
        if own.is_empty() {
            continue;
        }
        let name = plugin.manifest().name.clone();
        match asking(env, plugin.as_mut(), "lookup of linked refs", |p| p.fetch(&own)) {
            Ok(fetched) => {
                found.extend(fetched.items.into_iter().filter(|item| item.r#ref.to_lowercase().starts_with(&prefix)))
            }
            Err(err) => noted(err, &format!("{name} lookup of linked refs skipped"), notes)?,
        }
    }
    Ok(found)
}

/// Have every provider fill in what its sweep left out of its own items.
pub(crate) fn detail_all(env: &Env, items: &mut [Ref], notes: &mut Vec<String>) -> Result<()> {
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let name = plugin.manifest().name.clone();
        if let Err(err) = plugin.detail(items) {
            noted(err, &format!("{name} detail skipped"), notes)?;
        }
    }
    Ok(())
}

/// Sweep everything of yours and fold it into the store.
fn sweep(env: &Env, f: &Flags) -> Result<String> {
    let dry_run = f.on("dry-run");
    let skip = |name: &str| f.on(&format!("no-{name}"));
    let mut notes: Vec<String> = Vec::new();

    // Anything that left a sweep's scope since it was last seen is caught up.
    // A task found not reproducible stays yours until its issue closes, so its
    // issue is asked about too once it leaves the sweep.
    let live: Vec<Record> = env
        .store
        .list(true)
        .into_iter()
        .filter(|rec| rec.front.as_ref().is_none_or(|front| !is_terminal(&front.status) || !unclosed(front).is_empty()))
        .collect();
    let (swept, manifests) = sweep_providers(env, &live, &skip, &mut notes)?;
    let ticket_texts: Vec<(String, String)> = swept
        .texts
        .iter()
        .filter_map(|(named, text)| Some((skbd_store::refs::text_key(named)?, text.clone())))
        .collect();

    let scanned: Vec<(String, usize)> = manifests
        .iter()
        .filter_map(|manifest| Some((manifest.name.clone(), prefix_of(manifest)?)))
        .map(|(name, prefix)| {
            (name, swept.items.iter().filter(|item| item.r#ref.to_lowercase().starts_with(&prefix)).count())
        })
        .collect();
    // An item that was renamed names what it used to be called.
    let renamed: Vec<Ref> = swept.items.iter().filter(|item| item.extra.contains_key("was")).cloned().collect();
    // A link you split by hand is not followed again.
    let split = env.store.apart();
    let mut edges: Vec<(String, String)> = swept.edges.into_iter().filter(|(a, b)| !kept_apart(&split, a, b)).collect();
    let mut texts = swept.texts;

    // Later entries win, so the sweep's own answer replaces a recheck's.
    let mut by_ref: Vec<Ref> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    for it in swept.items {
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
    let known: Vec<&Manifest> = manifests.iter().collect();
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
        if !place.contains_key(&key) && !named_refs.contains(&key) {
            named_refs.push(key);
        }
    }
    let beyond = fetch_named(env, &named_refs, &mut notes)?;
    scanned_refs.extend(beyond.iter().map(|it| it.r#ref.to_lowercase()));

    let own = by_ref.len();
    by_ref.extend(beyond);
    detail_all(env, &mut by_ref, &mut notes)?;
    let beyond = by_ref.split_off(own);
    let beyond_of: HashMap<String, &Ref> = beyond.iter().map(|it| (it.r#ref.to_lowercase(), it)).collect();
    let resolved = |r: Ref| match beyond_of.get(&r.r#ref.to_lowercase()) {
        Some(known) if r.unresolved => Ref { beyond: true, ..(*known).clone() },
        _ => r,
    };
    let mut existing = env.store.list(true);
    for rec in &mut existing {
        let Some(front) = rec.front.as_ref().and_then(|front| follow_moves(front, &renamed)) else { continue };
        if !dry_run {
            env.store.write(&rec.id, &front, &rec.body)?;
        }
        notes.push(format!("{} follows an item that was renamed", rec.id));
        rec.front = Some(front);
    }
    let live: Vec<&Front> =
        existing.iter().filter_map(|rec| rec.front.as_ref()).filter(|front| !is_terminal(&front.status)).collect();
    let components = join_work(group_work(&by_ref, &edges, &beyond), &live);
    let actions = plan(&components, &existing);

    let mut summary = Summary { scanned, edges: edges.len(), tasks: components.len(), notes, dry_run, written: None };
    if dry_run {
        return Ok(report(&summary, &actions, f.on("json")));
    }

    // What a worker's brief quotes. Written only when the text changed.
    for (key, text) in &ticket_texts {
        env.store.write_ticket_text(key, text)?;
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
        // What a person joined stays, though the sweep only looked it up.
        let by_hand = |r: &str| beyond_of.contains_key(&r.to_lowercase()) && before.has_joined(r);
        let placed = |r: &str| scanned_refs.contains(&r.to_lowercase()) && !by_hand(r);
        let kept: Vec<Ref> = release_refs(&front.refs, u.refs, placed)
            .into_iter()
            .map(&resolved)
            .filter(|r| !(own_pr && r.beyond && r.is_pr()) || by_hand(&r.r#ref))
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
    summary.notes.extend(refresh_feedback(env, &fronts, &seen, &skip));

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

/// Record what a provider says is left of its allowance and log what this run spent of it.
/// It is asked last, so a spent limit still gets recorded.
fn note_rate(env: &Env, args: &[String]) {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--dry-run") || has("--help") {
        return;
    }
    // What each provider's calls cost, which the providers counted as they went.
    // The board keeps one reading, from the first provider that has one.
    let mut read: Option<Value> = None;
    for plugin in env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter_mut() {
        if read.is_none() {
            read = plugin.allowance();
        }
        charge(env, plugin.as_mut(), None);
    }
    let spent = std::mem::take(&mut *env.spent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    let now = chrono::Utc::now().timestamp_millis();
    let before = rate::read(&env.store);
    // The board keeps its last reading when no provider gives one.
    let Some(mut answer) = read.filter(|answer| answer["resources"].is_object()) else { return };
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
        .chain(spent.left.iter().map(limit))
        .chain(kept.as_ref().map(limit))
        .filter(|r| r["reset"].as_f64().is_some_and(|reset| reset * 1000.0 > now as f64))
        .collect();
    let remaining = |r: &Value| r["remaining"].as_f64().unwrap_or(f64::NAN);
    if let Some(lowest) = seen.into_iter().reduce(|a, b| if remaining(&b) < remaining(&a) { b } else { a }) {
        answer["resources"]["graphql"] = lowest;
    }
    rate::record(&env.store, &answer, now);

    // A whole sweep also asks what is left of the plans each plugin knows. One
    // that gives no answer keeps its last reading, or shows no chip at all.
    if !has("--task") {
        let mut plans = (env.hooks.plans)();
        for plugin in env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter_mut() {
            plans.extend(plugin.usage());
        }
        for plan in &plans {
            usage::record(&env.store, plan, now);
        }
    }
    let what = match args.iter().position(|a| a == "--task") {
        Some(at) => format!("refetch {}", args.get(at + 1).map_or("undefined", String::as_str)),
        None => "sweep".to_string(),
    };
    rate::log(&env.store, &what, &spent.steps, before.as_ref(), rate::read(&env.store).as_ref());
}

/// `skbd scan <args>` against the given surroundings, with what it printed kept.
pub fn run_in(env: &Env, args: &[String]) -> Outcome {
    let f = Flags::parse(args);
    let done = if f.on("help") || f.on("h") {
        Ok(help(env.org.as_deref()))
    } else if let Some(id) = f.text("task") {
        refetch_task(env, id, &|name: &str| f.on(&format!("no-{name}"))).map(|told| format!("{told}\n"))
    } else {
        sweep(env, &f)
    };
    note_rate(env, args);
    match done {
        Ok(stdout) => Outcome { code: 0, stdout, stderr: String::new() },
        Err(err) => {
            let failed = err.downcast_ref::<Failure>();
            let step = failed.filter(|f| !f.step.is_empty()).map(|f| format!("{}: ", f.step)).unwrap_or_default();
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

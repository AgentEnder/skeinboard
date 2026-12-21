//! The operations that read the store and the settings, and the ones that
//! change only the settings and the theme packs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Serialize, Serializer};
use serde_json::Value;
use skbd_board::board::{self, Options};
use skbd_board::jobs;
use skbd_board::themes::{self, Pack};
use skbd_config::config;
use skbd_config::paths;
use skbd_store::store::{self, FeedbackItem, Record};
use skbd_worktrees::find;
use skbd_worktrees::worktrees::{self, Named};

use crate::{Ops, Result, SLUG, Summary, strip_github};

/// Which tasks `list` shows.
#[derive(Clone, Debug, Default)]
pub struct List {
    /// Archived tasks too.
    pub all: bool,
    /// Only this lane, in the lane's own order.
    pub lane: Option<String>,
}

pub fn list(ops: &Ops, args: &List) -> Result<Vec<Summary>> {
    let mut rows = ops.store.list(args.all);
    if let Some(lane) = &args.lane {
        if !store::LANES.contains(&lane.as_str()) {
            bail!("unknown lane {lane} — one of {}", store::LANES.join(", "));
        }
        let stack = ops.stack();
        rows.retain(|r| store::lane_of(r.front.as_ref(), &stack) == lane);
        rows = store::sort_lane(lane, rows, &stack);
    }
    Ok(rows.iter().map(|r| ops.summary(r)).collect())
}

/// Every lane with its tasks, in the order the store lists lanes.
#[derive(Clone, Debug)]
pub struct Lanes(pub Vec<(&'static str, Vec<Summary>)>);

impl Lanes {
    pub fn of(&self, lane: &str) -> &[Summary] {
        self.0.iter().find(|(name, _)| *name == lane).map(|(_, tasks)| tasks.as_slice()).unwrap_or_default()
    }
}

impl Serialize for Lanes {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.collect_map(self.0.iter().map(|(lane, tasks)| (lane, tasks)))
    }
}

/// The tasks grouped into the board's lanes. `all` adds the archived ones.
pub fn lanes(ops: &Ops, all: bool) -> Lanes {
    let rows = ops.store.list(all);
    let groups = store::lanes(rows.clone(), &store::stack_index(&rows));
    let of = |lane: &str| groups.get(lane).map(Vec::as_slice).unwrap_or_default();
    Lanes(store::LANES.iter().map(|lane| (*lane, of(lane).iter().map(|r| ops.summary(r)).collect())).collect())
}

/// The whole view model, as the app renders it. `agents` says whether cards
/// may offer to start one, which also needs the chosen multiplexer to answer.
pub fn board_view(ops: &Ops, agents: bool) -> Value {
    let agents_up = agents && ops.mux.available();
    let opts = Options { scan: None, actions: jobs::ACTIONS, agents_up, settle: true };
    board::board(&ops.store, &ops.mux, &opts)
}

/// One PR whose base has moved under it.
#[derive(Clone, Debug, Serialize)]
pub struct Stale {
    pub task: String,
    pub r#ref: String,
    pub pr: String,
    pub url: Option<String>,
    pub why: &'static str,
    pub base: Option<String>,
    pub head: Option<String>,
}

/// The PRs whose base has moved under them, which is the input the rebase
/// workflow takes. Kept here so the board and the rebase sweep cannot
/// disagree about which PRs are stale. `all` adds other people's.
pub fn needs_rebase(ops: &Ops, all: bool) -> Vec<Stale> {
    let mut out = Vec::new();
    for rec in ops.store.list(false) {
        let Some(front) = &rec.front else { continue };
        for r in front.prs() {
            let Some(why) = store::stale_reason(r) else { continue };
            // A community PR's branch is its author's. Rebasing one is a choice
            // made on its card, never part of a sweep.
            if (r.theirs && !all) || r.read_only {
                continue;
            }
            out.push(Stale {
                task: rec.id.clone(),
                r#ref: r.r#ref.clone(),
                pr: strip_github(&r.r#ref).to_string(),
                url: r.url.clone(),
                why,
                base: r.base_ref_name.clone(),
                head: r.head_ref_name.clone(),
            });
        }
    }
    out
}

/// One task in full.
#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    #[serde(flatten)]
    pub summary: Summary,
    pub body: String,
}

pub fn show(ops: &Ops, id: Option<&str>) -> Result<Shown> {
    let rec = ops.must_read(id)?.record();
    Ok(Shown { summary: ops.summary(&rec), body: rec.body })
}

/// The tasks with a request nobody has taken, oldest first.
pub(crate) fn pending(ops: &Ops) -> Vec<Record> {
    let asked =
        |r: &Record| r.front.as_ref().and_then(|f| f.request.as_ref()).filter(|q| !q.action.is_empty()).cloned();
    let mut rows: Vec<Record> = ops.store.list(false).into_iter().filter(|r| asked(r).is_some()).collect();
    rows.sort_by_key(|r| asked(r).and_then(|q| q.at).unwrap_or_else(|| "undefined".to_string()));
    rows
}

/// What the board has asked for and nobody has taken, oldest first.
pub fn requests(ops: &Ops) -> Vec<Summary> {
    pending(ops).iter().map(|r| ops.summary(r)).collect()
}

static TICKET_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^linear:([A-Z][A-Z0-9]*-[0-9]+)$").unwrap());

/// A task that holds no Linear ticket, so there are no links to show.
#[derive(Clone, Debug, Serialize)]
pub struct NoTickets {
    pub id: String,
}

/// The GitHub links each of a task's Linear tickets holds.
///
/// Only a sweep keeps the Linear token, so with a ticket to ask about this
/// ends saying the token is absent.
pub fn links(ops: &Ops, id: Option<&str>) -> Result<NoTickets> {
    let Some(token) = id else { bail!("links needs <id>") };
    let task = ops.must_read(Some(token))?;
    let tickets = task.front.refs.iter().filter(|r| TICKET_REF.is_match(&r.r#ref)).count();
    if tickets == 0 {
        return Ok(NoTickets { id: task.id });
    }
    bail!("LINEAR_TOKEN is absent here, so Linear cannot be asked")
}

/// The comments waiting on a task.
#[derive(Clone, Debug, Serialize)]
pub struct Waiting {
    pub id: String,
    pub items: Vec<FeedbackItem>,
}

pub fn feedback(ops: &Ops, id: Option<&str>) -> Result<Waiting> {
    let task = ops.must_read(id)?;
    Ok(Waiting { items: ops.store.feedback_of(&task.front), id: task.id })
}

/// The comments that were set aside.
#[derive(Clone, Debug, Serialize)]
pub struct Dismissed {
    pub id: String,
    pub count: usize,
}

/// Set a task's waiting comments aside as not review feedback.
///
/// Dismissing records when, so a comment that arrives later still shows.
pub fn dismiss_feedback(ops: &Ops, id: Option<&str>) -> Result<Dismissed> {
    let mut task = ops.must_read(id)?;
    let waiting = ops.store.feedback_of(&task.front);
    if waiting.is_empty() {
        bail!("{} has no feedback waiting", task.id);
    }
    task.front.feedback_dismissed_at = Some(store::now());
    ops.save(&mut task)?;
    Ok(Dismissed { id: task.id, count: waiting.len() })
}

/// Every theme pack on disk, including the ones that fail validation.
pub fn themes() -> Vec<Pack> {
    themes::discover_all()
}

/// A pack that was copied in.
#[derive(Clone, Debug, Serialize)]
pub struct Installed {
    pub id: String,
    pub dir: PathBuf,
}

/// Install a pack from a directory.
///
/// A pack is data from somewhere else, so it is validated before a byte is
/// copied, and every problem is listed.
pub fn install_theme(from: &Path) -> Result<Installed> {
    let pack = themes::install(from, &themes::user_dir())?;
    if !pack.problems.is_empty() {
        bail!("not installed, {} problem(s):\n  {}", pack.problems.len(), pack.problems.join("\n  "));
    }
    let id = pack.manifest.as_ref().and_then(|m| m["id"].as_str()).unwrap_or(&pack.id).to_string();
    Ok(Installed { id, dir: pack.dir })
}

/// A setting as it reads after a change.
#[derive(Clone, Debug, Serialize)]
pub struct SettingSet {
    pub key: String,
    pub value: Value,
}

/// Write one setting from the text a person typed.
pub fn set_setting(key: &str, text: &str) -> Result<SettingSet> {
    config::set(key, Some(config::parse(key, text)?))?;
    let value = config::resolve(key)?.value.unwrap_or(Value::Null);
    Ok(SettingSet { key: key.to_string(), value })
}

/// Take one setting out of the file.
pub fn unset_setting(key: &str) -> Result<()> {
    Ok(config::set(key, None)?)
}

/// The repos `checkouts` names, or why it cannot be read.
fn named() -> Result<BTreeMap<String, Named>> {
    let repos = worktrees::Repos::from_config();
    match repos.checkouts_problem {
        Some(problem) => Err(worktrees::Error::Checkouts(problem).into()),
        None => Ok(repos.checkouts),
    }
}

/// Take a repo's entry out, whatever case its name is written in.
fn take(all: &mut BTreeMap<String, Named>, slug: &str) -> Option<Named> {
    let key = all.keys().find(|repo| repo.eq_ignore_ascii_case(slug))?.clone();
    all.remove(&key)
}

fn save(all: &BTreeMap<String, Named>) -> Result<()> {
    Ok(config::set("checkouts", Some(serde_json::to_value(all)?))?)
}

/// The directory a repo is checked out in, as it was recorded.
#[derive(Clone, Debug, Serialize)]
pub struct CheckedOut {
    pub slug: String,
    pub dir: PathBuf,
}

/// Name the directory a repo is checked out in.
pub fn set_checkout(slug: &str, dir: &str) -> Result<CheckedOut> {
    if !SLUG.is_match(slug) {
        bail!("not <owner>/<repo>: {slug}");
    }
    let Ok(dir) = paths::canonical(Path::new(dir)) else { bail!("no directory at {dir}") };
    if !dir.join(".git").exists() {
        bail!("{} is not a git checkout", dir.display());
    }
    // The one repo is named. Its pinned ref and the other repos stay as they are.
    let mut all = named()?;
    let base_ref = take(&mut all, slug).and_then(|was| was.base_ref);
    all.insert(slug.to_string(), Named { path: dir.clone(), base_ref });
    save(&all)?;
    Ok(CheckedOut { slug: slug.to_string(), dir })
}

/// Take a repo out of `checkouts`, with the ref it pinned.
pub fn forget_checkout(slug: &str) -> Result<()> {
    let mut all = named()?;
    take(&mut all, slug);
    save(&all)
}

/// One repo and where it is checked out, for whoever sets that up.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoRow {
    pub slug: String,
    /// The main checkout new work would use now.
    pub path: Option<PathBuf>,
    /// Where `path` comes from: `checkouts`, `reposDir` or nothing.
    pub from: &'static str,
    /// Whether `path` is no git checkout, which only one named by hand can be.
    pub missing: bool,
    /// The ref the repo pins.
    pub base_ref: Option<String>,
    /// The ref new work is cut from with no pin. Worked out for the repos asked about.
    pub detected_base: Option<String>,
    /// Other checkouts of the repo found on this machine, by any of their remotes.
    pub found: Vec<PathBuf>,
}

/// Every repo with a checkout to speak of: the ones `checkouts` names, the
/// ones in `also`, and every one found on this machine, in that order.
pub fn checkouts(also: &[String]) -> Result<Vec<RepoRow>> {
    let repos = worktrees::Repos::from_config();
    if let Some(problem) = &repos.checkouts_problem {
        return Err(worktrees::Error::Checkouts(problem.clone()).into());
    }
    let home = config::home_dir();
    let named_paths: Vec<PathBuf> = repos.checkouts.values().map(|named| named.path.clone()).collect();
    let mut found = find::detect(&find::roots(repos.repos_dir.as_deref(), &named_paths, &home));
    let same = |a: &Path, b: &Path| {
        a == b || paths::canonical(a).ok().zip(paths::canonical(b).ok()).is_some_and(|(a, b)| a == b)
    };

    let asked: Vec<String> = repos.checkouts.keys().cloned().chain(also.iter().cloned()).collect();
    // A checkout has a remote for every fork it fetched, and only the repo it was cloned from is worth a row.
    let cloned = |at: &[find::Found]| at.iter().any(|found| found.cloned_from);
    let others: Vec<String> = found.iter().filter(|(_, at)| cloned(at)).map(|(slug, _)| slug.clone()).collect();
    let mut rows: Vec<RepoRow> = Vec::new();
    for (at, slug) in asked.iter().chain(&others).enumerate() {
        if !SLUG.is_match(slug) || rows.iter().any(|row| row.slug.eq_ignore_ascii_case(slug)) {
            continue;
        }
        let named = repos.named(slug);
        let beside = || worktrees::checkout_for_in(&repos, Some(slug)).dir;
        let (path, from) = match named {
            Some(named) => (Some(named.path.clone()), "checkouts"),
            None => beside().map_or((None, ""), |dir| (Some(dir), "reposDir")),
        };
        let missing = path.as_ref().is_some_and(|path| !path.join(".git").exists());
        // Asking git costs a process or two, so only the repos somebody named are asked about.
        let detected_base =
            path.as_ref().filter(|_| at < asked.len() && !missing).map(|path| worktrees::base_of_pinned(path, None));
        let mut others: Vec<PathBuf> =
            found.remove(&slug.to_lowercase()).into_iter().flatten().map(|found| found.path).collect();
        others.retain(|other| !path.as_ref().is_some_and(|path| same(path, other)));
        rows.push(RepoRow {
            slug: slug.clone(),
            path,
            from,
            missing,
            base_ref: named.and_then(|named| named.base_ref.clone()).filter(|pinned| !pinned.is_empty()),
            detected_base,
            found: others,
        });
    }
    Ok(rows)
}

/// The ref a repo's new work is cut from, as it was recorded. `None` is no
/// pin, so the ref is whatever the repo's remote has.
#[derive(Clone, Debug, Serialize)]
pub struct BasePinned {
    pub slug: String,
    pub base: Option<String>,
}

/// Pin the ref one repo's new work is cut from, or take its pin away.
pub fn set_base(slug: &str, base: Option<&str>) -> Result<BasePinned> {
    if !SLUG.is_match(slug) {
        bail!("not <owner>/<repo>: {slug}");
    }
    let base = base.map(str::trim);
    if base.is_some_and(|base| base.is_empty() || base.contains(char::is_whitespace)) {
        bail!("not a ref: {}", base.unwrap_or_default());
    }
    // The one repo is changed, and the others stay as they are.
    let mut all = named()?;
    let was = take(&mut all, slug);
    let path = match (was, base) {
        (Some(was), _) => Some(was.path),
        (None, None) => None,
        // A repo found under `reposDir` is written down where it was found, so the pin has an entry to be in.
        (None, Some(_)) => {
            let found = worktrees::checkout_for(Some(slug));
            Some(found.dir.ok_or_else(|| found.problem.unwrap_or(worktrees::Error::NoRepo))?)
        }
    };
    if let Some(path) = path {
        all.insert(slug.to_string(), Named { path, base_ref: base.map(str::to_string) });
    }
    save(&all)?;
    Ok(BasePinned { slug: slug.to_string(), base: base.map(str::to_string) })
}

/// One setting, its value and where the value comes from.
#[derive(Clone, Debug, Serialize)]
pub struct SettingRow {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `env`, `config`, `fallback` or `unset`.
    pub from: &'static str,
    pub about: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    pub group: &'static str,
    /// The plugin that declares it, when one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

/// One brief a repo can be given instructions for.
#[derive(Clone, Debug, Serialize)]
pub struct Brief {
    pub key: &'static str,
    pub about: &'static str,
    /// The board's own template, or nothing for a brief that is only added to others.
    pub template: &'static str,
    /// The names the template may put in `{{ }}`.
    pub fields: Vec<String>,
}

/// Every setting, with the file they are kept in.
#[derive(Clone, Debug, Serialize)]
pub struct Settings {
    pub file: PathBuf,
    pub groups: &'static [&'static str],
    pub briefs: Vec<Brief>,
    pub settings: Vec<SettingRow>,
}

/// The settings and where each comes from.
pub fn settings() -> Result<Settings> {
    let mut rows = Vec::new();
    for setting in config::known() {
        let found = config::resolve_known(&setting)?;
        rows.push(SettingRow {
            group: config::group_of(&setting.key),
            key: setting.key,
            value: found.value,
            from: found.from,
            about: setting.about,
            kind: setting.kind.name().unwrap_or("text"),
            env: setting.env,
            plugin: setting.plugin,
        });
    }
    let brief = |(key, about): &(&'static str, &'static str)| Brief {
        key,
        about,
        template: jobs::template_of(key).unwrap_or_default(),
        fields: jobs::fields_of(key),
    };
    let briefs = jobs::PROMPT_BRIEFS.iter().map(brief).collect();
    Ok(Settings { file: config::file(), groups: config::GROUPS, briefs, settings: rows })
}

/// Every task's status and lane, in listing order, for a caller that watches for changes.
pub fn snapshot(ops: &Ops) -> Vec<(String, String)> {
    ops.restack();
    let stack = ops.stack();
    ops.store
        .list(true)
        .iter()
        .map(|r| {
            let status = r.front.as_ref().map(|f| f.status.as_str()).filter(|s| !s.is_empty()).unwrap_or("?");
            (r.id.clone(), format!("{status}|{}", store::lane_of(r.front.as_ref(), &stack)))
        })
        .collect()
}

/// Whether any task is in flight.
pub fn busy(ops: &Ops) -> bool {
    let stack = ops.stack();
    ops.store.list(false).iter().any(|r| store::lane_of(r.front.as_ref(), &stack) == "active")
}

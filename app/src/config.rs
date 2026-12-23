//! The settings in `config.json`, shown and edited in the board. Reads and
//! writes go through `skbd config`, which owns the file and checks each value.

use anyhow::{Context as _, Result};
use gpui::component::scroll::ScrollableElement as _;
use gpui::component::{Icon, IconName, Sizable as _};
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, SharedString, div, ease_out_quint, linear_color_stop,
    linear_gradient, prelude::*, px,
};
use serde::Deserialize;
use skbd_ops::edit::{self, PromptChange};
use skbd_ops::plugins;
use skbd_ops::view;

use crate::card::MONO;
use crate::field::Field;
use crate::field::{self, Typed};
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli};

#[derive(Debug, Clone, Deserialize)]
pub struct Row {
    pub key: String,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    /// `env`, `config`, `fallback` or `unset`.
    pub from: String,
    pub about: String,
    #[serde(default)]
    pub kind: Option<String>,
    /// The variable that overrides the file, when the setting has one.
    #[serde(default)]
    pub env: Option<String>,
    /// The section of the window it is listed in.
    #[serde(default)]
    pub group: String,
    /// The plugin that declares it, when one does.
    #[serde(default)]
    pub plugin: Option<String>,
}

/// Whether a setting that is a switch is on. `None` is a setting that holds something else.
fn switched(row: &Row) -> Option<bool> {
    if skbd_config::config::is_on_off(&row.key) {
        return Some(row.value.as_ref().and_then(|value| value.as_str()) == Some("on"));
    }
    (row.kind.as_deref() == Some("boolean")).then(|| row.value == Some(serde_json::Value::Bool(true)))
}

/// A brief an agent is sent, which a repo can add its own instructions to.
#[derive(Debug, Clone, Deserialize)]
pub struct Brief {
    pub key: String,
    /// When it is sent.
    pub about: String,
    /// The board's own template, or nothing for a brief that is only added to others.
    #[serde(default)]
    pub template: String,
    /// The names the template may put in `{{ }}`.
    #[serde(default)]
    pub fields: Vec<String>,
}

/// A fold in the sidebar that was just opened or shut, which is drawn moving.
pub struct Fold {
    /// The repo, or nothing for Prompts itself.
    what: String,
    opening: bool,
    /// Tells one press from the next, so each starts its own animation.
    n: u64,
}

const REPO_H: f32 = 26.;
const BRIEF_H: f32 = 23.;
const FOLD_GAP: f32 = 2.;

/// One repo and where it is checked out, as `skbd config checkouts` lists it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub slug: String,
    #[serde(default)]
    pub path: Option<String>,
    /// `checkouts`, `reposDir` or nothing.
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub detected_base: Option<String>,
    /// Other checkouts of the repo found on this machine.
    #[serde(default)]
    pub found: Vec<String>,
}

/// The setting the checkouts list edits, which is not shown as a row of JSON.
const CHECKOUTS: &str = "checkouts";

/// The section that edits the `prompts` setting, which has an editor of its own.
pub const PROMPTS: &str = "prompts";

/// The section that lists the plugins, which has a pane of its own.
pub const PLUGINS: &str = "plugins";

/// The setting that says which plugins are off, which each plugin's switch edits.
const OFF: &str = "plugins.off";

/// What is being typed when it is where to install a plugin from.
const FROM: &str = "plugin:from";

/// What a folder or a repository offers to install. A repository the board
/// fetched to look at is deleted when this is dropped.
pub struct Pending(pub plugins::Offer);

impl Drop for Pending {
    fn drop(&mut self) {
        plugins::discard(&self.0);
    }
}

/// What a job on the plugins did.
enum Did {
    Looked(Pending),
    Changed { log: String, note: Option<String> },
}

/// The repo name that stands for every repo.
const EVERY: &str = "*";

/// A section's title.
fn section(name: &str) -> &'static str {
    match name {
        "sweeps" => "Sweeps",
        "repos" => "Repos",
        "agents" => "Agents",
        "board" => "Board",
        PLUGINS => "Plugins",
        PROMPTS => "Prompts",
        _ => "Other",
    }
}

impl Row {
    /// The value as it is typed: a string bare, anything else as JSON.
    pub fn text(&self) -> String {
        match &self.value {
            None => String::new(),
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        }
    }
}

#[derive(Deserialize)]
struct Listing {
    file: String,
    #[serde(default)]
    groups: Vec<String>,
    #[serde(default)]
    briefs: Vec<Brief>,
    settings: Vec<Row>,
    #[serde(skip)]
    plugins: Vec<plugins::Row>,
    /// Why each plugin that cannot be read cannot be.
    #[serde(skip)]
    broken: Vec<String>,
}

/// The open settings window.
pub struct Config {
    pub file: String,
    pub rows: Vec<Row>,
    /// The sections, in the order the sidebar lists them. Prompts is last.
    pub sections: Vec<String>,
    pub briefs: Vec<Brief>,
    /// The section on show.
    pub section: String,
    /// The repo whose prompts are on show, or `*` for every repo.
    pub repo: String,
    /// The brief open in the editor.
    pub brief: Option<String>,
    /// The instructions as they were read, which is what a revert goes back to.
    pub loaded: String,
    /// The brief a repo's entry is added to or used in place of: every repo's template, or the board's.
    pub base: String,
    /// Whether the open entry is used in place of the brief.
    pub replace: bool,
    /// Whether the sidebar lists the repos under Prompts.
    pub prompts_open: bool,
    pub fold: Option<Fold>,
    /// Whether the board's own brief is shown above the instructions.
    pub sent_shown: bool,
    /// The entries whose file is not there, as a repo and a brief.
    pub missing: std::collections::BTreeSet<(String, String)>,
    /// The repos whose briefs the sidebar lists.
    pub unfolded: std::collections::BTreeSet<String>,
    /// Repos the board holds work for, which are the ones worth offering.
    pub known: Vec<String>,
    /// The setting being typed into, and what has been typed. A brief's
    /// instructions are held as `prompt:<brief>`.
    pub editing: Option<(String, Field)>,
    /// Why the last save was refused.
    pub error: Option<String>,
    /// Each repo's checkout. `None` until the machine has been looked over.
    pub checkouts: Option<Vec<Repo>>,
    pub plugins: Vec<plugins::Row>,
    pub broken: Vec<String>,
    /// The plugin whose reach and settings are on show.
    pub plugin: String,
    /// What a folder or a repository offers, until it is installed or let go.
    pub offer: Option<Pending>,
    /// What is being done to the plugins, while it is.
    pub busy: Option<String>,
    /// The plugin a first press on remove named, which a second press removes.
    pub removing: Option<String>,
}

impl Config {
    fn take(&mut self, listing: Listing) {
        self.file = listing.file;
        self.rows = listing.settings;
        self.briefs = listing.briefs;
        self.plugins = listing.plugins;
        self.broken = listing.broken;
        if !self.plugins.iter().any(|plugin| plugin.name == self.plugin) {
            self.plugin = self.plugins.first().map(|plugin| plugin.name.clone()).unwrap_or_default();
        }
        let set = self.rows.iter().find(|row| row.key == PROMPTS).and_then(|row| row.value.as_ref()?.as_object());
        let entries = set.into_iter().flatten().flat_map(|(repo, entry)| {
            entry.as_object().into_iter().flatten().map(move |(brief, at)| (repo, brief, at.get("file")))
        });
        self.missing = entries
            .filter(|(_, _, file)| {
                !file.and_then(|file| file.as_str()).is_some_and(|file| edit::prompt_file(file).exists())
            })
            .map(|(repo, brief, _)| (repo.clone(), brief.clone()))
            .collect();
        self.sections = listing.groups.into_iter().chain([PROMPTS.to_string()]).collect();
        if !self.sections.contains(&self.section) {
            self.section = self.sections[0].clone();
        }
    }

    /// What is set for one repo, by brief.
    fn prompts_of(&self, repo: &str) -> Option<&serde_json::Map<String, serde_json::Value>> {
        let all = self.rows.iter().find(|row| row.key == PROMPTS)?.value.as_ref()?.as_object()?;
        all.iter().find(|(name, _)| name.eq_ignore_ascii_case(repo))?.1.as_object()
    }

    /// Whether the open brief's text differs from what was read.
    fn unsaved(&self) -> bool {
        let typed = self.editing.as_ref().filter(|(key, _)| key.starts_with("prompt:"));
        typed.is_some_and(|(_, draft)| draft.text().trim() != self.loaded.trim())
    }

    /// Note a fold that a press opened or shut. Tests see folds in their end state.
    fn folded(&mut self, what: &str, opening: bool) {
        let n = self.fold.as_ref().map_or(0, |fold| fold.n + 1);
        self.fold = (!cfg!(test)).then(|| Fold { what: what.to_string(), opening, n });
    }

    fn folding(&self, what: &str) -> Option<&Fold> {
        self.fold.as_ref().filter(|fold| fold.what == what)
    }

    fn is_missing(&self, repo: &str, brief: &str) -> bool {
        self.missing.iter().any(|(r, b)| r.eq_ignore_ascii_case(repo) && b == brief)
    }

    /// The board's own template for a brief, which is what every repo's entry starts as.
    fn template_of(&self, repo: &str, brief: &str) -> &str {
        let brief = self.briefs.iter().find(|b| b.key == brief).filter(|_| repo == EVERY);
        brief.map_or("", |brief| brief.template.trim())
    }

    /// What a save writes for the open brief. Nothing typed clears the entry,
    /// and so does a template that reads as the board's own.
    fn to_write(&self, typed: &str) -> Option<String> {
        let typed = typed.trim();
        let own = self.brief.as_deref().map_or("", |brief| self.template_of(&self.repo, brief));
        (!typed.is_empty() && typed != own).then(|| typed.to_string())
    }

    fn replaces(&self, repo: &str, brief: &str) -> bool {
        let entry = self.prompts_of(repo).and_then(|set| set.get(brief));
        entry.and_then(|entry| entry.get("replace")).and_then(|flag| flag.as_bool()).unwrap_or(false)
    }

    /// The file an entry names, as the setting holds it.
    fn file_of(&self, repo: &str, brief: &str) -> Option<String> {
        self.prompts_of(repo)?.get(brief)?.get("file")?.as_str().map(str::to_string)
    }

    /// Every repo first, then each repo with something set or with work on the board.
    fn repos(&self) -> Vec<String> {
        let set = self.rows.iter().find(|row| row.key == PROMPTS).and_then(|row| row.value.as_ref()?.as_object());
        let mut repos: Vec<String> =
            set.into_iter().flat_map(|all| all.keys().cloned()).chain(self.known.iter().cloned()).collect();
        repos.retain(|repo| repo != EVERY);
        repos.sort_by_key(|repo| repo.to_lowercase());
        repos.dedup_by_key(|repo| repo.to_lowercase());
        repos.insert(0, EVERY.to_string());
        repos
    }
}

/// A fold's contents, growing to `tall` or shrinking from it while its fold moves.
fn moving(content: gpui::Div, fold: Option<&Fold>, tall: f32) -> AnyElement {
    let Some(fold) = fold else { return content.into_any_element() };
    let opening = fold.opening;
    let id = SharedString::from(format!("fold-{}-{}", fold.what, fold.n));
    let motion = Animation::new(std::time::Duration::from_millis(180)).with_easing(ease_out_quint());
    content
        .with_animation(id, motion, move |content, done| {
            let shown = if opening { done } else { 1. - done };
            content.h(px(tall * shown)).opacity(shown)
        })
        .into_any_element()
}

/// The arrow beside a fold. It points down when the fold is open, and turns with it.
fn chevron(open: bool, fold: Option<&Fold>) -> AnyElement {
    let quarter = std::f32::consts::FRAC_PI_2;
    let icon = Icon::new(IconName::ChevronRight).xsmall();
    let Some(fold) = fold else {
        return icon.rotate(gpui::radians(if open { quarter } else { 0. })).into_any_element();
    };
    let opening = fold.opening;
    let id = SharedString::from(format!("chevron-{}-{}", fold.what, fold.n));
    let motion = Animation::new(std::time::Duration::from_millis(180)).with_easing(ease_out_quint());
    icon.with_animation(id, motion, move |icon, done| {
        icon.rotate(gpui::radians(quarter * if opening { done } else { 1. - done }))
    })
    .into_any_element()
}

fn listing() -> Result<Listing> {
    let settings = serde_json::to_value(cli::guarded(|| Ok(view::settings()?))?)?;
    let mut listing: Listing = serde_json::from_value(settings).context("the settings are not what the app reads")?;
    let all = plugins::listing();
    (listing.plugins, listing.broken) = (all.plugins, all.failed);
    Ok(listing)
}

/// Each repo's checkout: the ones named, the ones `also` asks about, and the ones found here.
fn checkouts(also: &[String]) -> Result<Vec<Repo>> {
    let rows = serde_json::to_value(cli::guarded(|| Ok(view::checkouts(also)?))?)?;
    serde_json::from_value(rows).context("the checkouts are not what the app reads")
}

/// One change to the settings file.
enum Write {
    Checkout {
        slug: String,
        dir: String,
    },
    Forget {
        slug: String,
    },
    Base {
        slug: String,
        base: Option<String>,
    },
    Prompt {
        repo: String,
        brief: String,
        text: Option<String>,
        replace: bool,
    },
    /// Whether a repo's entry is added to the brief or used in place of it.
    Mode {
        repo: String,
        brief: String,
        replace: bool,
    },
    Setting {
        key: String,
        value: Option<String>,
    },
}

impl Write {
    fn run(self) -> skbd_ops::Result<()> {
        match self {
            Write::Prompt { repo, brief, text, replace } => {
                let mode = (text.is_some() && repo != EVERY).then_some(replace);
                let change = text.map_or(PromptChange::Clear, PromptChange::Text);
                edit::set_prompt(&repo, &brief, Some(&change), mode).map(drop)
            }
            Write::Mode { repo, brief, replace } => edit::set_prompt(&repo, &brief, None, Some(replace)).map(drop),
            Write::Setting { key, value: Some(text) } => view::set_setting(&key, &text).map(drop),
            Write::Setting { key, value: None } => view::unset_setting(&key).map(drop),
            Write::Checkout { slug, dir } => view::set_checkout(&slug, &dir).map(drop),
            Write::Forget { slug } => view::forget_checkout(&slug),
            Write::Base { slug, base } => view::set_base(&slug, base.as_deref()).map(drop),
        }
    }
}

/// A path under the home folder as `~/…`, and any other text as it is.
fn from_home(text: &str) -> String {
    crate::checkout::tilde(std::path::Path::new(text), &skbd_config::config::home_dir())
}

impl BoardView {
    pub fn open_config(&mut self, cx: &mut Context<Self>) {
        match listing() {
            Ok(listing) => {
                let mut known: Vec<String> = crate::model::OPEN
                    .iter()
                    .flat_map(|lane| self.board.lane(lane))
                    .flat_map(|t| t.prs.iter().chain(&t.issues))
                    .filter(|r| r.provider == "github")
                    .filter_map(|r| r.label.split_once('#').map(|(repo, _)| repo.to_string()))
                    .collect();
                known.sort();
                known.dedup();
                let mut config = Config {
                    file: String::new(),
                    rows: Vec::new(),
                    sections: Vec::new(),
                    briefs: Vec::new(),
                    section: String::new(),
                    repo: EVERY.to_string(),
                    brief: None,
                    loaded: String::new(),
                    prompts_open: false,
                    fold: None,
                    sent_shown: true,
                    base: String::new(),
                    replace: false,
                    missing: Default::default(),
                    unfolded: Default::default(),
                    known,
                    editing: None,
                    error: None,
                    checkouts: None,
                    plugins: Vec::new(),
                    broken: Vec::new(),
                    plugin: String::new(),
                    offer: None,
                    busy: None,
                    removing: None,
                };
                config.take(listing);
                // The repo a bare number means is the one most likely to be customised.
                let usual = config.rows.iter().find(|row| row.key == "github.defaultRepo").map(Row::text);
                config.repo = usual.filter(|repo| !repo.is_empty()).unwrap_or_else(|| EVERY.to_string());
                self.configuring = Some(config);
                self.find_checkouts(cx);
                self.audio.play("press");
            }
            Err(err) => self.fail("", format!("{err:#}"), cx),
        }
        cx.notify();
    }

    pub fn config_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let Some((key, _)) = config.editing.as_mut() else {
            if event.keystroke.key == "escape" {
                self.configuring = None;
            }
            return cx.notify();
        };
        if key.starts_with("prompt:") {
            let stroke = &event.keystroke;
            match stroke.key.as_str() {
                "escape" => self.leave_brief(cx),
                "s" | "enter" if crate::keys::held(&stroke.modifiers) => self.save_config(cx),
                _ => {}
            }
            return cx.notify();
        }
        // A setting is one line, so a bare enter saves it.
        if event.keystroke.key == "enter" {
            return self.save_config(cx);
        }
        match field::key(event) {
            Typed::Cancel => {
                config.editing = None;
                config.error = None;
            }
            Typed::Submit => return self.save_config(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// A press on a row. A switch flips where it is, and anything else opens for typing.
    fn edit_config(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let Some(row) = config.rows.iter().find(|row| row.key == key) else { return };
        if config.editing.as_ref().is_some_and(|(editing, _)| editing == key) {
            return;
        }
        if let Some(on) = switched(row) {
            let flipped = match (skbd_config::config::is_on_off(key), on) {
                (true, true) => "off",
                (true, false) => "on",
                (false, on) => {
                    if on {
                        "false"
                    } else {
                        "true"
                    }
                }
            };
            return self.write_config(key.to_string(), Some(flipped.to_string()), cx);
        }
        config.editing = Some((key.to_string(), Field::line(&row.text())));
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Save the open brief when its text has changed. Whatever leaves the
    /// editor calls this first, so nothing typed is lost to a press elsewhere.
    fn keep_prompt(&mut self) {
        let Some(config) = self.configuring.as_mut().filter(|config| config.unsaved()) else { return };
        let (Some(brief), Some((_, draft))) = (config.brief.clone(), config.editing.as_ref()) else { return };
        let text = config.to_write(draft.text());
        let write = Write::Prompt { repo: config.repo.clone(), brief: brief.clone(), text, replace: config.replace };
        let wrote = cli::guarded(|| Ok(write.run()?)).map_err(anyhow::Error::from).and_then(|()| listing());
        match wrote {
            Ok(listing) => {
                cli::log("action", &format!("changed the {brief} instructions for {}", config.repo));
                config.take(listing);
            }
            Err(err) => config.error = Some(format!("{err:#}")),
        }
    }

    /// Show another section. Pressing Prompts again folds its repos away.
    pub fn show_section(&mut self, name: &str, cx: &mut Context<Self>) {
        self.keep_prompt();
        let Some(config) = self.configuring.as_mut() else { return };
        let open = name == PROMPTS && !(config.section == PROMPTS && config.prompts_open);
        if open != config.prompts_open {
            config.folded("", open);
        }
        config.prompts_open = open;
        config.section = name.to_string();
        config.brief = None;
        config.editing = None;
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Show a repo's briefs. Pressing the repo on show folds its briefs away.
    fn show_repo(&mut self, repo: &str, cx: &mut Context<Self>) {
        self.keep_prompt();
        let Some(config) = self.configuring.as_mut() else { return };
        let shown = config.section == PROMPTS && config.brief.is_none() && config.repo.eq_ignore_ascii_case(repo);
        if shown && config.unfolded.contains(repo) {
            config.unfolded.remove(repo);
            config.folded(repo, false);
        } else if config.unfolded.insert(repo.to_string()) {
            config.folded(repo, true);
        }
        config.section = PROMPTS.to_string();
        config.repo = repo.to_string();
        config.brief = None;
        config.editing = None;
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Open one brief's file in the editor.
    pub(crate) fn open_brief(&mut self, repo: &str, brief: &str, cx: &mut Context<Self>) {
        self.keep_prompt();
        let Some(config) = self.configuring.as_mut() else { return };
        config.error = None;
        let there = config.file_of(repo, brief).filter(|_| !config.is_missing(repo, brief));
        let text = match there.map(|file| edit::read_prompt_file(&file)) {
            Some(Ok(text)) => text,
            Some(Err(err)) => {
                config.error = Some(format!("{err:#}"));
                String::new()
            }
            // Every repo's entry starts as the board's own template.
            None => config.template_of(repo, brief).to_string(),
        };
        let every = config.file_of(EVERY, brief).filter(|_| repo != EVERY && !config.is_missing(EVERY, brief));
        config.base = match every.map(|file| edit::read_prompt_file(&file)) {
            Some(Ok(text)) => text.trim().to_string(),
            _ if repo == EVERY => String::new(),
            _ => config.template_of(EVERY, brief).to_string(),
        };
        config.replace = config.replaces(repo, brief);
        config.section = PROMPTS.to_string();
        config.prompts_open = true;
        config.unfolded.insert(repo.to_string());
        config.repo = repo.to_string();
        config.brief = Some(brief.to_string());
        config.loaded = text.trim().to_string();
        config.editing = Some((format!("prompt:{brief}"), Field::code(text.trim_end())));
        self.audio.play("press");
        cx.notify();
    }

    /// Go back from the editor to the repo's briefs.
    fn leave_brief(&mut self, cx: &mut Context<Self>) {
        self.keep_prompt();
        let Some(config) = self.configuring.as_mut() else { return };
        config.brief = None;
        config.editing = None;
        cx.notify();
    }

    /// Have the open entry added to the brief, or used in place of it. An entry not yet saved takes it with its save.
    fn set_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let Some(brief) = config.brief.clone().filter(|_| config.replace != replace) else { return };
        config.replace = replace;
        let repo = config.repo.clone();
        if config.file_of(&repo, &brief).is_none() {
            return cx.notify();
        }
        let what = format!("how the {brief} instructions for {repo} are used");
        self.write_settings(what, Write::Mode { repo, brief, replace }, cx);
    }

    /// Put back what was read from the file.
    fn revert_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let loaded = config.loaded.clone();
        if let Some((_, draft)) = config.editing.as_mut() {
            draft.set(&loaded);
        }
        cx.notify();
    }

    /// Nothing typed takes the setting out of the file.
    fn save_config(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_ref() else { return };
        let Some((key, draft)) = config.editing.as_ref() else { return };
        let text = draft.text().trim().to_string();
        let text = Some(text).filter(|text| !text.is_empty());
        if key == FROM {
            return match text {
                Some(from) => self.look_at_plugins(from, cx),
                None => self.stop_typing(cx),
            };
        }
        if let Some(slug) = key.strip_prefix("base:") {
            let (slug, what) = (slug.to_string(), format!("the ref {slug} is cut from"));
            return self.write_settings(what, Write::Base { slug, base: text }, cx);
        }
        match key.strip_prefix("prompt:") {
            Some(brief) => self.write_prompt(brief.to_string(), config.to_write(draft.text()), cx),
            None => self.write_config(key.clone(), text, cx),
        }
    }

    /// Look this machine over for checkouts, off the main thread.
    fn find_checkouts(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_ref() else { return };
        let usual = config.rows.iter().find(|row| row.key == "github.defaultRepo").map(Row::text);
        let also: Vec<String> = usual.into_iter().filter(|repo| !repo.is_empty()).chain(config.known.clone()).collect();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { checkouts(&also) }).await;
            this.update(cx, |view, cx| {
                let Some(config) = view.configuring.as_mut() else { return };
                match found {
                    Ok(found) => config.checkouts = Some(found),
                    Err(err) => config.error = Some(format!("{err:#}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Read the settings again after something else changed them.
    pub fn refresh_config(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        if let Ok(listing) = listing() {
            config.take(listing);
        }
        self.find_checkouts(cx);
    }

    /// Open a repo's pinned ref for typing.
    fn edit_base(&mut self, slug: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let key = format!("base:{slug}");
        if config.editing.as_ref().is_some_and(|(editing, _)| *editing == key) {
            return;
        }
        let pinned = config.checkouts.iter().flatten().find(|repo| repo.slug == slug).and_then(|r| r.base_ref.clone());
        config.editing = Some((key, Field::line(&pinned.unwrap_or_default())));
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    fn write_checkout(&mut self, slug: &str, dir: Option<&str>, cx: &mut Context<Self>) {
        let what = format!("the checkout of {slug}");
        let write = match dir {
            Some(dir) => Write::Checkout { slug: slug.to_string(), dir: dir.to_string() },
            None => Write::Forget { slug: slug.to_string() },
        };
        self.write_settings(what, write, cx);
    }

    fn write_prompt(&mut self, brief: String, text: Option<String>, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let repo = config.repo.clone();
        // What is written is what the editor holds from here on. A cleared template is the board's own again.
        let own = config.template_of(&repo, &brief).to_string();
        config.loaded = text.clone().unwrap_or(own);
        if text.is_none() {
            config.replace = false;
            let loaded = config.loaded.clone();
            if let Some((_, draft)) = config.editing.as_mut() {
                draft.set(&loaded);
            }
        }
        let what = format!("the {brief} instructions for {repo}");
        let replace = config.replace;
        self.write_settings(what, Write::Prompt { repo, brief, text, replace }, cx);
    }

    fn write_config(&mut self, key: String, value: Option<String>, cx: &mut Context<Self>) {
        let what = format!("the setting {key}");
        self.write_settings(what, Write::Setting { key, value }, cx);
    }

    /// Make one change to the file, then read the file back.
    fn write_settings(&mut self, wrote: String, write: Write, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    cli::guarded(|| Ok(write.run()?))?;
                    listing()
                })
                .await;
            this.update(cx, |view, cx| {
                let Some(config) = view.configuring.as_mut() else { return };
                match outcome {
                    Ok(listing) => {
                        config.take(listing);
                        // A brief stays open in its editor after a save.
                        if config.brief.is_none() {
                            config.editing = None;
                        }
                        config.error = None;
                        cli::log("action", &format!("changed {wrote}"));
                        view.audio.play("act");
                        view.find_checkouts(cx);
                        // The multiplexer and what the CLI offers may have changed with it.
                        view.reload(cx);
                    }
                    Err(err) => {
                        config.error = Some(format!("{err:#}"));
                        view.audio.play("error");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn stop_typing(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        config.editing = None;
        cx.notify();
    }

    /// Show one plugin's reach and settings.
    fn show_plugin(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        config.plugin = name.to_string();
        (config.editing, config.error, config.removing) = (None, None, None);
        self.audio.play("press");
        cx.notify();
    }

    /// Open the line a folder or the address of a repository is typed into.
    fn ask_where_plugins_are(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        config.editing = Some((FROM.to_string(), Field::line("")));
        (config.error, config.removing) = (None, None);
        self.audio.play("press");
        cx.notify();
    }

    /// Pick a folder of plugins with the system's own panel.
    fn choose_plugin_folder(&mut self, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: None };
        let picked = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            this.update(cx, |view, cx| view.look_at_plugins(dir.to_string_lossy().into_owned(), cx)).ok();
        })
        .detach();
    }

    /// Run one job on the plugins off the main thread, then read everything back.
    fn plugin_job(
        &mut self,
        doing: String,
        job: impl FnOnce() -> cli::Done<Did> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(config) = self.configuring.as_mut().filter(|config| config.busy.is_none()) else { return };
        config.busy = Some(doing);
        (config.editing, config.error, config.removing) = (None, None, None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let did = cli::guarded(job)?;
                    Ok::<_, anyhow::Error>((did, listing()?))
                })
                .await;
            this.update(cx, |view, cx| {
                let Some(config) = view.configuring.as_mut() else { return };
                config.busy = None;
                match outcome {
                    Ok((Did::Looked(offer), listing)) => {
                        config.take(listing);
                        config.offer = Some(offer);
                    }
                    Ok((Did::Changed { log, note }, listing)) => {
                        config.take(listing);
                        config.error = note;
                        cli::log("action", &log);
                        view.audio.play("act");
                        // What a sweep covers and which agents are offered may have changed with it.
                        view.reload(cx);
                    }
                    Err(err) => {
                        config.error = Some(format!("{err:#}"));
                        view.audio.play("error");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// See what a folder or a git repository holds. Nothing in it is installed or run.
    fn look_at_plugins(&mut self, from: String, cx: &mut Context<Self>) {
        if let Some(config) = self.configuring.as_mut() {
            config.offer = None;
        }
        let doing = format!("Looking at {from}\u{2026}");
        self.plugin_job(doing, move || Ok(Did::Looked(Pending(plugins::offer(&from)?))), cx);
    }

    /// Install what was offered, building what is not compiled and replacing what is installed.
    fn install_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut().filter(|config| config.busy.is_none()) else { return };
        let Some(pending) = config.offer.take() else { return };
        let job = move || {
            let how = plugins::How { build: pending.0.needs_build(), replace: true, only: None };
            let did = plugins::install(&pending.0, &how)?;
            let names: Vec<&str> = did.done.iter().map(|manifest| manifest.name.as_str()).collect();
            let skipped: Vec<String> =
                did.skipped.iter().map(|(name, why)| format!("{name} was left out: {why}")).collect();
            let log = format!("installed {} from {}", names.join(", "), pending.0.from);
            Ok(Did::Changed { log, note: (!skipped.is_empty()).then(|| skipped.join("\n")) })
        };
        self.plugin_job("Installing\u{2026}".to_string(), job, cx);
    }

    fn turn_plugin(&mut self, name: String, on: bool, cx: &mut Context<Self>) {
        let (doing, turned) =
            (format!("Turning {name} {}\u{2026}", if on { "on" } else { "off" }), if on { "on" } else { "off" });
        let job = move || {
            plugins::turn(&name, on)?;
            Ok(Did::Changed { log: format!("turned the {name} plugin {turned}"), note: None })
        };
        self.plugin_job(doing, job, cx);
    }

    /// The first press asks, and the second removes.
    fn remove_plugin(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        if config.removing.as_deref() != Some(name.as_str()) {
            config.removing = Some(name);
            return cx.notify();
        }
        let job = move || {
            plugins::remove(&name)?;
            Ok(Did::Changed { log: format!("removed the {name} plugin"), note: None })
        };
        self.plugin_job("Removing\u{2026}".to_string(), job, cx);
    }

    pub fn config_layer(&self, viewport: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let config = self.configuring.as_ref()?;
        let p = self.palette;
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.keep_prompt();
            view.configuring = None;
            cx.notify();
        };
        let pane: Vec<AnyElement> = if config.section == PROMPTS {
            self.prompt_pane(config, viewport, cx)
        } else if config.section == PLUGINS {
            self.plugins_pane(config, cx)
        } else {
            let listed = |row: &&Row| row.group == config.section && ![PROMPTS, CHECKOUTS].contains(&row.key.as_str());
            let mut pane: Vec<AnyElement> =
                config.rows.iter().filter(listed).map(|row| self.config_row(config, row, cx)).collect();
            if config.section == "repos" {
                pane.extend(self.checkouts_pane(config, cx));
            }
            pane
        };
        let mut tabs: Vec<AnyElement> = config.sections.iter().map(|name| self.config_tab(config, name, cx)).collect();
        if config.prompts_open || config.folding("").is_some() {
            tabs.push(self.prompt_tree(config, cx));
        }
        Some(
            div()
                .id("config-box")
                .flex()
                .flex_col()
                .w_full()
                .h(px(f32::from(viewport.height) * 0.86))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .overflow_hidden()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(22.))
                        .py(px(14.))
                        .border_b_1()
                        .border_color(p.line)
                        .child(crate::card::lettering("settings".to_string(), 13., &p))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .font_family(MONO)
                                .text_size(px(11.))
                                .text_color(p.ink_faint)
                                .child(SharedString::from(from_home(&config.file))),
                        )
                        .child(
                            self.button("config-close", "close  esc")
                                .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h(px(0.))
                        .child(
                            div()
                                .id("config-tabs")
                                .flex_none()
                                .w(px(216.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .px(px(10.))
                                .py(px(14.))
                                .border_r_1()
                                .border_color(p.line)
                                .bg(gpui::Rgba { a: 0.18, ..BLACK })
                                .overflow_y_scrollbar()
                                .children(tabs),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .px(px(20.))
                                .py(px(16.))
                                .child(
                                    div()
                                        .id("config-rows")
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_h(px(0.))
                                        .gap(px(4.))
                                        .overflow_y_scrollbar()
                                        .children(pane),
                                )
                                .children(config.error.as_ref().map(|error| {
                                    div().text_size(px(12.)).text_color(p.bad).child(SharedString::from(error.clone()))
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Where to install from, what was offered, and each plugin with its switch.
    fn plugins_pane(&self, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let small = |view: &Self, id: String, label: &'static str| {
            view.button(SharedString::from(id), label).px(px(6.)).py(px(2.))
        };
        let faint = |text: String| div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(text));
        let reach = |reach: &[plugins::Reach]| -> Vec<AnyElement> {
            let line = |text: String| {
                div().font_family(MONO).text_size(px(11.)).text_color(p.ink_dim).child(SharedString::from(text))
            };
            if reach.is_empty() {
                return vec![line("no access to this machine".to_string()).into_any_element()];
            }
            reach.iter().map(|r| line(format!("{}: {}", r.kind, r.named.join(", "))).into_any_element()).collect()
        };

        let typing = config.editing.as_ref().filter(|(key, _)| key == FROM);
        let from = match typing {
            Some((_, draft)) => div()
                .debug_selector(|| "plugin-from-input".to_string())
                .px(px(6.))
                .py(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(p.accent)
                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                .flex()
                .flex_col()
                .font_family(MONO)
                .text_size(px(12.))
                .children(draft.lines("plugin-from")),
            None => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    small(self, "plugin-add".to_string(), "install\u{2026}")
                        .tooltip(crate::overlay::tip("from a folder or a git URL"))
                        .on_click(cx.listener(|view, _, _, cx| {
                            cx.stop_propagation();
                            view.ask_where_plugins_are(cx);
                        })),
                )
                .child(small(self, "plugin-folder".to_string(), "install from folder\u{2026}").on_click(cx.listener(
                    |view, _, _, cx| {
                        cx.stop_propagation();
                        view.choose_plugin_folder(cx);
                    },
                ))),
        };
        let mut pane = vec![from.into_any_element()];
        if let Some(doing) = &config.busy {
            pane.push(
                div()
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.ink_dim)
                    .child(SharedString::from(doing.clone()))
                    .into_any_element(),
            );
        }

        if let Some(Pending(offer)) = &config.offer {
            let each = offer.plugins.iter().map(|plugin| {
                let state = match (&plugin.problem, plugin.built, plugin.installed) {
                    (Some(why), ..) => div().text_color(p.bad).child(SharedString::from(format!("left out: {why}"))),
                    (None, false, _) => div().text_color(p.accent_lt).child("needs building"),
                    (None, true, true) => div().text_color(p.accent_lt).child("replaces the installed one"),
                    (None, true, false) => div(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .child(div().text_color(p.ink).child(SharedString::from(plugin.name.clone())))
                            .child(div().text_color(p.ink_faint).child(SharedString::from(plugin.version.clone())))
                            .child(div().text_color(p.ink_dim).child(SharedString::from(plugin.provides.join(", "))))
                            .child(state.text_size(px(11.))),
                    )
                    .children(reach(&plugin.reach))
                    .into_any_element()
            });
            let takes = offer.plugins.iter().any(|plugin| plugin.problem.is_none());
            let commit = offer.commit.get(..7).map(|short| format!("  at {short}")).unwrap_or_default();
            let install = takes.then(|| {
                let label = if offer.needs_build() { "build and install" } else { "install" };
                small(self, "plugin-install".to_string(), label).on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    view.install_plugins(cx);
                }))
            });
            let cancel = small(self, "plugin-cancel".to_string(), "cancel").on_click(cx.listener(|view, _, _, cx| {
                cx.stop_propagation();
                if let Some(config) = view.configuring.as_mut() {
                    config.offer = None;
                }
                cx.notify();
            }));
            let warned = offer.needs_build().then(|| {
                div()
                    .text_size(px(11.))
                    .text_color(p.bad)
                    .child("Building runs this source's build scripts on this machine, outside the plugin sandbox.")
            });
            pane.push(
                div()
                    .debug_selector(|| "plugin-offer".to_string())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(mix(p.accent, CLEAR, 0.55))
                    .child(faint(format!("{}{commit}", offer.from)).font_family(MONO))
                    .children(each)
                    .children(warned)
                    .child(div().flex().gap(px(8.)).children(install).child(cancel))
                    .into_any_element(),
            );
        }

        for plugin in &config.plugins {
            let shown = plugin.name == config.plugin;
            let (name, id) = (plugin.name.clone(), format!("plugin-row-{}", plugin.name));
            let turn = {
                let (name, to) = (plugin.name.clone(), !plugin.on);
                self.switch(format!("plugin-turn-{name}"), plugin.on, None, None, cx, move |view, cx| {
                    view.turn_plugin(name.clone(), to, cx)
                })
            };
            let remove = (!plugin.built_in).then(|| {
                let name = plugin.name.clone();
                let asked = config.removing.as_deref() == Some(name.as_str());
                small(self, format!("plugin-remove-{name}"), if asked { "confirm remove" } else { "remove" }).on_click(
                    cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.remove_plugin(name.clone(), cx);
                    }),
                )
            });
            // The actions on a kind of item come with the kind, so only the kinds are named.
            let adds: Vec<&str> =
                plugin.provides.iter().map(String::as_str).filter(|name| !name.ends_with("-actions")).collect();
            let head = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .font_family(MONO)
                .text_size(px(12.))
                .child(
                    div()
                        .flex_none()
                        .w(px(110.))
                        .text_color(if plugin.on { p.ink } else { p.ink_faint })
                        .child(SharedString::from(plugin.name.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(50.))
                        .text_color(p.ink_faint)
                        .child(SharedString::from(plugin.version.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(p.ink_dim)
                        .child(SharedString::from(adds.join(", "))),
                )
                .child(turn)
                .children(remove);
            let mut more: Vec<AnyElement> = Vec::new();
            if shown {
                more.extend(reach(&plugin.reach));
                if let Some(source) = &plugin.source {
                    let commit = source.commit.get(..7).map(|short| format!("  at {short}")).unwrap_or_default();
                    more.push(faint(format!("from {}{commit}", source.from)).font_family(MONO).into_any_element());
                }
                let own = |row: &&Row| row.plugin.as_deref() == Some(plugin.name.as_str());
                let rows: Vec<AnyElement> =
                    config.rows.iter().filter(own).map(|row| self.config_row(config, row, cx)).collect();
                more.extend(rows);
            }
            pane.push(
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if shown { mix(p.accent, CLEAR, 0.35) } else { CLEAR })
                    .cursor_pointer()
                    .hover(|row| row.bg(mix(p.accent, CLEAR, 0.06)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.show_plugin(&name, cx);
                    }))
                    .child(head)
                    .children(more)
                    .into_any_element(),
            );
        }
        let broken = config.broken.iter().map(|why| {
            div()
                .px(px(8.))
                .text_size(px(11.))
                .text_color(p.bad)
                .child(SharedString::from(why.clone()))
                .into_any_element()
        });
        pane.extend(broken);
        pane
    }

    /// Each repo with its checkout, the ref it is cut from and the other checkouts found for it.
    fn checkouts_pane(&self, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let home = skbd_config::config::home_dir();
        let short = |path: &str| crate::checkout::tilde(std::path::Path::new(path), &home);
        let head = div().pt(px(14.)).text_size(px(14.)).text_color(p.ink).child("Checkouts").into_any_element();
        let Some(repos) = &config.checkouts else {
            let looking =
                div().px(px(8.)).text_size(px(12.)).text_color(p.ink_faint).child("Looking for checkouts\u{2026}");
            return vec![head, looking.into_any_element()];
        };
        let small = |view: &Self, id: String, label: &'static str| {
            view.button(SharedString::from(id), label).px(px(6.)).py(px(2.))
        };
        let rows = repos.iter().map(|repo| {
            let slug = repo.slug.clone();
            let place = match (&repo.path, repo.from.as_str()) {
                (Some(path), "checkouts") if repo.missing => {
                    div().text_color(p.bad).child(SharedString::from(format!("{}  (missing)", short(path))))
                }
                (Some(path), "checkouts") => div().text_color(p.accent_lt).child(SharedString::from(short(path))),
                (Some(path), _) => {
                    div().text_color(p.ink_dim).child(SharedString::from(format!("{}  (from reposDir)", short(path))))
                }
                (None, _) => div().text_color(p.ink_faint).child(match repo.found.first() {
                    Some(found) => SharedString::from(format!("{}  (found)", short(found))),
                    None => "not chosen".into(),
                }),
            };
            let choose = {
                let slug = slug.clone();
                small(self, format!("checkout-choose-{slug}"), "choose\u{2026}").on_click(cx.listener(
                    move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.open_checkout_picker(None, &slug, cx);
                    },
                ))
            };
            let forget = (repo.from == "checkouts").then(|| {
                let slug = slug.clone();
                small(self, format!("checkout-forget-{slug}"), "forget")
                    .tooltip(crate::overlay::tip("remove the checkout and its pinned base"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.write_checkout(&slug, None, cx);
                    }))
            });
            let editing = config.editing.as_ref().filter(|(key, _)| key.strip_prefix("base:") == Some(slug.as_str()));
            // A repo with no checkout has no base to name, unless the settings pin one.
            let based = editing.is_some() || repo.path.is_some() || repo.base_ref.is_some();
            let base = match (editing, &repo.base_ref, &repo.detected_base) {
                (Some((_, draft)), _, _) => div()
                    .debug_selector(|| "checkout-base-input".to_string())
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(p.accent)
                    .bg(gpui::Rgba { a: 0.35, ..BLACK })
                    .flex()
                    .flex_col()
                    .min_w(px(160.))
                    .children(draft.lines("checkout-base")),
                (None, Some(pinned), _) => {
                    div().text_color(p.accent_lt).child(SharedString::from(format!("{pinned}  (pinned)")))
                }
                (None, None, Some(detected)) => {
                    div().text_color(p.ink_dim).child(SharedString::from(format!("{detected}  (detected)")))
                }
                (None, None, None) => div().text_color(p.ink_faint).child("auto"),
            };
            let base = {
                let (id, slug) = (format!("checkout-base-{slug}"), slug.clone());
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.edit_base(&slug, cx);
                    }))
                    .child(div().flex_none().w(px(170.)).text_color(p.ink_faint).child("  base"))
                    .child(base)
            };
            let using = |at: usize, dir: &str| {
                let (slug, dir) = (slug.clone(), dir.to_string());
                small(self, format!("checkout-use-{slug}-{at}"), "use").on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.write_checkout(&slug, Some(&dir), cx);
                }))
            };
            // With none chosen, the first one found stands in the repo's own row.
            let offered = repo.found.first().filter(|_| repo.path.is_none());
            let accept = offered.map(|dir| using(0, dir));
            let others = repo.found.iter().enumerate().skip(offered.iter().count()).map(|(at, other)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_none().w(px(170.)).text_color(p.ink_faint).child("  also at"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(p.ink_dim)
                            .child(SharedString::from(short(other))),
                    )
                    .child(using(at, other))
            });
            let name = format!("checkout-repo-{slug}");
            div()
                .debug_selector(move || name)
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(7.))
                .font_family(MONO)
                .text_size(px(12.))
                .hover(|row| row.bg(mix(p.accent, CLEAR, 0.06)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(170.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(p.ink)
                                .child(SharedString::from(slug.clone())),
                        )
                        .child(place.flex_1().min_w(px(0.)).overflow_hidden().text_ellipsis())
                        .children(accept)
                        .child(choose)
                        .children(forget),
                )
                .children(based.then_some(base))
                .children(others)
                .into_any_element()
        });
        std::iter::once(head).chain(rows).collect()
    }

    /// One section in the sidebar, with how many of its settings the file holds.
    fn config_tab(&self, config: &Config, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let on = config.section == name;
        let set = if name == PROMPTS {
            let all = config.rows.iter().find(|row| row.key == PROMPTS).and_then(|row| row.value.as_ref()?.as_object());
            all.map_or(0, |all| all.values().filter_map(|entry| entry.as_object()).map(|entry| entry.len()).sum())
        } else {
            let own =
                |row: &&Row| row.group == name && row.from == "config" && ![CHECKOUTS, OFF].contains(&row.key.as_str());
            config.rows.iter().filter(own).count()
        };
        let (id, to) = (format!("config-tab-{name}"), name.to_string());
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .border_1()
            .border_color(if on { mix(p.accent, CLEAR, 0.55) } else { CLEAR })
            .bg(if on { mix(p.accent, CLEAR, 0.16) } else { CLEAR })
            .text_size(px(13.))
            .text_color(if on { p.accent_lt } else { p.ink_dim })
            .cursor_pointer()
            .hover(|tab| tab.bg(mix(p.accent, CLEAR, 0.1)))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.show_section(&to, cx);
            }))
            .children((name == PROMPTS).then(|| chevron(config.prompts_open, config.folding(""))))
            .child(div().flex_1().child(section(name)))
            .children((set > 0).then(|| {
                div()
                    .px(px(6.))
                    .rounded(px(8.))
                    .bg(mix(p.accent, CLEAR, 0.22))
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(p.accent_lt)
                    .child(SharedString::from(set.to_string()))
            }))
            .into_any_element()
    }

    /// The repos under Prompts in the sidebar, each with its briefs when unfolded.
    fn prompt_tree(&self, config: &Config, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let on_prompts = config.section == PROMPTS;
        let briefs = config.briefs.len() as f32;
        let briefs_h = briefs * BRIEF_H + (briefs + 1.) * FOLD_GAP;
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut tall = 0.;
        for repo in config.repos() {
            let here = on_prompts && repo.eq_ignore_ascii_case(&config.repo);
            let open = config.unfolded.contains(&repo);
            let fold = config.folding(&repo);
            let count = config.prompts_of(&repo).map_or(0, |set| set.len());
            let label = if repo == EVERY { "every repo".to_string() } else { repo.clone() };
            let (id, to) = (format!("prompt-repo-{repo}"), repo.clone());
            let lit = here && config.brief.is_none();
            rows.push(
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(REPO_H))
                    .ml(px(6.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(if lit { mix(p.accent, CLEAR, 0.16) } else { CLEAR })
                    .text_size(px(12.))
                    .text_color(if here { p.accent_lt } else { p.ink_dim })
                    .cursor_pointer()
                    .hover(|row| row.bg(mix(p.accent, CLEAR, 0.1)).text_color(p.ink))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.show_repo(&to, cx);
                    }))
                    .child(chevron(open, fold))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(SharedString::from(label)))
                    .children((count > 0).then(|| {
                        div()
                            .px(px(5.))
                            .rounded(px(7.))
                            .bg(mix(p.accent, CLEAR, 0.18))
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(p.accent_lt)
                            .child(SharedString::from(count.to_string()))
                    }))
                    .into_any_element(),
            );
            tall += REPO_H + FOLD_GAP;
            // A fold that is shutting is drawn until it has shut.
            if !open && fold.is_none() {
                continue;
            }
            let list = config.briefs.iter().map(|brief| {
                let set = config.prompts_of(&repo).is_some_and(|entry| entry.contains_key(&brief.key));
                let gone = config.is_missing(&repo, &brief.key);
                let lit = here && config.brief.as_deref() == Some(brief.key.as_str());
                let id = format!("prompt-brief-{repo}-{}", brief.key);
                let (to, name) = (repo.clone(), brief.key.clone());
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(BRIEF_H))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(if lit { mix(p.accent, CLEAR, 0.16) } else { CLEAR })
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(if lit {
                        p.accent_lt
                    } else if set {
                        p.ink
                    } else {
                        p.ink_faint
                    })
                    .cursor_pointer()
                    .hover(|row| row.bg(mix(p.accent, CLEAR, 0.1)).text_color(p.ink))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.open_brief(&to, &name, cx);
                    }))
                    .child(div().flex_1().child(SharedString::from(brief.key.clone())))
                    .children(set.then(|| div().size(px(5.)).rounded_full().bg(if gone { p.bad } else { p.accent_lt })))
            });
            // A rule down the left ties the briefs to their repo.
            let list = div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(FOLD_GAP))
                .py(px(FOLD_GAP))
                .ml(px(20.))
                .pl(px(6.))
                .border_l_1()
                .border_color(p.line)
                .overflow_hidden()
                .children(list);
            rows.push(moving(list, fold, briefs_h));
            if open {
                tall += briefs_h + FOLD_GAP;
            }
        }
        let tree = div().flex().flex_col().flex_none().gap(px(FOLD_GAP)).overflow_hidden().children(rows);
        moving(tree, config.folding(""), tall)
    }

    /// The open brief in its editor, or each brief of the repo on show.
    fn prompt_pane(
        &self,
        config: &Config,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let repo = if config.repo == EVERY { "every repo".to_string() } else { config.repo.clone() };
        let open = config.brief.as_ref().and_then(|key| config.briefs.iter().find(|brief| brief.key == *key));
        let (Some(brief), Some((_, draft))) = (open, config.editing.as_ref()) else {
            let head = div()
                .pb(px(4.))
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(p.accent_lt)
                .child(SharedString::from(repo))
                .into_any_element();
            let briefs = config.briefs.iter().map(|brief| self.prompt_row(config, brief, cx));
            return std::iter::once(head).chain(briefs).collect();
        };

        let file = config.file_of(&config.repo, &brief.key);
        let gone = config.is_missing(&config.repo, &brief.key);
        let kept = match &file {
            Some(file) if gone => {
                format!("{} is missing", edit::prompt_file(file).display())
            }
            Some(file) => edit::prompt_file(file).display().to_string(),
            None => edit::prompt_file(&edit::prompt_home(&config.repo, &brief.key)).display().to_string(),
        };
        let unsaved = config.unsaved();
        let faint = |text: String| div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(text));
        let small = |id: &'static str, label: String| self.button(id, label).px(px(8.)).py(px(3.));
        let head = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(13.))
                            .text_color(p.accent_lt)
                            .child(SharedString::from(format!("{repo} \u{b7} {}", brief.key))),
                    )
                    .child(faint(brief.about.clone())),
            )
            .child(
                faint(kept)
                    .font_family(MONO)
                    .when(gone, |line| line.text_color(p.bad))
                    .debug_selector(|| "prompt-file".to_string()),
            );
        // The two boxes share what the window has left under its own header and this one.
        let room = (f32::from(viewport.height) * 0.86 - 190.).max(200.);
        let label = |text: &'static str| div().text_size(px(11.)).text_color(p.ink_dim).child(text);
        let every = config.repo == EVERY;
        let sent = (!config.base.is_empty()).then(|| {
            let toggle = self
                .button("prompt-sent-toggle", if config.sent_shown { "hide" } else { "show" })
                .px(px(6.))
                .py(px(1.))
                .on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(config) = view.configuring.as_mut() {
                        config.sent_shown = !config.sent_shown;
                    }
                    cx.notify();
                }));
            let head =
                div().flex().items_center().gap(px(8.)).child(label("the brief")).child(div().flex_1()).child(toggle);
            let text = config.sent_shown.then(|| {
                div()
                    .id("prompt-sent")
                    .debug_selector(|| "prompt-sent".to_string())
                    .h(px((room - 76.) * 0.4))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.line)
                    .bg(gpui::Rgba { a: 0.22, ..BLACK })
                    .font_family(MONO)
                    .text_size(px(11.5))
                    .text_color(p.ink_dim)
                    .when(config.replace, |text| text.opacity(0.45))
                    .overflow_y_scrollbar()
                    .child(SharedString::from(config.base.clone()))
            });
            div().flex().flex_col().gap(px(4.)).child(head).children(text)
        });
        let tall = match (&sent, config.sent_shown) {
            (Some(_), true) => (room - 76.) * 0.6,
            (Some(_), false) => room - 76.,
            (None, _) => room - 48.,
        };
        // One of the two is lit. A press on the other changes how the entry is used.
        let mode = |id: &'static str, text: &'static str, replace: bool| {
            let on = config.replace == replace;
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .px(px(8.))
                .py(px(1.))
                .rounded(px(5.))
                .border_1()
                .border_color(if on { mix(p.accent, CLEAR, 0.55) } else { p.line })
                .bg(if on { mix(p.accent, CLEAR, 0.18) } else { CLEAR })
                .text_size(px(11.))
                .text_color(if on { p.accent_lt } else { p.ink_dim })
                .cursor_pointer()
                .hover(|chip| chip.border_color(p.accent))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.set_replace(replace, cx);
                }))
                .child(text)
        };
        let yours = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(label(match (every, brief.template.is_empty()) {
                (true, false) => "template",
                _ => "your instructions",
            }))
            .child(div().flex_1())
            .children((!every).then(|| mode("prompt-extend", "extend", false)))
            .children((!every).then(|| mode("prompt-replace", "replace", true)));
        let fields: Vec<String> = brief.fields.iter().map(|name| format!("{{{{{name}}}}}")).collect();
        let fields = (!fields.is_empty()).then(|| {
            faint(format!("fields: {}", fields.join("  ")))
                .font_family(MONO)
                .debug_selector(|| "prompt-fields".to_string())
        });
        let editor = div()
            .debug_selector(|| "prompt-input".to_string())
            .h(px(tall))
            .rounded(px(6.))
            .overflow_hidden()
            .children(draft.lines("prompt"));
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                small("prompt-save", crate::keys::shown("save  \u{2318}S"))
                    .when(!unsaved, |b| b.opacity(0.5))
                    .on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        view.save_config(cx);
                    })),
            )
            .children(unsaved.then(|| {
                small("prompt-revert", "revert".into()).on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    view.revert_prompt(cx);
                }))
            }))
            .children(file.is_some().then(|| {
                let clear = brief.key.clone();
                small("prompt-clear", if every && !brief.template.is_empty() { "reset".into() } else { "clear".into() })
                    .tooltip(crate::overlay::tip("remove this entry from the settings"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.write_prompt(clear.clone(), None, cx);
                    }))
            }))
            .child(div().flex_1())
            .children(unsaved.then(|| faint("unsaved".to_string())));
        let mut pane = vec![head.into_any_element()];
        pane.extend(sent.map(IntoElement::into_any_element));
        pane.extend([yours.into_any_element(), editor.into_any_element()]);
        pane.extend(fields.map(IntoElement::into_any_element));
        pane.push(buttons.into_any_element());
        pane
    }

    /// One brief of the repo on show, with the start of its instructions. A press opens it.
    fn prompt_row(&self, config: &Config, brief: &Brief, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let set = config.prompts_of(&config.repo).and_then(|entry| entry.get(&brief.key));
        let (repo, name) = (config.repo.clone(), brief.key.clone());
        let value = set.map(|entry| {
            let file = entry.get("file").and_then(|file| file.as_str()).unwrap_or("?");
            if config.is_missing(&config.repo, &brief.key) {
                div().text_color(p.bad).child(SharedString::from(format!("{file} is missing")))
            } else {
                let used = if config.replaces(&config.repo, &brief.key) { " \u{b7} replaces the brief" } else { "" };
                div().text_color(p.ink_dim).child(SharedString::from(format!("{file}{used}")))
            }
        });
        let id = format!("prompt-{}", brief.key);
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(7.))
            .border_1()
            .border_color(if set.is_some() { mix(p.accent, CLEAR, 0.35) } else { CLEAR })
            .cursor_pointer()
            .hover(|row| row.bg(mix(p.accent, CLEAR, 0.08)))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.open_brief(&repo, &name, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(110.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .child(SharedString::from(brief.key.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .text_color(p.ink_faint)
                            .child(SharedString::from(brief.about.clone())),
                    )
                    .children(set.is_some().then(|| {
                        let clear = brief.key.clone();
                        self.button(SharedString::from(format!("prompt-clear-{}", brief.key)), "clear")
                            .px(px(6.))
                            .py(px(2.))
                            .tooltip(crate::overlay::tip("remove these instructions from the settings"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.write_prompt(clear.clone(), None, cx);
                            }))
                    })),
            )
            .children(value.map(|value| value.font_family(MONO).text_size(px(12.))))
            .into_any_element()
    }

    fn config_row(&self, config: &Config, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let editing = config.editing.as_ref().filter(|(key, _)| *key == row.key);
        let value = match (editing, &row.value) {
            (Some((_, draft)), _) => div()
                .debug_selector(|| "config-input".to_string())
                .px(px(6.))
                .py(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(p.accent)
                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                .flex()
                .flex_col()
                .children(draft.lines("config")),
            (None, _) if let Some(on) = switched(row) => {
                let key = row.key.clone();
                self.switch(format!("config-switch-{key}"), on, None, None, cx, move |view, cx| {
                    view.edit_config(&key, cx)
                })
            }
            (None, None) => div().text_color(p.ink_faint).child("unset"),
            (None, Some(_)) => div()
                .text_color(if row.from == "fallback" { p.ink_dim } else { p.accent_lt })
                .overflow_hidden()
                .line_clamp(2)
                .child(SharedString::from(match &row.value {
                    Some(serde_json::Value::Array(list)) if list.is_empty() => "none".to_string(),
                    _ => from_home(&row.text()),
                })),
        };
        // Where the value comes from, when that is not the file.
        let source = match (row.from.as_str(), &row.env) {
            ("env", Some(env)) => Some(format!("from {env}")),
            _ => None,
        };
        let (key, reset) = (row.key.clone(), row.key.clone());
        let name = format!("config-row-{}", row.key);
        div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name)
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|row| row.bg(mix(p.accent, CLEAR, 0.1)))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.edit_config(&key, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(div().flex_none().w(px(170.)).text_color(p.ink).child(SharedString::from(row.key.clone())))
                    .child(value.flex_1().min_w(px(0.)))
                    .children(source.map(|source| {
                        div().flex_none().text_size(px(10.)).text_color(p.ink_faint).child(SharedString::from(source))
                    }))
                    .children((row.from == "config").then(|| {
                        self.button(SharedString::from(format!("config-reset-{}", row.key)), "reset")
                            .px(px(6.))
                            .py(px(2.))
                            .tooltip(crate::overlay::tip("back to the default"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.write_config(reset.clone(), None, cx);
                            }))
                    })),
            )
            // The command line says which words a setting takes. A switch shows them.
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(p.ink_faint)
                    .child(SharedString::from(row.about.trim_end_matches(": on or off").to_string())),
            )
            .into_any_element()
    }
}

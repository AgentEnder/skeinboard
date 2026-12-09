//! The settings in `config.json`, shown and edited in the board. Reads and
//! writes go through `skbd config`, which owns the file and checks each value.

use anyhow::{Context as _, Result};
use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use serde::Deserialize;
use skbd_ops::edit::{self, PromptChange};
use skbd_ops::view;

use crate::card::MONO;
use crate::draft::Draft;
use crate::textbox::{self, Typed};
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
}

/// A brief an agent is sent, which a repo can add its own instructions to.
#[derive(Debug, Clone, Deserialize)]
pub struct Brief {
    pub key: String,
    /// When it is sent.
    pub about: String,
}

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

/// The repo name that stands for every repo.
const EVERY: &str = "*";

/// A section's title and what it holds.
fn section(name: &str) -> (&'static str, &'static str) {
    match name {
        "sweeps" => ("Sweeps", "What a sweep of GitHub and Linear covers, and how often it runs."),
        "repos" => ("Repos", "Where repos are checked out and where worktrees are made."),
        "agents" => ("Agents", "Which agent does the work, where its tab opens and how far it goes alone."),
        "board" => ("Board", "Where the board keeps its own files."),
        PROMPTS => {
            ("Prompts", "Your own instructions, added to the briefs agents are sent. They never replace a brief.")
        }
        _ => ("Other", ""),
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
    /// Repos the board holds work for, which are the ones worth offering.
    pub known: Vec<String>,
    /// The setting being typed into, and what has been typed. A brief's
    /// instructions are held as `prompt:<brief>`.
    pub editing: Option<(String, Draft)>,
    /// Why the last save was refused.
    pub error: Option<String>,
    /// Each repo's checkout. `None` until the machine has been looked over.
    pub checkouts: Option<Vec<Repo>>,
}

impl Config {
    fn take(&mut self, listing: Listing) {
        self.file = listing.file;
        self.rows = listing.settings;
        self.briefs = listing.briefs;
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

fn listing() -> Result<Listing> {
    let settings = serde_json::to_value(cli::guarded(|| Ok(view::settings()?))?)?;
    serde_json::from_value(settings).context("the settings are not what the app reads")
}

/// Each repo's checkout: the ones named, the ones `also` asks about, and the ones found here.
fn checkouts(also: &[String]) -> Result<Vec<Repo>> {
    let rows = serde_json::to_value(cli::guarded(|| Ok(view::checkouts(also)?))?)?;
    serde_json::from_value(rows).context("the checkouts are not what the app reads")
}

/// One change to the settings file.
enum Write {
    Checkout { slug: String, dir: String },
    Forget { slug: String },
    Base { slug: String, base: Option<String> },
    Prompt { repo: String, brief: String, text: Option<String> },
    Setting { key: String, value: Option<String> },
}

impl Write {
    fn run(self) -> skbd_ops::Result<()> {
        match self {
            Write::Prompt { repo, brief, text } => {
                let change = text.map_or(PromptChange::Clear, PromptChange::Text);
                edit::set_prompt(&repo, &brief, Some(&change)).map(drop)
            }
            Write::Setting { key, value: Some(text) } => view::set_setting(&key, &text).map(drop),
            Write::Setting { key, value: None } => view::unset_setting(&key).map(drop),
            Write::Checkout { slug, dir } => view::set_checkout(&slug, &dir).map(drop),
            Write::Forget { slug } => view::forget_checkout(&slug),
            Write::Base { slug, base } => view::set_base(&slug, base.as_deref()).map(drop),
        }
    }
}

impl BoardView {
    pub fn open_config(&mut self, cx: &mut Context<Self>) {
        match listing() {
            Ok(listing) => {
                let mut known: Vec<String> = crate::model::COLUMNS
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
                    known,
                    editing: None,
                    error: None,
                    checkouts: None,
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
        let Some((key, draft)) = config.editing.as_mut() else {
            if event.keystroke.key == "escape" {
                self.configuring = None;
            }
            return cx.notify();
        };
        // A setting is one line, so a bare enter saves it. Instructions run to many.
        if event.keystroke.key == "enter" && !key.starts_with("prompt:") {
            return self.save_config(cx);
        }
        match textbox::key(draft, event, cx) {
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
        if row.kind.as_deref() == Some("boolean") {
            let flipped = if row.value == Some(serde_json::Value::Bool(true)) { "false" } else { "true" };
            return self.write_config(key.to_string(), Some(flipped.to_string()), cx);
        }
        config.editing = Some((key.to_string(), Draft::plain(&row.text())));
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Show another section, dropping whatever was half typed in this one.
    fn show_section(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        config.section = name.to_string();
        config.editing = None;
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    fn show_repo(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        config.repo = repo.to_string();
        config.editing = None;
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Open a brief's instructions for typing. One kept in a file is edited there.
    fn edit_prompt(&mut self, brief: &str, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_mut() else { return };
        let key = format!("prompt:{brief}");
        if config.editing.as_ref().is_some_and(|(editing, _)| *editing == key) {
            return;
        }
        let text = match config.prompts_of(&config.repo).and_then(|set| set.get(brief)) {
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(_) => return,
            None => String::new(),
        };
        config.editing = Some((key, Draft::plain(&text)));
        config.error = None;
        self.audio.play("press");
        cx.notify();
    }

    /// Nothing typed takes the setting out of the file.
    fn save_config(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.configuring.as_ref() else { return };
        let Some((key, draft)) = config.editing.as_ref() else { return };
        let text = draft.text().trim().to_string();
        let text = Some(text).filter(|text| !text.is_empty());
        if let Some(slug) = key.strip_prefix("base:") {
            let (slug, what) = (slug.to_string(), format!("the ref {slug} is cut from"));
            return self.write_settings(what, Write::Base { slug, base: text }, cx);
        }
        match key.strip_prefix("prompt:") {
            Some(brief) => self.write_prompt(brief.to_string(), text, cx),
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
        config.editing = Some((key, Draft::plain(&pinned.unwrap_or_default())));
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
        let Some(repo) = self.configuring.as_ref().map(|config| config.repo.clone()) else { return };
        let what = format!("the {brief} instructions for {repo}");
        self.write_settings(what, Write::Prompt { repo, brief, text }, cx);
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
                        config.editing = None;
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

    pub fn config_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let config = self.configuring.as_ref()?;
        let p = self.palette;
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.configuring = None;
            cx.notify();
        };
        let (title, about) = section(&config.section);
        let pane: Vec<AnyElement> = if config.section == PROMPTS {
            self.prompt_pane(config, cx)
        } else {
            let listed = |row: &&Row| row.group == config.section && ![PROMPTS, CHECKOUTS].contains(&row.key.as_str());
            let mut pane: Vec<AnyElement> =
                config.rows.iter().filter(listed).map(|row| self.config_row(config, row, cx)).collect();
            if config.section == "repos" {
                pane.extend(self.checkouts_pane(config, cx));
            }
            pane
        };
        let tabs: Vec<AnyElement> = config.sections.iter().map(|name| self.config_tab(config, name, cx)).collect();
        let hint = if config.section == PROMPTS {
            "Press a brief to write its instructions. \u{2318}\u{21a9} saves, and saving nothing clears it."
        } else {
            "Press a setting to change it. Enter saves, and an empty value takes it out of the file. \
             The store and the sweep timer are read when the board opens."
        };
        Some(
            div()
                .id("config-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_click(cx.listener(move |view, _, _, cx| close(view, cx)))
                .child(
                    div()
                        .id("config-box")
                        .flex()
                        .flex_col()
                        .w(px(980.))
                        .max_w(gpui::relative(0.94))
                        .h(gpui::relative(0.86))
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
                                        .child(SharedString::from(config.file.clone())),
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
                                        .flex_none()
                                        .w(px(176.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .px(px(10.))
                                        .py(px(14.))
                                        .border_r_1()
                                        .border_color(p.line)
                                        .bg(gpui::Rgba { a: 0.18, ..BLACK })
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
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.))
                                                .child(div().text_size(px(16.)).text_color(p.ink).child(title))
                                                .child(div().text_size(px(12.)).text_color(p.ink_dim).child(about)),
                                        )
                                        .child(
                                            div()
                                                .id("config-rows")
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .min_h(px(0.))
                                                .gap(px(4.))
                                                .overflow_y_scroll()
                                                .children(pane),
                                        )
                                        .children(config.error.as_ref().map(|error| {
                                            div()
                                                .text_size(px(12.))
                                                .text_color(p.bad)
                                                .child(SharedString::from(error.clone()))
                                        }))
                                        .child(div().text_size(px(11.)).text_color(p.ink_faint).child(hint)),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Each repo with its checkout, the ref it is cut from and the other checkouts found for it.
    fn checkouts_pane(&self, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let home = skbd_config::config::home_dir();
        let short = |path: &str| crate::checkout::tilde(std::path::Path::new(path), &home);
        let head = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .pt(px(14.))
            .child(div().text_size(px(14.)).text_color(p.ink).child("Checkouts"))
            .child(div().text_size(px(12.)).text_color(p.ink_dim).child(
                "Each repo's main checkout, which worktrees are made from. Checkouts on this machine are found by their remotes.",
            ))
            .into_any_element();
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
                    div().text_color(p.bad).child(SharedString::from(format!("{}  (no checkout there)", short(path))))
                }
                (Some(path), "checkouts") => div().text_color(p.accent_lt).child(SharedString::from(short(path))),
                (Some(path), _) => {
                    div().text_color(p.ink_dim).child(SharedString::from(format!("{}  (under reposDir)", short(path))))
                }
                (None, _) => div().text_color(p.ink_faint).child("not chosen"),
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
                    .tooltip(crate::overlay::tip("take this repo out of checkouts, with the ref it pins", &p))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.write_checkout(&slug, None, cx);
                    }))
            });
            let editing = config.editing.as_ref().filter(|(key, _)| key.strip_prefix("base:") == Some(slug.as_str()));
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
                    .children(self.textbox(
                        "checkout-base",
                        draft,
                        |view| view.configuring.as_mut().and_then(|c| c.editing.as_mut()).map(|(_, draft)| draft),
                        cx,
                    )),
                (None, Some(pinned), _) => {
                    div().text_color(p.accent_lt).child(SharedString::from(format!("{pinned}  (pinned)")))
                }
                (None, None, Some(detected)) => {
                    div().text_color(p.ink_dim).child(SharedString::from(format!("{detected}  (detected)")))
                }
                (None, None, None) => div().text_color(p.ink_faint).child("detected when work starts"),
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
                    .child(div().flex_none().w(px(170.)).text_color(p.ink_faint).child("  new work is cut from"))
                    .child(base)
            };
            let others = repo.found.iter().enumerate().map(|(at, other)| {
                let (slug, dir) = (slug.clone(), other.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_none().w(px(170.)).text_color(p.ink_faint).child("  also found at"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(p.ink_dim)
                            .child(SharedString::from(short(other))),
                    )
                    .child(small(self, format!("checkout-use-{}-{at}", repo.slug), "make main").on_click(cx.listener(
                        move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.write_checkout(&slug, Some(&dir), cx);
                        },
                    )))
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
                        .child(choose)
                        .children(forget),
                )
                .child(base)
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
            config.rows.iter().filter(|row| row.group == name && row.from == "config" && row.key != CHECKOUTS).count()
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
            .child(div().flex_1().child(section(name).0))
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

    /// The repos to pick from, then each brief with what this repo adds to it.
    fn prompt_pane(&self, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let repos = config.repos().into_iter().map(|repo| {
            let on = repo.eq_ignore_ascii_case(&config.repo);
            let count = config.prompts_of(&repo).map_or(0, |set| set.len());
            let label = if repo == EVERY { "every repo".to_string() } else { repo.clone() };
            let id = format!("prompt-repo-{repo}");
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(12.))
                .border_1()
                .border_color(if on { p.accent } else { p.line })
                .bg(if on { mix(p.accent, CLEAR, 0.18) } else { CLEAR })
                .font_family(MONO)
                .text_size(px(11.))
                .text_color(if on { p.accent_lt } else { p.ink_dim })
                .cursor_pointer()
                .hover(|chip| chip.border_color(p.accent))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.show_repo(&repo, cx);
                }))
                .child(SharedString::from(label))
                .children(
                    (count > 0).then(|| div().text_color(p.accent_lt).child(SharedString::from(count.to_string()))),
                )
        });
        let picker = div().flex().flex_wrap().gap(px(6.)).pb(px(6.)).children(repos).into_any_element();
        let briefs = config.briefs.iter().map(|brief| self.prompt_row(config, brief, cx));
        std::iter::once(picker).chain(briefs).collect()
    }

    fn prompt_row(&self, config: &Config, brief: &Brief, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let set = config.prompts_of(&config.repo).and_then(|entry| entry.get(&brief.key));
        let key = format!("prompt:{}", brief.key);
        let editing = config.editing.as_ref().filter(|(editing, _)| *editing == key);
        let (name, clear) = (brief.key.clone(), brief.key.clone());
        let value = match (editing, set) {
            (Some((_, draft)), _) => div()
                .debug_selector(|| "prompt-input".to_string())
                .min_h(px(84.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(p.accent)
                .bg(gpui::Rgba { a: 0.35, ..BLACK })
                .flex()
                .flex_col()
                .text_color(p.ink)
                .children(self.textbox(
                    "prompt",
                    draft,
                    |view| view.configuring.as_mut().and_then(|c| c.editing.as_mut()).map(|(_, draft)| draft),
                    cx,
                )),
            (None, Some(serde_json::Value::String(text))) => {
                div().text_color(p.accent_lt).overflow_hidden().line_clamp(4).child(SharedString::from(text.clone()))
            }
            (None, Some(other)) => {
                let file = other.get("file").and_then(|file| file.as_str()).unwrap_or("?");
                div().text_color(p.ink_dim).child(SharedString::from(format!("read from {file}, so edit it there")))
            }
            (None, None) => div().text_color(p.ink_faint).child("(nothing added)"),
        };
        // What every repo is told reaches this one too.
        let inherited = config.repo != EVERY
            && config.prompts_of(EVERY).is_some_and(|all| all.contains_key(&brief.key) || all.contains_key("all"));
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
            .border_color(if set.is_some() || editing.is_some() { mix(p.accent, CLEAR, 0.35) } else { CLEAR })
            .cursor_pointer()
            .hover(|row| row.bg(mix(p.accent, CLEAR, 0.08)))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.edit_prompt(&name, cx);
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
                    .children(editing.is_some().then(|| {
                        self.button(SharedString::from(format!("prompt-save-{}", brief.key)), "save  \u{2318}\u{21a9}")
                            .px(px(6.))
                            .py(px(2.))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.save_config(cx);
                            }))
                    }))
                    .children((set.is_some() && editing.is_none()).then(|| {
                        self.button(SharedString::from(format!("prompt-clear-{}", brief.key)), "clear")
                            .px(px(6.))
                            .py(px(2.))
                            .tooltip(crate::overlay::tip("take these instructions out of the file", &p))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.write_prompt(clear.clone(), None, cx);
                            }))
                    })),
            )
            .child(value.font_family(MONO).text_size(px(12.)))
            .children(inherited.then(|| {
                div().text_size(px(10.)).text_color(p.ink_faint).child("also gets what is set for every repo")
            }))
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
                .children(self.textbox(
                    "config",
                    draft,
                    |view| view.configuring.as_mut().and_then(|c| c.editing.as_mut()).map(|(_, draft)| draft),
                    cx,
                )),
            (None, None) => div().text_color(p.ink_faint).child("(unset)"),
            (None, Some(_)) => div()
                .text_color(if row.from == "fallback" { p.ink_dim } else { p.accent_lt })
                .overflow_hidden()
                .line_clamp(2)
                .child(SharedString::from(row.text())),
        };
        // Where the value comes from, when that is not the file.
        let source = match (row.from.as_str(), &row.env) {
            ("env", Some(env)) => Some(format!("from {env}, which overrides the file")),
            ("fallback", _) => Some("default".to_string()),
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
                            .tooltip(crate::overlay::tip("take this setting out of the file", &p))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.write_config(reset.clone(), None, cx);
                            }))
                    })),
            )
            .child(div().text_size(px(11.)).text_color(p.ink_faint).child(SharedString::from(row.about.clone())))
            .into_any_element()
    }
}

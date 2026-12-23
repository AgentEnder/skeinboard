//! Naming the checkout of a repo that has none on record: a path box that
//! lists directories as they are typed, with checkouts of the repo first.

use std::path::{Path, PathBuf};

use gpui::assets::IconName;
use gpui::{AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px};
use skbd_config::config;
use skbd_worktrees::find::{self, Candidate, Kind};
use skbd_worktrees::worktrees::Repos;

use crate::card::MONO;
use crate::theme::{BLACK, CLEAR, mix};
use crate::{BoardView, cli};

/// How many rows are on screen at once.
const SHOWN: usize = 12;

/// The open checkout picker.
pub struct Picker {
    /// The failure this answers, which is forgotten once a checkout is named.
    /// The settings window opens a picker that answers none.
    pub failure: Option<String>,
    pub slug: String,
    /// The path as typed, with `~` for the home folder.
    pub text: String,
    home: PathBuf,
    /// Checkouts of the repo found in the usual places before anything was typed.
    found: Vec<Candidate>,
    /// What the list shows: `found` until something is typed, then what the path offers.
    rows: Vec<Candidate>,
    /// The row the keys act on.
    pub at: usize,
    pub busy: bool,
    pub error: Option<String>,
}

/// A path with the home folder written as `~`, and `/` between its names on every system.
pub(crate) fn tilde(path: &Path, home: &Path) -> String {
    let written = match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    };
    written.replace(std::path::MAIN_SEPARATOR, "/")
}

impl Picker {
    /// A picker for `slug` that has looked in `roots`. It opens on the first
    /// root, so there is a listing to walk even when nothing was found.
    pub fn new(failure: Option<&str>, slug: &str, home: PathBuf, roots: &[PathBuf]) -> Self {
        let found = find::suggest(slug, roots);
        let text = roots.first().map(|root| format!("{}/", tilde(root, &home))).unwrap_or_else(|| "~/".to_string());
        let mut picker = Picker {
            failure: failure.map(str::to_string),
            slug: slug.to_string(),
            text,
            home,
            found,
            rows: Vec::new(),
            at: 0,
            busy: false,
            error: None,
        };
        picker.list(true);
        picker
    }

    /// Read the list again for the text as it stands. `fresh` is before
    /// anything was typed, when what was found elsewhere leads the list.
    fn list(&mut self, fresh: bool) {
        let said = find::complete(&self.text, &self.slug, &self.home);
        let mut rows: Vec<Candidate> = if fresh { self.found.clone() } else { said.here.into_iter().collect() };
        rows.extend(
            said.candidates.into_iter().filter(|c| !rows.iter().any(|row| row.path == c.path)).collect::<Vec<_>>(),
        );
        self.rows = rows;
        self.at = 0;
        self.error = None;
    }

    fn edited(&mut self) {
        self.list(false);
    }

    /// Put a row's path in the box and list what is inside it.
    fn step_into(&mut self, path: &Path) {
        self.text = format!("{}/", tilde(path, &self.home));
        self.edited();
    }

    /// Drop the last name of the path, back to the separator before it.
    fn delete_name(&mut self) {
        let kept = self.text.trim_end_matches(std::path::is_separator);
        self.text = kept.rfind(std::path::is_separator).map(|slash| kept[..=slash].to_string()).unwrap_or_default();
        self.edited();
    }

    fn selected(&self) -> Option<&Candidate> {
        self.rows.get(self.at)
    }

    /// The rows on screen and the index of the first, kept around the selection.
    fn window(&self) -> (usize, &[Candidate]) {
        let first = (self.at + 1).saturating_sub(SHOWN);
        (first, &self.rows[first..self.rows.len().min(first + SHOWN)])
    }
}

/// What a key asks of the picker beyond editing its text.
enum Asked {
    Nothing,
    Close,
    Take(PathBuf),
}

fn key(picker: &mut Picker, event: &gpui::KeyDownEvent, cx: &mut gpui::App) -> Asked {
    let stroke = &event.keystroke;
    let mods = stroke.modifiers;
    let last = picker.rows.len().saturating_sub(1);
    match stroke.key.as_str() {
        "escape" => return Asked::Close,
        "down" => picker.at = (picker.at + 1).min(last),
        "up" => picker.at = picker.at.saturating_sub(1),
        "n" if mods.control => picker.at = (picker.at + 1).min(last),
        "p" if mods.control => picker.at = picker.at.saturating_sub(1),
        // Enter takes a checkout and walks into anything else. Tab always walks in.
        "enter" | "tab" | "right" => {
            let Some(row) = picker.selected().cloned() else { return Asked::Nothing };
            if stroke.key == "enter" && row.is_checkout() {
                return Asked::Take(row.path);
            }
            picker.step_into(&row.path);
        }
        "backspace" if crate::keys::held(&mods) || mods.alt => picker.delete_name(),
        "backspace" => {
            picker.text.pop();
            picker.edited();
        }
        "v" if crate::keys::held(&mods) => {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                picker.text = pasted.trim().to_string();
                picker.edited();
            }
        }
        _ if crate::keys::types(&mods) => {
            if let Some(typed) = &stroke.key_char {
                picker.text.push_str(typed);
                picker.edited();
            }
        }
        _ => {}
    }
    Asked::Nothing
}

impl BoardView {
    /// Open the picker for a repo that a failed action could not find.
    pub fn open_checkout_picker(&mut self, failure: Option<&str>, slug: &str, cx: &mut Context<Self>) {
        let home = config::home_dir();
        let named: Vec<PathBuf> = Repos::from_config().checkouts.into_values().map(|named| named.path).collect();
        let roots = find::roots(config::path("reposDir").as_deref(), &named, &home);
        self.choosing = Some(Picker::new(failure, slug, home, &roots));
        self.audio.play("press");
        cx.notify();
    }

    pub fn checkout_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(picker) = self.choosing.as_mut().filter(|picker| !picker.busy) else { return };
        match key(picker, event, cx) {
            Asked::Nothing => {}
            Asked::Close => self.choosing = None,
            Asked::Take(dir) => return self.take_checkout(dir, cx),
        }
        cx.notify();
    }

    /// Record `dir` as the repo's checkout and forget the failure that asked for one.
    fn take_checkout(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let Some(picker) = self.choosing.as_mut().filter(|picker| !picker.busy) else { return };
        picker.busy = true;
        picker.error = None;
        let (slug, failure) = (picker.slug.clone(), picker.failure.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (repo, at) = (slug.clone(), dir.clone());
            let outcome = cx.background_executor().spawn(async move { cli::name_checkout(&repo, &at) }).await;
            this.update(cx, |view, cx| {
                match outcome {
                    Ok(()) => {
                        cli::log("action", &format!("named {} as the checkout of {slug}", dir.display()));
                        view.audio.play("act");
                        view.choosing = None;
                        if let Some(failure) = &failure {
                            view.failed.remove(failure);
                            view.say(format!("{slug} is checked out at {}; run the action again", dir.display()), cx);
                        }
                        view.remeasure = true;
                        view.refresh_config(cx);
                    }
                    Err(err) => {
                        view.audio.play("error");
                        if let Some(picker) = view.choosing.as_mut() {
                            picker.busy = false;
                            picker.error = Some(err.text);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn checkout_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.choosing.as_ref()?;
        let p = self.palette;
        let (first, shown) = picker.window();
        let rows = shown.iter().enumerate().map(|(n, row)| {
            let at = first + n;
            let on = at == picker.at;
            let path = row.path.clone();
            let remote = row.remote.clone().unwrap_or_default();
            let (mark, tone, note) = match row.kind {
                Kind::Match => (IconName::FolderGit2, p.accent_lt, remote),
                Kind::Namesake if remote.is_empty() => {
                    (IconName::FolderGit2, p.ink, "same name, no remote".to_string())
                }
                Kind::Namesake => (IconName::FolderGit2, p.ink, format!("same name, remote is {remote}")),
                Kind::Checkout => (IconName::FolderGit2, p.ink_dim, remote),
                Kind::Dir => (IconName::Folder, p.ink_dim, String::new()),
            };
            // A row found elsewhere shows where it is. One in the listed folder shows its name.
            let inside = picker.text.ends_with('/')
                && row.path.parent().is_some_and(|dir| tilde(dir, &picker.home) == picker.text.trim_end_matches('/'));
            let label =
                if inside || !picker.text.ends_with('/') { row.name.clone() } else { tilde(&row.path, &picker.home) };
            let label = if row.is_checkout() { label } else { format!("{label}/") };
            let id = format!("checkout-row-{at}");
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(if on { mix(p.accent, CLEAR, 0.18) } else { CLEAR })
                .cursor_pointer()
                .hover(|row| row.bg(mix(p.accent, CLEAR, 0.1)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    let Some(picker) = view.choosing.as_mut() else { return };
                    match picker.rows.get(at).cloned() {
                        Some(row) if row.is_checkout() => view.take_checkout(path.clone(), cx),
                        Some(row) => {
                            picker.step_into(&row.path);
                            cx.notify();
                        }
                        None => {}
                    }
                }))
                .child(div().flex_none().text_color(tone).child(crate::kit::sign(mark, 13.)))
                .child(div().flex_none().text_color(tone).child(SharedString::from(label)))
                .child(div().text_color(p.ink_faint).child(SharedString::from(note)))
        });
        let more = picker.rows.len().saturating_sub(first + shown.len());
        let hint = match picker.selected() {
            _ if picker.busy => Some("saving\u{2026}"),
            None => Some("no matching folder"),
            Some(_) => None,
        };
        let picked = picker.selected().filter(|_| !picker.busy);
        let take = picked.filter(|row| row.is_checkout()).map(|row| row.path.clone());
        // Enter takes a checkout, so opening one is left to tab.
        let open_key = if take.is_some() { "open  \u{21e5}" } else { "open  \u{21b5}" };
        let open = picked.map(|row| row.path.clone());
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            if !view.choosing.as_ref().is_some_and(|picker| picker.busy) {
                view.choosing = None;
            }
            cx.notify();
        };
        Some(
            div()
                .id("checkout-box")
                .debug_selector(|| "checkout-box".to_string())
                .flex()
                .flex_col()
                .gap(px(10.))
                .w(px(680.))
                .px(px(22.))
                .py(px(18.))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(crate::card::lettering(format!("checkout of {}", picker.slug), 13., &p))
                .child(
                    div()
                        .debug_selector(|| "checkout-input".to_string())
                        .flex()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(p.ink)
                        .child(SharedString::from(picker.text.clone()))
                        .child(div().w(px(7.)).h(px(15.)).bg(p.accent_lt)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_h(px(120.))
                        .font_family(MONO)
                        .text_size(px(12.))
                        .children(rows)
                        .children((more > 0).then(|| {
                            div()
                                .px(px(8.))
                                .text_color(p.ink_faint)
                                .child(SharedString::from(format!("\u{2026} {more} more")))
                        })),
                )
                .children(hint.map(|hint| div().text_size(px(11.)).text_color(p.ink_faint).child(hint)))
                .children(
                    picker.error.as_ref().map(|error| {
                        div().text_size(px(12.)).text_color(p.bad).child(SharedString::from(error.clone()))
                    }),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            self.button(
                                "checkout-up",
                                (IconName::FolderUp, crate::keys::shown("up  \u{2325}\u{232b}")),
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(picker) = view.choosing.as_mut().filter(|picker| !picker.busy) {
                                    picker.delete_name();
                                    cx.notify();
                                }
                            })),
                        )
                        .child(div().flex_1())
                        .child(
                            self.button("checkout-cancel", "cancel  esc")
                                .on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                        )
                        .children(open.map(|path| {
                            self.button("checkout-open", (IconName::FolderOpen, crate::keys::shown(open_key))).on_click(
                                cx.listener(move |view, _, _, cx| {
                                    if let Some(picker) = view.choosing.as_mut() {
                                        picker.step_into(&path);
                                        cx.notify();
                                    }
                                }),
                            )
                        }))
                        .children(take.map(|path| {
                            self.gold("checkout-use", "use  \u{21b5}")
                                .on_click(cx.listener(move |view, _, _, cx| view.take_checkout(path.clone(), cx)))
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout(dir: &Path, url: &str) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/config"), format!("[remote \"origin\"]\n\turl = {url}\n")).unwrap();
    }

    fn names(picker: &Picker) -> Vec<&str> {
        picker.rows.iter().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn the_picker_opens_on_what_it_found_and_walks_folders_as_they_are_typed() {
        let home = tempfile::tempdir().unwrap();
        let home = skbd_config::paths::real(home.path());
        checkout(&home.join("code/acme/platform"), "git@github.com:acme/platform.git");
        checkout(&home.join("repos/nx"), "git@github.com:nrwl/nx.git");
        std::fs::create_dir_all(home.join("repos/plans")).unwrap();
        let roots = [home.join("repos"), home.join("code")];

        // The checkout found elsewhere leads, ahead of the listing of the first root.
        let mut picker = Picker::new(Some("t-1"), "acme/platform", home.clone(), &roots);
        assert_eq!(picker.text, "~/repos/");
        assert_eq!(names(&picker), ["platform", "nx", "plans"]);
        assert_eq!(
            picker.selected().map(|row| (row.kind, row.path.clone())),
            Some((Kind::Match, home.join("code/acme/platform")))
        );

        // Typing narrows, and a trailing slash lists what is inside.
        picker.text = "~/repos/pl".into();
        picker.edited();
        assert_eq!(names(&picker), ["plans"]);
        picker.step_into(&home.join("code"));
        assert_eq!((picker.text.as_str(), names(&picker)), ("~/code/", vec!["acme"]));
        picker.step_into(&home.join("code/acme"));
        assert_eq!(picker.selected().map(|row| row.kind), Some(Kind::Match));

        // Deleting a name goes up a folder, and a path that is a checkout offers itself.
        picker.delete_name();
        assert_eq!(picker.text, "~/code/");
        picker.text = "~/repos/nx".into();
        picker.edited();
        assert_eq!(picker.selected().map(|row| row.path.clone()), Some(home.join("repos/nx")));
    }

    #[test]
    fn a_long_list_shows_the_rows_around_the_selection() {
        let home = tempfile::tempdir().unwrap();
        for n in 0..30 {
            std::fs::create_dir_all(home.path().join(format!("repos/d{n:02}"))).unwrap();
        }
        let mut picker = Picker::new(Some("t-1"), "o/r", home.path().to_path_buf(), &[home.path().join("repos")]);
        assert_eq!(picker.window().1.len(), SHOWN);
        picker.at = 20;
        let (first, shown) = picker.window();
        assert_eq!((first, shown.last().map(|row| row.name.as_str())), (9, Some("d20")));
    }
}

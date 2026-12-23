//! Adding a link to the open task from its details. When another task holds
//! what the link names, the two become one.

use gpui::assets::IconName;
use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, div, px};
use skbd_ops::link::{self, Linked as Added};

use crate::field::{self, Field, Typed};
use crate::kit::{marked, sign};
use crate::model::Task;
use crate::spotlight::Linked;
use crate::theme::{CLEAR, mix};
use crate::{BLACK, BoardView, MONO, cli};

/// The box a link is typed in, and the task it goes on.
pub struct Linking {
    task: String,
    pub draft: Field,
    links: skbd_ops::Links,
}

/// What adding the text would do.
#[derive(Debug, PartialEq)]
pub enum Would {
    Nothing,
    /// The task already holds it.
    Held,
    /// Keep a link no provider knows.
    Keep,
    Add(String),
    /// Merge with the task that holds it.
    Merge(String),
}

/// What adding `typed` to `task` would do, from what the board shows.
pub fn would(links: &skbd_ops::Links, typed: &str, task: &str, tasks: &[&Task]) -> Would {
    let typed = typed.trim();
    let Some(link) = Linked::of(links, typed, tasks) else {
        let web = typed.starts_with("https://") || typed.starts_with("http://");
        return if web && !typed.contains(char::is_whitespace) { Would::Keep } else { Would::Nothing };
    };
    if link.holders.iter().any(|t| t.id == task) {
        return Would::Held;
    }
    match link.holders.first() {
        Some(holder) => Would::Merge(holder.id.clone()),
        None => Would::Add(link.label),
    }
}

/// A link as its row shows it, without the scheme.
fn short(link: &str) -> &str {
    let bare = link.split_once("://").map_or(link, |(_, rest)| rest);
    bare.trim_start_matches("www.").trim_end_matches('/')
}

impl BoardView {
    pub fn open_linking(&mut self, id: &str, cx: &mut Context<Self>) {
        let draft = Field::line("").hint("https://");
        self.linking = Some(Linking { task: id.to_string(), draft, links: skbd_ops::Links::load() });
        self.refocus = true;
        self.audio.play("press");
        cx.notify();
    }

    /// Whether the box is showing, which is on the details tab of its task.
    pub fn linking_now(&self) -> bool {
        self.detail_tab.is_none() && self.linking.as_ref().is_some_and(|l| self.detail.as_deref() == Some(&l.task))
    }

    fn stop_linking(&mut self, cx: &mut Context<Self>) {
        self.linking = None;
        self.refocus = true;
        cx.notify();
    }

    pub fn linking_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        match field::key(event) {
            Typed::Cancel => self.stop_linking(cx),
            Typed::Submit => self.add_link(cx),
            Typed::Edited if event.keystroke.key == "enter" => self.add_link(cx),
            Typed::Edited => cx.notify(),
        }
    }

    fn would_link(&self) -> Would {
        let Some(linking) = &self.linking else { return Would::Nothing };
        let lanes = crate::model::OPEN.iter().chain(&["done"]);
        let tasks: Vec<&Task> = lanes.flat_map(|lane| self.board.lane(lane)).collect();
        would(&linking.links, linking.draft.text(), &linking.task, &tasks)
    }

    /// Add what the box holds. The box stays until that has worked, so a link
    /// that is refused can be put right.
    pub fn add_link(&mut self, cx: &mut Context<Self>) {
        let Some(linking) = &self.linking else { return };
        let (id, typed) = (linking.task.clone(), linking.draft.text().trim().to_string());
        if typed.is_empty() {
            return self.stop_linking(cx);
        }
        if self.doing.contains_key(&id) {
            return;
        }
        // A terminal that is still opening is on no record yet, so a merge would not see it.
        let holder = match self.would_link() {
            Would::Merge(holder) => Some(holder),
            _ => None,
        };
        if let Some(busy) =
            [Some(&id), holder.as_ref()].into_iter().flatten().find(|id| self.starting.contains_key(*id))
        {
            let why = format!("an agent is starting on {busy}. Add the link once it is up");
            return self.fail(&id, why, cx);
        }
        self.failed.remove(&id);
        self.doing.insert(id.clone(), "link".to_string());
        cx.notify();

        let token = self.linear_token.clone();
        let (task, link) = (id.clone(), typed);
        cx.spawn(async move |this, cx| {
            let job = async move { (cli::run(|ops| link::link(ops, &task, &link)), cli::board()) };
            let (added, loaded) = cx.background_executor().spawn(job).await;
            let read = this.update(cx, |view, cx| {
                view.doing.remove(&id);
                view.take(loaded, cx);
                let added = match added {
                    Ok(added) => added,
                    Err(failure) => {
                        view.fail(&id, failure, cx);
                        return None;
                    }
                };
                // Escape may have closed the box, and another task's may be open by now.
                if view.linking.as_ref().is_some_and(|linking| linking.task == id) {
                    view.stop_linking(cx);
                }
                view.linked(&added, cx);
                (!matches!(added, Added::Kept { .. })).then(|| added.id().to_string())
            });
            // A new ref is only a number until it is read.
            let Ok(Some(id)) = read else { return };
            let scan = async move {
                if let Err(err) = cli::scan(Some(&id), token.as_deref()) {
                    cli::log("action", &format!("{id} has a new link that could not be read yet: {err:#}"));
                }
            };
            cx.background_executor().spawn(scan).await;
            this.update(cx, |view, cx| view.reload(cx)).ok();
        })
        .detach();
    }

    /// Say what adding a link did. The details move to the task that stayed when theirs was closed.
    fn linked(&mut self, added: &Added, cx: &mut Context<Self>) {
        let said = match added {
            Added::Kept { .. } => "link added".to_string(),
            Added::Added { r#ref, .. } => {
                format!("added {}", r#ref.split_once(':').map_or(r#ref.as_str(), |(_, id)| id))
            }
            Added::Merged { id, closed, .. } => {
                if self.detail.as_deref() == Some(closed) {
                    self.selected = Some(id.clone());
                    self.open_detail(id, cx);
                }
                format!("merged {closed} into {id}")
            }
        };
        cli::log("action", &said);
        self.audio.play("act");
        self.say(said, cx);
    }

    /// The head of the linked section, with the button that opens the box.
    pub fn links_head(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let task = id.to_string();
        div()
            .mt(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child("linked")
            .child(
                div()
                    .id("detail-link-add")
                    .debug_selector(|| "detail-link-add".to_string())
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_color(p.ink_dim)
                    .hover(|add| add.text_color(p.ink).bg(mix(p.accent, CLEAR, 0.12)))
                    .tooltip(crate::overlay::tip("add a link"))
                    .child(sign(IconName::Plus, 12.))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.open_linking(&task, cx);
                    })),
            )
            .into_any_element()
    }

    /// The box, and beside it what the link typed so far would do.
    pub fn link_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let linking = self.linking.as_ref().filter(|_| self.linking_now())?;
        let p = self.palette;
        let would = match self.would_link() {
            Would::Nothing => None,
            Would::Held => Some(marked(IconName::Check, "already linked")),
            Would::Keep => Some(marked(IconName::Link, "link")),
            Would::Add(label) => Some(marked(IconName::Plus, label)),
            Would::Merge(holder) => Some(marked(IconName::GitMerge, format!("merges with {holder}"))),
        };
        let busy = self.doing.get(&linking.task).is_some_and(|doing| doing == "link");
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .font_family(MONO)
                .text_size(px(11.))
                .child(
                    div()
                        .debug_selector(|| "link-input".to_string())
                        .flex_1()
                        .min_w(px(0.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .children(linking.draft.lines("link-line")),
                )
                .children(
                    would.map(|would| {
                        would.debug_selector(|| "link-would".to_string()).flex_none().text_color(p.ink_dim)
                    }),
                )
                .child(
                    self.button_as(crate::Face::busy_if(busy), "link-go", "add  \u{21b5}")
                        .on_click(cx.listener(|view, _, _, cx| view.add_link(cx))),
                )
                .into_any_element(),
        )
    }

    /// The row of a link no provider knows.
    pub fn link_row(&self, id: &str, n: usize, link: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (task, url, gone) = (id.to_string(), link.to_string(), link.to_string());
        let group = SharedString::from(format!("detail-link-{n}"));
        div()
            .id(group.clone())
            .debug_selector(move || format!("detail-link-{n}"))
            .group(group.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(mix(p.ink, CLEAR, 0.05))
            .font_family(MONO)
            .text_size(px(11.))
            .cursor_pointer()
            .hover(|row| row.bg(mix(p.accent, CLEAR, 0.12)))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
            .child(div().flex_none().text_color(p.ink_faint).child(sign(IconName::Link, 13.)))
            .child(div().flex_1().min_w(px(0.)).truncate().text_color(p.ink).child(short(link).to_string()))
            .child(
                div()
                    .id(SharedString::from(format!("detail-link-remove-{n}")))
                    .debug_selector(move || format!("detail-link-remove-{n}"))
                    .flex_none()
                    .opacity(0.)
                    .group_hover(group, |remove| remove.opacity(1.))
                    .text_color(p.ink_dim)
                    .hover(|remove| remove.text_color(p.ink))
                    .tooltip(crate::overlay::tip("remove the link"))
                    .child(sign(IconName::X, 12.))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        let (task, link) = (task.clone(), gone.clone());
                        view.act("link removed", cx, move || cli::run(|ops| skbd_ops::edit::detach(ops, &task, &link)));
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ref;

    #[test]
    fn the_box_says_what_a_link_would_do() {
        let holding = |id: &str, label: &str| Task {
            id: id.into(),
            issues: vec![Ref { provider: "github".into(), label: label.into(), ..Ref::default() }],
            ..Task::default()
        };
        let (one, two) = (holding("t-1", "o/r#1"), holding("t-2", "o/r#2"));
        let links = skbd_ops::Links::load();
        let would = |typed: &str| would(&links, typed, "t-1", &[&one, &two]);
        assert_eq!(would("https://github.com/o/r/issues/1"), Would::Held);
        assert_eq!(would(" https://github.com/o/r/issues/2 "), Would::Merge("t-2".into()));
        assert_eq!(would("https://github.com/o/r/pull/3"), Would::Add("o/r#3".into()));
        assert_eq!(would("https://example.com/notes"), Would::Keep);
        assert_eq!(would("https://"), Would::Keep);
        assert_eq!(would("some words"), Would::Nothing);
    }

    #[test]
    fn a_link_is_shown_without_its_scheme() {
        assert_eq!(short("https://www.example.com/notes/"), "example.com/notes");
        assert_eq!(short("example.com"), "example.com");
    }
}

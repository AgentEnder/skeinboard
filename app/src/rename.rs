//! The box a task is renamed in.

use gpui::prelude::*;
use gpui::{AnyElement, Context, div, linear_color_stop, linear_gradient, px};
use skbd_ops::edit;

use crate::field::{self, Field, Typed};
use crate::{BLACK, BoardView, MONO, cli};

impl BoardView {
    pub fn open_rename(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(title) = self.shown_task(id).map(|t| t.title.clone()) else { return };
        self.renaming = Some((id.to_string(), Field::line(&title)));
        self.refocus = true;
        self.audio.play("press");
        cx.notify();
    }

    /// Whether the name is being edited in the header of the open details, in place of the box.
    pub fn renaming_inline(&self) -> bool {
        self.renaming.as_ref().is_some_and(|(id, _)| self.detail.as_deref() == Some(id))
    }

    /// The header's title while it is being edited.
    pub fn rename_inline(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (_, draft) = self.renaming.as_ref().filter(|_| self.renaming_inline())?;
        let p = self.palette;
        let hint = |text: &'static str| {
            div().flex_none().font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(text)
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .debug_selector(|| "rename-inline".to_string())
                        .flex_1()
                        .min_w(px(0.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .children(draft.lines("rename")),
                )
                .child(hint("\u{21b5} rename"))
                .child(hint("esc cancel").id("rename-inline-cancel").cursor_pointer().on_click(cx.listener(
                    |view, _, _, cx| {
                        view.renaming = None;
                        cx.notify();
                    },
                )))
                .into_any_element(),
        )
    }

    pub fn rename_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.renaming.is_none() {
            return;
        }
        match field::key(event) {
            Typed::Cancel => self.renaming = None,
            Typed::Submit => return self.start_rename(cx),
            Typed::Edited if event.keystroke.key == "enter" => return self.start_rename(cx),
            Typed::Edited => {}
        }
        cx.notify();
    }

    /// Name the task what the box holds. An empty box gives it back the title of its issue or PR.
    pub fn start_rename(&mut self, cx: &mut Context<Self>) {
        let Some((id, draft)) = self.renaming.take() else { return };
        let title = draft.text().to_string();
        self.act(format!("renamed {id}"), cx, move || cli::run(|ops| edit::rename(ops, &id, &title)));
    }

    pub fn rename_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, draft) = self.renaming.as_ref().filter(|_| !self.renaming_inline())?;
        let p = self.palette;
        let note = if draft.text().trim().is_empty() {
            "empty, it takes the title of its issue or PR again"
        } else {
            "a scan keeps the name you give it"
        };
        Some(
            div()
                .id("rename-box")
                .flex()
                .flex_col()
                .gap(px(12.))
                .w(px(560.))
                .px(px(22.))
                .py(px(18.))
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_dk)
                .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(crate::card::lettering(format!("rename {id}"), 13., &p))
                .child(
                    div()
                        .debug_selector(|| "rename-input".to_string())
                        .px(px(10.))
                        .py(px(8.))
                        .min_h(px(34.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(gpui::Rgba { a: 0.35, ..BLACK })
                        .font_family(MONO)
                        .text_size(px(12.))
                        .children(draft.lines("rename")),
                )
                .child(div().text_size(px(12.)).text_color(p.ink_faint).child(note))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(self.button("rename-cancel", "cancel  esc").on_click(cx.listener(|view, _, _, cx| {
                            view.renaming = None;
                            cx.notify();
                        })))
                        .child(
                            self.gold("rename-go", "rename  \u{21b5}")
                                .on_click(cx.listener(|view, _, _, cx| view.start_rename(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

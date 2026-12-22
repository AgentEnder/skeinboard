//! Opening a review pane from the board: one window for each task.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, WeakEntity, WindowBounds, WindowOptions, px, size,
};

use super::ReviewPane;
use crate::BoardView;

/// A review window that is open.
pub struct Open {
    window: AnyWindowHandle,
    pane: WeakEntity<ReviewPane>,
}

impl ReviewPane {
    /// Bring the board's window forward with the task's details open.
    pub(super) fn show_task(&self, cx: &mut Context<Self>) {
        let (board, task) = (self.board.clone(), self.task.clone());
        cx.defer(move |cx| {
            let window = board.update(cx, |view, cx| {
                view.open_detail(&task, cx);
                view.own_window
            });
            if let Ok(Some(window)) = window {
                window.update(cx, |_, window, _| window.activate_window()).ok();
            }
        });
    }
}

impl BoardView {
    /// Open the review pane of a task, at a comment's thread when one is named.
    /// A pane that is open already comes forward.
    pub fn open_pane(&mut self, id: &str, thread: Option<String>, cx: &mut Context<Self>) {
        let Some(card) = self.shown_task(id).cloned() else { return };
        if let Some(open) = self.panes.get(id) {
            let (window, pane) = (open.window, open.pane.clone());
            cx.defer(move |cx| {
                window.update(cx, |_, window, _| window.activate_window()).ok();
                if let Some(thread) = thread {
                    pane.update(cx, |pane, cx| pane.open_thread(&thread, cx)).ok();
                }
            });
            return;
        }
        let (board, palette, id) = (cx.weak_entity(), self.palette, id.to_string());
        let title = format!("{} \u{b7} review", card.title);
        let build = move |window: &mut gpui::Window, cx: &mut App| -> Entity<ReviewPane> {
            let pane = cx.new(|cx| ReviewPane::new(board, card, palette, thread, window, cx));
            let focus = pane.read(cx).focus.clone();
            window.focus(&focus, cx);
            pane
        };
        let opened = gpui::open_window(options(&title, cx), cx, build);
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |view, cx| match opened {
                Ok((window, pane)) => {
                    let (gone, task) = (pane.downgrade(), id.clone());
                    cx.observe_release(&pane, move |view, _, _| {
                        // A pane opened again since is another one.
                        if view.panes.get(&task).is_some_and(|open| open.pane == gone) {
                            view.panes.remove(&task);
                        }
                    })
                    .detach();
                    view.panes.insert(id, Open { window, pane: pane.downgrade() });
                }
                Err(err) => view.fail(&id, crate::cli::Failure::from(format!("the review did not open: {err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Tell every open review pane that the store was read again.
    pub fn tell_panes(&self, cx: &mut Context<Self>) {
        for (id, open) in &self.panes {
            let card = self.shown_task(id).cloned();
            open.pane.update(cx, |pane, cx| pane.heard(card, cx)).ok();
        }
    }

    pub fn dress_panes(&self, cx: &mut Context<Self>) {
        for open in self.panes.values() {
            open.pane.update(cx, |pane, cx| pane.wear(self.palette, cx)).ok();
        }
    }
}

fn options(title: &str, cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1480.), px(920.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("dev.skeinboard.app".into()),
        #[cfg(target_os = "linux")]
        icon: crate::window_icon(),
        titlebar: Some(gpui::TitlebarOptions { title: Some(title.to_string().into()), ..Default::default() }),
        window_min_size: Some(size(px(900.), px(480.))),
        ..Default::default()
    }
}

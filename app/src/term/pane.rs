//! The floating pane, for the terminals no task owns: a shell opened by
//! hand, or one whose task has left the board.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui::assets::IconName;
use gpui::prelude::*;
use gpui::{Context, Entity, FocusHandle, KeyDownEvent, MouseDownEvent, SharedString, Window, div, px};
use skbd_daemon_client::daemon::TermInfo;

use super::{Hub, Surface, state_of, tab_button, term_tab};
use crate::overlay::tip;
use crate::theme::Palette;

pub struct Pane {
    hub: Entity<Hub>,
    surface: Entity<Surface>,
    /// Where focus goes when the pane closes.
    back: FocusHandle,
    pub open: bool,
    wide: bool,
    shown: Option<String>,
    /// The terminals that are tabs of a task's details, which the pane leaves out.
    tasked: HashSet<String>,
    palette: Palette,
    /// When a press outside the pane last closed it.
    dismissed: Option<Instant>,
}

impl Pane {
    pub fn new(hub: Entity<Hub>, back: FocusHandle, palette: Palette, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |pane, _, cx| pane.settle(cx)).detach();
        let surface = cx.new(|cx| Surface::new(&hub, palette, cx));
        Pane {
            hub,
            surface,
            back,
            open: false,
            wide: false,
            shown: None,
            tasked: HashSet::new(),
            palette,
            dismissed: None,
        }
    }

    pub fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.palette = palette;
        self.surface.update(cx, |surface, cx| surface.set_palette(palette, cx));
        cx.notify();
    }

    /// Say which terminals belong to a task, and so are not the pane's.
    pub fn set_tasked(&mut self, tasked: HashSet<String>, cx: &mut Context<Self>) {
        if self.tasked != tasked {
            self.tasked = tasked;
            self.settle(cx);
        }
    }

    /// The terminals no task owns.
    pub fn loose(&self, cx: &gpui::App) -> Vec<TermInfo> {
        self.hub.read(cx).terms().iter().filter(|t| !self.tasked.contains(&t.term)).cloned().collect()
    }

    /// Keep the pane on a terminal it still lists.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let loose = self.loose(cx);
        if !self.shown.as_ref().is_some_and(|id| loose.iter().any(|t| t.term == *id)) {
            self.shown = loose.first().map(|t| t.term.clone());
            if self.open {
                self.point(cx);
            }
        }
        cx.notify();
    }

    /// Put the surface on the terminal shown, attaching to it the first time.
    fn point(&mut self, cx: &mut Context<Self>) {
        let session = self.shown.clone().map(|term| self.hub.update(cx, |hub, _| hub.session(&term)));
        self.surface.update(cx, |surface, cx| surface.show(session, cx));
    }

    /// Open the pane on a terminal and give it the keyboard.
    pub fn show(&mut self, term: &str, cx: &mut Context<Self>) {
        self.shown = Some(term.to_string());
        self.open = true;
        self.point(cx);
        cx.notify();
        let focus = self.surface.read(cx).focus.clone();
        cx.defer(move |cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, cx| window.focus(&focus, cx));
            }
        });
    }

    /// Open the pane on the terminal it last showed, or close it.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.close(window, cx);
        }
        // The press on the chip that opens the pane has just closed it.
        if self.dismissed.take().is_some_and(|at| at.elapsed() < Duration::from_millis(400)) {
            return;
        }
        self.open = true;
        self.point(cx);
        let focus = self.surface.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// A press anywhere else puts the pane away.
    fn on_press_out(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.dismissed = Some(Instant::now());
            self.close(window, cx);
        }
    }

    /// Put the pane away when something else has taken the keyboard.
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        window.focus(&self.back.clone(), cx);
        cx.notify();
    }

    /// Start a login shell in a new terminal and show it.
    fn new_shell(&mut self, cx: &mut Context<Self>) {
        if let Some(term) = self.hub.update(cx, |hub, cx| hub.open_shell(cx)) {
            self.show(&term, cx);
        }
    }

    /// The shortcuts the surface passes on, and every key when it shows nothing.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The pane has the keyboard, so nothing typed here is a board shortcut.
        cx.stop_propagation();
        let stroke = &event.keystroke;
        if !crate::keys::held(&stroke.modifiers) {
            if stroke.key == "escape" {
                self.close(window, cx);
            }
            return;
        }
        match stroke.key.as_str() {
            "j" => self.close(window, cx),
            "t" => self.new_shell(cx),
            "enter" => {
                self.wide = !self.wide;
                cx.notify();
            }
            digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
                let at = (digit.as_bytes()[0] - b'0') as usize;
                let loose = self.loose(cx);
                if let Some(term) = at.checked_sub(1).and_then(|at| loose.get(at)).map(|t| t.term.clone()) {
                    self.show(&term, cx);
                }
            }
            _ => {}
        }
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut row =
            div().flex().flex_none().items_center().gap(px(4.)).px(px(8.)).h(px(34.)).border_b_1().border_color(p.line);
        for (at, t) in self.loose(cx).into_iter().enumerate() {
            let shown = self.shown.as_deref() == Some(t.term.as_str());
            let (term, ending) = (t.term.clone(), t.term.clone());
            let ended = t.exited.is_some();
            row = row.child(
                term_tab(format!("term-tab-{at}"), t.name.clone(), state_of(&t, None), shown, &p)
                    .on_click(cx.listener(move |pane, _, _, cx| pane.show(&term, cx)))
                    .when(ended, |tab| {
                        tab.child(
                            div()
                                .id(SharedString::from(format!("term-end-{at}")))
                                .debug_selector(move || format!("term-end-{at}"))
                                .text_color(p.ink_dim)
                                .child(crate::kit::sign(gpui::assets::IconName::X, 11.))
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    cx.stop_propagation();
                                    pane.hub.update(cx, |hub, cx| hub.end(&ending, cx));
                                })),
                        )
                    }),
            );
        }
        row.child(
            tab_button("term-new", (IconName::Plus, "shell"))
                .text_color(p.ink_dim)
                .on_click(cx.listener(|pane, _, _, cx| pane.new_shell(cx))),
        )
        .child(div().flex_1())
        .child(
            tab_button("term-wide", (if self.wide { IconName::Minimize2 } else { IconName::Maximize2 }, ""))
                .text_color(p.ink_dim)
                .tooltip(tip(crate::keys::shown_in_terminal(if self.wide {
                    "narrow (\u{2318}\u{21b5})"
                } else {
                    "widen (\u{2318}\u{21b5})"
                })))
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.wide = !pane.wide;
                    cx.notify();
                })),
        )
        .child(
            tab_button("term-close", (IconName::X, ""))
                .text_color(p.ink_dim)
                .tooltip(tip(crate::keys::shown_in_terminal("hide (\u{2318}J)")))
                .on_click(cx.listener(|pane, _, window, cx| pane.close(window, cx))),
        )
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let p = self.palette;
        let focused = self.surface.read(cx).focus.is_focused(window);
        let trouble = self.hub.read(cx).trouble();
        let empty = self.shown.is_none().then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.ink_dim)
                .child("no terminal open")
        });

        div()
            .id("terminals")
            .debug_selector(|| "terminals".to_string())
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(Self::on_press_out))
            .occlude()
            .absolute()
            .top(px(54.))
            .right(px(10.))
            .bottom(px(36.))
            .map(|pane| if self.wide { pane.left(px(10.)) } else { pane.w(gpui::relative(0.56)).min_w(px(640.)) })
            .flex()
            .flex_col()
            .bg(p.panel)
            .border_1()
            .border_color(if focused { p.accent } else { p.line })
            .rounded(px(p.radius))
            .overflow_hidden()
            .shadow_lg()
            .child(self.tabs(cx))
            .children(trouble.map(|text| div().px(px(10.)).py(px(4.)).text_color(p.bad).child(text)))
            .child(div().relative().flex_1().min_h(px(0.)).child(self.surface.clone()).children(empty))
            .into_any_element()
    }
}

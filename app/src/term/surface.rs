//! One terminal on screen: its grid, and the keys and the mouse that reach
//! its program.

use std::sync::{Arc, Mutex};

use alacritty_terminal::vte::ansi::CursorShape;
use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, FocusHandle, FontStyle, FontWeight, KeyDownEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent,
    StrikethroughStyle, TextRun, UnderlineStyle, Window, canvas, div, fill, font, outline, point, px, size,
};

use super::keys::{self, Act, Button, Tracking};
use super::session::{Colors, Frame, Session};
use super::{Hub, News};
use crate::card::MONO;
use crate::theme::{Palette, alpha, mix};

const FONT_SIZE: f32 = 13.;
const PAD: f32 = 8.;

/// How big one cell of the grid is drawn.
#[derive(Clone, Copy)]
struct Metrics {
    cell: Pixels,
    line: Pixels,
}

/// Where the grid was last drawn, which the paint pass writes for the handlers to read.
type Drawn = Arc<Mutex<Option<(Bounds<Pixels>, Metrics)>>>;

/// The view of one terminal. Whoever hosts it says which session it shows,
/// and hears the shortcuts it does not use itself.
pub struct Surface {
    pub focus: FocusHandle,
    session: Option<Arc<Session>>,
    palette: Palette,
    /// Where the grid was last drawn, so a press can be placed on a cell.
    drawn: Drawn,
    /// The cell the pointer was last over, so movement is reported once a cell.
    pointed: Option<(usize, usize)>,
    /// The part of a line the wheel has moved that no scroll has used yet.
    wheel: f32,
}

/// The whole lines a wheel movement comes to, with what is left over kept in
/// `carry` for the next one. A trackpad moves a few pixels at a time, so most
/// of its events are less than a line. A turn the other way starts from nothing.
fn whole_lines(carry: &mut f32, moved: f32) -> i32 {
    if *carry * moved < 0. {
        *carry = 0.;
    }
    *carry += moved;
    let lines = carry.trunc();
    *carry -= lines;
    lines as i32
}

impl Surface {
    pub fn new(hub: &Entity<Hub>, palette: Palette, cx: &mut Context<Self>) -> Self {
        cx.subscribe(hub, |_, _, news, cx| {
            if matches!(news, News::Woke) {
                cx.notify();
            }
        })
        .detach();
        Surface {
            focus: cx.focus_handle(),
            session: None,
            palette,
            drawn: Arc::new(Mutex::new(None)),
            pointed: None,
            wheel: 0.,
        }
    }

    /// Show a terminal's session, or nothing.
    pub fn show(&mut self, session: Option<Arc<Session>>, cx: &mut Context<Self>) {
        self.session = session;
        self.pointed = None;
        self.wheel = 0.;
        cx.notify();
    }

    pub fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        let stroke = &event.keystroke;
        // Ctrl with a digit sends a program nothing, so it changes tabs as it does on the rest of the board.
        if !crate::keys::MAC && crate::detail::TabKey::of(stroke).is_some() {
            return;
        }
        if crate::keys::held_in_terminal(&stroke.modifiers) {
            // Paste, copy and the line-editing keys are the terminal's. Every other shortcut is its host's.
            match stroke.key.as_str() {
                "v" => {
                    cx.stop_propagation();
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        session.type_bytes(&keys::paste(&text, session.mode()));
                    }
                }
                "c" => {
                    cx.stop_propagation();
                    if let Some(text) = session.selected() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                key if crate::keys::MAC || key.chars().count() > 1 && key != "enter" => {
                    if let Some(bytes) = keys::bytes_for(stroke, session.mode()) {
                        cx.stop_propagation();
                        session.type_bytes(&bytes);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }
        // Plain escape is the host's, which closes on it. Shift-escape sends the program its escape.
        if stroke.key == "escape" && !stroke.modifiers.modified() {
            return;
        }
        // The terminal has the keyboard, so nothing else typed here is a board shortcut.
        cx.stop_propagation();
        if let Some(bytes) = keys::bytes_for(stroke, session.mode()) {
            session.type_bytes(&bytes);
            cx.notify();
        }
    }

    /// The cell under a point of the window, when the grid has been drawn.
    fn cell_at(&self, at: Point<Pixels>) -> Option<(usize, usize)> {
        let (bounds, m) = (*self.drawn.lock().ok()?)?;
        let x = f32::from(at.x - bounds.origin.x) - PAD;
        let y = f32::from(at.y - bounds.origin.y) - PAD;
        if y < -PAD || f32::from(at.y) > f32::from(bounds.origin.y + bounds.size.height) {
            return None;
        }
        Some(((x / f32::from(m.cell)).max(0.) as usize, (y / f32::from(m.line)).max(0.) as usize))
    }

    /// Tell the program of a mouse event, when it asked to hear of it. Shift
    /// keeps the mouse for selecting and for scrolling history.
    fn report(&self, session: &Session, button: Option<Button>, act: Act, at: Point<Pixels>, held: &Modifiers) -> bool {
        if held.shift {
            return false;
        }
        let Some((col, row)) = self.cell_at(at) else { return false };
        let Some(bytes) = keys::mouse(button, act, col, row, held, session.mode()) else { return false };
        session.write(&bytes);
        true
    }

    fn on_press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus.clone(), cx);
        if let Some(session) = self.session.clone() {
            if self.report(&session, button_of(event.button), Act::Press, event.position, &event.modifiers)
                || event.button != MouseButton::Left
            {
                return;
            }
            match self.cell_at(event.position) {
                Some((col, row)) => session.select(col, row, event.click_count),
                None => session.clear_selection(),
            }
        }
        cx.notify();
    }

    fn on_release(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(session) = self.session.clone() {
            self.report(&session, button_of(event.button), Act::Release, event.position, &event.modifiers);
        }
    }

    fn on_drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else { return };
        let cell = self.cell_at(event.position);
        let moved = std::mem::replace(&mut self.pointed, cell) != cell;
        if session.mode().mouse != Tracking::Off && !event.modifiers.shift {
            if moved {
                let button = event.pressed_button.and_then(button_of);
                self.report(&session, button, Act::Move, event.position, &event.modifiers);
            }
            return;
        }
        if event.pressed_button == Some(MouseButton::Left)
            && let Some((col, row)) = cell
        {
            session.select_to(col, row);
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(session) = self.session.clone() else { return };
        let moved = match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => f32::from(delta.y) / (FONT_SIZE * 1.4),
        };
        let lines = whole_lines(&mut self.wheel, moved);
        if lines == 0 {
            return;
        }
        let wheel = Some(if lines > 0 { Button::WheelUp } else { Button::WheelDown });
        if session.mode().mouse != Tracking::Off && !event.modifiers.shift {
            for _ in 0..lines.unsigned_abs().min(20) {
                self.report(&session, wheel, Act::Press, event.position, &event.modifiers);
            }
        } else if session.full_screen() && session.mode().wheel_as_arrows {
            // A full-screen program has no history. The wheel moves its cursor.
            let key = if lines > 0 { "up" } else { "down" };
            if let Ok(stroke) = gpui::Keystroke::parse(key)
                && let Some(bytes) = keys::bytes_for(&stroke, session.mode())
            {
                for _ in 0..lines.unsigned_abs().min(20) {
                    session.write(&bytes);
                }
            }
        } else {
            session.scroll(lines);
        }
        cx.notify();
    }

    fn colors(&self) -> Colors {
        let p = self.palette;
        Colors::on(p.ink, mix(p.bg, crate::theme::BLACK, 0.35), p.accent_lt)
    }
}

fn metrics(window: &Window) -> Metrics {
    let text = window.text_system();
    let id = text.resolve_font(&font(MONO));
    let cell = text.advance(id, px(FONT_SIZE), 'm').map_or(px(FONT_SIZE * 0.6), |advance| advance.width);
    Metrics { cell, line: px((FONT_SIZE * 1.4).ceil()) }
}

/// How many columns and rows fit in a space.
fn fit(bounds: Bounds<Pixels>, m: Metrics) -> (usize, usize) {
    let cols = ((f32::from(bounds.size.width) - 2. * PAD) / f32::from(m.cell)).floor().max(2.) as usize;
    let rows = ((f32::from(bounds.size.height) - 2. * PAD) / f32::from(m.line)).floor().max(2.) as usize;
    (cols, rows)
}

fn paint(
    bounds: Bounds<Pixels>,
    frame: &Frame,
    m: Metrics,
    colors: &Colors,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(fill(bounds, colors.bg));
    let origin = point(bounds.origin.x + px(PAD), bounds.origin.y + px(PAD));
    let at = |col: usize, row: usize| point(origin.x + m.cell * col as f32, origin.y + m.line * row as f32);

    for (row, runs) in frame.lines.iter().enumerate() {
        for run in runs {
            if let Some(bg) = run.bg {
                window.paint_quad(fill(Bounds::new(at(run.col, row), size(m.cell * run.cols as f32, m.line)), bg));
            }
        }
        for run in runs {
            if run.text.trim().is_empty() && !run.underline && !run.strike {
                continue;
            }
            let mut face = font(MONO);
            if run.bold {
                face.weight = FontWeight::BOLD;
            }
            if run.italic {
                face.style = FontStyle::Italic;
            }
            let color: gpui::Hsla = run.fg.into();
            let style = TextRun {
                len: run.text.len(),
                font: face,
                color,
                background_color: None,
                underline: run.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
                strikethrough: run.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
            };
            let shaped = window.text_system().shape_line(run.text.clone().into(), px(FONT_SIZE), &[style], None);
            let _ = shaped.paint(at(run.col, row), m.line, gpui::TextAlign::Left, None, window, cx);
        }
    }

    if let Some(cursor) = frame.cursor.filter(|_| frame.scrolled == 0) {
        let cell = Bounds::new(at(cursor.col, cursor.row), size(m.cell, m.line));
        let ink = alpha(colors.cursor, 0.75);
        if !focused {
            window.paint_quad(outline(cell, colors.cursor, gpui::BorderStyle::Solid));
        } else {
            match cursor.shape {
                CursorShape::Beam => window.paint_quad(fill(Bounds::new(cell.origin, size(px(2.), m.line)), ink)),
                CursorShape::Underline => {
                    let under = point(cell.origin.x, cell.origin.y + m.line - px(2.));
                    window.paint_quad(fill(Bounds::new(under, size(m.cell, px(2.))), ink));
                }
                _ => window.paint_quad(fill(cell, ink)),
            }
        }
    }
}
impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors();
        let focused = self.focus.is_focused(window);
        let drawn = Arc::clone(&self.drawn);
        let grid = self.session.clone().map(|session| {
            canvas(
                move |bounds, window, _| {
                    let m = metrics(window);
                    if let Ok(mut drawn) = drawn.lock() {
                        *drawn = Some((bounds, m));
                    }
                    let (cols, rows) = fit(bounds, m);
                    session.resize(cols, rows);
                    (session.frame(&colors), m)
                },
                move |bounds, (frame, m), window, cx| paint(bounds, &frame, m, &colors, focused, window, cx),
            )
            .size_full()
        });
        div()
            .id("terminal")
            .debug_selector(|| "terminal".to_string())
            .key_context(crate::menubar::TERMINAL)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_wheel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_press))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_release))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_release))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_release))
            .on_mouse_move(cx.listener(Self::on_drag))
            .size_full()
            .font_family(MONO)
            .children(grid)
    }
}

fn button_of(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Right),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_fits_inside_the_padding() {
        let m = Metrics { cell: px(8.), line: px(18.) };
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(816.), px(376.)));
        assert_eq!(fit(bounds, m), (100, 20));
        let tiny = Bounds::new(point(px(0.), px(0.)), size(px(4.), px(4.)));
        assert_eq!(fit(tiny, m), (2, 2));
    }
    #[test]
    fn small_wheel_movements_add_up_to_lines() {
        let mut carry = 0.;
        let scrolled: Vec<i32> = [0.2, 0.3, 0.3, 0.3, 1.4, 0.4].iter().map(|m| whole_lines(&mut carry, *m)).collect();
        assert_eq!(scrolled, [0, 0, 0, 1, 1, 0], "nothing a trackpad sends is thrown away");
        assert_eq!(whole_lines(&mut carry, 0.1), 1);
        // A turn the other way does not have to undo what was left over.
        carry = 0.9;
        assert_eq!(whole_lines(&mut carry, -0.4), 0);
        assert_eq!(whole_lines(&mut carry, -0.7), -1);
        assert_eq!(whole_lines(&mut carry, 3.), 3);
    }
}

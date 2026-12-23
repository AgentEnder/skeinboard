//! What the pointer works beside the source: the button that comments on a
//! line, or on several when it is dragged, and the tick that marks a hunk read.
//!
//! The kit draws a marker on each line and nothing at the line's right end. So
//! every marker notes where its line is, and a layer over the source draws the
//! tick and follows a drag from what they noted.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::assets::IconName;
use gpui::component::diff::{DiffFile, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide};
use gpui::{
    AnyElement, AvailableSpace, Bounds, ContentMask, Context, DispatchPhase, HitboxBehavior, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window, canvas, div, point, prelude::*,
    px, size,
};
use skbd_worktrees::changes::Change;

use super::ReviewPane;
use crate::overlay::tip;

/// The room the tick leaves for the scrollbar.
const EDGE: f32 = 18.;
const TICK: f32 = 18.;

/// Where each line on screen is, as this frame laid them out.
pub(super) type Rows = Rc<RefCell<Vec<(DiffLinePosition, Bounds<Pixels>)>>>;

/// A press on a line's comment button that is still held.
#[derive(Clone, Debug)]
pub(super) struct Drag {
    from: DiffLinePosition,
    to: DiffLinePosition,
}

fn holds(change: &Change, at: &DiffLinePosition) -> bool {
    let lines = if at.side() == DiffSide::Original { change.old } else { change.new };
    lines.is_some_and(|(first, last)| (first..=last).contains(&at.line()))
}

/// The top and bottom of a hunk on screen. Its last line reaches to the next
/// one, so a folded line counts whole.
fn stretch(rows: &Rows, change: &Change) -> Option<(Pixels, Pixels)> {
    let rows = rows.borrow();
    let own = || rows.iter().filter(|(at, _)| holds(change, at)).map(|(_, bounds)| *bounds);
    let top = own().map(|bounds| bounds.top()).reduce(Pixels::min)?;
    let last = own().max_by(|a, b| a.top().cmp(&b.top()))?;
    let next = rows.iter().map(|(_, bounds)| bounds.top()).filter(|y| *y > last.top()).reduce(Pixels::min);
    Some((top, next.unwrap_or(last.bottom())))
}

/// The line at a height, or the nearest one above it.
fn line_at(rows: &Rows, y: Pixels, side: Option<DiffSide>) -> Option<DiffLinePosition> {
    let rows = rows.borrow();
    let mut rows: Vec<_> = rows.iter().filter(|(at, _)| side.is_none_or(|side| at.side() == side)).collect();
    rows.sort_by(|a, b| a.1.top().cmp(&b.1.top()));
    let above = rows.iter().rev().find(|(_, bounds)| bounds.top() <= y);
    above.or(rows.first()).map(|(at, _)| at.clone())
}

/// The lines from one to another, in the order the file shows them.
fn between(file: &DiffFile, from: &DiffLinePosition, to: &DiffLinePosition) -> DiffLineRange {
    let first = file.source_lines().map(|(at, _)| at).find(|at| at == from || at == to);
    let (a, b) = if first.as_ref() == Some(to) { (to, from) } else { (from, to) };
    DiffLineRange::new(a.path().clone(), a.side(), a.line(), b.line()).with_end_side(b.side())
}

impl ReviewPane {
    /// A place for the comment button on every line.
    pub(super) fn line_places(file: &DiffFile) -> Vec<DiffGutterMarker> {
        file.source_lines().enumerate().map(|(nth, (at, _))| DiffGutterMarker::new(nth, at)).collect()
    }

    /// The button that comments on a line. It shows while the pointer is on the line.
    pub(super) fn line_button(&self, at: &DiffLinePosition, rows: &Rows, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (rows, noted) = (rows.clone(), at.clone());
        let held = self.source.drag.as_ref().is_some_and(|drag| drag.to == *at);
        let side = if at.side() == DiffSide::Original { "old" } else { "new" };
        let name = format!("pane-add-{side}-{}", at.line());
        let selector = name.clone();
        let from = at.clone();
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                canvas(move |bounds, _, _| rows.borrow_mut().push((noted, bounds)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .id(SharedString::from(name))
                    .debug_selector(move || selector)
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .bg(p.accent)
                    .text_color(p.bg)
                    .cursor_pointer()
                    .when(!held, |add| add.opacity(0.).group_hover("diff-line", |add| add.opacity(1.)))
                    .when(self.source.drag.is_none(), |add| add.tooltip(tip("comment on this line".to_string())))
                    .child(crate::kit::sign(IconName::Plus, 12.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |pane, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            pane.drag_lines(from.clone(), from.clone(), cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    fn drag_lines(&mut self, from: DiffLinePosition, to: DiffLinePosition, cx: &mut Context<Self>) {
        let Some((state, range)) = self.dragged(&from, &to) else { return };
        state.update(cx, |state, cx| state.set_selected_lines(Some(range), cx));
        self.source.drag = Some(Drag { from, to });
        cx.notify();
    }

    fn dragged(
        &self,
        from: &DiffLinePosition,
        to: &DiffLinePosition,
    ) -> Option<(gpui::Entity<gpui::component::diff::DiffState>, DiffLineRange)> {
        let shown = self.shown()?;
        Some((shown.state.clone()?, between(shown.page.file.as_ref().ok()?, from, to)))
    }

    /// Open the box on the lines a drag covered.
    fn drop_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Drag { from, to }) = self.source.drag.take() else { return };
        let Some((_, range)) = self.dragged(&from, &to) else { return };
        self.pick_lines(&range, cx);
        self.comment_on_picked(false, window, cx);
    }

    /// The layer over the source. A tick is at the right end of a hunk's top
    /// line while the pointer is on the hunk, and stays on one that is read.
    pub(super) fn over_source(&self, file: &DiffFile, rows: Rows, cx: &mut Context<Self>) -> AnyElement {
        let pane = cx.entity();
        let hunks = self.hunks_to_tick(file);
        let inside = self.source.inside;
        // In split view a drag stays on the side it began on.
        let side = self.source.drag.as_ref().filter(|_| self.split).map(|drag| drag.from.side());
        let laid = rows.clone();
        canvas(
            move |area, window, cx| {
                let pointer = window.mouse_position();
                let mut on = None;
                let hitbox = window.insert_hitbox(area, HitboxBehavior::Normal);
                let mut ticks = Vec::new();
                for (nth, change, read) in &hunks {
                    let Some((top, bottom)) = stretch(&laid, change) else { continue };
                    if bottom <= area.top() || top >= area.bottom() {
                        continue;
                    }
                    let over = area.contains(&pointer) && (top..bottom).contains(&pointer.y);
                    if over {
                        on = Some(*nth);
                    }
                    if !(*read || over && inside) {
                        continue;
                    }
                    // A hunk whose top has scrolled away keeps its tick in sight.
                    let y = top.max(area.top()).min(bottom - px(TICK));
                    let mut tick = pane.update(cx, |pane, cx| pane.hunk_tick(*nth, change, *read, cx));
                    window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                        let room = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
                        tick.prepaint_as_root(point(area.right() - px(EDGE + TICK), y), room, window, cx);
                    });
                    ticks.push(tick);
                }
                (hitbox, ticks, hunks, on, pane)
            },
            move |area, (hitbox, mut ticks, hunks, was, pane), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    ticks.iter_mut().for_each(|tick| tick.paint(window, cx));
                });
                let hunk_at = {
                    let rows = rows.clone();
                    move |at: Point<Pixels>| {
                        let on = |change| stretch(&rows, change).is_some_and(|(top, end)| (top..end).contains(&at.y));
                        hunks.iter().find(|(_, change, _)| on(change)).map(|(nth, ..)| *nth)
                    }
                };
                let moved = pane.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // The tick itself lies over the source, and this counts it as part of it.
                    let within = area.contains(&event.position) && hitbox.should_handle_scroll(window);
                    let on = hunk_at(event.position).filter(|_| within);
                    moved.update(cx, |pane, cx| {
                        if within != inside || on != was {
                            pane.source.inside = within;
                            cx.notify();
                        }
                        let Some(drag) = pane.source.drag.clone() else { return };
                        if event.pressed_button != Some(MouseButton::Left) {
                            pane.source.drag = None;
                            pane.unpick(cx);
                            return cx.notify();
                        }
                        if let Some(to) = line_at(&rows, event.position.y, side).filter(|to| *to != drag.to) {
                            pane.drag_lines(drag.from, to, cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        pane.update(cx, |pane, cx| pane.drop_lines(window, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

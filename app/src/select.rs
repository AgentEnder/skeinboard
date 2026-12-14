//! Text that can be selected with the pointer and copied.
//!
//! The kit keeps one selection for the window. Each block of text here joins
//! it, so a drag runs on from one block into the next, and into the inbox's
//! messages. Two presses take a word, three take the block, and cmd-c copies.

use std::ops::Range;

use gpui::base::{TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui::{
    App, Bounds, ClipboardItem, Context, Element, ElementId, GlobalElementId, HighlightStyle, Hitbox, Hsla,
    InspectorElementId, InteractiveElement, LayoutId, ParentElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledText, Subscription, TextLayout, Window, div, fill, point,
};

use crate::BoardView;
use crate::theme::{CLEAR, mix};

/// A block's place in the window's selection. It lives as long as the block is drawn.
struct Joined {
    handle: TextSelectionHandle,
    _redraw: Subscription,
}

/// One block of text, drawn plainly, that reports itself to the kit's selection.
struct Block {
    key: SharedString,
    text: SharedString,
    styled: StyledText,
    wash: Hsla,
}

impl Element for Block {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TextSelectionHandle) {
        let joined = window.use_keyed_state(ElementId::Name(self.key.clone()), cx, |window, cx| {
            let handle = TextSelectionHandle::new("", cx);
            Joined { _redraw: handle.refresh_window_on_change(window, cx), handle }
        });
        let handle = joined.read(cx).handle.clone();
        (self.styled.request_layout(id, inspector, window, cx).0, handle)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.styled.prepaint(id, inspector, bounds, &mut (), window, cx);
        let hitbox: Hitbox = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
        let here = TextSelectionRegistration::new(hitbox, bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx);
        handle.register(here, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let shown = handle.update_runs(&[TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)], cx);
        if let Some(Some(range)) = shown.ranges().first() {
            for line in washes(&layout, bounds, range) {
                window.paint_quad(fill(line, self.wash));
            }
        }
        self.styled.paint(id, inspector, bounds, &mut (), &mut (), window, cx);
    }
}

/// The boxes behind a selected range, one for each line it touches.
fn washes(layout: &TextLayout, bounds: Bounds<Pixels>, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(from), Some(to)) = (layout.position_for_index(range.start), layout.position_for_index(range.end)) else {
        return Vec::new();
    };
    let tall = layout.line_height();
    let line =
        |left: Pixels, top: Pixels, right: Pixels| Bounds::from_corners(point(left, top), point(right, top + tall));
    if range.is_empty() {
        return Vec::new();
    }
    if from.y == to.y {
        return vec![line(from.x, from.y, to.x)];
    }
    let mut lines = vec![line(from.x, from.y, bounds.right())];
    let mut top = from.y + tall;
    while top < to.y {
        lines.push(line(bounds.left(), top, bounds.right()));
        top += tall;
    }
    lines.push(line(bounds.left(), to.y, to.x));
    lines
}

/// Styles for the whole text, in order and without gaps or overlaps.
fn highlights(len: usize, tints: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut tints: Vec<_> = tints.iter().filter(|(r, _)| r.start < r.end && r.end <= len).cloned().collect();
    tints.sort_by_key(|(r, _)| r.start);
    let mut at = 0;
    tints.retain(|(r, _)| {
        let kept = r.start >= at;
        if kept {
            at = r.end;
        }
        kept
    });
    tints
}

impl BoardView {
    /// A block of text that can be selected. It takes the font, size and
    /// colour of whatever holds it.
    pub fn selectable(
        &self,
        key: impl Into<String>,
        text: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        self.selectable_tinted(key, text, &[], cx)
    }

    /// The same, with some ranges drawn in their own colour.
    pub fn selectable_tinted(
        &self,
        key: impl Into<String>,
        text: impl Into<SharedString>,
        tints: &[(Range<usize>, Hsla)],
        _: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let (key, text): (String, SharedString) = (key.into(), text.into());
        let styles: Vec<(Range<usize>, HighlightStyle)> = tints
            .iter()
            .filter(|(r, _)| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
            .map(|(r, color)| (r.clone(), HighlightStyle { color: Some(*color), ..Default::default() }))
            .collect();
        let name = format!("select-{key}");
        let block = Block {
            key: SharedString::from(name.clone()),
            styled: StyledText::new(text.clone()).with_highlights(highlights(text.len(), &styles)),
            text,
            wash: mix(self.palette.accent, CLEAR, 0.35).into(),
        };
        div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name)
            .min_w(gpui::px(0.))
            .cursor_text()
            .child(block)
            // A drag that ends here selected something. It is not a click on whatever holds the text.
            .on_click(|_, window, cx| {
                if TextSelection::has_selection(window, cx) {
                    cx.stop_propagation();
                }
            })
    }

    /// Copy the selection. False when nothing is selected.
    pub fn copy_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = TextSelection::selected_text(window, cx);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say("copied the selection", cx);
        true
    }
}

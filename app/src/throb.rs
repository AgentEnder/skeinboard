//! A button that is busy or just done: its words give way to three pulsing
//! dots or a tick, and it keeps the size the words gave it.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, ElementId, InteractiveElement, ParentElement, Rgba, SharedString, Styled, div, px,
};

use crate::theme::CLEAR;

/// Three dots that swell one after another.
fn dots(key: &str, color: Rgba) -> gpui::Div {
    div().flex().items_center().gap(px(3.)).children((0..3).map(|at| {
        div().size(px(4.)).rounded_full().bg(color).with_animation(
            ElementId::Name(SharedString::from(format!("throb-{key}-{at}"))),
            Animation::new(Duration::from_millis(900)).repeat(),
            move |dot, delta| {
                // Each dot peaks a third of the cycle after the one before it.
                let phase = (delta - at as f32 / 3.).rem_euclid(1.);
                dot.opacity(0.25 + 0.75 * (1. - (phase * 2. - 1.).abs()))
            },
        )
    }))
}

/// Put a button into its busy state. The words stay in the layout, unseen, so
/// the button does not change size, and the dots sit over them.
pub fn busy<B>(button: B, key: &str, color: Rgba) -> B
where
    B: Styled + ParentElement,
{
    cover(button, dots(key, color))
}

/// Show a tick on a button whose action has just gone right.
pub fn done<B>(button: B, color: Rgba) -> B
where
    B: Styled + ParentElement,
{
    cover(button, div().text_color(color).child("\u{2713}"))
}

fn cover<B>(button: B, over: gpui::Div) -> B
where
    B: Styled + ParentElement,
{
    // The cover takes the pointer, so the button neither lights up under it
    // nor hears a press meanwhile.
    button.relative().text_color(CLEAR).child(
        div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().occlude().child(over),
    )
}

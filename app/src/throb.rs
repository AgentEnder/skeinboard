//! A button that is busy or just done: its words give way to the kit's
//! spinner or a tick, and it keeps the size the words gave it.

use gpui::component::Sizable as _;
use gpui::component::spinner::Spinner;
use gpui::{InteractiveElement, ParentElement, Rgba, Styled, div};

use crate::theme::CLEAR;

/// The kit's spinner, in one colour.
pub fn spinner(color: Rgba) -> gpui::Div {
    div().flex().items_center().child(Spinner::new().color(color.into()).xsmall())
}

/// Put a button into its busy state. The words stay in the layout, unseen, so
/// the button does not change size, and the spinner sits over them.
pub fn busy<B>(button: B, color: Rgba) -> B
where
    B: Styled + ParentElement,
{
    cover(button, spinner(color))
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

//! A button that is busy or just done: its words give way to the kit's
//! spinner or a tick, and it keeps the size the words gave it.

use gpui::component::Sizable as _;
use gpui::component::spinner::Spinner;
use gpui::{InteractiveElement, ParentElement, Rgba, Styled, div};

use crate::theme::CLEAR;

/// What a button shows. It is chosen as the button is built, because a hover
/// colour would show the words again under the spinner or the tick, and gpui
/// cannot take a hover style back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    Words,
    Busy,
    Done,
}

impl Face {
    pub fn busy_if(busy: bool) -> Self {
        if busy { Face::Busy } else { Face::Words }
    }

    /// Put this face on a button. One that shows no words must have no hover style.
    pub fn on<B: Styled + ParentElement>(self, button: B, color: Rgba) -> B {
        match self {
            Face::Words => button,
            Face::Busy => cover(button, spinner(color)),
            Face::Done => {
                cover(button, div().text_color(color).child(crate::kit::sign(gpui::assets::IconName::Check, 14.)))
            }
        }
    }
}

/// The kit's spinner, in one colour.
pub fn spinner(color: Rgba) -> gpui::Div {
    div().flex().items_center().child(Spinner::new().color(color.into()).xsmall())
}

/// An arc that turns, for work going on elsewhere, such as a CI run. It stands in a row of icons.
pub fn arc(color: Rgba, size: f32) -> gpui::Div {
    let icon = gpui::component::Icon::new(gpui::assets::IconName::LoaderCircle);
    let turning = Spinner::new().icon(icon).ease(|done| done).color(color.into()).with_size(gpui::px(size));
    div().flex().flex_none().items_center().child(turning)
}

/// The words stay in the layout, unseen, so the button does not change size.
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

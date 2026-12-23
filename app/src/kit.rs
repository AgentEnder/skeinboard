//! The board's palette, handed to the kit's controls.
//!
//! Every kit control reads one global theme. [`wear`] writes the palette
//! into it, so a control drawn anywhere matches the board around it.

use gpui::assets::IconName;
use gpui::component::highlighter::HighlightTheme;
use gpui::component::theme::{Theme, ThemeMode};
use gpui::component::{Icon, Sizable as _};
use gpui::{App, Hsla, SharedString, div, prelude::*, px};

use crate::theme::{BLACK, CLEAR, Palette, mix};

/// Dark is the kit's nearest stock theme. A change of mode reloads the
/// kit's own colours, so it is set once, before any palette is worn.
pub fn init(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    // A toast stands clear of the footer.
    Theme::global_mut(cx).notification.margins.bottom = px(52.);
    wear(&Palette::default(), cx);
}

pub fn wear(p: &Palette, cx: &mut App) {
    let p = *p;
    let c = |color| -> Hsla { Hsla::from(color) };
    let faint = |color, share| c(mix(color, CLEAR, share));
    Theme::update(cx, move |t| {
        t.radius = px(p.radius.min(8.));
        t.radius_lg = px(p.radius);
        t.font_size = px(16.);
        t.mono_font_family = crate::card::MONO.into();
        t.mono_font_size = px(12.);
        t.shadow = false;
        // Code is coloured for the ground it sits on.
        t.highlight_theme = if p.light() { HighlightTheme::default_light() } else { HighlightTheme::default_dark() };

        let k = &mut t.colors;
        // The board paints its own backdrop, and the kit's root stays out of its way.
        k.background = c(CLEAR);
        k.foreground = c(p.ink);
        k.border = c(p.line);
        k.input = c(p.line);
        k.ring = c(p.accent);
        k.caret = c(p.accent);
        k.selection = faint(p.accent, 0.35);
        k.overlay = faint(BLACK, 0.6);
        k.link = c(p.review);
        k.link_hover = c(p.review);
        k.link_active = c(p.review);
        k.muted = c(p.panel);
        k.muted_foreground = c(p.ink_faint);
        k.accent = c(p.card_hi);
        k.accent_foreground = c(p.ink);
        k.popover = c(p.panel);
        k.popover_foreground = c(p.ink);

        k.primary = c(p.accent);
        k.primary_hover = c(p.accent_lt);
        k.primary_active = c(p.accent_dk);
        k.primary_foreground = c(p.bg);
        k.secondary = c(p.card);
        k.secondary_hover = c(p.card_hi);
        k.secondary_active = c(p.card_hi);
        k.secondary_foreground = c(p.ink);
        k.danger = c(p.bad);
        k.danger_foreground = c(p.bg);
        k.success = c(p.good);
        k.success_foreground = c(p.bg);
        k.info = c(p.review);
        k.info_foreground = c(p.bg);
        k.warning = c(p.mine);
        k.warning_foreground = c(p.bg);

        k.list = c(CLEAR);
        k.list_hover = c(p.card_hi);
        k.list_active = faint(p.accent, 0.18);
        k.list_active_border = c(p.accent);

        k.scrollbar = c(CLEAR);
        k.scrollbar_thumb = faint(p.ink_faint, 0.55);
        k.scrollbar_thumb_hover = c(p.ink_dim);

        k.tab = c(CLEAR);
        k.tab_bar = c(CLEAR);
        k.tab_active = c(p.card_hi);
        k.tab_foreground = c(p.ink_dim);
        k.tab_active_foreground = c(p.ink);

        k.switch = c(p.line);
        k.switch_thumb = c(p.ink);
        k.slider_bar = c(p.accent);
        k.slider_thumb = c(p.ink);
        k.window_border = c(CLEAR);
    });
}

/// The kit's bare button, laid out as a plain box would be. It brings the press and the
/// accessibility role. The board keeps the keyboard, so a press leaves focus where it is.
pub fn button(id: impl Into<gpui::ElementId>) -> gpui::base::Button {
    use gpui::Styled as _;
    gpui::base::Button::new(id).focusable(false).justify_start().line_height(gpui::phi())
}

/// An icon and the words beside it, for the inside of a chip. Words too long for the chip are cut.
pub fn marked(icon: IconName, words: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w(px(0.))
        .child(sign(icon, 11.).flex_none())
        .child(div().min_w(px(0.)).truncate().child(words.into()))
}

/// A Lucide icon at the size of the words beside it. It takes their color.
pub fn sign(name: IconName, size: f32) -> Icon {
    Icon::new(name).with_size(px(size))
}

/// What a button says: its words, with an icon ahead of them or not.
/// With no words it is the icon alone.
/// Two spaces set off the key that presses the button, and that key is drawn dimmer.
pub struct Label {
    icon: Option<IconName>,
    words: SharedString,
}

impl From<&'static str> for Label {
    fn from(words: &'static str) -> Self {
        Self { icon: None, words: words.into() }
    }
}

impl From<String> for Label {
    fn from(words: String) -> Self {
        Self { icon: None, words: words.into() }
    }
}

impl From<SharedString> for Label {
    fn from(words: SharedString) -> Self {
        Self { icon: None, words }
    }
}

impl<W: Into<SharedString>> From<(IconName, W)> for Label {
    fn from((icon, words): (IconName, W)) -> Self {
        Self { icon: Some(icon), words: words.into() }
    }
}

impl Label {
    pub fn draw(self) -> gpui::Div {
        let (words, key) = match self.words.split_once("  ") {
            Some((words, key)) if !words.is_empty() => {
                (SharedString::from(words.to_string()), Some(SharedString::from(key.trim().to_string())))
            }
            _ => (self.words, None),
        };
        let alone = words.is_empty();
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(self.icon.map(|icon| sign(icon, if alone { 14. } else { 12. }).flex_none()))
            .when(!alone, |label| label.child(words))
            .children(key.map(|key| div().flex_none().opacity(0.6).child(key)))
    }
}

/// A wide space, which gives a button that holds only an icon the height of a label.
pub const ROOM: &str = "\u{2003}";

/// An icon in the middle of a button whose label is [`ROOM`].
pub fn over(name: IconName) -> gpui::Div {
    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(sign(name, 14.))
}

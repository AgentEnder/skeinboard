//! The theme picker: packs down the left, the chosen pack's variations on the
//! right. Nothing chosen means chance picks, and every choice can be cleared.

use gpui::assets::IconName;
use gpui::component::Sizable as _;
use gpui::component::scroll::ScrollableElement as _;
use gpui::component::switch::Switch;
use gpui::{
    AnyElement, Context, FontWeight, SharedString, div, img, linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::BoardView;
use crate::card::{MONO, bevel, lettering};
use crate::kit::sign;
use crate::menubar::Command;
use crate::overlay::tip;
use crate::theme::{BLACK, CLEAR, Pack, Variation, WHITE, alpha, mix};

impl BoardView {
    /// The picker's own button look: the board's key, wide and left-aligned,
    /// with a bar down its left edge when it is the chosen one.
    fn pick_row(&self, id: String, chosen: bool) -> gpui::base::Button {
        let p = self.palette;
        let name = id.clone();
        crate::kit::button(SharedString::from(id))
            .debug_selector(move || name)
            .relative()
            .rounded(px(7.))
            .border_1()
            .border_color(if chosen { p.accent } else { p.bg })
            .border_l(px(3.))
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.card, 1.)))
            .shadow(bevel(0.09, 0.4))
            .font_family(MONO)
            .text_color(p.ink_dim)
            .cursor_pointer()
            .hover(|row| row.text_color(p.ink).top(px(-1.)))
            .active(|row| row.top(px(1.)))
            .on_hover(self.hover_sound())
    }

    /// A switch that says its state in words and moves a knob, so it reads
    /// without relying on colour.
    pub fn switch(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        word: Option<&'static str>,
        about: Option<&'static str>,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::Div {
        let id: SharedString = id.into();
        let name = format!("btn-{id}");
        let flip = std::rc::Rc::new(flip);
        let turn = flip.clone();
        // The kit fixes the size of a switch's own label, so the word is drawn here and pressed like one.
        let word_id = SharedString::from(format!("{id}-word"));
        let written = word.map(|word| {
            div().id(word_id).cursor_pointer().child(word).on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                turn(view, cx);
            }))
        });
        let switch = Switch::new(id)
            .checked(on)
            .when_some(word, |switch, word| switch.accessibility_label(word))
            .small()
            .on_click(cx.listener(move |view, _: &bool, _, cx| {
                view.audio.play("press");
                flip(view, cx);
            }));
        div()
            .debug_selector(move || name)
            .flex()
            .flex_none()
            .font_family(MONO)
            .text_size(px(12.))
            .items_center()
            .gap(px(8.))
            .child(switch.when_some(about, |switch, about| switch.tooltip(about)))
            .children(written)
    }

    /// The right-hand end of a section's heading: a way back to chance when
    /// something is pinned, and otherwise what chance is doing.
    fn chance(
        &self,
        id: &'static str,
        pinned: bool,
        words: &'static str,
        cx: &mut Context<Self>,
        clear: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        let p = self.palette;
        if pinned {
            return self
                .button(id, (IconName::Shuffle, "random"))
                .ml_auto()
                .px(px(8.))
                .py(px(4.))
                .text_size(px(10.))
                .tooltip(tip("go back to a random pick"))
                .on_click(cx.listener(move |view, _, _, cx| clear(view, cx)))
                .into_any_element();
        }
        div()
            .ml_auto()
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child(crate::kit::marked(IconName::Shuffle, words))
            .into_any_element()
    }

    fn pack_button(&self, pack: &Pack, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let pinned = self.settings.get("pinnedTheme") == Some(pack.id.as_str());
        let now = self.pack.as_ref().is_some_and(|current| current.id == pack.id);
        let id = pack.id.clone();
        self.pick_row(format!("pack-{}", pack.id), pinned)
            .when(now, |row| row.border_color(p.accent))
            .gap(px(10.))
            .px(px(10.))
            .py(px(8.))
            .tooltip(tip(pack.manifest.blurb.clone()))
            .children(pack.icon("logo").map(|path| img(path).size(px(28.)).flex_none()))
            .child(
                div().relative().flex().flex_col().flex_1().min_w(px(0.)).gap(px(2.)).child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if now { p.accent_lt } else { p.ink })
                        .child(SharedString::from(pack.manifest.name.clone())),
                ),
            )
            .children(pinned.then(|| div().relative().flex_none().text_color(p.accent).child(sign(IconName::Pin, 13.))))
            // Pressing the pinned pack again lets chance choose once more.
            .on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                view.choose_theme(if pinned { None } else { Some(&id) }, cx);
            }))
            .into_any_element()
    }

    /// A collection's heading, and its packs under it while it is open.
    fn shelf(&self, name: &str, held: &[&Pack], cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let here = |id: &str| held.iter().any(|pack| pack.id == id);
        let holds_now = self.pack.as_ref().is_some_and(|now| here(&now.id));
        let open = self.folds.get(name).copied().unwrap_or(holds_now);
        let key = name.to_string();
        let id = format!("shelf-{name}");
        let debug = id.clone();
        let head = crate::kit::button(SharedString::from(id))
            .debug_selector(move || debug)
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(6.))
            .py(px(6.))
            .rounded(px(p.corner(6.)))
            .text_color(if holds_now { p.accent_lt } else { p.ink_dim })
            .cursor_pointer()
            .hover(|head| head.bg(p.card_hi).text_color(p.ink))
            .on_hover(self.hover_sound())
            .child(sign(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 13.).flex_none())
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(p.label_font())
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(name.to_string())),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(p.ink_faint)
                    .child(SharedString::from(held.len().to_string())),
            )
            // Shut, a collection shows whose it is by their logos.
            .when(!open, |head| {
                head.child(div().flex().flex_none().items_center().gap(px(3.)).ml_auto().children(
                    held.iter().take(6).filter_map(|pack| pack.icon("logo")).map(|path| img(path).size(px(18.))),
                ))
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                view.folds.insert(key.clone(), !open);
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(5.))
            .child(head)
            .when(open, |shelf| {
                shelf.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .ml(px(11.))
                        .pl(px(9.))
                        .border_l_1()
                        .border_color(p.line)
                        .children(held.iter().map(|pack| self.pack_button(pack, cx))),
                )
            })
            .into_any_element()
    }

    fn backdrop_tile(&self, pack: &Pack, backdrop: &Variation, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let pinned = self.settings.get(&format!("pin:backdrop:{}", pack.id)) == Some(backdrop.src.as_str());
        let showing = self.backdrop_src.as_deref() == Some(backdrop.src.as_str());
        let src = backdrop.src.clone();
        let label = backdrop.label();
        let height = width * 10. / 16.;
        let thumb = if backdrop.is_video() {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BLACK, 0.18))
                .text_color(p.ink_dim)
                .child(crate::kit::sign(IconName::Play, 28.))
                .into_any_element()
        } else {
            img(pack.asset(&backdrop.src)).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element()
        };
        div()
            .id(SharedString::from(format!("backdrop-{}", backdrop.src)))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(8.))
            .border_2()
            .border_color(if pinned { p.accent } else { p.line })
            .overflow_hidden()
            .cursor_pointer()
            .when(pinned, |tile| {
                tile.shadow(vec![gpui::BoxShadow {
                    inset: false,
                    color: mix(p.accent, CLEAR, 0.45).into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                }])
            })
            .tooltip(tip(label.clone()))
            .child(thumb)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px(px(8.))
                    .pt(px(14.))
                    .pb(px(6.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(alpha(BLACK, 0.), 0.),
                        linear_color_stop(alpha(BLACK, 0.82), 1.),
                    ))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(WHITE)
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    // Kept is a thick frame and a pin, so it does not rest on colour.
                    .child(match pinned {
                        true => crate::kit::marked(IconName::Pin, label),
                        false => div().child(SharedString::from(label)),
                    }),
            )
            .when(showing, |tile| {
                tile.child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .right(px(6.))
                        .px(px(6.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .bg(p.accent)
                        .font_family(MONO)
                        .text_size(px(9.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(0x111111))
                        .child("showing"),
                )
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                view.pin_slot("backdrop", if pinned { None } else { Some(&src) }, cx);
            }))
            .into_any_element()
    }

    fn track_tile(&self, pack: &Pack, track: &Variation, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let pinned = self.settings.get(&format!("pin:music:{}", pack.id)) == Some(track.src.as_str());
        let playing = self.track_src.as_deref() == Some(track.src.as_str());
        let src = track.src.clone();
        self.pick_row(format!("track-{}", track.src), pinned)
            .flex_none()
            .w(px(width))
            .gap(px(8.))
            .px(px(11.))
            .py(px(9.))
            .text_size(px(12.))
            .when(pinned, |row| row.text_color(p.ink))
            .child(div().relative().flex_none().text_color(if playing { p.accent_lt } else { p.ink_faint }).child(
                sign(
                    match (playing, self.audio.muted()) {
                        (true, false) => IconName::Volume2,
                        (true, true) => IconName::VolumeX,
                        _ => IconName::Music,
                    },
                    14.,
                ),
            ))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .child(SharedString::from(track.label())),
            )
            .when(pinned, |row| {
                row.child(div().relative().flex_none().text_color(p.accent).child(sign(IconName::Pin, 13.)))
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                view.audio.play("press");
                view.pin_slot("music", if pinned { None } else { Some(&src) }, cx);
            }))
            .into_any_element()
    }

    pub fn picker(&self, viewport: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(pack) = self.pack.clone() else { return div().into_any_element() };
        let width = (f32::from(viewport.width) * 0.94).min(1060.);
        let height = (f32::from(viewport.height) * 0.86).min(700.);
        // The grids fill the width with as many columns as fit, as the web
        // board's `auto-fill` did.
        // A few pixels are held back, so rounding never pushes the last tile of a row onto the next.
        let inner = width - 320. - 44. - 4.;
        let columns = |least: f32, gap: f32| {
            let count = ((inner + gap) / (least + gap)).floor().max(1.);
            (inner - gap * (count - 1.)) / count
        };
        let (tile, track) = (columns(150., 9.), columns(200., 7.));

        let heading = |text: &'static str| {
            div()
                .font_family(MONO)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.ink_dim)
                .child(text)
        };
        let section = || div().flex().items_center().gap(px(10.)).mt(px(16.)).mb(px(9.)).min_h(px(22.));
        let pinned_theme = self.settings.get("pinnedTheme").is_some();
        let pinned_backdrop = self.settings.get(&format!("pin:backdrop:{}", pack.id)).is_some();
        let pinned_track = self.settings.get(&format!("pin:music:{}", pack.id)).is_some();

        let (loose, shelves) = crate::theme::shelved(&self.packs);
        let side = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(320.))
            .min_h(px(0.))
            .pt(px(18.))
            .pr(px(12.))
            .pb(px(14.))
            .pl(px(16.))
            .bg(mix(p.bg, CLEAR, 0.55))
            .border_r_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .mx(px(4.))
                    .mb(px(12.))
                    .min_h(px(22.))
                    .child(lettering("themes", 13., &p))
                    .child(
                        self.chance("theme-clear", pinned_theme, "random", cx, |view, cx| view.choose_theme(None, cx)),
                    ),
            )
            .child(
                div()
                    .id("picker-packs")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .gap(px(5.))
                    .pr(px(4.))
                    .overflow_y_scrollbar()
                    // A shut collection is one row, so the collections go first and hide nothing.
                    .children(shelves.iter().map(|(name, held)| self.shelf(name, held, cx)))
                    .children(loose.iter().map(|pack| self.pack_button(pack, cx))),
            )
            .when(!self.broken_packs.is_empty(), |side| {
                side.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .mt(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_dashed()
                        .border_color(p.bad)
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(p.ink_dim)
                        .children(self.broken_packs.iter().map(|broken| {
                            let more = broken.problems.len().saturating_sub(1);
                            let first = broken.problems.first().cloned().unwrap_or_default();
                            let tail = if more > 0 { format!(" (and {more} more)") } else { String::new() };
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .text_color(p.bad)
                                        .font_weight(FontWeight::BOLD)
                                        .child(SharedString::from(broken.id.clone())),
                                )
                                .child(SharedString::from(format!("could not be loaded: {first}{tail}")))
                        })),
                )
            });

        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .pt(px(18.))
                    .px(px(22.))
                    .pb(px(14.))
                    .border_b_1()
                    .border_color(p.line)
                    .children(pack.icon("logo").map(|path| img(path).size(px(34.)).flex_none()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .children(pack.manifest.collection.clone().map(|collection| {
                                div()
                                    .font_family(MONO)
                                    .text_size(px(10.))
                                    .text_color(p.ink_faint)
                                    .child(SharedString::from(collection))
                            }))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.accent_lt)
                                    .child(SharedString::from(pack.manifest.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.ink_faint)
                                    .child(SharedString::from(pack.manifest.blurb.clone())),
                            ),
                    ),
            )
            .child(
                div()
                    .id("picker-body")
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(22.))
                    .pt(px(4.))
                    .pb(px(16.))
                    .overflow_y_scrollbar()
                    .child(
                        section()
                            .child(heading("backdrop"))
                            .child(self.switch(
                                "backdrop-switch",
                                self.backdrop_on,
                                None,
                                Some("show or hide the backdrop (v)"),
                                cx,
                                |view, cx| {
                                    view.toggle_backdrop();
                                    cx.notify();
                                },
                            ))
                            .child(self.chance("backdrop-clear", pinned_backdrop, "random", cx, |view, cx| {
                                view.pin_slot("backdrop", None, cx)
                            })),
                    )
                    .child(div().flex().flex_wrap().gap(px(9.)).children(
                        pack.manifest.backdrops.iter().map(|backdrop| self.backdrop_tile(&pack, backdrop, tile, cx)),
                    ))
                    .child(
                        section()
                            .child(heading("sound"))
                            .child(self.switch(
                                "sound-switch",
                                !self.audio.muted(),
                                None,
                                Some("mute or unmute (m)"),
                                cx,
                                |view, cx| view.toggle_mute(cx),
                            ))
                            .child(
                                self.button("mixer-open", (IconName::SlidersHorizontal, "mixer\u{2026}"))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_size(px(10.))
                                    .tooltip(tip("set the level of each sound and track"))
                                    .on_click(cx.listener(|view, _, _, cx| view.run(Command::Mixer, cx))),
                            )
                            .child(self.chance("music-clear", pinned_track, "random", cx, |view, cx| {
                                view.pin_slot("music", None, cx)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(7.))
                            .children(pack.manifest.music.iter().map(|m| self.track_tile(&pack, m, track, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .px(px(22.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(self.gold("picker-done", "done").on_click(cx.listener(|view, _, _, cx| {
                        view.picking = false;
                        cx.notify();
                    }))),
            );

        div()
            .id("picker")
            .relative()
            .flex()
            .w(px(width))
            .h(px(height))
            .rounded(px(13.))
            .border_1()
            .border_color(p.accent_dk)
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .overflow_hidden()
            // A click inside the box is not a click on the shade.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(side)
            .child(main)
            .into_any_element()
    }
}

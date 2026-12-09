//! The sound mixer: a level and a switch for each sound effect and each music
//! track, under one master for effects and one for music.
//!
//! Effects are kept by name, so a setting carries across packs. Tracks are
//! kept by pack and file.

use std::collections::HashMap;

use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, SharedString, canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative,
};

use crate::BoardView;
use crate::card::{MONO, lettering};
use crate::overlay::tip;
use crate::settings::Settings;
use crate::theme::{BLACK, alpha, mix};

pub const MASTER_SFX: &str = "mix:master:sfx";
pub const MASTER_MUSIC: &str = "mix:master:music";

/// The channel an effect is mixed on. Every column's arrival sound shares one.
pub fn sfx_key(name: &str) -> String {
    if name.starts_with("col:") { "mix:sfx:column".into() } else { format!("mix:sfx:{name}") }
}

pub fn music_key(pack: &str, src: &str) -> String {
    format!("mix:music:{pack}:{src}")
}

/// One row of the mixer. It is stored as `<percent>,on` or `<percent>,off`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Channel {
    /// 0 to 100.
    pub level: u8,
    pub on: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Self { level: 100, on: true }
    }
}

impl Channel {
    fn parse(text: &str) -> Option<Self> {
        let (level, on) = text.split_once(',')?;
        let on = match on {
            "on" => true,
            "off" => false,
            _ => return None,
        };
        Some(Self { level: level.parse::<u8>().ok()?.min(100), on })
    }

    fn stored(self) -> String {
        format!("{},{}", self.level, if self.on { "on" } else { "off" })
    }

    pub fn gain(self) -> f32 {
        if self.on { f32::from(self.level) / 100.0 } else { 0.0 }
    }
}

/// Every channel that is away from its default, by settings key.
#[derive(Debug, Clone, Default)]
pub struct Mix {
    channels: HashMap<String, Channel>,
}

impl Mix {
    pub fn load(settings: &Settings) -> Self {
        let channels = settings
            .starting_with("mix:")
            .filter_map(|(key, value)| Some((key.to_string(), Channel::parse(value)?)))
            .collect();
        Self { channels }
    }

    pub fn channel(&self, key: &str) -> Channel {
        self.channels.get(key).copied().unwrap_or_default()
    }

    /// Set a channel and store it. A channel at its default is forgotten.
    pub fn set(&mut self, settings: &mut Settings, key: &str, channel: Channel) {
        if channel == Channel::default() {
            self.channels.remove(key);
            settings.set(key, None);
        } else {
            self.channels.insert(key.to_string(), channel);
            settings.set(key, Some(&channel.stored()));
        }
    }

    /// What an effect's volume is multiplied by. Zero when it is switched off.
    pub fn sfx_gain(&self, name: &str) -> f32 {
        self.channel(MASTER_SFX).gain() * self.channel(&sfx_key(name)).gain()
    }

    /// What a track's volume is multiplied by. Zero when it is switched off.
    pub fn music_gain(&self, pack: &str, src: &str) -> f32 {
        self.channel(MASTER_MUSIC).gain() * self.channel(&music_key(pack, src)).gain()
    }
}

/// The level bar being dragged: its channel and where the bar is.
pub type Sliding = (String, Bounds<Pixels>);

const BAR_WIDTH: f32 = 190.;

fn level_at(bar: Bounds<Pixels>, at: Point<Pixels>) -> u8 {
    (((at.x - bar.left()) / bar.size.width).clamp(0., 1.) * 100.).round() as u8
}

/// One row of the panel.
struct Strip {
    /// Names the row's switch, bar and play button for the tests.
    id: String,
    key: String,
    label: String,
    /// The effect the play button plays.
    preview: Option<String>,
    playing: bool,
    /// False under a master that is switched off.
    live: bool,
}

impl BoardView {
    fn set_channel(&mut self, key: &str, channel: Channel, cx: &mut Context<Self>) {
        let settings = &mut self.settings;
        self.audio.remix(|mix| mix.set(settings, key, channel));
        cx.notify();
    }

    fn slide(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((key, bar)) = self.sliding.clone() else { return };
        let channel = self.audio.mix().channel(&key);
        let level = level_at(bar, at);
        if channel.level != level {
            self.set_channel(&key, Channel { level, ..channel }, cx);
        }
    }

    fn level_bar(&self, strip: &Strip, channel: Channel) -> gpui::Div {
        let p = self.palette;
        let name = format!("mix-level-{}", strip.id);
        let (view, key) = (self.this.clone(), strip.key.clone());
        let fill = if channel.on && strip.live { mix(p.accent, p.line, 0.75) } else { p.ink_faint };
        div()
            .debug_selector(move || name)
            .relative()
            .flex_none()
            .w(px(BAR_WIDTH))
            .h(px(12.))
            .rounded(px(6.))
            .bg(alpha(BLACK, 0.4))
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .cursor_pointer()
            .child(div().h_full().w(relative(f32::from(channel.level) / 100.)).bg(fill))
            .child(
                // The bar's place is known only at paint, so the press is taken there.
                canvas(
                    |_, _, _| {},
                    move |bar, _, window, _| {
                        let shown = window.content_mask().bounds;
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                            let inside = bar.contains(&event.position) && shown.contains(&event.position);
                            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !inside {
                                return;
                            }
                            view.update(cx, |view, cx| {
                                view.sliding = Some((key.clone(), bar));
                                view.slide(event.position, cx);
                            })
                            .ok();
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    fn strip(&self, strip: Strip, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let channel = self.audio.mix().channel(&strip.key);
        let heard = channel.on && strip.live;
        let key = strip.key.clone();
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(7.))
            .bg(alpha(BLACK, 0.16))
            .font_family(MONO)
            .text_size(px(12.))
            .text_color(if heard { p.ink } else { p.ink_faint })
            .child(
                self.switch(format!("mix-on-{}", strip.id), channel.on, if channel.on { "on" } else { "off" })
                    .w(px(64.))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_channel(&key, Channel { on: !channel.on, ..channel }, cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .child(SharedString::from(strip.label.clone())),
            )
            .when(strip.playing, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .text_color(p.accent_lt)
                        .child(if heard && !self.audio.muted() { "playing" } else { "selected" }),
                )
            })
            .children(strip.preview.clone().map(|name| {
                self.button(format!("mix-play-{}", strip.id), "\u{25b6}")
                    .px(px(7.))
                    .py(px(3.))
                    .text_size(px(9.))
                    .tooltip(tip("play it at this level", &p))
                    .on_click(cx.listener(move |view, _, _, _| view.audio.play(&name)))
            }))
            .child(self.level_bar(&strip, channel))
            .child(
                div()
                    .flex_none()
                    .w(px(34.))
                    .flex()
                    .justify_end()
                    .text_size(px(11.))
                    .text_color(p.ink_dim)
                    .child(SharedString::from(format!("{}%", channel.level))),
            )
            .into_any_element()
    }

    pub fn mixer_layer(&self, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.mixing {
            return None;
        }
        let p = self.palette;
        let width = (f32::from(viewport.width) * 0.94).min(620.);
        let height = (f32::from(viewport.height) * 0.86).min(700.);
        let mix = self.audio.mix();
        let (sfx_on, music_on) = (mix.channel(MASTER_SFX).on, mix.channel(MASTER_MUSIC).on);
        let muted = self.audio.muted();

        let master = |id: &str, key: &str, label: &str| Strip {
            id: id.into(),
            key: key.into(),
            label: label.into(),
            preview: None,
            playing: false,
            live: true,
        };
        // The column sounds come last and share a channel, so they make one
        // row. Its play button plays the first of them.
        let mut effects: Vec<Strip> = Vec::new();
        for name in self.audio.sounds() {
            let key = sfx_key(&name);
            if effects.iter().any(|strip| strip.key == key) {
                continue;
            }
            let column = name.starts_with("col:");
            effects.push(Strip {
                id: if column { "sfx-column".into() } else { format!("sfx-{name}") },
                key,
                label: if column { "column enter".into() } else { name.clone() },
                preview: Some(name),
                playing: false,
                live: sfx_on,
            });
        }
        let tracks: Vec<Strip> = self
            .pack
            .iter()
            .flat_map(|pack| pack.manifest.music.iter().map(move |track| (pack, track)))
            .map(|(pack, track)| Strip {
                id: format!("music-{}", track.src),
                key: music_key(&pack.id, &track.src),
                label: track.label(),
                preview: None,
                playing: self.track_src.as_deref() == Some(track.src.as_str()),
                live: music_on,
            })
            .collect();

        let heading = |text: &'static str| {
            div()
                .mt(px(14.))
                .mb(px(2.))
                .font_family(MONO)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.ink_dim)
                .child(text)
        };
        let none = |text: &'static str| div().px(px(10.)).text_size(px(12.)).text_color(p.ink_faint).child(text);
        let rows = |strips: Vec<Strip>, cx: &mut Context<Self>| -> Vec<AnyElement> {
            strips.into_iter().map(|strip| self.strip(strip, cx)).collect()
        };
        let pack_name = self.pack.as_ref().map(|pack| pack.manifest.name.clone()).unwrap_or_default();
        let close = |view: &mut Self, cx: &mut Context<Self>| {
            view.mixing = false;
            view.sliding = None;
            cx.notify();
        };

        let panel = div()
            .id("mixer")
            .relative()
            .flex()
            .flex_col()
            .w(px(width))
            .max_h(px(height))
            .rounded(px(13.))
            .border_1()
            .border_color(p.accent_dk)
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .overflow_hidden()
            // A press inside the box is not a press on the shade.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .pt(px(16.))
                    .px(px(20.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(lettering("sound mixer", 13., &p))
                    .child(
                        div()
                            .ml(px(8.))
                            .text_size(px(12.))
                            .text_color(p.ink_faint)
                            .child(SharedString::from(pack_name)),
                    )
                    .child(
                        self.switch("mixer-sound", !muted, if muted { "muted" } else { "on" })
                            .ml_auto()
                            .tooltip(tip("sound effects and music \u{2014} press m", &p))
                            .on_click(cx.listener(|view, _, _, cx| view.toggle_mute(cx))),
                    ),
            )
            .child(
                div()
                    .id("mixer-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .gap(px(4.))
                    .px(px(20.))
                    .pb(px(14.))
                    .overflow_y_scroll()
                    .child(heading("MASTER"))
                    .children(rows(
                        vec![
                            master("master-sfx", MASTER_SFX, "all effects"),
                            master("master-music", MASTER_MUSIC, "music"),
                        ],
                        cx,
                    ))
                    .child(heading("EFFECTS"))
                    .when(effects.is_empty(), |body| body.child(none("this theme has no sound effects")))
                    .children(rows(effects, cx))
                    .child(heading("MUSIC"))
                    .when(tracks.is_empty(), |body| body.child(none("this theme has no music")))
                    .children(rows(tracks, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(p.line)
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(p.ink_faint)
                    .child("effects are kept by name across themes; music is kept per track")
                    .child(
                        self.gold("mixer-done", "done").on_click(cx.listener(move |view, _, _, cx| close(view, cx))),
                    ),
            )
            .child(
                // A drag follows the pointer wherever it goes, until the button comes up.
                canvas(|_, _, _| {}, {
                    let view = self.this.clone();
                    move |_, _, window, _| {
                        let dragged = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            dragged
                                .update(cx, |view, cx| {
                                    if event.dragging() {
                                        view.slide(event.position, cx);
                                    } else {
                                        view.sliding = None;
                                    }
                                })
                                .ok();
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                            view.update(cx, |view, _| view.sliding = None).ok();
                        });
                    }
                })
                .absolute()
                .size_0(),
            );

        Some(
            div()
                .id("mixer-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x04060cbd))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, _, cx| close(view, cx)))
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> std::path::PathBuf {
        let file = std::env::temp_dir().join(format!("skeinboard-mixer-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        file
    }

    #[test]
    fn gain_is_the_master_times_the_channel() {
        let mut settings = Settings::default();
        let mut mix = Mix::default();
        assert_eq!(mix.sfx_gain("act"), 1.0);
        assert_eq!(mix.music_gain("pack", "song.mp3"), 1.0);

        mix.set(&mut settings, MASTER_SFX, Channel { level: 50, on: true });
        mix.set(&mut settings, &sfx_key("act"), Channel { level: 40, on: true });
        assert!((mix.sfx_gain("act") - 0.2).abs() < 1e-6);
        assert_eq!(mix.sfx_gain("hover"), 0.5);
        assert_eq!(mix.music_gain("pack", "song.mp3"), 1.0, "the effects master leaves music alone");

        mix.set(&mut settings, &music_key("pack", "song.mp3"), Channel { level: 30, on: true });
        mix.set(&mut settings, MASTER_MUSIC, Channel { level: 50, on: true });
        assert!((mix.music_gain("pack", "song.mp3") - 0.15).abs() < 1e-6);
        assert_eq!(mix.music_gain("other", "song.mp3"), 0.5, "a track is kept per pack");
    }

    #[test]
    fn every_column_sound_is_mixed_on_one_channel() {
        let mut settings = Settings::default();
        let mut mix = Mix::load(&settings);
        assert_eq!(sfx_key("col:mine"), sfx_key("col:todo"));
        mix.set(&mut settings, &sfx_key("col:mine"), Channel { level: 50, on: true });
        assert_eq!(mix.sfx_gain("col:todo"), 0.5);
        assert_eq!(mix.sfx_gain("act"), 1.0);
    }

    #[test]
    fn a_channel_or_its_master_switched_off_is_silent() {
        let mut settings = Settings::default();
        let mut mix = Mix::default();
        mix.set(&mut settings, &sfx_key("act"), Channel { level: 100, on: false });
        assert_eq!((mix.sfx_gain("act"), mix.sfx_gain("scan")), (0.0, 1.0));
        mix.set(&mut settings, MASTER_SFX, Channel { level: 80, on: false });
        assert_eq!(mix.sfx_gain("scan"), 0.0);
        mix.set(&mut settings, MASTER_MUSIC, Channel { level: 80, on: false });
        assert_eq!(mix.music_gain("pack", "song.mp3"), 0.0);
    }

    #[test]
    fn channels_survive_a_reload_and_a_default_is_forgotten() {
        let file = store("reload");
        let mut settings = Settings::load(file.clone());
        let mut mix = Mix::load(&settings);
        mix.set(&mut settings, &sfx_key("col:mine"), Channel { level: 35, on: false });
        mix.set(&mut settings, &music_key("pack", "a/b.mp3"), Channel { level: 60, on: true });
        assert_eq!(settings.get("mix:sfx:column"), Some("35,off"));
        assert_eq!(settings.get("mix:music:pack:a/b.mp3"), Some("60,on"));

        let mut settings = Settings::load(file.clone());
        let mut mix = Mix::load(&settings);
        assert_eq!(mix.channel("mix:sfx:column"), Channel { level: 35, on: false });
        assert!((mix.music_gain("pack", "a/b.mp3") - 0.6).abs() < 1e-6);

        mix.set(&mut settings, "mix:sfx:column", Channel::default());
        assert_eq!(settings.get("mix:sfx:column"), None);
        assert_eq!(Mix::load(&Settings::load(file.clone())).channel("mix:sfx:column"), Channel::default());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_stored_value_that_does_not_parse_reads_as_the_default() {
        let file = store("broken");
        let mut settings = Settings::load(file.clone());
        settings.set(MASTER_SFX, Some("loud"));
        settings.set(MASTER_MUSIC, Some("250,on"));
        let mix = Mix::load(&settings);
        assert_eq!(mix.channel(MASTER_SFX), Channel::default());
        assert_eq!(mix.channel(MASTER_MUSIC), Channel { level: 100, on: true });
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_press_on_the_bar_reads_as_a_level() {
        let bar = Bounds::new(gpui::point(px(100.), px(10.)), gpui::size(px(200.), px(12.)));
        let at = |x: f32| level_at(bar, gpui::point(px(x), px(16.)));
        assert_eq!((at(100.), at(150.), at(300.)), (0, 25, 100));
        assert_eq!((at(20.), at(900.)), (0, 100), "a drag past either end stops there");
    }
}

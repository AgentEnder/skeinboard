//! Theme packs, as `skbd themes --json` lists them, and the colours they name.

use gpui::{Hsla, Rgba};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Pack {
    pub id: String,
    pub dir: String,
    pub manifest: Manifest,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Manifest {
    pub name: String,
    pub blurb: String,
    pub tokens: HashMap<String, String>,
    pub hints: HashMap<String, String>,
    /// A pack's own names for the columns, where it gives any.
    pub headings: HashMap<String, String>,
    pub icons: HashMap<String, String>,
    pub motion: HashMap<String, String>,
    pub layout: Layout,
    pub sfx: HashMap<String, String>,
    pub lane_sfx: HashMap<String, String>,
    pub volume: Option<f32>,
    pub music: Vec<Variation>,
    pub music_volume: Option<f32>,
    pub backdrops: Vec<Variation>,
    pub backdrop_dim: Option<f32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Layout {
    pub selection: Option<String>,
    pub density: Option<String>,
    pub pixel_art: bool,
}

/// A backdrop or a music track. A pack may write one as a bare path.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(from = "VariationEntry")]
pub struct Variation {
    pub src: String,
    pub title: Option<String>,
    /// Videos loop unless this is false.
    pub looping: bool,
    /// The still a video that does not loop settles on.
    pub then: Option<String>,
    pub dim: Option<f32>,
    pub volume: Option<f32>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum VariationEntry {
    Path(String),
    Full {
        src: String,
        title: Option<String>,
        #[serde(rename = "loop")]
        looping: Option<bool>,
        then: Option<String>,
        dim: Option<f32>,
        volume: Option<f32>,
    },
}

impl From<VariationEntry> for Variation {
    fn from(entry: VariationEntry) -> Self {
        match entry {
            VariationEntry::Path(src) => Self { src, looping: true, ..Self::default() },
            VariationEntry::Full { src, title, looping, then, dim, volume } => {
                Self { src, title, looping: looping.unwrap_or(true), then, dim, volume }
            }
        }
    }
}

impl Variation {
    pub fn is_video(&self) -> bool {
        let src = self.src.to_lowercase();
        src.ends_with(".mp4") || src.ends_with(".webm")
    }

    /// A name for a variation whose pack did not give one.
    pub fn label(&self) -> String {
        self.title.clone().unwrap_or_else(|| {
            let file = self.src.rsplit('/').next().unwrap_or(&self.src);
            file.rsplit_once('.').map_or(file, |(stem, _)| stem).replace(['-', '_'], " ")
        })
    }
}

impl Pack {
    /// A pack file's path on disk.
    pub fn asset(&self, rel: &str) -> PathBuf {
        PathBuf::from(&self.dir).join(rel)
    }

    /// A slot's icon. A pack that predates a column borrows its `done` icon.
    pub fn icon(&self, slot: &str) -> Option<PathBuf> {
        let icons = &self.manifest.icons;
        icons.get(slot).or_else(|| icons.get("done")).map(|rel| self.asset(rel))
    }
}

/// The theme for this launch: the one asked for, else the pinned one, else
/// one at random that is not the one shown last time.
pub fn pick<'a>(
    packs: &'a [Pack],
    wanted: Option<&str>,
    pinned: Option<&str>,
    last: Option<&str>,
    roll: usize,
) -> Option<&'a Pack> {
    for id in [wanted, pinned].into_iter().flatten() {
        if let Some(pack) = packs.iter().find(|p| p.id == id) {
            return Some(pack);
        }
    }
    let pool: Vec<&Pack> = if packs.len() > 1 {
        packs.iter().filter(|p| Some(p.id.as_str()) != last).collect()
    } else {
        packs.iter().collect()
    };
    if pool.is_empty() { None } else { Some(pool[roll % pool.len()]) }
}

/// A variation for a slot: the pinned one if the pack still has it, else a
/// random one that is not the one used last time.
pub fn pick_variation<'a>(
    all: &'a [Variation],
    pinned: Option<&str>,
    last: Option<&str>,
    roll: usize,
) -> Option<&'a Variation> {
    if let Some(v) = all.iter().find(|v| Some(v.src.as_str()) == pinned) {
        return Some(v);
    }
    let pool: Vec<&Variation> = if all.len() > 1 {
        all.iter().filter(|v| Some(v.src.as_str()) != last).collect()
    } else {
        all.iter().collect()
    };
    if pool.is_empty() { None } else { Some(pool[roll % pool.len()]) }
}

/// A number that differs from one call to the next. Chance here only has to
/// vary, so the clock is enough.
pub fn roll() -> usize {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize / 1000)
}

/// The board's colours. The defaults are the web board's own.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Rgba,
    pub panel: Rgba,
    pub card: Rgba,
    pub card_hi: Rgba,
    pub line: Rgba,
    pub ink: Rgba,
    pub ink_dim: Rgba,
    pub ink_faint: Rgba,
    pub accent: Rgba,
    pub accent_lt: Rgba,
    pub accent_dk: Rgba,
    pub bad: Rgba,
    pub good: Rgba,
    pub todo: Rgba,
    pub community: Rgba,
    pub active: Rgba,
    pub mine: Rgba,
    pub review: Rgba,
    pub radius: f32,
}

impl Default for Palette {
    fn default() -> Self {
        let c = |s| parse_color(s).unwrap();
        Self {
            bg: c("#0a0e1a"),
            panel: c("#121a2e"),
            card: c("#1a2340"),
            card_hi: c("#212c4e"),
            line: c("#2b3759"),
            ink: c("#e9edf7"),
            ink_dim: c("#9aa6bf"),
            ink_faint: c("#64708c"),
            accent: c("#ffcf3f"),
            accent_lt: c("#ffe9a0"),
            accent_dk: c("#9a6f10"),
            bad: c("#ff5f52"),
            good: c("#52e07a"),
            todo: c("#52e07a"),
            community: c("#ff6b9a"),
            active: c("#b06bf0"),
            mine: c("#ff8a4a"),
            review: c("#5ab0ff"),
            radius: 9.0,
        }
    }
}

impl Palette {
    /// A pack's tokens over the defaults. A token that will not parse keeps
    /// the default, so one bad value cannot blank the board.
    pub fn of(pack: &Pack) -> Self {
        let mut p = Self::default();
        let tokens = &pack.manifest.tokens;
        let set = |slot: &mut Rgba, name: &str| {
            if let Some(color) = tokens.get(name).and_then(|v| parse_color(v)) {
                *slot = color;
            }
        };
        set(&mut p.bg, "--bg");
        set(&mut p.panel, "--panel");
        set(&mut p.card, "--card");
        set(&mut p.card_hi, "--card-hi");
        set(&mut p.line, "--line");
        set(&mut p.ink, "--ink");
        set(&mut p.ink_dim, "--ink-dim");
        set(&mut p.ink_faint, "--ink-faint");
        set(&mut p.accent, "--accent");
        set(&mut p.accent_lt, "--accent-lt");
        set(&mut p.accent_dk, "--accent-dk");
        set(&mut p.bad, "--bad");
        set(&mut p.good, "--good");
        set(&mut p.todo, "--todo");
        set(&mut p.community, "--community");
        set(&mut p.active, "--active");
        set(&mut p.mine, "--mine");
        set(&mut p.review, "--review");
        if let Some(px) = tokens.get("--radius").and_then(|v| v.trim_end_matches("px").parse().ok()) {
            p.radius = px;
        }
        p
    }

    pub fn lane(&self, lane: &str) -> Rgba {
        match lane {
            "todo" => self.todo,
            "community" => self.community,
            "active" => self.active,
            "mine" => self.mine,
            "review" => self.review,
            _ => self.good,
        }
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn parse_color(text: &str) -> Option<Rgba> {
    let hex = text.trim().strip_prefix('#')?;
    let wide: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_string(),
        _ => return None,
    };
    let byte = |i: usize| u8::from_str_radix(wide.get(i..i + 2)?, 16).ok().map(|b| b as f32 / 255.0);
    Some(Rgba { r: byte(0)?, g: byte(2)?, b: byte(4)?, a: if wide.len() == 8 { byte(6)? } else { 1.0 } })
}

/// CSS `color-mix(in srgb, a <pct>, b)`, with premultiplied alpha as CSS does.
pub fn mix(a: Rgba, b: Rgba, share_of_a: f32) -> Rgba {
    let (wa, wb) = (share_of_a * a.a, (1.0 - share_of_a) * b.a);
    let alpha = wa + wb;
    if alpha <= 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    }
    Rgba {
        r: (a.r * wa + b.r * wb) / alpha,
        g: (a.g * wa + b.g * wb) / alpha,
        b: (a.b * wa + b.b * wb) / alpha,
        a: alpha,
    }
}

pub const CLEAR: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
pub const BLACK: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
pub const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

pub fn alpha(color: Rgba, a: f32) -> Hsla {
    Hsla::from(Rgba { a, ..color })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.005
    }

    #[test]
    fn hex_colours_parse_in_all_three_lengths() {
        let c = parse_color("#ffd600").unwrap();
        assert!(close(c.r, 1.0) && close(c.g, 0.839) && close(c.b, 0.0) && close(c.a, 1.0));
        assert!(close(parse_color("#fff").unwrap().b, 1.0));
        assert!(close(parse_color("#00000080").unwrap().a, 0.502));
        assert!(parse_color("radial-gradient(1px, #fff, #000)").is_none());
        assert!(parse_color("#12").is_none());
    }

    #[test]
    fn mixing_with_transparent_keeps_the_colour_and_scales_alpha() {
        let m = mix(parse_color("#102030").unwrap(), CLEAR, 0.46);
        assert!(close(m.a, 0.46) && close(m.r, 0x10 as f32 / 255.0));
    }

    #[test]
    fn mixing_two_opaque_colours_is_a_weighted_average() {
        let m = mix(parse_color("#ff0000").unwrap(), parse_color("#0000ff").unwrap(), 0.25);
        assert!(close(m.r, 0.25) && close(m.b, 0.75) && close(m.a, 1.0));
    }

    #[test]
    fn a_variation_reads_as_a_path_or_an_object() {
        let m: Manifest = serde_json::from_str(
            r#"{ "backdrops": ["backdrops/0.jpg", { "src": "backdrops/3.mp4", "title": "Opening", "loop": false, "then": "backdrops/0.jpg", "dim": 0.5 }],
                 "music": [{ "src": "music/my-track_01.mp3", "volume": 0.4 }], "laneSfx": { "todo": "sfx/a.mp3" },
                 "layout": { "selection": "glow", "pixelArt": true }, "musicVolume": 0.2 }"#,
        )
        .unwrap();
        assert!(m.backdrops[0].looping && !m.backdrops[0].is_video());
        assert!(!m.backdrops[1].looping && m.backdrops[1].is_video());
        assert_eq!(m.backdrops[1].then.as_deref(), Some("backdrops/0.jpg"));
        assert_eq!(m.backdrops[1].label(), "Opening");
        assert_eq!(m.music[0].label(), "my track 01");
        assert_eq!(m.lane_sfx["todo"], "sfx/a.mp3");
        assert!(m.layout.pixel_art && m.layout.selection.as_deref() == Some("glow"));
        assert_eq!(m.music_volume, Some(0.2));
    }

    #[test]
    fn a_theme_is_the_asked_one_then_the_pinned_one_then_not_the_last() {
        let packs: Vec<Pack> = ["a", "b", "c"].iter().map(|id| Pack { id: (*id).into(), ..Pack::default() }).collect();
        let id = |p: Option<&Pack>| p.map(|p| p.id.clone());
        assert_eq!(id(pick(&packs, Some("c"), Some("b"), None, 0)), Some("c".into()));
        assert_eq!(id(pick(&packs, Some("gone"), Some("b"), None, 0)), Some("b".into()));
        for roll in 0..6 {
            assert_ne!(id(pick(&packs, None, None, Some("a"), roll)), Some("a".into()));
        }
        assert_eq!(id(pick(&packs[..1], None, None, Some("a"), 5)), Some("a".into()));
        assert_eq!(id(pick(&[], None, None, None, 0)), None);
    }

    #[test]
    fn a_pinned_variation_wins_while_the_pack_still_has_it() {
        let all = vec![
            Variation { src: "x".into(), ..Variation::default() },
            Variation { src: "y".into(), ..Variation::default() },
        ];
        assert_eq!(pick_variation(&all, Some("y"), Some("y"), 0).unwrap().src, "y");
        assert_eq!(pick_variation(&all, Some("gone"), Some("y"), 0).unwrap().src, "x");
        assert!(pick_variation(&[], None, None, 0).is_none());
    }

    #[test]
    fn a_pack_overrides_only_the_tokens_it_parses() {
        let mut pack = Pack::default();
        pack.manifest.tokens.insert("--accent".into(), "#ffd600".into());
        pack.manifest.tokens.insert("--bg".into(), "not a colour".into());
        pack.manifest.tokens.insert("--radius".into(), "14px".into());
        let p = Palette::of(&pack);
        assert!(close(p.accent.g, 0.839));
        assert!(close(p.bg.r, Palette::default().bg.r));
        assert_eq!(p.radius, 14.0);
    }
}

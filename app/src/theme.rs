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
    /// The collection the picker lists this pack under, with the others that name it.
    #[serde(deserialize_with = "word")]
    pub collection: Option<String>,
    pub tokens: HashMap<String, String>,
    /// A pack's own names for the columns, where it gives any.
    pub headings: HashMap<String, String>,
    pub icons: HashMap<String, String>,
    #[serde(deserialize_with = "lenient")]
    pub fonts: Fonts,
    #[serde(deserialize_with = "lenient")]
    pub skin: Skin,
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
    #[serde(deserialize_with = "Chrome::read")]
    pub chrome: Chrome,
    #[serde(deserialize_with = "word")]
    pub edges: Option<String>,
    #[serde(deserialize_with = "word")]
    pub footer: Option<String>,
}

/// The fonts a pack names, and the font files it brings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Fonts {
    pub heading: Option<String>,
    pub body: Option<String>,
    pub files: Vec<String>,
}

/// The pictures a pack draws its chrome with.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Skin {
    /// How many of a picture's pixels make one of the window's points.
    pub scale: Option<f32>,
    /// A picture for the end of each column's title bar.
    pub controls: Option<String>,
    /// `left` puts that picture at the bar's left end.
    pub controls_side: Option<String>,
    pub parts: HashMap<String, SkinPart>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SkinPart {
    pub src: String,
    /// How much of the top, right, bottom and left keeps its size.
    pub slice: [u32; 4],
    pub fill: Option<String>,
}

/// A part of the manifest that reads as empty when it is not what the app
/// expects. A broken pack is listed beside the good ones, and one odd value
/// must not stop the list from parsing.
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).unwrap_or_default())
}

/// A value that is text, or nothing. A broken pack is listed beside the good
/// ones, so a value of another kind must not stop the list from parsing.
fn word<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(serde_json::Value::deserialize(from)?.as_str().map(str::to_string))
}

/// The packs as the picker sorts them: those in no collection, and each collection
/// with its packs, in the order its first pack comes.
pub fn shelved(packs: &[Pack]) -> (Vec<&Pack>, Vec<(&str, Vec<&Pack>)>) {
    let mut loose = Vec::new();
    let mut shelves: Vec<(&str, Vec<&Pack>)> = Vec::new();
    for pack in packs {
        let Some(name) = pack.manifest.collection.as_deref().filter(|name| !name.trim().is_empty()) else {
            loose.push(pack);
            continue;
        };
        match shelves.iter_mut().find(|(shelf, _)| *shelf == name) {
            Some((_, held)) => held.push(pack),
            None => shelves.push((name, vec![pack])),
        }
    }
    (loose, shelves)
}

/// How the columns, cards and bars are painted over a backdrop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Chrome {
    /// The backdrop shows through, blurred.
    #[default]
    Glass,
    /// Opaque, in the pack's own colours.
    Solid,
    /// Solid, with a title bar in the accent colour on each column.
    Window,
}

impl Chrome {
    pub fn solid(self) -> bool {
        self != Self::Glass
    }

    /// A value this does not know reads as glass.
    fn read<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(match word(from)?.as_deref() {
            Some("solid") => Self::Solid,
            Some("window") => Self::Window,
            _ => Self::Glass,
        })
    }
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
    /// A backdrop that repeats at its own size.
    pub tile: bool,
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
        tile: Option<bool>,
    },
}

impl From<VariationEntry> for Variation {
    fn from(entry: VariationEntry) -> Self {
        match entry {
            VariationEntry::Path(src) => Self { src, looping: true, ..Self::default() },
            VariationEntry::Full { src, title, looping, then, dim, volume, tile } => {
                Self { src, title, looping: looping.unwrap_or(true), then, dim, volume, tile: tile.unwrap_or(false) }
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

/// The board's colours and chrome. The default colours are the web board's own.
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
    pub chrome: Chrome,
    /// A column's title bar under `Chrome::Window`: its two shades and its lettering.
    pub title: Rgba,
    pub title_lt: Rgba,
    pub title_ink: Rgba,
    /// The header's and footer's own colour, where the pack gives one, and the text on it.
    pub strip: Option<Rgba>,
    pub strip_ink: Rgba,
    /// Edges are two hard tones, lit from the top left, and not a soft shade.
    pub hard: bool,
    /// The footer is a taskbar, with a start button and a clock.
    pub taskbar: bool,
    /// The pack's fonts, where it names any.
    pub heading_font: Option<&'static str>,
    pub body_font: Option<&'static str>,
}

/// A font name that lives as long as the program, so the palette stays `Copy`.
/// Packs name a handful between them, and each is kept once.
fn font_name(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = names.iter().find(|known| **known == name) {
        return known;
    }
    let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(kept);
    kept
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
            ink_faint: c("#7f8ba7"),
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
            chrome: Chrome::Glass,
            title: c("#ffcf3f"),
            title_lt: c("#ffe9a0"),
            title_ink: c("#0a0e1a"),
            strip: None,
            strip_ink: c("#9aa6bf"),
            hard: false,
            taskbar: false,
            heading_font: None,
            body_font: None,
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
        // What a pack leaves out follows from the colours it did give.
        let given = |name: &str| tokens.get(name).and_then(|v| parse_color(v));
        p.title = given("--title").unwrap_or(p.accent);
        p.title_lt = given("--title-lt").unwrap_or(mix(p.title, p.accent_lt, 0.55));
        p.title_ink = given("--title-ink").unwrap_or(p.bg);
        p.strip = given("--strip");
        p.strip_ink = given("--strip-ink").unwrap_or(p.ink_dim);
        let layout = &pack.manifest.layout;
        p.chrome = layout.chrome;
        p.hard = layout.edges.as_deref() == Some("hard");
        p.taskbar = layout.footer.as_deref() == Some("taskbar");
        let font = |name: &Option<String>| name.as_deref().map(|name| font_name(name.trim()));
        p.heading_font = font(&pack.manifest.fonts.heading);
        p.body_font = font(&pack.manifest.fonts.body);
        p
    }

    /// A corner no rounder than `most`, so small parts follow the pack's corners.
    pub fn corner(&self, most: f32) -> f32 {
        self.radius.min(most)
    }

    /// A pill's corner. A pack with sharp corners has no pills.
    pub fn pill(&self) -> f32 {
        if self.radius < 5. { self.radius } else { 999. }
    }

    /// The font for buttons and labels: the pack's body font, or the fixed-width one.
    pub fn label_font(&self) -> &'static str {
        self.body_font.unwrap_or(crate::card::MONO)
    }

    /// The strong and the quiet text colour on the header and the footer.
    pub fn strip_inks(&self) -> (Rgba, Rgba) {
        match self.strip {
            Some(strip) => (self.strip_ink, mix(self.strip_ink, strip, 0.72)),
            None => (self.ink, self.ink_dim),
        }
    }

    /// Whether the panels are light, with dark ink on them.
    pub fn light(&self) -> bool {
        lightness(self.panel) > 0.5
    }

    /// Whether lists are drawn as a desktop's are: on the lightest ground, the picked row in the accent.
    pub fn listed(&self) -> bool {
        self.chrome == Chrome::Window && self.light()
    }

    /// The shade of a box sunk into a panel, such as a block of code. `depth` is how dark
    /// it is on a dark panel. A light panel takes a fifth of that, or the box turns to mud.
    pub fn well(&self, depth: f32) -> Rgba {
        Rgba { a: if self.light() { depth * 0.2 } else { depth }, ..BLACK }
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

/// How light a colour looks, from 0 to 1.
pub fn lightness(color: Rgba) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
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
                 "layout": { "selection": "glow", "pixelArt": true, "chrome": "window" }, "musicVolume": 0.2 }"#,
        )
        .unwrap();
        assert!(m.backdrops[0].looping && !m.backdrops[0].is_video());
        assert!(!m.backdrops[1].looping && m.backdrops[1].is_video());
        assert_eq!(m.backdrops[1].then.as_deref(), Some("backdrops/0.jpg"));
        assert_eq!(m.backdrops[1].label(), "Opening");
        assert_eq!(m.music[0].label(), "my track 01");
        assert_eq!(m.lane_sfx["todo"], "sfx/a.mp3");
        assert!(m.layout.pixel_art && m.layout.selection.as_deref() == Some("glow"));
        assert_eq!(m.layout.chrome, Chrome::Window);
        assert_eq!(Manifest::default().layout.chrome, Chrome::Glass);
        let odd: Manifest = serde_json::from_str(r#"{ "layout": { "chrome": 7 } }"#).unwrap();
        assert_eq!(odd.layout.chrome, Chrome::Glass);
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

    #[test]
    fn a_palette_knows_its_chrome_and_whether_it_is_light() {
        let mut pack = Pack::default();
        assert!(!Palette::of(&pack).chrome.solid() && !Palette::of(&pack).light());
        pack.manifest.layout.chrome = Chrome::Solid;
        pack.manifest.tokens.insert("--panel".into(), "#d4d0c8".into());
        let p = Palette::of(&pack);
        assert!(p.chrome.solid() && p.light());
    }

    #[test]
    fn a_palette_fills_in_the_bar_colours_a_pack_leaves_out() {
        let mut pack = Pack::default();
        pack.manifest.tokens.insert("--accent".into(), "#0054e3".into());
        pack.manifest.tokens.insert("--bg".into(), "#ffffff".into());
        let p = Palette::of(&pack);
        assert!(close(p.title.b, 0.89) && close(p.title_ink.r, 1.0) && p.strip.is_none());
        assert!(!p.hard && !p.taskbar && p.pill() == 999.);

        pack.manifest.tokens.insert("--title".into(), "#000080".into());
        pack.manifest.tokens.insert("--strip".into(), "#245edb".into());
        pack.manifest.tokens.insert("--strip-ink".into(), "#ffffff".into());
        pack.manifest.tokens.insert("--radius".into(), "2px".into());
        pack.manifest.layout.edges = Some("hard".into());
        pack.manifest.layout.footer = Some("taskbar".into());
        let p = Palette::of(&pack);
        assert!(close(p.title.b, 0.5) && p.strip.is_some() && close(p.strip_inks().0.r, 1.0));
        assert!(p.hard && p.taskbar && p.pill() == 2. && p.corner(4.) == 2.);
    }

    #[test]
    fn a_manifest_reads_its_fonts_its_skin_and_a_tiled_backdrop() {
        let m: Manifest = serde_json::from_str(
            r#"{ "fonts": { "heading": "Face", "files": ["fonts/face.ttf"] },
                 "skin": { "scale": 2, "controls": "skin/c.png",
                           "parts": { "bar": { "src": "skin/bar.png", "slice": [4, 6, 2, 6], "fill": "tile" } } },
                 "backdrops": [{ "src": "backdrops/weave.png", "tile": true }, "backdrops/sky.jpg"] }"#,
        )
        .unwrap();
        assert_eq!((m.fonts.heading.as_deref(), m.fonts.files.len()), (Some("Face"), 1));
        assert_eq!((m.skin.scale, m.skin.parts["bar"].slice), (Some(2.), [4, 6, 2, 6]));
        assert!(m.backdrops[0].tile && !m.backdrops[1].tile);
        // A part of another shape reads as empty, and the rest of the manifest still reads.
        let odd: Manifest = serde_json::from_str(r#"{ "name": "Odd", "fonts": "Tahoma", "skin": [1] }"#).unwrap();
        assert!(odd.name == "Odd" && odd.fonts.heading.is_none() && odd.skin.parts.is_empty());
    }

    #[test]
    fn a_layout_word_of_another_kind_reads_as_nothing() {
        let m: Manifest = serde_json::from_str(r#"{ "layout": { "edges": 3, "footer": "taskbar" } }"#).unwrap();
        assert_eq!((m.layout.edges, m.layout.footer.as_deref()), (None, Some("taskbar")));
    }

    #[test]
    fn a_palette_carries_the_fonts_a_pack_names() {
        let mut pack = Pack::default();
        assert_eq!(Palette::of(&pack).heading_font, None);
        pack.manifest.fonts.heading = Some(" Trebuchet MS ".into());
        let p = Palette::of(&pack);
        assert_eq!((p.heading_font, p.body_font), (Some("Trebuchet MS"), None));
        // The same name is kept once.
        assert!(std::ptr::eq(Palette::of(&pack).heading_font.unwrap(), p.heading_font.unwrap()));
    }

    #[test]
    fn a_light_panel_takes_a_fainter_well_and_lists_as_a_desktop_does_under_window_chrome() {
        let dark = Palette::default();
        assert_eq!(dark.well(0.3).a, 0.3);
        assert!(!dark.listed());

        let light = Palette { panel: WHITE, chrome: Chrome::Window, ..dark };
        assert!((light.well(0.3).a - 0.06).abs() < 1e-6);
        assert!(light.listed());
        assert!(!Palette { chrome: Chrome::Glass, ..light }.listed());
    }

    #[test]
    fn packs_that_name_a_collection_are_listed_together_after_those_that_name_none() {
        let pack = |id: &str, collection: Option<&str>| Pack {
            id: id.into(),
            manifest: Manifest { collection: collection.map(str::to_string), ..Manifest::default() },
            ..Pack::default()
        };
        let packs = [pack("a", Some("Old")), pack("b", None), pack("c", Some("New")), pack("d", Some("Old"))];
        let (loose, shelves) = shelved(&packs);
        let ids = |held: &[&Pack]| held.iter().map(|pack| pack.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&loose), ["b"]);
        let shelves: Vec<_> = shelves.iter().map(|(name, held)| (*name, ids(held))).collect();
        assert_eq!(shelves, [("Old", vec!["a".to_string(), "d".to_string()]), ("New", vec!["c".to_string()])]);

        let read: Manifest = serde_json::from_str(r#"{ "name": "x", "collection": 7 }"#).unwrap();
        assert_eq!(read.collection, None, "a collection that is not text is no collection");
    }
}

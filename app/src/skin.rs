//! A pack's skin: pictures drawn over the chrome in place of its colours.
//!
//! Each picture is cut in nine. The corners keep their size, the edges stretch
//! or repeat along their length, and the middle fills what is left, so one
//! small picture dresses a part of any size.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{IntoElement as _, ParentElement as _, RenderImage, Styled as _, div, px};
use image::{Frame, RgbaImage, imageops};

use crate::theme::{Pack, SkinPart};

/// Drawn pictures kept at once. A window being dragged wider asks for a new
/// size each frame, and past this many the old ones are dropped.
const KEPT: usize = 96;

struct Part {
    pixels: RgbaImage,
    /// How much of the top, right, bottom and left keeps its size, in the picture's pixels.
    slice: [u32; 4],
    tile: bool,
}

/// A picture that sits in a title bar at its own size.
#[derive(Clone)]
pub struct Controls {
    pub path: PathBuf,
    pub width: f32,
    pub height: f32,
    /// At the bar's left end, and not its right.
    pub left: bool,
}

#[derive(Default)]
pub struct Skin {
    parts: HashMap<String, Part>,
    /// How many of a picture's pixels make one of the window's points.
    scale: f32,
    pub controls: Option<Controls>,
    drawn: RefCell<HashMap<(String, u32, u32), Arc<RenderImage>>>,
}

impl Skin {
    /// Read a pack's skin. A picture that will not load leaves its part unskinned.
    pub fn load(pack: &Pack) -> Self {
        let skin = &pack.manifest.skin;
        let scale = skin.scale.filter(|s| *s > 0.).unwrap_or(1.);
        let part = |part: &SkinPart| {
            let pixels = image::open(pack.asset(&part.src)).ok()?.to_rgba8();
            let (w, h) = pixels.dimensions();
            let [t, r, b, l] = part.slice;
            // Slices that meet or cross leave no middle to stretch.
            (l + r < w && t + b < h).then(|| Part {
                pixels,
                slice: part.slice,
                tile: part.fill.as_deref() == Some("tile"),
            })
        };
        let controls = skin.controls.as_ref().and_then(|rel| {
            let path = pack.asset(rel);
            let (w, h) = image::image_dimensions(&path).ok()?;
            let left = skin.controls_side.as_deref() == Some("left");
            Some(Controls { path, width: w as f32 / scale, height: h as f32 / scale, left })
        });
        Self {
            parts: skin.parts.iter().filter_map(|(name, p)| Some((name.clone(), part(p)?))).collect(),
            scale,
            controls,
            drawn: RefCell::default(),
        }
    }

    pub fn has(&self, part: &str) -> bool {
        self.parts.contains_key(part)
    }

    /// A layer that fills its parent with a part's picture, when the pack skins that part.
    pub fn layer(self: &Rc<Self>, part: &'static str) -> Option<gpui::AnyElement> {
        if !self.has(part) {
            return None;
        }
        let skin = self.clone();
        let paint = move |bounds: gpui::Bounds<gpui::Pixels>, _, window: &mut gpui::Window, _: &mut gpui::App| {
            let device = window.scale_factor();
            let (w, h) = (
                (f32::from(bounds.size.width) * device).round() as u32,
                (f32::from(bounds.size.height) * device).round() as u32,
            );
            if let Some(picture) = skin.drawn(part, w, h, device) {
                let _ = window.paint_image(bounds, bounds, gpui::Corners::all(px(0.)), picture, 0, false);
            }
        };
        let layer = div().absolute().top_0().left_0().size_full();
        Some(layer.child(gpui::canvas(|_, _, _| (), paint).size_full()).into_any_element())
    }

    fn drawn(&self, name: &str, w: u32, h: u32, device: f32) -> Option<Arc<RenderImage>> {
        if w == 0 || h == 0 {
            return None;
        }
        let key = (name.to_string(), w, h);
        let mut drawn = self.drawn.borrow_mut();
        if let Some(picture) = drawn.get(&key) {
            return Some(picture.clone());
        }
        if drawn.len() >= KEPT {
            drawn.clear();
        }
        let part = self.parts.get(name)?;
        let mut pixels = stretch(&part.pixels, part.slice, part.tile, w, h, device / self.scale);
        // The renderer wants premultiplied BGRA.
        for px in pixels.pixels_mut() {
            let a = u32::from(px.0[3]);
            let over = |c: u8| (u32::from(c) * a / 255) as u8;
            px.0 = [over(px.0[2]), over(px.0[1]), over(px.0[0]), px.0[3]];
        }
        let picture = Arc::new(RenderImage::new(vec![Frame::new(pixels)]));
        drawn.insert(key, picture.clone());
        Some(picture)
    }
}

/// Cut `source` in nine by `slice` and lay it out `w` by `h`. `k` is how many
/// pixels of the result one of the source's makes.
pub fn stretch(source: &RgbaImage, slice: [u32; 4], tile: bool, w: u32, h: u32, k: f32) -> RgbaImage {
    let (sw, sh) = source.dimensions();
    let [t, r, b, l] = slice;
    let grown = |n: u32| (n as f32 * k).round() as u32;
    // Corners give way before they overlap in a part smaller than they are.
    let (dl, dt) = (grown(l).min(w / 2), grown(t).min(h / 2));
    let (dr, db) = (grown(r).min(w - dl), grown(b).min(h - dt));
    let (from_x, from_y) = ([0, l, sw - r, sw], [0, t, sh - b, sh]);
    let (to_x, to_y) = ([0, dl, w - dr, w], [0, dt, h - db, h]);

    let mut out = RgbaImage::new(w, h);
    for row in 0..3 {
        for col in 0..3 {
            let (sx, sy) = (from_x[col], from_y[row]);
            let (pw, ph) = (from_x[col + 1] - sx, from_y[row + 1] - sy);
            let (dx, dy) = (to_x[col], to_y[row]);
            let (dw, dh) = (to_x[col + 1] - dx, to_y[row + 1] - dy);
            if pw == 0 || ph == 0 || dw == 0 || dh == 0 {
                continue;
            }
            // A tiled stretch repeats at the picture's own scale, and any other fills its room.
            let bw = if tile && col == 1 { grown(pw).max(1) } else { dw };
            let bh = if tile && row == 1 { grown(ph).max(1) } else { dh };
            let piece = imageops::crop_imm(source, sx, sy, pw, ph).to_image();
            let exact = k.fract() == 0. && bw == grown(pw) && bh == grown(ph);
            let filter = if exact { imageops::FilterType::Nearest } else { imageops::FilterType::Triangle };
            let piece = if (bw, bh) == (pw, ph) { piece } else { imageops::resize(&piece, bw, bh, filter) };
            for y in 0..dh {
                for x in 0..dw {
                    out.put_pixel(dx + x, dy + y, *piece.get_pixel(x % bw, y % bh));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4x4 picture: red corners, green edges, a blue middle.
    fn sample() -> RgbaImage {
        RgbaImage::from_fn(4, 4, |x, y| {
            let edge = |v: u32| v == 0 || v == 3;
            image::Rgba(match (edge(x), edge(y)) {
                (true, true) => [255, 0, 0, 255],
                (false, false) => [0, 0, 255, 255],
                _ => [0, 255, 0, 255],
            })
        })
    }

    #[test]
    fn the_corners_keep_their_size_and_the_middle_fills_the_rest() {
        let out = stretch(&sample(), [1, 1, 1, 1], false, 10, 6, 1.);
        assert_eq!(out.dimensions(), (10, 6));
        for (x, y) in [(0, 0), (9, 0), (0, 5), (9, 5)] {
            assert_eq!(out.get_pixel(x, y).0, [255, 0, 0, 255], "corner {x},{y}");
        }
        for (x, y) in [(1, 0), (8, 5), (0, 3), (9, 2)] {
            assert_eq!(out.get_pixel(x, y).0, [0, 255, 0, 255], "edge {x},{y}");
        }
        assert_eq!(out.get_pixel(5, 3).0, [0, 0, 255, 255]);
    }

    #[test]
    fn a_scale_grows_the_corners_with_the_picture() {
        let out = stretch(&sample(), [1, 1, 1, 1], false, 12, 12, 2.);
        assert_eq!(out.get_pixel(1, 1).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(2, 2).0, [0, 0, 255, 255]);
    }

    #[test]
    fn a_tiled_middle_repeats_and_does_not_stretch() {
        // The middle is two columns, dark then light.
        let mut striped = sample();
        striped.put_pixel(1, 1, image::Rgba([10, 10, 10, 255]));
        striped.put_pixel(1, 2, image::Rgba([10, 10, 10, 255]));
        let out = stretch(&striped, [1, 1, 1, 1], true, 10, 4, 1.);
        let middle: Vec<u8> = (1..9).map(|x| out.get_pixel(x, 1).0[0]).collect();
        assert_eq!(middle, [10, 0, 10, 0, 10, 0, 10, 0]);
    }

    #[test]
    fn a_part_smaller_than_its_corners_still_draws() {
        let out = stretch(&sample(), [1, 1, 1, 1], false, 1, 1, 4.);
        assert_eq!(out.dimensions(), (1, 1));
    }
}

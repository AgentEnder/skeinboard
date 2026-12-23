//! What sits behind the board: a pack's picture, or the theme's colour wash.
//!
//! gpui cannot blur what is behind an element, so the blurred look of the
//! header and the columns is made here instead. The picture is blurred once,
//! and each piece of chrome draws its own slice of that copy.

use std::path::Path;
use std::sync::Arc;

use gpui::{RenderImage, Rgba};
use image::{Frame, RgbaImage, imageops};

use crate::theme::parse_color;

/// The width blurred copies are made at. Blur hides the lost detail.
const SKBD_WIDTH: u32 = 960;
/// The window width the blur radii are judged against.
const REFERENCE_WIDTH: f32 = 1500.0;

/// A picture blurred the two ways the board needs.
pub struct Blurred {
    /// Behind the columns: CSS `blur(3px)`.
    pub soft: Arc<RenderImage>,
    /// Behind the header: CSS `blur(8px)`.
    pub strong: Arc<RenderImage>,
}

fn render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // gpui wants BGRA.
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

/// Blur a still backdrop. Slow enough to belong off the main thread.
pub fn blur_still(path: &Path) -> Option<Blurred> {
    let source = image::open(path).ok()?.to_rgba8();
    let height = (source.height() as f32 * SKBD_WIDTH as f32 / source.width() as f32).round().max(1.0) as u32;
    let small = imageops::resize(&source, SKBD_WIDTH, height, imageops::FilterType::Triangle);
    let sigma = |css_px: f32| css_px * SKBD_WIDTH as f32 / REFERENCE_WIDTH;
    Some(Blurred {
        soft: render_image(imageops::blur(&small, sigma(3.0))),
        strong: render_image(imageops::blur(&small, sigma(8.0))),
    })
}

/// A picture repeated over a window `width` by `height` points. Each of its
/// pixels is one point, drawn two pixels wide so it stays sharp on a dense screen.
pub fn tile(path: &Path, width: f32, height: f32) -> Option<Arc<RenderImage>> {
    const DENSITY: u32 = 2;
    let source = image::open(path).ok()?.to_rgba8();
    let (tw, th) = (source.width() * DENSITY, source.height() * DENSITY);
    let source = imageops::resize(&source, tw, th, imageops::FilterType::Nearest);
    let (w, h) = ((width.ceil().max(1.0) as u32) * DENSITY, (height.ceil().max(1.0) as u32) * DENSITY);
    Some(render_image(RgbaImage::from_fn(w, h, |x, y| *source.get_pixel(x % tw, y % th))))
}

/// A CSS `radial-gradient(<rx>px <ry>px at <x>% <y>%, <color> <a>%, transparent <b>%)`,
/// which is the only shape a pack's `--bg-wash` takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wash {
    pub rx: f32,
    pub ry: f32,
    /// The centre, as fractions of the window.
    pub cx: f32,
    pub cy: f32,
    pub color: Rgba,
    /// Where the colour starts to fade and where it is gone, as fractions of the radius.
    pub from: f32,
    pub to: f32,
}

impl Wash {
    pub fn parse(css: &str) -> Option<Self> {
        let inner = css.trim().strip_prefix("radial-gradient(")?.strip_suffix(')')?;
        let mut parts = inner.split(',').map(str::trim);
        let shape = parts.next()?;
        let (size, at) = shape.split_once(" at ")?;
        let mut radii = size.split_whitespace().map(|v| v.strip_suffix("px")?.parse::<f32>().ok());
        let (rx, ry) = (radii.next()??, radii.next()??);
        let mut centre = at.split_whitespace().map(|v| Some(v.strip_suffix('%')?.parse::<f32>().ok()? / 100.0));
        let (cx, cy) = (centre.next()??, centre.next()??);
        let stop = |text: &str| -> Option<(String, f32)> {
            let (color, pct) = text.rsplit_once(' ')?;
            Some((color.trim().to_string(), pct.strip_suffix('%')?.parse::<f32>().ok()? / 100.0))
        };
        let (color, from) = stop(parts.next()?)?;
        let (fade, to) = stop(parts.next()?)?;
        if fade != "transparent" || to <= from {
            return None;
        }
        Some(Self { rx, ry, cx, cy, color: parse_color(&color)?, from, to })
    }

    /// How much of the colour shows at a point, 0 to 1.
    pub fn strength(&self, x: f32, y: f32, width: f32, height: f32) -> f32 {
        let dx = (x - self.cx * width) / self.rx;
        let dy = (y - self.cy * height) / self.ry;
        let distance = (dx * dx + dy * dy).sqrt();
        (1.0 - (distance - self.from) / (self.to - self.from)).clamp(0.0, 1.0)
    }

    /// The wash for a window of this size, drawn small and stretched.
    pub fn render(&self, width: f32, height: f32) -> Arc<RenderImage> {
        const SCALE: f32 = 4.0;
        let (w, h) = ((width / SCALE).ceil().max(1.0) as u32, (height / SCALE).ceil().max(1.0) as u32);
        let byte = |v: f32| (v * 255.0).round() as u8;
        let pixels = RgbaImage::from_fn(w, h, |x, y| {
            let a = self.strength((x as f32 + 0.5) * SCALE, (y as f32 + 0.5) * SCALE, width, height) * self.color.a;
            // Premultiplied, as the renderer expects.
            image::Rgba([byte(self.color.r * a), byte(self.color.g * a), byte(self.color.b * a), byte(a)])
        });
        render_image(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_wash_parses() {
        let w = Wash::parse("radial-gradient(1100px 650px at 50% -12%, #1f6fd0 0%, transparent 64%)").unwrap();
        assert_eq!((w.rx, w.ry, w.cx, w.cy, w.from, w.to), (1100.0, 650.0, 0.5, -0.12, 0.0, 0.64));
        assert!((w.color.b - 0xd0 as f32 / 255.0).abs() < 0.001);
        assert!(Wash::parse("linear-gradient(red, blue)").is_none());
        assert!(Wash::parse("radial-gradient(10px 10px at 50% 50%, #fff 0%, #000 50%)").is_none());
    }

    #[test]
    fn the_wash_is_full_at_its_centre_and_gone_past_its_edge() {
        let w = Wash::parse("radial-gradient(1000px 500px at 50% 0%, #ffffff 0%, transparent 50%)").unwrap();
        assert_eq!(w.strength(500.0, 0.0, 1000.0, 800.0), 1.0);
        assert!((w.strength(750.0, 0.0, 1000.0, 800.0) - 0.5).abs() < 0.001);
        assert_eq!(w.strength(500.0, 250.0, 1000.0, 800.0), 0.0);
    }
}

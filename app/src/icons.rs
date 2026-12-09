//! Pack icons that need work before they are drawn.
//!
//! gpui smooths every image it scales and cannot rotate one, so a pixel-art
//! icon is scaled here with hard edges, and a spinning icon is drawn as the
//! frames of its own turn.
//!
//! Moving icons are kept as separate frames and the board picks one by the
//! clock. Left to gpui, an animated image redraws the whole window at the
//! display's refresh rate for as long as it is on screen.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::RenderImage;
use image::{AnimationDecoder, Frame, Rgba, RgbaImage, imageops};

/// Icons are made at twice their size, for a Retina display.
const DENSITY: u32 = 2;
const SPIN_FRAMES: u32 = 36;
/// One turn every 4.5 seconds, as the web board had it.
const SPIN_TURN: Duration = Duration::from_millis(4500);

/// An icon that moves: its frames, and how long each one shows.
#[derive(Clone)]
pub struct Moving {
    frames: Vec<(Arc<RenderImage>, Duration)>,
    total: Duration,
}

impl Moving {
    fn new(frames: Vec<(Arc<RenderImage>, Duration)>) -> Option<Self> {
        let total: Duration = frames.iter().map(|(_, shown)| *shown).sum();
        (!frames.is_empty() && !total.is_zero()).then_some(Self { frames, total })
    }

    /// The frame showing this long after the icon started.
    pub fn at(&self, elapsed: Duration) -> Arc<RenderImage> {
        let mut into = Duration::from_nanos((elapsed.as_nanos() % self.total.as_nanos()) as u64);
        for (frame, shown) in &self.frames {
            if into < *shown {
                return frame.clone();
            }
            into -= *shown;
        }
        self.frames[0].0.clone()
    }
}

/// SVGs are left to gpui, which draws them itself.
fn load(path: &Path) -> Option<RgbaImage> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if ext == "svg" || ext == "gif" {
        return None;
    }
    Some(image::open(path).ok()?.to_rgba8())
}

fn still(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Frame::new(bgra(pixels))]))
}

/// An animated GIF as its own frames. A GIF with one frame is not moving.
pub fn gif(path: &Path, size: u32, hard: bool) -> Option<Moving> {
    if path.extension()?.to_str()?.to_lowercase() != "gif" {
        return None;
    }
    let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let frames = image::codecs::gif::GifDecoder::new(file).ok()?.into_frames().collect_frames().ok()?;
    if frames.len() < 2 {
        return None;
    }
    Moving::new(
        frames
            .into_iter()
            .map(|frame| {
                // A GIF that names no delay is drawn at ten frames a second.
                let shown = Duration::from(frame.delay()).max(Duration::from_millis(20));
                let shown = if shown <= Duration::from_millis(20) { Duration::from_millis(100) } else { shown };
                (still(fit(frame.buffer(), size * DENSITY, hard)), shown)
            })
            .collect(),
    )
}

fn bgra(mut pixels: RgbaImage) -> RgbaImage {
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2);
    }
    pixels
}

/// The icon fitted into a square of `side` pixels, keeping its shape.
fn fit(source: &RgbaImage, side: u32, hard: bool) -> RgbaImage {
    let scale = side as f32 / source.width().max(source.height()) as f32;
    let (w, h) = (
        ((source.width() as f32 * scale).round() as u32).max(1),
        ((source.height() as f32 * scale).round() as u32).max(1),
    );
    let filter = if hard { imageops::FilterType::Nearest } else { imageops::FilterType::CatmullRom };
    let scaled = imageops::resize(source, w, h, filter);
    let mut square = RgbaImage::new(side, side);
    imageops::overlay(&mut square, &scaled, ((side - w) / 2) as i64, ((side - h) / 2) as i64);
    square
}

/// A pixel-art icon scaled without smoothing.
pub fn pixelated(path: &Path, size: u32) -> Option<Arc<RenderImage>> {
    Some(still(fit(&load(path)?, size * DENSITY, true)))
}

/// `source` turned clockwise about its centre by `turns` of a full circle.
pub fn rotated(source: &RgbaImage, turns: f32, hard: bool) -> RgbaImage {
    let side = source.width() as f32;
    let centre = (side - 1.0) / 2.0;
    let (sin, cos) = (turns * std::f32::consts::TAU).sin_cos();
    RgbaImage::from_fn(source.width(), source.height(), |x, y| {
        // Where this pixel came from: the same turn, backwards.
        let (dx, dy) = (x as f32 - centre, y as f32 - centre);
        let (sx, sy) = (centre + dx * cos + dy * sin, centre - dx * sin + dy * cos);
        if hard { nearest(source, sx, sy) } else { bilinear(source, sx, sy) }
    })
}

fn at(source: &RgbaImage, x: i64, y: i64) -> [f32; 4] {
    if x < 0 || y < 0 || x >= source.width() as i64 || y >= source.height() as i64 {
        return [0.0; 4];
    }
    source.get_pixel(x as u32, y as u32).0.map(|v| v as f32)
}

fn nearest(source: &RgbaImage, x: f32, y: f32) -> Rgba<u8> {
    Rgba(at(source, x.round() as i64, y.round() as i64).map(|v| v as u8))
}

fn bilinear(source: &RgbaImage, x: f32, y: f32) -> Rgba<u8> {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let corners = [at(source, x0, y0), at(source, x0 + 1, y0), at(source, x0, y0 + 1), at(source, x0 + 1, y0 + 1)];
    let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    // Colour is weighted by alpha, so a clear neighbour does not darken an edge.
    let alpha: f32 = (0..4).map(|i| corners[i][3] * weights[i]).sum();
    if alpha <= 0.0 {
        return Rgba([0; 4]);
    }
    let channel =
        |c: usize| ((0..4).map(|i| corners[i][c] * corners[i][3] * weights[i]).sum::<f32>() / alpha).round() as u8;
    Rgba([channel(0), channel(1), channel(2), alpha.round() as u8])
}

/// An icon as the frames of one full turn.
pub fn spinning(path: &Path, size: u32, hard: bool) -> Option<Moving> {
    let icon = fit(&load(path)?, size * DENSITY, hard);
    Moving::new(
        (0..SPIN_FRAMES)
            .map(|i| (still(rotated(&icon, i as f32 / SPIN_FRAMES as f32, hard)), SPIN_TURN / SPIN_FRAMES))
            .collect(),
    )
}

/// How far up a bobbing icon is, in pixels, and how much bigger a pulsing one
/// is. Both ease in and out, there and back.
pub fn bob(elapsed: Duration) -> f32 {
    -3.0 * swing(elapsed, Duration::from_millis(1800))
}

pub fn pulse(elapsed: Duration) -> f32 {
    3.6 * swing(elapsed, Duration::from_millis(1600))
}

/// 0 to 1 and back over one period, eased at both ends.
fn swing(elapsed: Duration, period: Duration) -> f32 {
    let phase = (elapsed.as_secs_f32() / period.as_secs_f32()).fract();
    (1.0 - (phase * std::f32::consts::TAU).cos()) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);

    #[test]
    fn a_moving_icon_shows_each_frame_for_its_time_and_loops() {
        let frame = |shade: u8| still(RgbaImage::from_pixel(1, 1, Rgba([shade, 0, 0, 255])));
        let (a, b) = (frame(1), frame(2));
        let moving =
            Moving::new(vec![(a.clone(), Duration::from_millis(100)), (b.clone(), Duration::from_millis(300))])
                .unwrap();
        let at = |ms: u64| moving.at(Duration::from_millis(ms)).id;
        assert_eq!(at(0), a.id);
        assert_eq!(at(99), a.id);
        assert_eq!(at(100), b.id);
        assert_eq!(at(399), b.id);
        assert_eq!(at(400), a.id);
        assert!(Moving::new(vec![]).is_none());
    }

    #[test]
    fn a_swing_starts_at_rest_peaks_halfway_and_returns() {
        let period = Duration::from_millis(1800);
        assert!(bob(Duration::ZERO).abs() < 0.001);
        assert!((bob(period / 2) + 3.0).abs() < 0.001);
        assert!(bob(period).abs() < 0.001);
        assert!((pulse(Duration::from_millis(800)) - 3.6).abs() < 0.001);
    }

    #[test]
    fn a_quarter_turn_moves_the_top_edge_to_the_right() {
        let mut icon = RgbaImage::new(5, 5);
        icon.put_pixel(2, 0, RED);
        let turned = rotated(&icon, 0.25, true);
        assert_eq!(*turned.get_pixel(4, 2), RED);
        assert_eq!(turned.get_pixel(2, 0).0[3], 0);
        assert_eq!(*rotated(&icon, 0.0, true).get_pixel(2, 0), RED);
    }

    #[test]
    fn an_icon_is_centred_in_its_square_with_hard_edges() {
        let mut wide = RgbaImage::new(4, 2);
        for px in wide.pixels_mut() {
            *px = RED;
        }
        let square = fit(&wide, 8, true);
        assert_eq!((square.width(), square.height()), (8, 8));
        assert_eq!(square.get_pixel(0, 0).0[3], 0);
        assert_eq!(*square.get_pixel(0, 2), RED);
        assert_eq!(*square.get_pixel(7, 5), RED);
        assert_eq!(square.get_pixel(0, 6).0[3], 0);
    }

    #[test]
    fn a_smooth_turn_keeps_edge_colour() {
        let mut icon = RgbaImage::new(6, 6);
        for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            icon.put_pixel(x, y, RED);
        }
        let turned = rotated(&icon, 0.125, false);
        let edge = turned.pixels().find(|p| p.0[3] > 0 && p.0[3] < 255).expect("a soft edge");
        assert_eq!((edge.0[0], edge.0[1], edge.0[2]), (255, 0, 0));
    }
}

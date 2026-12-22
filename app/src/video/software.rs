//! Video backdrops where the system has no player gpui can draw from.
//!
//! Each frame is decoded in software, then turned into the three pictures the
//! board draws, all on the decoder's own thread.

use std::path::Path;
use std::sync::Arc;

use gpui::{AnyElement, IntoElement as _, ObjectFit, RenderImage, Styled as _, StyledImage as _, img};
use image::{RgbaImage, imageops};

use crate::webm::{Picture, Player};

/// The width blurred frames are made at. Blur hides the lost detail.
const SKBD_WIDTH: u32 = 640;
/// The window width the blur radii are judged against.
const REFERENCE_WIDTH: f32 = 1500.0;

/// One frame, sharp and blurred the two ways the board needs.
#[derive(Clone)]
pub struct Frame {
    pub sharp: Arc<RenderImage>,
    /// Behind the columns: CSS `blur(3px)`.
    pub soft: Arc<RenderImage>,
    /// Behind the header: CSS `blur(8px)`.
    pub strong: Arc<RenderImage>,
}

impl Frame {
    fn of(picture: Picture) -> Self {
        let sharp = bgra(&picture);
        let (width, height) = sharp.dimensions();
        let small_width = width.min(SKBD_WIDTH);
        let small_height = (height * small_width / width.max(1)).max(1);
        let small = imageops::thumbnail(&sharp, small_width, small_height);
        let blur =
            |css_px: f32| render_image(imageops::fast_blur(&small, css_px * SKBD_WIDTH as f32 / REFERENCE_WIDTH));
        Self { soft: blur(3.0), strong: blur(8.0), sharp: render_image(sharp) }
    }

    /// The pictures gpui keeps a texture for until it is told to let go.
    pub fn textures(&self) -> Vec<Arc<RenderImage>> {
        vec![self.sharp.clone(), self.soft.clone(), self.strong.clone()]
    }
}

fn render_image(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// A picture's pixels in the order gpui takes them, blue first.
fn bgra(picture: &Picture) -> RgbaImage {
    let chroma_row = picture.chroma_size().0 * 2;
    let mut pixels = Vec::with_capacity(picture.width * picture.height * 4);
    for (y, row) in picture.luma.chunks_exact(picture.width).enumerate() {
        let chroma = &picture.chroma[y / 2 * chroma_row..][..chroma_row];
        for (x, luma) in row.iter().enumerate() {
            let at = x / 2 * 2;
            let (luma, cb, cr) = (i32::from(*luma) << 16, i32::from(chroma[at]) - 128, i32::from(chroma[at + 1]) - 128);
            // The full-range BT.601 matrix, in 16.16 fixed point.
            let byte = |v: i32| ((v + (1 << 15)) >> 16).clamp(0, 255) as u8;
            pixels.extend([
                byte(luma + 116_130 * cb),
                byte(luma - 22_553 * cb - 46_802 * cr),
                byte(luma + 91_881 * cr),
                255,
            ]);
        }
    }
    RgbaImage::from_raw(picture.width as u32, picture.height as u32, pixels).expect("four bytes for each pixel")
}

pub struct Video {
    player: Player<Frame>,
    /// A video that plays once has reached its end.
    pub ended: bool,
    frame: Option<Frame>,
}

impl Video {
    pub fn open(path: &Path, looping: bool) -> Option<Self> {
        Some(Self { player: Player::open(path, looping, Frame::of)?, ended: false, frame: None })
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Take the frame that is due, if a new one is. Returns whether the
    /// picture changed.
    pub fn tick(&mut self) -> bool {
        let due = self.player.due();
        self.ended |= self.player.ended;
        let changed = due.is_some();
        self.frame = due.or(self.frame.take());
        changed
    }
}

/// A frame over the whole of what it is put in.
pub fn cover(picture: &Arc<RenderImage>) -> AnyElement {
    img(picture.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element()
}

/// Play each file for three seconds and say how many frames arrived. This is
/// `skeinboard --probe-video <file>...`, for finding out whether a backdrop
/// can be decoded at all, and fast enough.
pub fn probe(files: &[String]) {
    for file in files {
        let Some(mut video) = Video::open(Path::new(file), true) else {
            println!("{file}: could not be opened");
            continue;
        };
        let mut frames = 0;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(30));
            frames += u32::from(video.tick());
        }
        let size = video.frame().map(|f| f.sharp.size(0));
        let size = size.map_or("no frame".into(), |s| format!("{}x{}", s.width.0, s.height.0));
        println!("{file}: {frames} frames in 3s, last {size}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A picture of one colour, given as luma, Cb and Cr.
    fn flat(luma: u8, cb: u8, cr: u8) -> Picture {
        Picture { width: 3, height: 3, luma: vec![luma; 9], chroma: [cb, cr].repeat(4), at: Duration::ZERO }
    }

    #[test]
    fn a_picture_becomes_the_colours_it_holds() {
        assert_eq!(bgra(&flat(255, 128, 128)).get_pixel(2, 2).0, [255, 255, 255, 255]);
        assert_eq!(bgra(&flat(0, 128, 128)).get_pixel(0, 0).0, [0, 0, 0, 255]);
        let [blue, green, red, _] = bgra(&flat(76, 85, 255)).get_pixel(1, 1).0;
        assert!(red > 250 && green < 5 && blue < 5, "{red} {green} {blue}");
    }

    #[test]
    fn a_frame_has_a_blurred_copy_of_each_kind() {
        let frame = Frame::of(flat(90, 100, 150));
        assert_eq!(frame.textures().len(), 3);
        assert_eq!(frame.sharp.size(0), frame.strong.size(0), "a small picture is not enlarged");
    }
}

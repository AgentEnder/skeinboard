//! Video backdrops on macOS.
//!
//! An MP4 is decoded by AVFoundation straight into CoreVideo pixel buffers,
//! which gpui draws without a copy. AVFoundation does not read WebM, so a
//! WebM is decoded in software (see `webm.rs`) and written into pixel buffers
//! of the same kind. Either way, Core Image makes the blurred copies: a pixel
//! buffer for the header, and a picture for the columns.
//!
//! Everything here runs on the main thread.

#![allow(non_upper_case_globals, unexpected_cfgs)]

use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_video::pixel_buffer::{
    CVPixelBuffer, CVPixelBufferRef, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
};
use gpui::{IntoElement as _, RenderImage, Styled as _};
use objc::rc::autoreleasepool;
use objc::runtime::{BOOL, NO, Object, YES};
use objc::{class, msg_send, sel, sel_impl};

type Id = *mut Object;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGAffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreImage", kind = "framework")]
unsafe extern "C" {
    static kCIFormatBGRA8: i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    static kCMTimeZero: CMTime;
    fn CMTimeGetSeconds(time: CMTime) -> f64;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}

/// `AVPlayerActionAtItemEndPause`: the player stops on the last frame, and
/// looping is a seek back to the start.
const PAUSE_AT_END: isize = 1;

/// The width blurred frames are made at. Blur hides the lost detail.
const SKBD_WIDTH: f64 = 640.0;
/// The window width the blur radii are judged against.
const REFERENCE_WIDTH: f64 = 1500.0;

/// The buffer attributes gpui's renderer needs: its one pixel format, backed
/// by an IOSurface so Metal can sample it.
fn buffer_attributes() -> CFDictionary<CFString, CFType> {
    let empty: CFDictionary<CFString, CFType> = CFDictionary::from_CFType_pairs(&[]);
    unsafe {
        CFDictionary::from_CFType_pairs(&[
            (
                CFString::wrap_under_get_rule(kCVPixelBufferPixelFormatTypeKey),
                CFNumber::from(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange as i64).as_CFType(),
            ),
            (CFString::wrap_under_get_rule(kCVPixelBufferMetalCompatibilityKey), CFBoolean::true_value().as_CFType()),
            (CFString::wrap_under_get_rule(kCVPixelBufferIOSurfacePropertiesKey), empty.as_CFType()),
        ])
    }
}

/// One frame, sharp and blurred the two ways the board needs.
#[derive(Clone)]
pub struct Frame {
    pub sharp: CVPixelBuffer,
    /// Behind the columns: CSS `blur(3px)`.
    pub soft: Arc<RenderImage>,
    /// Behind the header: CSS `blur(8px)`.
    pub strong: CVPixelBuffer,
}

impl Frame {
    /// The pictures gpui keeps a texture for until it is told to let go.
    pub fn textures(&self) -> Vec<Arc<RenderImage>> {
        vec![self.soft.clone()]
    }
}

/// Where the frames come from.
enum Source {
    /// AVFoundation, for MP4.
    Av { player: Id, output: Id },
    /// The software decoder, for WebM.
    Soft(crate::webm::Player<crate::webm::Picture>),
}

pub struct Video {
    source: Source,
    context: Id,
    looping: bool,
    /// A video that plays once has reached its end.
    pub ended: bool,
    frame: Option<Frame>,
    /// Two buffers for the header's blur, used in turn, so the one gpui is still showing
    /// is never the one being drawn into.
    scratch: [Option<CVPixelBuffer>; 2],
    /// The buffers software-decoded frames are written into, used in turn.
    canvas: [Option<CVPixelBuffer>; 2],
    turn: usize,
}

impl Video {
    fn with(source: Source, context: Id, looping: bool) -> Self {
        Self {
            source,
            context,
            looping,
            ended: false,
            frame: None,
            scratch: Default::default(),
            canvas: Default::default(),
            turn: 0,
        }
    }

    pub fn open(path: &Path, looping: bool) -> Option<Self> {
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("webm")) {
            let source = Source::Soft(crate::webm::Player::open(path, looping, |picture| picture)?);
            let context = autoreleasepool(|| unsafe {
                let context: Id = msg_send![class!(CIContext), context];
                let context: Id = msg_send![context, retain];
                context
            });
            return Some(Self::with(source, context, looping));
        }
        let path = path.to_str()?;
        autoreleasepool(|| unsafe {
            let text = CFString::new(path);
            let url: Id = msg_send![class!(NSURL), fileURLWithPath: text.as_concrete_TypeRef() as Id];
            let item: Id = msg_send![class!(AVPlayerItem), playerItemWithURL: url];
            if item.is_null() {
                return None;
            }
            let attributes = buffer_attributes();
            let output: Id = msg_send![class!(AVPlayerItemVideoOutput), alloc];
            let output: Id = msg_send![output, initWithPixelBufferAttributes: attributes.as_concrete_TypeRef() as Id];
            let _: () = msg_send![item, addOutput: output];
            let player: Id = msg_send![class!(AVPlayer), alloc];
            let player: Id = msg_send![player, initWithPlayerItem: item];
            let _: () = msg_send![player, setMuted: YES];
            let _: () = msg_send![player, setActionAtItemEnd: PAUSE_AT_END];
            let _: () = msg_send![player, play];
            let context: Id = msg_send![class!(CIContext), context];
            let context: Id = msg_send![context, retain];
            Some(Self::with(Source::Av { player, output }, context, looping))
        })
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Pull the frame that is due, if a new one is. Returns whether the
    /// picture changed.
    pub fn tick(&mut self) -> bool {
        autoreleasepool(|| unsafe {
            let fresh = match &mut self.source {
                Source::Av { output, .. } => {
                    let due: CMTime = msg_send![*output, itemTimeForHostTime: CACurrentMediaTime()];
                    let fresh: BOOL = msg_send![*output, hasNewPixelBufferForItemTime: due];
                    if fresh == NO {
                        None
                    } else {
                        let raw: CVPixelBufferRef = msg_send![*output, copyPixelBufferForItemTime: due
                                                                       itemTimeForDisplay: std::ptr::null_mut::<CMTime>()];
                        (!raw.is_null()).then(|| CVPixelBuffer::wrap_under_create_rule(raw))
                    }
                }
                Source::Soft(player) => {
                    let picture = player.due();
                    self.ended |= player.ended;
                    picture.and_then(|p| paint(&p, &mut self.canvas[self.turn]))
                }
            };
            let mut changed = false;
            if let Some(sharp) = fresh
                && let (Some(soft), Some(strong)) = (self.soften(&sharp), self.blur(&sharp))
            {
                self.frame = Some(Frame { sharp, soft, strong });
                self.turn ^= 1;
                changed = true;
            }

            // AVFoundation stops on the last frame; looping is a seek back.
            // The software decoder loops, or ends, by itself.
            if let Source::Av { player, .. } = &self.source {
                let item: Id = msg_send![*player, currentItem];
                let length: CMTime = msg_send![item, duration];
                let at: CMTime = msg_send![*player, currentTime];
                let (length, at) = (CMTimeGetSeconds(length), CMTimeGetSeconds(at));
                if length.is_finite() && length > 0.0 && at >= length - 0.05 {
                    if self.looping {
                        let _: () = msg_send![*player, seekToTime: kCMTimeZero];
                        let _: () = msg_send![*player, play];
                    } else {
                        let _: () = msg_send![*player, pause];
                        self.ended = true;
                    }
                }
            }
            changed
        })
    }

    /// The blurred copy the columns sit on, as a picture, because gpui rounds
    /// the corners of a picture and not of a video surface.
    unsafe fn soften(&self, frame: &CVPixelBuffer) -> Option<Arc<RenderImage>> {
        unsafe {
            let (w, h) = blurred_size(frame);
            let extent = CGRect { x: 0.0, y: 0.0, width: w as f64, height: h as f64 };
            let mut pixels = vec![0u8; w * h * 4];
            let colors = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            let _: () = msg_send![self.context, render: blurred(frame, 3.0)
                                               toBitmap: pixels.as_mut_ptr() as *mut c_void
                                               rowBytes: (w * 4) as isize
                                               bounds: extent
                                               format: kCIFormatBGRA8
                                               colorSpace: colors];
            CGColorSpaceRelease(colors);
            // gpui wants BGRA, which is what Core Image was asked for.
            let pixels = image::RgbaImage::from_raw(w as u32, h as u32, pixels)?;
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
        }
    }

    /// The blurred copy the header sits on, drawn into this turn's buffer.
    unsafe fn blur(&mut self, frame: &CVPixelBuffer) -> Option<CVPixelBuffer> {
        unsafe {
            let (w, h) = blurred_size(frame);
            let slot = &mut self.scratch[self.turn];
            if slot.as_ref().is_none_or(|b| b.get_width() != w || b.get_height() != h) {
                let attributes = buffer_attributes();
                *slot =
                    CVPixelBuffer::new(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, w, h, Some(&attributes)).ok();
            }
            let target = slot.clone()?;
            let _: () = msg_send![self.context, render: blurred(frame, 8.0)
                                               toCVPixelBuffer: target.as_concrete_TypeRef() as *mut c_void];
            Some(target)
        }
    }
}

/// The size blurred copies of a frame are made at. The video format is 4:2:0,
/// so both sides have to be even.
fn blurred_size(frame: &CVPixelBuffer) -> (usize, usize) {
    let (width, height) = (frame.get_width() as f64, frame.get_height() as f64);
    let scale = (SKBD_WIDTH / width).min(1.0);
    let even = |v: f64| ((v * scale / 2.0).round() as usize * 2).max(2);
    (even(width), even(height))
}

/// A frame shrunk and blurred by Core Image, not yet drawn anywhere.
unsafe fn blurred(frame: &CVPixelBuffer, css_px: f64) -> Id {
    unsafe {
        let (width, height) = (frame.get_width() as f64, frame.get_height() as f64);
        let (w, h) = blurred_size(frame);
        let image: Id = msg_send![class!(CIImage), imageWithCVPixelBuffer: frame.as_concrete_TypeRef() as *mut c_void];
        let shrink = CGAffineTransform { a: w as f64 / width, b: 0.0, c: 0.0, d: h as f64 / height, tx: 0.0, ty: 0.0 };
        let small: Id = msg_send![image, imageByApplyingTransform: shrink];
        // Clamped first, so the blur does not fade to black at the edges.
        let clamped: Id = msg_send![small, imageByClampingToExtent];
        let sigma = css_px * SKBD_WIDTH / REFERENCE_WIDTH;
        let blurred: Id = msg_send![clamped, imageByApplyingGaussianBlurWithSigma: sigma];
        let extent = CGRect { x: 0.0, y: 0.0, width: w as f64, height: h as f64 };
        msg_send![blurred, imageByCroppingToRect: extent]
    }
}

/// A frame as gpui draws one. gpui holds its own count on the buffer.
fn shown(buffer: &CVPixelBuffer) -> gpui::SurfaceSource {
    let raw = buffer.as_concrete_TypeRef().cast::<objc2_core_video::CVPixelBuffer>();
    let raw = std::ptr::NonNull::new(raw).expect("a pixel buffer is never null");
    // SAFETY: `raw` is a live CVPixelBuffer, which `buffer` keeps alive while it is retained.
    gpui::SurfaceSource::Surface(unsafe { objc2_core_foundation::CFRetained::retain(raw) })
}

/// A frame over the whole of what it is put in.
pub fn cover(buffer: &CVPixelBuffer) -> gpui::AnyElement {
    gpui::surface(shown(buffer)).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element()
}

/// A buffer's size and the spread of its brightness, for checking that a
/// frame holds a picture and that a blur really flattened it.
fn describe(buffer: &CVPixelBuffer) -> String {
    use core_video::pixel_buffer::kCVPixelBufferLock_ReadOnly;
    buffer.lock_base_address(kCVPixelBufferLock_ReadOnly);
    let (rows, stride, width) =
        (buffer.get_height_of_plane(0), buffer.get_bytes_per_row_of_plane(0), buffer.get_width());
    let base = unsafe { buffer.get_base_address_of_plane(0) } as *const u8;
    let (mut sum, mut squares, mut count) = (0f64, 0f64, 0f64);
    if !base.is_null() {
        for y in (0..rows).step_by(4) {
            let row = unsafe { std::slice::from_raw_parts(base.add(y * stride), width) };
            for luma in row.iter().step_by(4) {
                let v = *luma as f64;
                sum += v;
                squares += v * v;
                count += 1.0;
            }
        }
    }
    buffer.unlock_base_address(kCVPixelBufferLock_ReadOnly);
    let mean = sum / count.max(1.0);
    let spread = (squares / count.max(1.0) - mean * mean).max(0.0).sqrt();
    format!("{}x{} luma {mean:.0}\u{b1}{spread:.0}", buffer.get_width(), buffer.get_height())
}

/// Write a software-decoded picture into a pixel buffer of the kind gpui
/// draws, making the buffer first if this slot has none of the right size.
fn paint(picture: &crate::webm::Picture, slot: &mut Option<CVPixelBuffer>) -> Option<CVPixelBuffer> {
    // The format is 4:2:0, so the buffer's sides are even.
    let (width, height) = (picture.width & !1, picture.height & !1);
    if width == 0 || height == 0 {
        return None;
    }
    if slot.as_ref().is_none_or(|b| b.get_width() != width || b.get_height() != height) {
        *slot = CVPixelBuffer::new(
            kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            width,
            height,
            Some(&buffer_attributes()),
        )
        .ok();
    }
    let buffer = slot.clone()?;
    buffer.lock_base_address(0);
    let (chroma_width, _) = picture.chroma_size();
    // Each plane is copied row by row, because a buffer's rows are padded.
    let rows =
        [(0, &picture.luma, picture.width, width, height), (1, &picture.chroma, chroma_width * 2, width, height / 2)];
    for (plane, samples, source_row, copy, count) in rows {
        let stride = buffer.get_bytes_per_row_of_plane(plane);
        let base = unsafe { buffer.get_base_address_of_plane(plane) } as *mut u8;
        if base.is_null() {
            buffer.unlock_base_address(0);
            return None;
        }
        for row in 0..count {
            let from = &samples[row * source_row..row * source_row + copy];
            unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), base.add(row * stride), copy) };
        }
    }
    buffer.unlock_base_address(0);
    Some(buffer)
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            if let Source::Av { player, output } = &self.source {
                let _: () = msg_send![*player, pause];
                let _: () = msg_send![*player, release];
                let _: () = msg_send![*output, release];
            }
            let _: () = msg_send![self.context, release];
        }
    }
}

/// Play each file for three seconds and say how many frames arrived. This is
/// `skeinboard --probe-video <file>...`, for finding out whether this Mac can
/// decode a backdrop at all. It has to run on the main thread, which is where
/// AVFoundation does its bookkeeping.
pub fn probe(files: &[String]) {
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source_handled: u8) -> i32;
    }
    for file in files {
        let Some(mut video) = Video::open(Path::new(file), true) else {
            println!("{file}: could not be opened");
            continue;
        };
        let mut frames = 0;
        for _ in 0..100 {
            unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.03, 0) };
            frames += video.tick() as u32;
        }
        let picture = video.frame().map(|f| describe(&f.sharp)).unwrap_or_else(|| "no frame".into());
        println!("{file}: {frames} frames in 3s, last {picture}");
    }
}

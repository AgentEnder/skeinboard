//! WebM backdrops, decoded in software, and the player every software decoder feeds.
//!
//! No system's player hands gpui a WebM, so the file is taken apart here: the container by `matroska-demuxer`, VP8 and VP9 by decoders
//! written in Rust. A thread decodes a little ahead of the clock and hands
//! over finished frames; the board shows the one that is due.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use matroska_demuxer::{Frame, MatroskaFile, TrackType};

/// One picture, ready for a pixel buffer: full-range luma, then Cb and Cr
/// interleaved at half size, which is the layout gpui's renderer takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub luma: Vec<u8>,
    pub chroma: Vec<u8>,
    /// When it is due, counted from the start of playback.
    pub at: Duration,
}

impl Picture {
    pub fn chroma_size(&self) -> (usize, usize) {
        (self.width.div_ceil(2), self.height.div_ceil(2))
    }
}

/// Video is usually stored in "limited" range, with black at 16 and white at
/// 235. The renderer expects 0 to 255, so the samples are stretched.
fn full_luma(v: u8) -> u8 {
    (((v as i32 - 16) * 255 + 109) / 219).clamp(0, 255) as u8
}

fn full_chroma(v: u8) -> u8 {
    (((v as i32 - 128) * 255) / 224 + 128).clamp(0, 255) as u8
}

/// Pack three planes, each `stride` samples to a row, into a `Picture`.
/// `sample` reads one sample, so 8-bit and 16-bit sources share this.
#[allow(clippy::too_many_arguments)]
pub fn pack<T: Copy>(
    width: usize,
    height: usize,
    (y, y_stride): (&[T], usize),
    (u, u_stride): (&[T], usize),
    (v, v_stride): (&[T], usize),
    sample: impl Fn(T) -> u8,
    full_range: bool,
    at: Duration,
) -> Picture {
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let lift = |v: u8| if full_range { v } else { full_luma(v) };
    let tint = |v: u8| if full_range { v } else { full_chroma(v) };
    let mut luma = Vec::with_capacity(width * height);
    for row in 0..height {
        luma.extend(y[row * y_stride..row * y_stride + width].iter().map(|s| lift(sample(*s))));
    }
    let mut chroma = Vec::with_capacity(cw * ch * 2);
    for row in 0..ch {
        for col in 0..cw {
            chroma.push(tint(sample(u[row * u_stride + col])));
            chroma.push(tint(sample(v[row * v_stride + col])));
        }
    }
    Picture { width, height, luma, chroma, at }
}

enum Codec {
    Vp8(Box<vp8_decoder::Decoder>),
    Vp9(Box<vp9_mt::Vp9Decoder>),
}

impl Codec {
    fn for_id(id: &str) -> Option<Self> {
        match id {
            "V_VP8" => Some(Self::Vp8(Box::new(vp8_decoder::Decoder::new()))),
            // Tile threads help large streams; a backdrop is small.
            "V_VP9" => Some(Self::Vp9(Box::new(vp9_mt::Vp9Decoder::with_threads(2)))),
            _ => None,
        }
    }

    /// Decode one stored frame into the pictures it shows, which is none for
    /// a hidden frame.
    fn decode(&mut self, data: &[u8], at: Duration, out: &mut Vec<Picture>) {
        match self {
            Self::Vp8(decoder) => {
                if let Ok(Some(p)) = decoder.decode(data) {
                    let (w, h) = (p.width as usize, p.height as usize);
                    out.push(pack(
                        w,
                        h,
                        (p.y, p.y_stride),
                        (p.u, p.uv_stride),
                        (p.v, p.uv_stride),
                        |s: u8| s,
                        false,
                        at,
                    ));
                }
            }
            Self::Vp9(decoder) => {
                if decoder.push(data, None).is_err() {
                    return;
                }
                while let Ok(p) = decoder.next_picture() {
                    // A backdrop is 4:2:0. Anything else is skipped, not guessed at.
                    if p.subsampling() != (1, 1) {
                        continue;
                    }
                    let shift = p.bit_depth().saturating_sub(8);
                    let (w, h) = (p.width() as usize, p.height() as usize);
                    out.push(pack(
                        w,
                        h,
                        p.plane(0),
                        p.plane(1),
                        p.plane(2),
                        |s: u16| (s >> shift) as u8,
                        p.full_range(),
                        at,
                    ));
                }
            }
        }
    }
}

enum Message<T> {
    /// A picture as it will be shown, and when.
    Picture(Duration, T),
    /// A file that plays once has reached its end.
    End,
}

/// Decode `path` from the start, once, giving each picture to `show`, which
/// answers `None` to stop. Returns how long the file ran, or `None` if nothing could be shown.
fn play_through(path: &Path, offset: Duration, show: &mut dyn FnMut(Picture) -> Option<()>) -> Option<Duration> {
    let mut file = MatroskaFile::open(BufReader::new(File::open(path).ok()?)).ok()?;
    let scale = file.info().timestamp_scale().get();
    let track = file.tracks().iter().find(|t| t.track_type() == TrackType::Video)?;
    let (number, mut codec) = (track.track_number().get(), Codec::for_id(track.codec_id())?);
    // Used for the length of the last frame, which the file does not give.
    let step = track.default_duration().map_or(Duration::from_millis(33), |d| Duration::from_nanos(d.get()));

    let mut frame = Frame::default();
    let mut pictures = Vec::new();
    let mut last = None;
    while file.next_frame(&mut frame).ok()? {
        if frame.track != number {
            continue;
        }
        let at = Duration::from_nanos(frame.timestamp.saturating_mul(scale));
        codec.decode(&frame.data, offset + at, &mut pictures);
        for picture in pictures.drain(..) {
            last = Some(at);
            show(picture)?;
        }
    }
    last.map(|at| at + step)
}

/// Whether the file holds VP8 or VP9 video.
fn playable(path: &Path) -> bool {
    let file = File::open(path).ok().and_then(|file| MatroskaFile::open(BufReader::new(file)).ok());
    file.is_some_and(|file| {
        let track = file.tracks().iter().find(|t| t.track_type() == TrackType::Video);
        track.is_some_and(|track| Codec::for_id(track.codec_id()).is_some())
    })
}

/// The decoder that reads a file, by the file's name.
type Play = fn(&Path, Duration, &mut dyn FnMut(Picture) -> Option<()>) -> Option<Duration>;

fn decoder_of(path: &Path) -> Option<Play> {
    #[cfg(not(target_os = "macos"))]
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp4")) {
        return crate::mp4::playable(path).then_some(crate::mp4::play_through as Play);
    }
    playable(path).then_some(play_through as Play)
}

/// Plays a file by the clock. `T` is what each picture is made into, on the decoder's thread.
pub struct Player<T> {
    pictures: Receiver<Message<T>>,
    started: Instant,
    /// Decoded, and waiting for its time.
    waiting: Option<(Duration, T)>,
    pub ended: bool,
}

impl<T: Send + 'static> Player<T> {
    /// Start decoding. `None` when the file holds no video that can be decoded here.
    pub fn open(path: &Path, looping: bool, make: fn(Picture) -> T) -> Option<Self> {
        let play = decoder_of(path)?;

        // A few frames of slack: enough to ride out a slow one, and little
        // enough that the decoder idles instead of running ahead.
        let (tx, rx): (SyncSender<Message<T>>, _) = sync_channel(4);
        let path: PathBuf = path.to_path_buf();
        std::thread::spawn(move || {
            let mut offset = Duration::ZERO;
            // The receiver going away is the signal to stop.
            let mut show = |picture: Picture| tx.send(Message::Picture(picture.at, make(picture))).ok();
            loop {
                let Some(length) = play(&path, offset, &mut show) else { return };
                if !looping {
                    let _ = tx.send(Message::End);
                    return;
                }
                offset += length;
            }
        });
        Some(Self { pictures: rx, started: Instant::now(), waiting: None, ended: false })
    }

    /// The picture that is due now, if a new one is. Frames whose time has
    /// already passed are dropped in favour of the latest.
    pub fn due(&mut self) -> Option<T> {
        self.due_at(self.started.elapsed())
    }

    fn due_at(&mut self, now: Duration) -> Option<T> {
        let mut shown = None;
        loop {
            if self.waiting.is_none() {
                match self.pictures.try_recv() {
                    Ok(Message::Picture(at, p)) => self.waiting = Some((at, p)),
                    Ok(Message::End) => {
                        self.ended = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
            if self.waiting.as_ref().is_some_and(|(at, _)| *at <= now) {
                shown = self.waiting.take().map(|(_, p)| p);
            } else {
                break;
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

    #[test]
    fn limited_range_is_stretched_to_full() {
        assert_eq!((full_luma(16), full_luma(235), full_luma(0), full_luma(255)), (0, 255, 0, 255));
        assert_eq!((full_chroma(128), full_chroma(16), full_chroma(240)), (128, 1, 255));
    }

    #[test]
    fn planes_are_packed_without_their_stride_padding() {
        // A 3x2 picture whose rows are padded out to 4 samples.
        let y = [16u8, 126, 235, 99, 16, 16, 16, 99];
        let (u, v) = ([128u8, 240, 99], [16u8, 128, 99]);
        let p = pack(3, 2, (&y, 4), (&u, 3), (&v, 3), |s: u8| s, false, Duration::ZERO);
        assert_eq!(p.luma, [0, 128, 255, 0, 0, 0]);
        assert_eq!(p.chroma_size(), (2, 1));
        assert_eq!(p.chroma, [128, 1, 255, 128]);
        // Full-range samples pass through untouched.
        let same = pack(3, 2, (&y, 4), (&u, 3), (&v, 3), |s: u8| s, true, Duration::ZERO);
        assert_eq!(same.luma[..3], [16, 126, 235]);
    }

    /// Every picture a file decodes to, in order, whatever the clock says.
    fn decode_all(name: &str, looping: bool, take: usize) -> Vec<Picture> {
        let player = Player::open(&Path::new(FIXTURES).join(name), looping, |p| p).expect("the fixture opens");
        let mut out = Vec::new();
        while out.len() < take {
            match player.pictures.recv_timeout(Duration::from_secs(20)) {
                Ok(Message::Picture(_, p)) => out.push(p),
                _ => break,
            }
        }
        out
    }

    /// The fixtures are colour bars: the left edge is white-ish and the bars
    /// get darker to the right, so a decoded frame is easy to tell from noise.
    fn looks_like_bars(p: &Picture) -> bool {
        let row = &p.luma[p.width * (p.height / 3)..][..p.width];
        let (left, right) = (row[p.width / 16] as i32, row[p.width - p.width / 16] as i32);
        left - right > 60
    }

    #[test]
    fn a_vp9_webm_decodes_to_pictures_in_time_order() {
        let pictures = decode_all("bars-vp9.webm", false, usize::MAX);
        assert_eq!(pictures.len(), 10, "ten frames at ten a second");
        assert_eq!((pictures[0].width, pictures[0].height), (160, 120));
        assert!(pictures.iter().all(looks_like_bars));
        assert!(pictures.windows(2).all(|w| w[0].at < w[1].at));
        assert_eq!(pictures[3].at, Duration::from_millis(300));
    }

    #[test]
    fn a_vp8_webm_decodes_to_pictures_in_time_order() {
        let pictures = decode_all("bars-vp8.webm", false, usize::MAX);
        assert_eq!(pictures.len(), 10);
        assert_eq!((pictures[0].width, pictures[0].height), (160, 120));
        assert!(pictures.iter().all(looks_like_bars));
        assert!(pictures.windows(2).all(|w| w[0].at < w[1].at));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn an_mp4_decodes_to_pictures_in_time_order() {
        let pictures = decode_all("bars-h264.mp4", false, usize::MAX);
        assert_eq!(pictures.len(), 10, "every stored frame is shown, reordered ones included");
        assert_eq!((pictures[0].width, pictures[0].height), (160, 120));
        assert!(pictures.iter().all(looks_like_bars));
        let times: Vec<u128> = pictures.iter().map(|p| p.at.as_millis()).collect();
        assert_eq!(times, [0, 100, 200, 300, 400, 500, 600, 700, 800, 900]);
    }

    #[test]
    fn a_looping_file_starts_again_where_it_left_off() {
        let pictures = decode_all("bars-vp8.webm", true, 13);
        assert_eq!(pictures.len(), 13);
        // The eleventh picture is the first of the second pass, one second in.
        assert_eq!(pictures[10].at, Duration::from_millis(1000));
        assert!(looks_like_bars(&pictures[12]));
    }

    #[test]
    fn a_picture_waits_for_its_time_and_a_late_one_is_skipped() {
        let mut player = Player::open(&Path::new(FIXTURES).join("bars-vp8.webm"), false, |p| p).unwrap();
        // Ask what is due at `now`, once the decoder has got far enough ahead
        // to say: the next picture is in hand and its time has not come.
        let wait = |player: &mut Player<Picture>, now: Duration| {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut shown = None;
            loop {
                if let Some(p) = player.due_at(now) {
                    shown = Some(p);
                }
                if player.waiting.is_some() || player.ended || Instant::now() > deadline {
                    return shown;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert_eq!(wait(&mut player, Duration::ZERO).unwrap().at, Duration::ZERO);
        // Nothing new is due until the next frame's time comes.
        assert!(wait(&mut player, Duration::from_millis(50)).is_none());
        // Jumping ahead shows the latest frame that is due, not each one missed.
        assert_eq!(wait(&mut player, Duration::from_millis(450)).unwrap().at, Duration::from_millis(400));
    }

    #[test]
    fn a_file_that_is_not_webm_video_is_refused() {
        assert!(Player::open(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")), true, |p| p).is_none());
    }
}

//! MP4 backdrops, decoded in software.
//!
//! macOS plays these itself. Elsewhere the file is taken apart by `mp4`, and
//! its H.264 is decoded by Cisco's OpenH264, which is built into the board.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

use mp4::{MediaType, Mp4Reader, Mp4Track};
use openh264::OpenH264API;
use openh264::decoder::{DecodedYUV, Decoder, DecoderConfig, Flush};
use openh264::formats::YUVSource as _;

use crate::webm::{Picture, pack};

type Reader = Mp4Reader<BufReader<File>>;

const START_CODE: [u8; 4] = [0, 0, 0, 1];

fn read(path: &Path) -> Option<Reader> {
    let file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    Mp4Reader::read_header(BufReader::new(file), size).ok()
}

/// The first H.264 track, by its number.
fn video_track(reader: &Reader) -> Option<(u32, &Mp4Track)> {
    let h264 = |track: &Mp4Track| track.media_type().is_ok_and(|kind| kind == MediaType::H264);
    reader.tracks().iter().find(|(_, track)| h264(track)).map(|(id, track)| (*id, track))
}

/// Whether the file holds video this can play.
pub fn playable(path: &Path) -> bool {
    read(path).is_some_and(|reader| video_track(&reader).is_some())
}

/// A sample's units, each with the start code the decoder looks for in place
/// of the length the file gives, which is `width` bytes long.
fn with_start_codes(sample: &[u8], width: usize, out: &mut Vec<u8>) {
    let mut rest = sample;
    while rest.len() > width {
        let (length, after) = rest.split_at(width);
        let length = length.iter().fold(0usize, |n, byte| n << 8 | usize::from(*byte)).min(after.len());
        let (unit, next) = after.split_at(length);
        out.extend(START_CODE);
        out.extend(unit);
        rest = next;
    }
}

fn picture(decoded: &DecodedYUV, at: Duration) -> Picture {
    let (width, height) = decoded.dimensions();
    let (y, u, v) = decoded.strides();
    pack(width, height, (decoded.y(), y), (decoded.u(), u), (decoded.v(), v), |s: u8| s, false, at)
}

/// Decode `path` from the start, once, giving each picture to `show`, which
/// answers `None` to stop. Returns how long the file ran.
pub fn play_through(path: &Path, offset: Duration, show: &mut dyn FnMut(Picture) -> Option<()>) -> Option<Duration> {
    let mut reader = read(path)?;
    let (id, track) = video_track(&reader)?;
    let (count, scale) = (track.sample_count(), f64::from(track.timescale().max(1)));
    let avc = track.trak.mdia.minf.stbl.stsd.avc1.as_ref()?;
    let width = usize::from(avc.avcc.length_size_minus_one & 3) + 1;
    let mut units = Vec::new();
    for set in [track.sequence_parameter_set().ok()?, track.picture_parameter_set().ok()?] {
        units.extend(START_CODE);
        units.extend(set);
    }

    // Left to itself, the decoder holds a picture back until the ones shown before it are out.
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(OpenH264API::from_source(), config).ok()?;
    let seconds = |ticks: i64| Duration::from_secs_f64(ticks.max(0) as f64 / scale);
    // Pictures come out in the order they are shown, which is not the order they are stored.
    // So the earliest time not yet used belongs to the next one.
    let mut times = std::collections::BTreeSet::new();
    let (mut first, mut end) = (None, Duration::ZERO);
    for number in 1..=count {
        let Some(sample) = reader.read_sample(id, number).ok()? else { continue };
        let shown_at = sample.start_time as i64 + i64::from(sample.rendering_offset);
        times.insert(shown_at);
        end = end.max(seconds(sample.start_time as i64 + i64::from(sample.duration)));
        with_start_codes(&sample.bytes, width, &mut units);
        let decoded = decoder.decode(&units);
        units.clear();
        if let Ok(Some(decoded)) = decoded {
            let at = times.pop_first().unwrap_or(shown_at);
            let start = *first.get_or_insert(at);
            show(picture(&decoded, offset + seconds(at - start)))?;
        }
    }
    for decoded in decoder.flush_remaining().ok()? {
        let at = times.pop_first()?;
        let start = *first.get_or_insert(at);
        show(picture(&decoded, offset + seconds(at - start)))?;
    }
    first.map(|_| end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_become_start_codes() {
        let mut out = Vec::new();
        with_start_codes(&[0, 2, 7, 8, 0, 1, 9], 2, &mut out);
        assert_eq!(out, [0, 0, 0, 1, 7, 8, 0, 0, 0, 1, 9]);
        out.clear();
        with_start_codes(&[0, 9, 7], 2, &mut out);
        assert_eq!(out, [0, 0, 0, 1, 7], "a length past the end is cut to what is there");
    }
}

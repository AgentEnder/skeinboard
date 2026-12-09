//! Synthesizes the built-in themes' sound effects and music loops.
//!
//! Every sound comes from an oscillator, so the packs ship nothing recorded.
//! Each theme has one voice (a waveform, a register and an envelope) and plays
//! the same gestures in it.
//!
//! Run with `cargo run -p skbd-board --example make_sfx [OUT_DIR]`. `OUT_DIR`
//! replaces the repo's `themes` directory as the output root.

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const RATE: u32 = 22050;
const MUSIC_RATE: u32 = 11025;

/// A note is (semitones from the base, start seconds, length seconds).
type Note = (f64, f64, f64);

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Triangle,
    Square,
    Saw,
}

impl Wave {
    /// Samples the waveform at phase `p`, measured in cycles.
    fn at(self, p: f64) -> f64 {
        match self {
            Wave::Sine => (2.0 * PI * p).sin(),
            Wave::Triangle => 2.0 * (2.0 * (p % 1.0) - 1.0).abs() - 1.0,
            Wave::Square => {
                if p % 1.0 < 0.5 {
                    0.6
                } else {
                    -0.6
                }
            }
            Wave::Saw => 2.0 * (p % 1.0) - 1.0,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Wave::Sine => "sine",
            Wave::Triangle => "triangle",
            Wave::Square => "square",
            Wave::Saw => "saw",
        }
    }
}

struct Voice {
    wave: Wave,
    base: f64,
    decay: f64,
}

/// A quiet loop: a four-chord pad with a slow arpeggio on top.
struct Music {
    wave: Wave,
    base: f64,
    beat: f64,
    chords: [[f64; 4]; 4],
}

struct Theme {
    id: &'static str,
    voice: Voice,
    music: Music,
}

const THEMES: [Theme; 4] = [
    Theme {
        id: "oot",
        voice: Voice { wave: Wave::Triangle, base: 523.25, decay: 9.0 },
        music: Music {
            wave: Wave::Triangle,
            base: 220.0,
            beat: 0.75,
            chords: [[0.0, 7.0, 12.0, 16.0], [-4.0, 3.0, 8.0, 12.0], [-7.0, 0.0, 5.0, 9.0], [-5.0, 2.0, 7.0, 11.0]],
        },
    },
    Theme {
        id: "banjo",
        voice: Voice { wave: Wave::Sine, base: 392.0, decay: 14.0 },
        music: Music {
            wave: Wave::Sine,
            base: 196.0,
            beat: 0.5,
            chords: [[0.0, 4.0, 7.0, 12.0], [5.0, 9.0, 12.0, 17.0], [7.0, 11.0, 14.0, 19.0], [0.0, 4.0, 7.0, 12.0]],
        },
    },
    Theme {
        id: "mario64",
        voice: Voice { wave: Wave::Square, base: 659.25, decay: 11.0 },
        music: Music {
            wave: Wave::Triangle,
            base: 261.63,
            beat: 0.45,
            chords: [[0.0, 4.0, 7.0, 11.0], [-3.0, 0.0, 4.0, 9.0], [-7.0, 0.0, 5.0, 9.0], [-5.0, 2.0, 7.0, 11.0]],
        },
    },
    Theme {
        id: "metroid",
        voice: Voice { wave: Wave::Saw, base: 220.0, decay: 7.0 },
        music: Music {
            wave: Wave::Sine,
            base: 110.0,
            beat: 1.0,
            chords: [[0.0, 7.0, 15.0, 19.0], [-2.0, 5.0, 12.0, 17.0], [-4.0, 3.0, 10.0, 15.0], [-5.0, 2.0, 10.0, 14.0]],
        },
    },
];

/// `hover` is the cursor crossing a button and `press` is the button going down.
const GESTURES: [(&str, &[Note]); 8] = [
    ("move", &[(0.0, 0.0, 0.05)]),
    ("lane", &[(0.0, 0.0, 0.05), (5.0, 0.045, 0.06)]),
    ("act", &[(0.0, 0.0, 0.08), (4.0, 0.07, 0.08), (7.0, 0.14, 0.16)]),
    ("alert", &[(12.0, 0.0, 0.09), (6.0, 0.11, 0.09), (12.0, 0.22, 0.09), (6.0, 0.33, 0.14)]),
    ("scan", &[(7.0, 0.0, 0.1), (12.0, 0.08, 0.1), (19.0, 0.16, 0.22)]),
    ("error", &[(-12.0, 0.0, 0.12), (-13.0, 0.1, 0.2)]),
    ("hover", &[(12.0, 0.0, 0.025)]),
    ("press", &[(7.0, 0.0, 0.03), (0.0, 0.025, 0.05)]),
];

/// One short motif per column. They climb left to right, which makes the
/// column recognisable by ear.
const COLUMN_MOTIFS: [(&str, &[Note]); 5] = [
    ("todo", &[(0.0, 0.0, 0.07), (7.0, 0.06, 0.12)]),
    ("community", &[(2.0, 0.0, 0.07), (5.0, 0.06, 0.12)]),
    ("active", &[(4.0, 0.0, 0.05), (7.0, 0.045, 0.05), (11.0, 0.09, 0.1)]),
    ("mine", &[(12.0, 0.0, 0.06), (12.0, 0.09, 0.12)]),
    ("review", &[(9.0, 0.0, 0.07), (4.0, 0.06, 0.14)]),
];

/// The arpeggio's path through a chord over one bar.
const ARPEGGIO: [usize; 8] = [0, 1, 2, 3, 2, 1, 2, 3];

/// Rounds half up toward positive infinity, like JavaScript's `Math.round`.
fn round_half_up(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// Mixes `value` into the sample at `index`. The sum is taken in f64 and
/// stored as f32. An index past the end is ignored.
fn mix(out: &mut [f32], index: usize, value: f64) {
    if let Some(sample) = out.get_mut(index) {
        *sample = (f64::from(*sample) + value) as f32;
    }
}

fn render(voice: &Voice, notes: &[Note]) -> Vec<f32> {
    let rate = f64::from(RATE);
    let total = notes.iter().map(|&(_, at, len)| at + len).fold(f64::NEG_INFINITY, f64::max) + 0.03;
    let mut out = vec![0f32; (total * rate).ceil() as usize];
    for &(semi, at, len) in notes {
        let freq = voice.base * 2f64.powf(semi / 12.0);
        let start = (at * rate).floor() as usize;
        let n = (len * rate).floor() as usize;
        for i in 0..n {
            let t = i as f64 / rate;

            // A 4ms attack keeps the note from clicking. The decay shapes the voice.
            let env = (t / 0.004).min(1.0) * (-voice.decay * t).exp() * ((n - i) as f64 / 60.0).min(1.0);
            mix(&mut out, start + i, voice.wave.at(freq * t) * env * 0.5);
        }
    }
    out
}

/// Renders a music loop. Every note's envelope closes inside the loop and the
/// length is a whole number of beats, so the end meets the start without a click.
fn render_loop(music: &Music) -> Vec<f32> {
    let rate = f64::from(MUSIC_RATE);
    let bar = music.beat * 8.0;
    let mut out = vec![0f32; round_half_up(bar * music.chords.len() as f64 * rate) as usize];
    let mut add = |semi: f64, at: f64, len: f64, gain: f64, swell: bool| {
        let freq = music.base * 2f64.powf(semi / 12.0);
        let start = round_half_up(at * rate) as usize;
        let n = round_half_up(len * rate) as usize;
        for i in 0..n.min(out.len().saturating_sub(start)) {
            let t = i as f64 / rate;
            let env = if swell {
                (PI * i as f64 / n as f64).sin().powf(2.0)
            } else {
                (t / 0.01).min(1.0) * (-3.2 * t).exp() * ((n - i) as f64 / 200.0).min(1.0)
            };
            mix(&mut out, start + i, music.wave.at(freq * t) * env * gain);
        }
    };
    for (c, chord) in music.chords.iter().enumerate() {
        let bar_start = c as f64 * bar;
        for &semi in &chord[..3] {
            add(semi - 12.0, bar_start, bar, 0.11, true);
        }
        for (step, &tone) in ARPEGGIO.iter().enumerate() {
            add(chord[tone], bar_start + step as f64 * music.beat, music.beat * 1.6, 0.16, false);
        }
    }
    out
}

/// Encodes samples as a mono 16-bit PCM WAV file.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + samples.len() * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&rate.to_le_bytes());
    buf.extend_from_slice(&(rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for &sample in samples {
        let pcm = round_half_up(f64::from(sample).clamp(-1.0, 1.0) * 32767.0) as i16;
        buf.extend_from_slice(&pcm.to_le_bytes());
    }
    buf
}

fn main() -> io::Result<()> {
    let root = match env::args_os().nth(1) {
        Some(dir) => PathBuf::from(dir),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join("themes"),
    };
    for theme in &THEMES {
        let sfx = root.join(theme.id).join("sfx");
        fs::create_dir_all(&sfx)?;
        for (name, notes) in GESTURES {
            fs::write(sfx.join(format!("{name}.wav")), wav(&render(&theme.voice, notes), RATE))?;
        }
        for (lane, notes) in COLUMN_MOTIFS {
            fs::write(sfx.join(format!("col-{lane}.wav")), wav(&render(&theme.voice, notes), RATE))?;
        }

        let music = root.join(theme.id).join("music");
        fs::create_dir_all(&music)?;
        let samples = render_loop(&theme.music);
        fs::write(music.join("loop.wav"), wav(&samples, MUSIC_RATE))?;
        println!(
            "{}  {} sounds, {:.0}s loop  ({})",
            theme.id,
            GESTURES.len(),
            samples.len() as f64 / f64::from(MUSIC_RATE),
            theme.voice.wave.name()
        );
    }
    Ok(())
}

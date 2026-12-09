//! A theme's sounds and music.
//!
//! No sound device, or a file that will not decode, means silence. Neither is
//! worth an error on a board that works fine without them.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::sync::Arc;

use rodio::mixer::Mixer;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::mixer::Mix;
use crate::theme::{Pack, Variation};

const DEFAULT_VOLUME: f32 = 0.35;
const DEFAULT_MUSIC_VOLUME: f32 = 0.12;

pub struct Audio {
    /// Held so the device stays open. Everything plays through `mixer`.
    _device: Option<MixerDeviceSink>,
    mixer: Option<Mixer>,
    clips: HashMap<String, Arc<[u8]>>,
    volume: f32,
    /// Column sounds share one voice. They can be seconds long, and the cursor
    /// crosses columns faster than that, so a new one cuts the last one off.
    column: Option<Player>,
    music: Option<Player>,
    /// The playing track: its pack, its file and its volume before the mixer's levels.
    track: Option<(String, String, f32)>,
    mix: Mix,
    muted: bool,
}

/// What plays when a pack predates a slot, so an older pack is not silent.
fn fallback(name: &str) -> Option<&'static str> {
    match name {
        "hover" => Some("move"),
        "press" => Some("lane"),
        _ => None,
    }
}

/// Hovering happens constantly, so it sits well under everything else.
pub fn gain(name: &str) -> f32 {
    match name {
        "hover" => 0.45,
        "press" => 0.8,
        _ if name.starts_with("col:") => 0.6,
        _ => 1.0,
    }
}

impl Audio {
    pub fn new(muted: bool) -> Self {
        let mut device = DeviceSinkBuilder::open_default_sink().ok();
        if let Some(d) = device.as_mut() {
            d.log_on_drop(false);
        }
        let mixer = device.as_ref().map(|d| d.mixer().clone());
        Self { _device: device, ..Self::on(mixer, muted) }
    }

    /// Sound that goes to a mixer nobody is listening to, or to none at all.
    /// The tests read what it would have played.
    pub fn on(mixer: Option<Mixer>, muted: bool) -> Self {
        Self {
            _device: None,
            mixer,
            clips: HashMap::new(),
            volume: DEFAULT_VOLUME,
            column: None,
            music: None,
            track: None,
            mix: Mix::default(),
            muted,
        }
    }

    /// Load a pack's sounds and start one of its tracks.
    pub fn load(&mut self, pack: &Pack, track: Option<&Variation>) {
        let m = &pack.manifest;
        self.clips.clear();
        let sounds = m.sfx.iter().map(|(name, rel)| (name.clone(), rel));
        let columns = m.lane_sfx.iter().map(|(lane, rel)| (format!("col:{lane}"), rel));
        for (name, rel) in sounds.chain(columns) {
            if let Ok(bytes) = std::fs::read(pack.asset(rel)) {
                self.clips.insert(name, bytes.into());
            }
        }
        self.volume = m.volume.unwrap_or(DEFAULT_VOLUME);
        for player in [self.column.take(), self.music.take()].into_iter().flatten() {
            player.stop();
        }
        self.track = None;
        let (Some(mixer), Some(track)) = (&self.mixer, track) else { return };
        let Ok(file) = File::open(pack.asset(&track.src)) else { return };
        let Ok(source) = Decoder::new_looped(BufReader::new(file)) else { return };
        let player = Player::connect_new(mixer);
        player.append(source);
        self.music = Some(player);
        let volume = track.volume.or(m.music_volume).unwrap_or(DEFAULT_MUSIC_VOLUME);
        self.track = Some((pack.id.clone(), track.src.clone(), volume));
        self.tune_music();
    }

    /// Set the track's volume from the mixer, and pause it while it is silenced.
    fn tune_music(&self) {
        let (Some(music), Some((pack, src, volume))) = (&self.music, &self.track) else { return };
        let gain = self.mix.music_gain(pack, src);
        music.set_volume(volume * gain);
        if self.muted || gain == 0.0 { music.pause() } else { music.play() }
    }

    pub fn mix(&self) -> &Mix {
        &self.mix
    }

    /// Change the mixer's levels. The playing track follows at once.
    pub fn remix(&mut self, change: impl FnOnce(&mut Mix)) {
        change(&mut self.mix);
        self.tune_music();
    }

    /// The loaded sounds by name, with the column sounds last.
    pub fn sounds(&self) -> Vec<String> {
        let mut names: Vec<String> = self.clips.keys().cloned().collect();
        names.sort_by_key(|name| (name.starts_with("col:"), name.clone()));
        names
    }

    pub fn play(&mut self, name: &str) {
        if self.muted {
            return;
        }
        let Some(mixer) = &self.mixer else { return };
        // The mixer goes by the clip that sounds, which is the one its panel lists.
        let clip = if self.clips.contains_key(name) { Some(name) } else { fallback(name) };
        let Some((clip, bytes)) = clip.and_then(|clip| Some((clip, self.clips.get(clip)?))) else { return };
        let level = self.mix.sfx_gain(clip);
        if level == 0.0 {
            return;
        }
        let Ok(source) = Decoder::new(Cursor::new(bytes.clone())) else { return };
        let source = source.amplify(self.volume * gain(name) * level);
        if name.starts_with("col:") {
            let voice = Player::connect_new(mixer);
            voice.append(source);
            // Letting go of a player does not silence it, so the old voice is stopped.
            if let Some(last) = self.column.replace(voice) {
                last.stop();
            }
        } else {
            mixer.add(source);
        }
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted && let Some(voice) = self.column.take() {
            voice.stop();
        }
        self.tune_music();
    }
}

/// Open the sound device and play each file for a second, very quietly, and
/// say whether the device took it. This is `skeinboard --probe-audio <file>...`,
/// for telling a silent board from a broken one.
pub fn probe(files: &[String]) {
    let Ok(mut device) = DeviceSinkBuilder::open_default_sink() else {
        return println!("no sound device could be opened");
    };
    device.log_on_drop(false);
    let config = device.config();
    println!("device open: {} channel(s) at {} Hz", config.channel_count(), config.sample_rate());
    for file in files {
        let Ok(opened) = File::open(file) else {
            println!("{file}: could not be read");
            continue;
        };
        let Ok(source) = Decoder::try_from(opened) else {
            println!("{file}: could not be decoded");
            continue;
        };
        let player = Player::connect_new(device.mixer());
        player.set_volume(0.02);
        player.append(source);
        std::thread::sleep(std::time::Duration::from_millis(1000));
        println!("{file}: the device played {:.2}s of it", player.get_pos().as_secs_f32());
        player.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes the files named in `SKBD_TEST_AUDIO` (colon separated), which
    /// needs no sound device. Run with `--ignored` against real pack files.
    #[test]
    #[ignore]
    fn real_pack_files_decode() {
        let files = std::env::var("SKBD_TEST_AUDIO").expect("set SKBD_TEST_AUDIO");
        for file in files.split(':') {
            let bytes: Arc<[u8]> = std::fs::read(file).unwrap().into();
            let samples = Decoder::new(Cursor::new(bytes)).unwrap_or_else(|e| panic!("{file}: {e}")).take(1000).count();
            assert_eq!(samples, 1000, "{file} decoded to too few samples");
            let looped = Decoder::new_looped(BufReader::new(File::open(file).unwrap()));
            assert!(looped.is_ok(), "{file} did not open as a loop");
        }
    }

    /// One second of a 440 Hz tone as a WAV file.
    fn tone() -> Vec<u8> {
        let rate = 8000u32;
        let samples: Vec<i16> = (0..rate)
            .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 12000.0) as i16)
            .collect();
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        wav
    }

    /// A pack on disk with one sound, one column sound and one track.
    fn pack(name: &str) -> Pack {
        let dir = std::env::temp_dir().join(format!("skeinboard-audio-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["act.wav", "col.wav", "song.wav"] {
            std::fs::write(dir.join(file), tone()).unwrap();
        }
        let mut pack = Pack { dir: dir.to_string_lossy().into_owned(), ..Pack::default() };
        pack.manifest.sfx.insert("act".into(), "act.wav".into());
        pack.manifest.lane_sfx.insert("mine".into(), "col.wav".into());
        pack.manifest.volume = Some(1.0);
        pack
    }

    /// How loud the next stretch of the mixer's output is.
    fn loudness(output: &mut rodio::mixer::MixerSource) -> f32 {
        output.take(4000).map(|s| s.abs()).fold(0.0, f32::max)
    }

    fn offline(muted: bool) -> (Audio, rodio::mixer::MixerSource) {
        let (mixer, output) =
            rodio::mixer::mixer(std::num::NonZero::new(1).unwrap(), std::num::NonZero::new(8000).unwrap());
        (Audio::on(Some(mixer), muted), output)
    }

    #[test]
    fn a_sound_reaches_the_mixer_and_a_missing_one_does_not() {
        let (mut audio, mut output) = offline(false);
        audio.load(&pack("sfx"), None);
        assert_eq!(loudness(&mut output), 0.0);
        audio.play("nope");
        assert_eq!(loudness(&mut output), 0.0);
        audio.play("act");
        assert!(loudness(&mut output) > 0.2);
    }

    #[test]
    fn a_column_sound_is_quieter_and_muting_silences_everything() {
        let (mut audio, mut output) = offline(false);
        audio.load(&pack("col"), None);
        audio.play("col:mine");
        let column = loudness(&mut output);
        assert!(column > 0.1 && column < 0.3, "a column sound plays at 0.6 gain, got {column}");
        audio.set_muted(true);
        audio.play("act");
        let _ = output.by_ref().take(800).count();
        assert_eq!(loudness(&mut output), 0.0);
    }

    #[test]
    fn a_new_column_sound_cuts_the_last_one_off() {
        let (mut audio, mut output) = offline(false);
        audio.load(&pack("cut"), None);
        audio.play("col:mine");
        let _ = output.by_ref().take(800).count();
        audio.play("col:mine");
        let _ = output.by_ref().take(800).count();
        // Two voices at once would peak at twice one voice's level.
        let together = loudness(&mut output);
        assert!(together < 0.3, "only the newest column sound should be playing, got {together}");
    }

    #[test]
    fn changing_theme_stops_the_old_track() {
        let (mut audio, mut output) = offline(false);
        let track = Variation { src: "song.wav".into(), volume: Some(0.5), looping: true, ..Variation::default() };
        audio.load(&pack("swap"), Some(&track));
        assert!(loudness(&mut output) > 0.1);
        audio.load(&pack("swap"), None);
        let _ = output.by_ref().take(800).count();
        assert_eq!(loudness(&mut output), 0.0);
    }

    #[test]
    fn music_loops_at_its_volume_and_pauses_when_muted() {
        let (mut audio, mut output) = offline(false);
        let track = Variation { src: "song.wav".into(), volume: Some(0.5), looping: true, ..Variation::default() };
        audio.load(&pack("music"), Some(&track));
        let playing = loudness(&mut output);
        assert!(playing > 0.1 && playing < 0.25, "the track plays at half volume, got {playing}");
        // Past the end of the one-second file: a loop is still sounding.
        let _ = output.by_ref().take(16000).count();
        assert!(loudness(&mut output) > 0.1);
        audio.set_muted(true);
        let _ = output.by_ref().take(2000).count();
        assert_eq!(loudness(&mut output), 0.0);
        audio.set_muted(false);
        let _ = output.by_ref().take(2000).count();
        assert!(loudness(&mut output) > 0.1);
    }

    fn set(audio: &mut Audio, key: &str, level: u8, on: bool) {
        let mut settings = crate::settings::Settings::default();
        audio.remix(|mix| mix.set(&mut settings, key, crate::mixer::Channel { level, on }));
    }

    #[test]
    fn the_mixer_scales_an_effect_and_switches_it_off() {
        use crate::mixer::{MASTER_SFX, sfx_key};
        let (mut audio, mut output) = offline(false);
        audio.load(&pack("mix"), None);
        let mut heard = |audio: &mut Audio| {
            audio.play("act");
            let peak = loudness(&mut output);
            // The rest of the one-second clip is let run out.
            let _ = output.by_ref().take(8000).count();
            peak
        };
        let full = heard(&mut audio);
        set(&mut audio, &sfx_key("act"), 50, true);
        let half = heard(&mut audio);
        assert!((half / full - 0.5).abs() < 0.02, "half level is half as loud, got {half} of {full}");
        set(&mut audio, MASTER_SFX, 50, true);
        let quarter = heard(&mut audio);
        assert!((quarter / full - 0.25).abs() < 0.02, "the master scales it again, got {quarter} of {full}");

        set(&mut audio, &sfx_key("act"), 50, false);
        assert_eq!(heard(&mut audio), 0.0);
        set(&mut audio, &sfx_key("act"), 100, true);
        set(&mut audio, MASTER_SFX, 100, false);
        assert_eq!(heard(&mut audio), 0.0, "the master switched off silences every effect");
    }

    #[test]
    fn the_mixer_moves_the_playing_track_and_pauses_one_switched_off() {
        use crate::mixer::{MASTER_MUSIC, music_key};
        let (mut audio, mut output) = offline(false);
        let track = Variation { src: "song.wav".into(), volume: Some(1.0), looping: true, ..Variation::default() };
        let pack = Pack { id: "mixed".into(), ..pack("mixmusic") };
        audio.load(&pack, Some(&track));
        let heard = |output: &mut rodio::mixer::MixerSource| {
            let _ = output.by_ref().take(2000).count();
            loudness(output)
        };
        let full = heard(&mut output);
        assert!(full > 0.3);
        let key = music_key("mixed", "song.wav");
        set(&mut audio, &key, 50, true);
        let half = heard(&mut output);
        assert!((half / full - 0.5).abs() < 0.02, "half level is half as loud, got {half} of {full}");
        set(&mut audio, MASTER_MUSIC, 50, true);
        let quarter = heard(&mut output);
        assert!((quarter / full - 0.25).abs() < 0.02, "the master scales it again, got {quarter} of {full}");
        set(&mut audio, &music_key("other", "song.wav"), 10, false);
        assert!(heard(&mut output) > 0.05, "another pack's track of the same name is a different channel");

        set(&mut audio, &key, 50, false);
        assert_eq!(heard(&mut output), 0.0);
        set(&mut audio, &key, 100, true);
        assert!(heard(&mut output) > 0.1);
        set(&mut audio, MASTER_MUSIC, 100, false);
        assert_eq!(heard(&mut output), 0.0);
        // Unmuting does not start a track the mixer has switched off.
        audio.set_muted(true);
        audio.set_muted(false);
        assert_eq!(heard(&mut output), 0.0);

        // A track loaded while its channel is quiet starts that way.
        set(&mut audio, MASTER_MUSIC, 100, true);
        set(&mut audio, &key, 50, true);
        audio.load(&pack, Some(&track));
        let loaded = heard(&mut output);
        assert!((loaded / full - 0.5).abs() < 0.02, "got {loaded} of {full}");
    }

    #[test]
    fn an_older_packs_stand_in_sound_follows_its_own_channel() {
        let (mut audio, mut output) = offline(false);
        let mut pack = pack("standin");
        pack.manifest.sfx.insert("lane".into(), "act.wav".into());
        audio.load(&pack, None);
        assert_eq!(audio.sounds(), ["act", "lane", "col:mine"]);
        set(&mut audio, &crate::mixer::sfx_key("lane"), 100, false);
        audio.play("press");
        assert_eq!(loudness(&mut output), 0.0);
        audio.play("act");
        assert!(loudness(&mut output) > 0.2);
    }

    #[test]
    fn quiet_sounds_are_scaled_down() {
        assert_eq!(gain("hover"), 0.45);
        assert_eq!(gain("col:mine"), 0.6);
        assert_eq!(gain("act"), 1.0);
        assert_eq!(fallback("press"), Some("lane"));
        assert_eq!(fallback("act"), None);
    }
}

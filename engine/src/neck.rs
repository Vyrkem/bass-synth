//! The neck, whole or split in two parts, each with its own sound: the current
//! one, a preset, or the bass alone.
//!
//! Each part has its own synth, so that what one was playing can end while the
//! other starts. Both listen to the whole bass and play only their notes.

use crate::presets::Preset;
use crate::synth::{BassSynth, NoteRange, Settings};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sound {
    /// What the knobs are set to.
    Current,
    Dry,
    Patch,
}

/// A preset ready to be played.
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    pub settings: Settings,
    pub synth_level: f32,
    /// Length of the LFO cycles in beats, for those locked to the tempo.
    pub lfo_beats: [Option<f32>; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct NeckSettings {
    /// First note of the high part. `None` plays the current sound everywhere.
    pub split: Option<i32>,
    /// Low part, then high part.
    pub sounds: [Sound; 2],
    pub patches: [Patch; 2],
    /// Beats per minute.
    pub tempo: f32,
}

/// Fade between the dry level of the two parts.
const DRY_FADE_S: f32 = 0.008;

pub struct NeckSynth {
    sample_rate: f32,
    synths: [BassSynth; 2],
    settings: [Settings; 2],
    /// Level of each part, when it is not the one of the current sound.
    levels: [Option<f32>; 2],
    split: Option<i32>,
    dry: [bool; 2],
    /// The second synth is needed.
    both: bool,
    /// Synth that plays the current sound, for display.
    main: usize,
    dry_boost: f32,
}

impl NeckSynth {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            synths: [BassSynth::new(sample_rate), BassSynth::new(sample_rate)],
            settings: [Settings::DEFAULT; 2],
            levels: [None; 2],
            split: None,
            dry: [false; 2],
            both: false,
            main: 0,
            dry_boost: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.synths.iter_mut().for_each(BassSynth::reset);
        self.dry_boost = 0.0;
    }

    /// The synth playing the current sound. Hears every note, even those that
    /// it leaves to the other part.
    pub fn main(&self) -> &BassSynth {
        &self.synths[self.main]
    }

    /// How far the dry signal must go from its usual level to full level: 0
    /// for a synth part, 1 for a dry one.
    pub fn dry_boost(&self) -> f32 {
        self.dry_boost
    }

    /// To be called before `process`, each time the settings change.
    pub fn configure(&mut self, current: &Settings, neck: &NeckSettings) {
        // A single synth when both parts sound the same: it can glide from
        // one to the other.
        let split = neck.split.filter(|_| neck.sounds != [Sound::Current; 2]);
        let both = split.is_some();
        if both && !self.both {
            // Do not play what was left when it was last used.
            self.synths[1].reset();
        }
        self.both = both;
        self.split = split;
        self.main = usize::from(both && neck.sounds[0] != Sound::Current && neck.sounds[1] == Sound::Current);

        let Some(from) = split else {
            self.settings[0] = *current;
            self.levels = [None; 2];
            self.dry = [false; 2];
            self.synths[0].set_range(NoteRange::ALL);
            return;
        };
        let ranges = [NoteRange { first: i32::MIN, last: from - 1 }, NoteRange { first: from, last: i32::MAX }];
        for (i, (range, sound)) in ranges.into_iter().zip(neck.sounds).enumerate() {
            self.dry[i] = sound == Sound::Dry;
            self.synths[i].set_range(if self.dry[i] { NoteRange::NONE } else { range });
            (self.settings[i], self.levels[i]) = match sound {
                Sound::Patch => {
                    let patch = &neck.patches[i];
                    (patch.for_bass_of(current, neck.tempo), Some(patch.synth_level))
                }
                Sound::Current | Sound::Dry => (*current, None),
            };
        }
    }

    /// Takes one mono sample of bass, returns one stereo sample of synth at
    /// its final level; `level` is the one of the current sound.
    pub fn process(&mut self, input: f32, level: f32) -> [f32; 2] {
        let used = if self.both { 2 } else { 1 };
        let mut out = [0.0; 2];
        for i in 0..used {
            let level = self.levels[i].unwrap_or(level);
            let wet = self.synths[i].process(input, &self.settings[i]);
            for (out, wet) in out.iter_mut().zip(wet) {
                *out += wet * level;
            }
        }

        let dry = match (self.split, self.main().note_started()) {
            (Some(from), Some(note)) => self.dry[usize::from(note >= from)],
            // Until the note is known, let the attack through: a dry part
            // would lose it.
            (Some(_), None) => self.dry.contains(&true),
            (None, _) => false,
        };
        let target = f32::from(u8::from(dry));
        self.dry_boost += (target - self.dry_boost) / (DRY_FADE_S * self.sample_rate);
        out
    }
}

impl From<&Preset> for Patch {
    fn from(preset: &Preset) -> Self {
        Self {
            settings: preset.settings,
            synth_level: preset.synth_level,
            lfo_beats: [None; 2],
        }
    }
}

impl Patch {
    /// The settings that depend on the bass and the player are not part of a
    /// preset: they are the current ones.
    fn for_bass_of(&self, current: &Settings, tempo: f32) -> Settings {
        let mut settings = Settings {
            sensitivity: current.sensitivity,
            gate: current.gate,
            repeat: current.repeat,
            tracking: current.tracking,
            strings: current.strings,
            scale: current.scale,
            key: current.key,
            ..self.settings
        };
        for (lfo, beats) in settings.lfos.iter_mut().zip(self.lfo_beats) {
            if let Some(beats) = beats {
                lfo.rate_hz = tempo / 60.0 / beats;
            }
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::PRESETS;
    use crate::scale::Scale;

    const SR: f32 = 48_000.0;

    /// A low E then a high G, on each side of the split, then silence.
    fn bass() -> Vec<f32> {
        let note = |freq: f32| {
            (0..24_000).map(move |i| {
                let t = i as f32 / SR;
                let wave: f32 = (1..=5)
                    .map(|h| (std::f32::consts::TAU * (freq * h as f32 * t).fract()).sin() / h as f32)
                    .sum();
                0.3 * wave * (-3.0 * t).exp()
            })
        };
        note(41.2).chain(note(98.0)).chain(std::iter::repeat_n(0.0, 24_000)).collect()
    }

    fn patch(name: &str) -> Patch {
        let preset = PRESETS.iter().find(|p| p.name == name).unwrap();
        Patch { settings: preset.settings, synth_level: preset.synth_level, lfo_beats: [None; 2] }
    }

    fn neck(sounds: [Sound; 2]) -> NeckSettings {
        NeckSettings {
            split: Some(40),
            sounds,
            patches: [patch("Reese"), patch("Funk")],
            tempo: 120.0,
        }
    }

    /// Output, and dry boost, for each sample.
    fn play(neck: &NeckSettings) -> (Vec<f32>, Vec<f32>) {
        let mut synth = NeckSynth::new(SR);
        synth.configure(&Settings::DEFAULT, neck);
        bass().into_iter().map(|x| (synth.process(x, 0.7)[0], synth.dry_boost())).unzip()
    }

    fn alone(patch: &Patch) -> Vec<f32> {
        let mut synth = BassSynth::new(SR);
        let level = patch.synth_level;
        bass().into_iter().map(|x| synth.process(x, &patch.settings)[0] * level).collect()
    }

    fn loudest(signal: &[f32]) -> f32 {
        signal.iter().fold(0.0, |max, x| max.max(x.abs()))
    }

    #[test]
    fn a_whole_neck_is_the_plain_synth() {
        let expected = alone(&patch("Init"));
        let whole = NeckSettings { split: None, ..neck([Sound::Dry, Sound::Patch]) };
        for neck in [whole, neck([Sound::Current; 2])] {
            let (out, boost) = play(&neck);
            assert_eq!(out, expected);
            assert_eq!(loudest(&boost), 0.0);
        }
    }

    #[test]
    fn one_part_can_stay_dry() {
        // Leaves the low note time to fade once the high one is found.
        for (sounds, dry, synth) in [
            ([Sound::Current, Sound::Dry], 36_000..48_000, 6_000..24_000),
            ([Sound::Dry, Sound::Current], 6_000..24_000, 36_000..48_000),
        ] {
            let (out, boost) = play(&neck(sounds));
            assert!(loudest(&out[dry.clone()]) < 1e-3, "{sounds:?}: {}", loudest(&out[dry.clone()]));
            assert!(boost[dry].iter().all(|b| *b > 0.99));
            assert!(loudest(&out[synth.clone()]) > 0.05, "{sounds:?}");
            assert!(boost[synth].iter().all(|b| *b < 0.01));
        }
    }

    #[test]
    fn each_part_plays_its_own_preset() {
        let settings = neck([Sound::Patch; 2]);
        let (out, _) = play(&settings);
        let low = alone(&settings.patches[0]);
        assert_eq!(out[..24_000], low[..24_000]);
        // The free LFOs and oscillators are not at the same point of their
        // cycle: compare the levels.
        let energy = |x: &[f32]| x[30_000..48_000].iter().map(|x| x * x).sum::<f32>();
        let ratio = energy(&out) / energy(&alone(&settings.patches[1]));
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
        let other = energy(&out) / energy(&low);
        assert!(!(0.95..1.05).contains(&other), "the test cannot tell the presets apart");
    }

    #[test]
    fn the_tail_of_a_part_goes_on_over_the_other() {
        let mut settings = neck([Sound::Patch, Sound::Dry]);
        settings.patches[0].settings.reverb.on = true;
        settings.patches[0].settings.reverb.mix = 1.0;
        let (out, _) = play(&settings);
        assert!(loudest(&out[30_000..36_000]) > 1e-3);
    }

    #[test]
    fn a_preset_plays_in_the_current_scale() {
        let current = Settings { scale: Scale::Dorian, key: 9, ..Settings::DEFAULT };
        let settings = patch("Reese").for_bass_of(&current, 120.0);
        assert_eq!((settings.scale, settings.key), (Scale::Dorian, 9));
    }

    #[test]
    fn locked_lfos_follow_the_tempo() {
        let patch = Patch { lfo_beats: [Some(0.5), None], ..patch("Wobble") };
        let settings = patch.for_bass_of(&Settings::DEFAULT, 90.0);
        assert_eq!(settings.lfos[0].rate_hz, 3.0);
        assert_eq!(settings.lfos[1].rate_hz, patch.settings.lfos[1].rate_hz);
    }
}

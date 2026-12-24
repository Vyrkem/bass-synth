//! The synth voice: turns a bass signal into a synth signal.
//! Independent from nih-plug so it can be tested and rendered offline.

use crate::dsp::{EnvelopeFollower, Lowpass, Oscillator, PitchTracker, Shape};

/// The gate closes at this fraction of its opening threshold, so that a
/// decaying note does not make it chatter.
const GATE_HYSTERESIS: f32 = 0.5;
const GATE_ATTACK_S: f32 = 0.002;
const GATE_RELEASE_S: f32 = 0.030;

/// Snapshot of all the sound settings, for one sample.
/// `Default` is also the source of the plugin parameters' default values.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Linear gain applied before the detection.
    pub sensitivity: f32,
    /// Envelope level that opens the gate.
    pub gate: f32,
    pub glide_s: f32,
    /// Snap to the nearest semitone (loses bends and vibrato).
    pub snap: bool,
    pub shape: Shape,
    pub octave: i32,
    pub detune_cents: f32,
    pub sub: f32,
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub env_amount: f32,
    /// 0 = constant level, 1 = follows the playing.
    pub dynamics: f32,
}

impl Settings {
    pub const DEFAULT: Self = Self {
        sensitivity: 2.0,
        gate: 0.03,
        glide_s: 0.01,
        snap: false,
        shape: Shape::Saw,
        octave: 0,
        detune_cents: 8.0,
        sub: 0.4,
        cutoff_hz: 250.0,
        resonance: 0.4,
        env_amount: 0.6,
        dynamics: 0.7,
    };
}

impl Default for Settings {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Maps how hard you play to the filter cutoff: this is the "touch" of the
/// instrument. `env` and `amount` are both in 0..=1.
///
/// TODO(Cedric): shape this response to your playing. Currently it is linear
/// in octaves: a full-strength note opens the filter by 5 octaves.
fn filter_cutoff(base_hz: f32, env: f32, amount: f32) -> f32 {
    const RANGE_OCTAVES: f32 = 5.0;
    base_hz * (RANGE_OCTAVES * amount * env).exp2()
}

pub struct BassSynth {
    sample_rate: f32,
    tracker: PitchTracker,
    follower: EnvelopeFollower,
    osc_a: Oscillator,
    osc_b: Oscillator,
    osc_sub: Oscillator,
    filter: Lowpass,

    gate_open: bool,
    gate_gain: f32,
    /// Current pitch in MIDI notes, after glide. `None` until the first note.
    pitch: Option<f32>,
    env: f32,
}

impl BassSynth {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            tracker: PitchTracker::new(sample_rate),
            follower: EnvelopeFollower::new(sample_rate),
            osc_a: Oscillator::default(),
            osc_b: Oscillator::default(),
            osc_sub: Oscillator::default(),
            filter: Lowpass::default(),
            gate_open: false,
            gate_gain: 0.0,
            pitch: None,
            env: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.tracker.reset();
        self.follower.reset();
        self.osc_a.reset();
        self.osc_b.reset();
        self.osc_sub.reset();
        self.filter.reset();
        self.gate_open = false;
        self.gate_gain = 0.0;
        self.pitch = None;
        self.env = 0.0;
    }

    /// Pitch being played in MIDI notes, or `None` when silent.
    pub fn playing_note(&self) -> Option<f32> {
        self.pitch.filter(|_| self.gate_open)
    }

    /// Input level after sensitivity, 0..=1.
    pub fn level(&self) -> f32 {
        self.env
    }

    pub fn process(&mut self, input: f32, s: &Settings) -> f32 {
        // A single NaN would otherwise stay in the filters forever.
        let input = if input.is_finite() { input * s.sensitivity } else { 0.0 };

        self.env = self.follower.process(input).min(1.0);
        if !self.gate_open && self.env > s.gate {
            self.gate_open = true;
            self.tracker.forget_note();
        } else if self.gate_open && self.env < s.gate * GATE_HYSTERESIS {
            self.gate_open = false;
        }

        let tracked = self.tracker.process(input).filter(|_| self.gate_open);
        if let Some(freq) = tracked {
            let mut target = 69.0 + 12.0 * (freq / 440.0).log2();
            if s.snap {
                target = target.round();
            }
            self.pitch = Some(match self.pitch {
                // Glide between linked notes only, not out of a silence.
                Some(p) if self.gate_gain > 0.01 && s.glide_s > 0.0 => {
                    p + (target - p) * (1.0 - (-1.0 / (s.glide_s * self.sample_rate)).exp())
                }
                _ => target,
            });
        }

        // Stay silent until the pitch is known rather than play a wrong note.
        let (gate_target, gate_time) = if tracked.is_some() {
            (1.0, GATE_ATTACK_S)
        } else {
            (0.0, GATE_RELEASE_S)
        };
        self.gate_gain += (gate_target - self.gate_gain) / (gate_time * self.sample_rate);

        let Some(pitch) = self.pitch else { return 0.0 };
        let note = pitch + 12.0 * s.octave as f32;
        let hz = |semitones: f32| 440.0 * ((semitones - 69.0) / 12.0).exp2();
        let spread = s.detune_cents / 200.0;

        let a = self.osc_a.process(hz(note - spread), s.shape, self.sample_rate);
        let b = self.osc_b.process(hz(note + spread), s.shape, self.sample_rate);
        let sub = self.osc_sub.process(hz(note - 12.0), Shape::Sine, self.sample_rate);
        let mix = 0.35 * (a + b) + 0.7 * s.sub * sub;

        let cutoff = filter_cutoff(s.cutoff_hz, self.env, s.env_amount);
        let q = 0.707 * (4.0 * s.resonance).exp2();
        let filtered = self.filter.process(mix, cutoff, q, self.sample_rate);

        // tanh tames the resonance peaks and adds a little warmth.
        (filtered * self.env.powf(s.dynamics) * self.gate_gain).tanh()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    const TARGET_DB: f32 = -16.3;

    /// Rough plucked string: decaying harmonics, brighter at the attack.
    fn pluck(freq: f32, seconds: f32, sr: f32) -> Vec<f32> {
        (0..(seconds * sr) as usize)
            .map(|i| {
                let t = i as f32 / sr;
                let sum: f32 = (1..=8)
                    .map(|h| {
                        let h = h as f32;
                        let phase = std::f32::consts::TAU * (freq * h * t).fract();
                        phase.sin() / h * (-t * (1.0 + h)).exp()
                    })
                    .sum();
                0.3 * sum
            })
            .collect()
    }

    #[test]
    fn presets_have_matched_loudness() {
        for preset in crate::presets::PRESETS {
            // Average over the open strings, each note played for 0.5 s.
            let mut energy = 0.0;
            let mut peak = 0.0f32;
            let mut count = 0;
            for freq in [30.87, 41.2, 55.0, 73.42, 98.0] {
                let mut synth = BassSynth::new(SR);
                for x in pluck(freq, 0.5, SR) {
                    let y = synth.process(x, &preset.settings) * preset.synth_level;
                    assert!(y.is_finite());
                    energy += y * y;
                    peak = peak.max(y.abs());
                    count += 1;
                }
            }
            let rms_db = 10.0 * (energy / count as f32).log10();
            println!("{}: {rms_db:.1} dB rms, peak {peak:.2}", preset.name);
            assert!((rms_db - TARGET_DB).abs() < 0.5, "{} at {rms_db:.1} dB", preset.name);
        }
    }

    fn midi(freq: f32) -> f32 {
        69.0 + 12.0 * (freq / 440.0).log2()
    }

    #[test]
    fn locks_on_open_strings_quickly_and_in_tune() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            for freq in [30.87, 41.2, 55.0, 73.42, 98.0, 196.0, 392.0] {
                let mut synth = BassSynth::new(sr);
                let mut locked_at = None;
                let mut worst = 0.0f32;
                let settings = Settings { glide_s: 0.0, ..Default::default() };
                for (i, x) in pluck(freq, 0.5, sr).into_iter().enumerate() {
                    let out = synth.process(x, &settings);
                    assert!(out.is_finite() && out.abs() <= 1.0);
                    if let Some(note) = synth.playing_note() {
                        locked_at.get_or_insert(i);
                        worst = worst.max((note - midi(freq)).abs());
                    }
                }
                let ms = locked_at.expect("never locked") as f32 / sr * 1000.0;
                println!("{sr} Hz, {freq} Hz: {ms:.1} ms, worst {:.1} cents", worst * 100.0);
                assert!(ms < 80.0, "{freq} Hz locked after {ms} ms");
                assert!(worst < 0.5, "{freq} Hz off by {worst} semitones");
            }
        }
    }

    #[test]
    fn follows_a_note_change_without_passing_through_silence() {
        let mut synth = BassSynth::new(SR);
        let settings = Settings { glide_s: 0.0, ..Default::default() };
        for freq in [41.2, 61.74, 82.41, 55.0] {
            for x in pluck(freq, 0.4, SR) {
                synth.process(x, &settings);
            }
            let note = synth.playing_note().expect("note lost");
            assert!((note - midi(freq)).abs() < 0.2, "{freq} Hz tracked as {note}");
        }
    }

    #[test]
    fn silence_and_nan_produce_silence() {
        let mut synth = BassSynth::new(SR);
        for i in 0..48_000 {
            let x = if i == 100 { f32::NAN } else { 0.0 };
            assert_eq!(synth.process(x, &Settings::default()), 0.0);
        }
    }

    #[test]
    fn goes_silent_after_the_note() {
        let mut synth = BassSynth::new(SR);
        for x in pluck(55.0, 0.5, SR) {
            synth.process(x, &Settings::default());
        }
        let tail: Vec<f32> = (0..48_000).map(|_| synth.process(0.0, &Settings::default())).collect();
        assert!(tail[47_000..].iter().all(|x| x.abs() < 1e-4));
        assert!(synth.playing_note().is_none());
    }
}

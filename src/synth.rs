//! The synth voice: turns a bass signal into a synth signal.
//! Independent from nih-plug so it can be tested, rendered offline, or
//! ported to other hardware.

use crate::dsp::{
    EnvelopeFollower, FilterMode, PitchTracker, Shape, Svf, SvfCoeffs, Tracking, UnisonOscillator,
};
use crate::effects::{
    Chorus, ChorusSettings, Distortion, DistortionMode, DistortionSettings,
};
use crate::modulation::{
    Adsr, AdsrSettings, DESTINATION_COUNT, Destination, Lfo, LfoShape, Noise, SLOT_COUNT, SOURCE_COUNT, Slot, Source,
};

/// Envelopes, LFOs and modulations are updated once per this many samples.
pub const CONTROL_INTERVAL: usize = 8;

/// The gate closes at this fraction of its opening threshold, so that a
/// decaying note does not make it chatter.
const GATE_HYSTERESIS: f32 = 0.5;
const GATE_ATTACK_S: f32 = 0.002;
const GATE_RELEASE_S: f32 = 0.030;
/// Below this the voice is inaudible and is not computed.
const GATE_SILENT: f32 = 1e-5;
/// A pitch jump larger than this counts as a new note, not as a bend.
const NEW_NOTE_SEMITONES: f32 = 0.6;
/// The strength of a note is its highest level within this delay.
const VELOCITY_S: f32 = 0.04;

#[derive(Clone, Copy, Debug)]
pub struct OscSettings {
    pub shape: Shape,
    pub octave: i32,
    pub semitones: i32,
    pub fine_cents: f32,
    pub unison: usize,
    pub detune_cents: f32,
    pub width: f32,
    pub level: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct LfoSettings {
    pub shape: LfoShape,
    pub rate_hz: f32,
    /// Restart the cycle on each new note.
    pub retrigger: bool,
}

/// Snapshot of all the sound settings.
/// `DEFAULT` is also the source of the plugin parameters' default values.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Linear gain applied before the detection.
    pub sensitivity: f32,
    /// Envelope level that opens the gate.
    pub gate: f32,
    /// How easily the same note played again is detected; 0 = never.
    pub repeat: f32,
    pub tracking: Tracking,
    pub glide_s: f32,
    /// Snap to the nearest semitone (loses bends and vibrato).
    pub snap: bool,

    pub osc_a: OscSettings,
    pub osc_b: OscSettings,
    /// Phase modulation of oscillator A by oscillator B, whatever B's level.
    pub fm: f32,
    pub sub: f32,
    pub sub_octave: i32,
    /// Sub bypasses drive and filter, and stays clean and mono.
    pub sub_direct: bool,
    pub noise: f32,

    pub drive: f32,
    pub filter_mode: FilterMode,
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub env_amount: f32,

    pub distortion: DistortionSettings,
    pub chorus: ChorusSettings,

    /// Extra attack and release of the envelope used as a modulation source.
    pub env_attack_s: f32,
    pub env_release_s: f32,
    pub adsr: AdsrSettings,
    pub lfos: [LfoSettings; 2],
    pub mods: [Slot; SLOT_COUNT],

    /// 0 = constant level, 1 = follows the playing.
    pub dynamics: f32,
}

impl Settings {
    pub const DEFAULT: Self = Self {
        sensitivity: 2.0,
        gate: 0.03,
        repeat: 0.5,
        tracking: Tracking::Normal,
        glide_s: 0.01,
        snap: false,
        osc_a: OscSettings {
            shape: Shape::Saw,
            octave: 0,
            semitones: 0,
            fine_cents: 0.0,
            unison: 2,
            detune_cents: 8.0,
            width: 0.0,
            level: 1.0,
        },
        osc_b: OscSettings {
            shape: Shape::Saw,
            octave: 0,
            semitones: 0,
            fine_cents: 0.0,
            unison: 1,
            detune_cents: 10.0,
            width: 0.0,
            level: 0.0,
        },
        fm: 0.0,
        sub: 0.4,
        sub_octave: -1,
        sub_direct: false,
        noise: 0.0,
        drive: 0.0,
        filter_mode: FilterMode::Lowpass,
        cutoff_hz: 250.0,
        resonance: 0.4,
        env_amount: 0.6,
        distortion: DistortionSettings {
            on: false,
            mode: DistortionMode::Soft,
            mid: 0.4,
            high: 0.2,
            low_split_hz: 150.0,
            high_split_hz: 2000.0,
        },
        chorus: ChorusSettings { on: false, rate_hz: 0.6, depth: 0.5, mix: 0.5 },
        env_attack_s: 0.0,
        env_release_s: 0.0,
        adsr: AdsrSettings {
            attack_s: 0.002,
            decay_s: 0.3,
            sustain: 0.5,
            release_s: 0.1,
            amp: false,
        },
        lfos: [
            LfoSettings { shape: LfoShape::Sine, rate_hz: 1.0, retrigger: false },
            LfoSettings { shape: LfoShape::Triangle, rate_hz: 0.3, retrigger: false },
        ],
        mods: [Slot::EMPTY; SLOT_COUNT],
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

/// `amount` 0 is exactly clean.
fn drive(x: f32, amount: f32) -> f32 {
    let gain = 1.0 + 24.0 * amount * amount;
    let driven = (x * gain).tanh() * 0.7;
    x + (driven - x) * (4.0 * amount).min(1.0)
}

fn midi_to_hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

/// Fraction of the way to go in `dt` for a one-pole of the given time.
fn approach(dt: f32, time_s: f32) -> f32 {
    if time_s > 0.0 { 1.0 - (-dt / time_s).exp() } else { 1.0 }
}

/// Values computed at control rate and used for the following samples.
struct Controls {
    level_a: f32,
    level_b: f32,
    fm: f32,
    sub: f32,
    noise: f32,
    drive: f32,
    filter: SvfCoeffs,
    distortion_mid: f32,
    distortion_high: f32,
    chorus_mix: f32,
    volume: f32,
}

pub struct BassSynth {
    sample_rate: f32,
    tracker: PitchTracker,
    follower: EnvelopeFollower,
    osc_a: UnisonOscillator,
    osc_b: UnisonOscillator,
    osc_sub: UnisonOscillator,
    noise: Noise,
    filters: [Svf; 2],
    distortion: Distortion,
    chorus: Chorus,
    lfos: [Lfo; 2],
    adsr: Adsr,
    /// Level at the start of the note, and seconds elapsed since.
    velocity: f32,
    note_age: f32,

    gate_open: bool,
    gate_gain: f32,
    /// Pitch being played, in MIDI notes. `None` until the first note.
    target_pitch: Option<f32>,
    /// The same after glide.
    pitch: f32,
    tracking: bool,
    new_note: bool,
    /// The held note was played again on this very sample.
    repeated: bool,
    /// The next pitch comes out of a silence: do not glide to it.
    skip_glide: bool,

    env: f32,
    mod_env: f32,
    sources: [f32; SOURCE_COUNT],
    cutoff_hz: f32,
    controls: Controls,
    /// `Controls::volume`, smoothed between two updates.
    volume: f32,
    control_count: usize,
}

impl BassSynth {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            tracker: PitchTracker::new(sample_rate),
            follower: EnvelopeFollower::new(sample_rate),
            osc_a: UnisonOscillator::new(),
            osc_b: UnisonOscillator::new(),
            osc_sub: UnisonOscillator::new(),
            noise: Noise::new(0x1234_5678),
            filters: Default::default(),
            distortion: Distortion::new(sample_rate),
            chorus: Chorus::new(sample_rate),
            lfos: [Lfo::new(0x9E37_79B9), Lfo::new(0x7F4A_7C15)],
            adsr: Adsr::default(),
            velocity: 0.0,
            note_age: 0.0,
            gate_open: false,
            gate_gain: 0.0,
            target_pitch: None,
            pitch: 0.0,
            tracking: false,
            new_note: false,
            repeated: false,
            skip_glide: true,
            env: 0.0,
            mod_env: 0.0,
            sources: [0.0; SOURCE_COUNT],
            cutoff_hz: 0.0,
            controls: Controls {
                level_a: 0.0,
                level_b: 0.0,
                fm: 0.0,
                sub: 0.0,
                noise: 0.0,
                drive: 0.0,
                filter: SvfCoeffs::new(1000.0, 0.707, sample_rate),
                distortion_mid: 0.0,
                distortion_high: 0.0,
                chorus_mix: 0.0,
                volume: 0.0,
            },
            volume: 0.0,
            control_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.tracker.reset();
        self.follower.reset();
        self.filters = Default::default();
        self.distortion.reset();
        self.chorus.reset();
        self.adsr.reset();
        self.volume = 0.0;
        self.gate_open = false;
        self.gate_gain = 0.0;
        self.target_pitch = None;
        self.tracking = false;
        self.new_note = false;
        self.skip_glide = true;
        self.env = 0.0;
        self.mod_env = 0.0;
        self.control_count = 0;
    }

    /// Pitch being played in MIDI notes, or `None` when silent.
    pub fn playing_note(&self) -> Option<f32> {
        self.target_pitch.filter(|_| self.tracking)
    }

    /// True on the sample where the held note is found to be played again.
    pub fn repeated(&self) -> bool {
        self.repeated
    }

    /// Input level after sensitivity, 0..=1.
    pub fn level(&self) -> f32 {
        self.env
    }

    /// Current value of each modulation source, indexed by `Source`.
    pub fn sources(&self) -> &[f32; SOURCE_COUNT] {
        &self.sources
    }

    pub fn lfo_phases(&self) -> [f32; 2] {
        [self.lfos[0].phase(), self.lfos[1].phase()]
    }

    /// Filter cutoff after all modulations.
    pub fn cutoff_hz(&self) -> f32 {
        self.cutoff_hz
    }

    /// Takes one mono sample of bass, returns one stereo sample of synth.
    pub fn process(&mut self, input: f32, s: &Settings) -> [f32; 2] {
        // A single NaN would otherwise stay in the filters forever.
        let input = if input.is_finite() { input * s.sensitivity } else { 0.0 };

        self.env = self.follower.process(input).min(1.0);
        if !self.gate_open && self.env > s.gate {
            self.gate_open = true;
            self.tracker.begin_note();
        } else if self.gate_open && self.env < s.gate * GATE_HYSTERESIS {
            self.gate_open = false;
            self.tracker.end_note();
        }

        let tracked = self.tracker.process(input).filter(|_| self.gate_open);
        if let Some(freq) = tracked {
            let mut target = 69.0 + 12.0 * (freq / 440.0).log2();
            if s.snap {
                target = target.round();
            }
            let jumped = self
                .target_pitch
                .is_none_or(|old| (target - old).abs() > NEW_NOTE_SEMITONES);
            if !self.tracking || jumped {
                self.new_note = true;
                self.skip_glide |= self.gate_gain < 0.01;
            }
            self.target_pitch = Some(target);
        }
        self.tracking = tracked.is_some();
        self.repeated = self.tracker.take_repeated() && self.tracking;
        self.new_note |= self.repeated;

        if self.control_count == 0 {
            self.update_controls(s);
        }
        self.control_count = (self.control_count + 1) % CONTROL_INTERVAL;

        // Stay silent until the pitch is known rather than play a wrong note.
        let (gate_target, gate_time) = if self.tracking {
            (1.0, GATE_ATTACK_S)
        } else {
            (0.0, GATE_RELEASE_S)
        };
        self.gate_gain += (gate_target - self.gate_gain) / (gate_time * self.sample_rate);
        // In amp mode, the release may outlast the string.
        let gain = if s.adsr.amp { self.adsr.value() } else { self.gate_gain };
        let silent = gain < GATE_SILENT || self.target_pitch.is_none();
        self.volume += (self.controls.volume - self.volume) / CONTROL_INTERVAL as f32;
        let (voice, direct_sub) = if silent { ([0.0; 2], 0.0) } else { self.voice(s) };

        // Runs in silence too, to let its tail ring.
        let wet = self.chorus.process(voice, &s.chorus, self.controls.chorus_mix);
        // tanh tames the resonance peaks and adds a little warmth.
        wet.map(|y| (y + direct_sub).tanh())
    }

    fn update_controls(&mut self, s: &Settings) {
        let dt = CONTROL_INTERVAL as f32 / self.sample_rate;
        self.tracker.set_repeat_sensitivity(s.repeat);
        self.tracker.set_tracking(s.tracking);

        let time = if self.env > self.mod_env { s.env_attack_s } else { s.env_release_s };
        self.mod_env += (self.env - self.mod_env) * approach(dt, time);

        if let Some(target) = self.target_pitch {
            let step = if self.skip_glide { 1.0 } else { approach(dt, s.glide_s) };
            self.skip_glide = false;
            self.pitch += (target - self.pitch) * step;
        }
        self.note_age += dt;
        if std::mem::take(&mut self.new_note) {
            self.adsr.trigger();
            self.velocity = 0.0;
            self.note_age = 0.0;
            for (lfo, settings) in self.lfos.iter_mut().zip(&s.lfos) {
                if settings.retrigger {
                    lfo.retrigger();
                }
            }
        }

        if self.note_age < VELOCITY_S {
            self.velocity = self.velocity.max(self.env);
        }

        // The LFOs still see the previous sources, so that they can modulate
        // each other's rate.
        let rate_1 = self.modulated(s, Destination::Lfo1Rate, s.lfos[0].rate_hz);
        let rate_2 = self.modulated(s, Destination::Lfo2Rate, s.lfos[1].rate_hz);
        self.sources[Source::Envelope as usize] = self.mod_env;
        self.sources[Source::Lfo1 as usize] = self.lfos[0].process(s.lfos[0].shape, rate_1, dt);
        self.sources[Source::Lfo2 as usize] = self.lfos[1].process(s.lfos[1].shape, rate_2, dt);
        self.sources[Source::Note as usize] = ((self.pitch - 38.0) / 24.0).clamp(-1.0, 1.0);

        self.sources[Source::Adsr as usize] = self.adsr.process(&s.adsr, self.tracking, dt);

        let mut sums = [0.0; DESTINATION_COUNT];
        for slot in &s.mods {
            sums[slot.destination as usize] += slot.amount * self.sources[slot.source as usize];
        }
        let m = |destination: Destination, base: f32| {
            destination.apply(base, sums[destination as usize])
        };

        let pitch = m(Destination::Pitch, self.pitch);
        let osc_pitch =
            |o: &OscSettings| pitch + (12 * o.octave + o.semitones) as f32 + o.fine_cents / 100.0;
        let (a, b) = (&s.osc_a, &s.osc_b);
        self.osc_a.configure(
            midi_to_hz(osc_pitch(a)),
            a.unison,
            m(Destination::DetuneA, a.detune_cents),
            a.width,
            self.sample_rate,
        );
        self.osc_b.configure(
            midi_to_hz(m(Destination::PitchB, osc_pitch(b))),
            b.unison,
            m(Destination::DetuneB, b.detune_cents),
            b.width,
            self.sample_rate,
        );
        // Without its own transposition the sub follows oscillator A.
        let sub_pitch = pitch + (12 * (a.octave + s.sub_octave)) as f32;
        self.osc_sub.configure(midi_to_hz(sub_pitch), 1, 0.0, 0.0, self.sample_rate);

        self.cutoff_hz =
            filter_cutoff(m(Destination::Cutoff, s.cutoff_hz), self.mod_env, s.env_amount)
                .clamp(20.0, 20_000.0);
        if s.distortion.on {
            self.distortion.configure(&s.distortion);
        }
        let volume = if s.adsr.amp {
            self.velocity.powf(s.dynamics) * self.adsr.value()
        } else {
            self.env.powf(s.dynamics)
        };
        let q = 0.707 * (4.0 * m(Destination::Resonance, s.resonance)).exp2();
        self.controls = Controls {
            level_a: m(Destination::LevelA, a.level),
            level_b: m(Destination::LevelB, b.level),
            fm: m(Destination::Fm, s.fm),
            sub: m(Destination::Sub, s.sub),
            noise: m(Destination::Noise, s.noise),
            drive: m(Destination::Drive, s.drive),
            filter: SvfCoeffs::new(self.cutoff_hz, q, self.sample_rate),
            distortion_mid: m(Destination::DistortionMid, s.distortion.mid),
            distortion_high: m(Destination::DistortionHigh, s.distortion.high),
            chorus_mix: m(Destination::ChorusMix, s.chorus.mix),
            volume: m(Destination::Volume, volume),
        };
    }

    fn modulated(&self, s: &Settings, destination: Destination, base: f32) -> f32 {
        let sum = s
            .mods
            .iter()
            .filter(|slot| slot.destination == destination)
            .map(|slot| slot.amount * self.sources[slot.source as usize])
            .sum();
        destination.apply(base, sum)
    }

    /// Returns the stereo voice, and the sub that bypasses everything.
    fn voice(&mut self, s: &Settings) -> ([f32; 2], f32) {
        let c = &self.controls;

        let b = if c.level_b > 0.0 || c.fm > 0.0 {
            self.osc_b.process(s.osc_b.shape, 0.0)
        } else {
            [0.0; 2]
        };
        // Squared for finer control at low depths; up to one full cycle.
        let phase_mod = 0.5 * (b[0] + b[1]) * c.fm * c.fm;
        let a = self.osc_a.process(s.osc_a.shape, phase_mod);
        let sub = 0.7 * c.sub * self.osc_sub.process(Shape::Sine, 0.0)[0];
        let noise = 0.3 * c.noise * self.noise.next();
        let (filtered_sub, direct_sub) = if s.sub_direct { (0.0, sub) } else { (sub, 0.0) };

        let mut out = std::array::from_fn(|ch| {
            let mix = 0.5 * (c.level_a * a[ch] + c.level_b * b[ch]) + noise + filtered_sub;
            let driven = drive(mix, c.drive);
            self.filters[ch].process(driven, &c.filter, s.filter_mode)
        });
        // Before the VCA: the grain stays the same as the note fades.
        if s.distortion.on {
            out = self.distortion.process(
                out,
                s.distortion.mode,
                c.distortion_mid,
                c.distortion_high,
            );
        }
        let gain = self.volume * if s.adsr.amp { 1.0 } else { self.gate_gain };
        (out.map(|y| y * gain), direct_sub * gain)
    }
}

#[cfg(test)]
mod tests {
    use nih_plug::prelude::Enum;

    use super::*;
    use crate::midi::{Event, MidiConverter};
    use crate::modulation::DESTINATION_COUNT;

    const SR: f32 = 48_000.0;
    const TARGET_DB: f32 = -17.0;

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
            // Average over the open strings, long enough for slow beatings.
            let mut synth = BassSynth::new(SR);
            let mut energy = 0.0;
            let mut peak = 0.0f32;
            let mut count = 0;
            let strings = [30.87, 41.2, 55.0, 73.42, 98.0];
            for freq in strings.into_iter().cycle().take(60) {
                for x in pluck(freq, 0.5, SR) {
                    for y in synth.process(x, &preset.settings) {
                        let y = y * preset.synth_level;
                        assert!(y.is_finite());
                        energy += y * y;
                        peak = peak.max(y.abs());
                        count += 1;
                    }
                }
            }
            let rms_db = 10.0 * (energy / count as f32).log10();
            println!("{}: {rms_db:.1} dB rms, peak {peak:.2}", preset.name);
            // A short sound is as loud as a long one with less energy.
            let adsr = preset.settings.adsr;
            let short = adsr.amp && adsr.sustain == 0.0;
            let target = if short { TARGET_DB - 4.0 } else { TARGET_DB };
            assert!((rms_db - target).abs() < 0.5, "{} at {rms_db:.1} dB", preset.name);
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
                    assert!(out.iter().all(|y| y.is_finite() && y.abs() <= 1.0));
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

    /// Every routing at full depth: the output must stay finite and bounded.
    #[test]
    fn survives_every_modulation_at_full_depth() {
        for source in [Source::Envelope, Source::Lfo1, Source::Lfo2, Source::Note, Source::Adsr] {
            for index in 1..DESTINATION_COUNT {
                let destination = Destination::from_index(index);
                for amount in [-1.0, 1.0] {
                    let mut settings = Settings::DEFAULT;
                    settings.osc_b.level = 1.0;
                    settings.fm = 0.5;
                    settings.drive = 1.0;
                    settings.resonance = 1.0;
                    settings.distortion.on = true;
                    settings.chorus.on = true;
                    settings.mods[0] = Slot::new(source, destination, amount);
                    let mut synth = BassSynth::new(SR);
                    for x in pluck(55.0, 0.2, SR) {
                        let out = synth.process(x, &settings);
                        assert!(
                            out.iter().all(|y| y.is_finite() && y.abs() <= 1.0),
                            "{source:?} > {destination:?}: {out:?}"
                        );
                    }
                }
            }
        }
    }

    /// A modulation must be audible, i.e. really wired to the engine.
    #[test]
    fn every_destination_changes_the_sound() {
        let render = |slot| {
            let mut settings = Settings::DEFAULT;
            // Not at their limits, so that they can move both ways.
            settings.osc_a.level = 0.5;
            settings.osc_b.level = 0.5;
            settings.osc_b.unison = 3;
            settings.fm = 0.3;
            settings.distortion.on = true;
            settings.chorus.on = true;
            // Makes both LFO rates audible.
            settings.mods[1] = Slot::new(Source::Lfo1, Destination::Cutoff, 0.3);
            settings.mods[2] = Slot::new(Source::Lfo2, Destination::Cutoff, 0.3);
            settings.mods[0] = slot;
            let mut synth = BassSynth::new(SR);
            pluck(55.0, 0.5, SR).into_iter().map(|x| synth.process(x, &settings)[0]).collect::<Vec<_>>()
        };
        let reference = render(Slot::EMPTY);
        for index in 1..DESTINATION_COUNT {
            let destination = Destination::from_index(index);
            let changed = render(Slot::new(Source::Envelope, destination, 0.5));
            let difference: f32 = reference.iter().zip(&changed).map(|(a, b)| (a - b).abs()).sum();
            assert!(difference > 1.0, "{destination:?} has no effect");
        }
    }

    #[test]
    fn silence_and_nan_produce_silence() {
        let mut synth = BassSynth::new(SR);
        for i in 0..48_000 {
            let x = if i == 100 { f32::NAN } else { 0.0 };
            assert_eq!(synth.process(x, &Settings::default()), [0.0; 2]);
        }
    }

    #[test]
    fn goes_silent_after_the_note() {
        let mut synth = BassSynth::new(SR);
        for x in pluck(55.0, 0.5, SR) {
            synth.process(x, &Settings::default());
        }
        let tail: Vec<f32> = (0..48_000).map(|_| synth.process(0.0, &Settings::default())[0]).collect();
        assert!(tail[47_000..].iter().all(|x| x.abs() < 1e-4));
        assert!(synth.playing_note().is_none());
    }

    /// Plays `notes` one after the other, then silence; returns the events.
    fn to_midi(signal: &[f32], bends: bool) -> Vec<Event> {
        let mut synth = BassSynth::new(SR);
        let mut midi = MidiConverter::new(SR);
        let mut events = Vec::new();
        for &x in signal.iter().chain(&[0.0; 48_000]) {
            synth.process(x, &Settings::DEFAULT);
            midi.process(synth.playing_note(), synth.repeated(), synth.level(), bends, |e| events.push(e));
        }
        events
    }

    fn started(events: &[Event]) -> Vec<u8> {
        events
            .iter()
            .filter_map(|e| if let Event::On { note, .. } = e { Some(*note) } else { None })
            .collect()
    }

    #[test]
    fn midi_plays_each_note_once_including_repeats() {
        // Low B, E, E again, A, A again, D.
        let signal: Vec<f32> = [30.87, 41.2, 41.2, 55.0, 55.0, 73.42]
            .into_iter()
            .flat_map(|f| pluck(f, 0.5, SR))
            .collect();
        for bends in [false, true] {
            let events = to_midi(&signal, bends);
            assert_eq!(started(&events), [23, 28, 28, 33, 33, 38], "bends: {bends}");

            let mut held = None;
            for event in events {
                match event {
                    Event::On { note, velocity } => {
                        assert!(held.replace(note).is_none(), "overlapping notes");
                        assert!((0.1..=1.0).contains(&velocity));
                    }
                    Event::Off { note } => assert_eq!(held.take(), Some(note)),
                    Event::Bend(_) => {}
                }
            }
            assert!(held.is_none(), "stuck note");
        }
    }

    #[test]
    fn midi_bend_follows_a_slide_without_new_note() {
        // A1 bent up by one and a half semitone.
        let mut phase = 0.0f32;
        let signal: Vec<f32> = (0..48_000)
            .map(|i| {
                let up = ((i as f32 - 12_000.0) / 24_000.0).clamp(0.0, 1.0);
                phase = (phase + 55.0 * (1.5 * up / 12.0).exp2() / SR).fract();
                0.3 * Shape::Sine.value(phase, 0.0)
            })
            .collect();
        let events = to_midi(&signal, true);
        assert_eq!(started(&events), [33]);
        let highest = events
            .iter()
            .filter_map(|e| if let Event::Bend(b) = e { Some(*b) } else { None })
            .fold(0.0, f32::max);
        assert!((highest - 1.5).abs() < 0.1, "bent to {highest}");
    }

    /// Rounded notes heard one after the other; `None` is silence.
    fn heard(signal: &[f32]) -> Vec<Option<i32>> {
        let mut synth = BassSynth::new(SR);
        let mut heard = vec![None];
        for &x in signal {
            synth.process(x, &Settings::DEFAULT);
            let note = synth.playing_note().map(|n| n.round() as i32);
            if heard.last() != Some(&note) {
                heard.push(note);
            }
        }
        heard
    }

    fn hum(i: usize) -> f32 {
        0.004 * Shape::Sine.value((i as f32 * 60.0 / SR).fract(), 0.0)
    }

    #[test]
    fn hum_does_not_shake_the_end_of_a_note() {
        let signal: Vec<f32> =
            pluck(41.2, 2.2, SR).iter().enumerate().map(|(i, x)| x + hum(i)).collect();
        // It may end early, but on the right pitch.
        let notes: Vec<i32> = heard(&signal).into_iter().flatten().collect();
        assert_eq!(notes, [28]);
    }

    #[test]
    fn hum_is_not_a_note_after_a_muted_string() {
        let signal: Vec<f32> = pluck(41.2, 1.5, SR)
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let muted = (i as f32 / SR - 0.6).max(0.0);
                x * (-muted / 0.03).exp() + hum(i)
            })
            .collect();
        assert_eq!(heard(&signal), [None, Some(28), None]);
    }

    #[test]
    fn hears_a_new_note_over_a_ringing_string() {
        let mut signal = pluck(55.0, 1.0, SR);
        for (x, new) in signal[14_400..].iter_mut().zip(pluck(73.42, 0.7, SR)) {
            *x += new;
        }
        assert_eq!(heard(&signal), [None, Some(33), Some(38)]);
    }

    #[test]
    fn high_harmonics_are_not_an_octave_low() {
        let signal: Vec<f32> = (0..24_000)
            .map(|i| 0.2 * Shape::Sine.value((i as f32 * 587.33 / SR).fract(), 0.0))
            .collect();
        assert_eq!(heard(&signal), [None, Some(74)]);
    }

    /// Runs the ADSR as a short pluck; returns its value and the output.
    fn play_adsr(signal: &[f32], release_s: f32) -> Vec<(f32, f32)> {
        let mut settings = Settings::DEFAULT;
        settings.adsr =
            AdsrSettings { attack_s: 0.002, decay_s: 0.1, sustain: 0.0, release_s, amp: true };
        let mut synth = BassSynth::new(SR);
        signal
            .iter()
            .map(|&x| {
                let out = synth.process(x, &settings)[0];
                (synth.sources()[Source::Adsr as usize], out)
            })
            .collect()
    }

    fn starts(run: &[(f32, f32)]) -> usize {
        run.windows(2).filter(|w| w[0].0 < 0.9 && w[1].0 >= 0.9).count()
    }

    #[test]
    fn adsr_starts_once_per_note_including_repeats() {
        for freq in [30.87, 41.2, 55.0, 73.42, 98.0, 196.0] {
            assert_eq!(starts(&play_adsr(&pluck(freq, 1.0, SR), 0.05)), 1, "{freq} Hz held");
            let repeated: Vec<f32> = (0..4).flat_map(|_| pluck(freq, 0.4, SR)).collect();
            assert_eq!(starts(&play_adsr(&repeated, 0.05)), 4, "{freq} Hz repeated");
        }
        // Large leaps both ways must not fire on the old note first.
        let leaps: Vec<f32> =
            [196.0, 30.87, 98.0, 41.2, 196.0].iter().flat_map(|&f| pluck(f, 0.4, SR)).collect();
        assert_eq!(starts(&play_adsr(&leaps, 0.05)), 5);
    }

    #[test]
    fn adsr_shapes_the_volume_whatever_the_string_does() {
        // Short although the string rings.
        let run = play_adsr(&pluck(55.0, 0.6, SR), 0.05);
        let peak = run.iter().map(|y| y.1.abs()).fold(0.0, f32::max);
        assert!(peak > 0.1);
        assert!(run[24_000..].iter().all(|y| y.1.abs() < 0.001));

        // Still ringing 0.2 s after the string is muted, then silent.
        let mut signal = pluck(55.0, 0.08, SR);
        signal.resize(96_000, 0.0);
        let mut settings = Settings::DEFAULT;
        settings.adsr = AdsrSettings {
            attack_s: 0.002,
            decay_s: 0.1,
            sustain: 1.0,
            release_s: 1.0,
            amp: true,
        };
        let mut synth = BassSynth::new(SR);
        let out: Vec<f32> = signal.iter().map(|&x| synth.process(x, &settings)[0]).collect();
        assert!(out[14_000..18_000].iter().any(|y| y.abs() > 0.03));
        assert!(out[95_000..].iter().all(|y| y.abs() < 0.001));
    }

    /// Same string again, but softer and softer.
    #[test]
    fn midi_hears_softer_repeats() {
        let signal: Vec<f32> = [1.0, 0.6, 0.4, 0.25]
            .iter()
            .flat_map(|gain| pluck(41.2, 0.5, SR).into_iter().map(move |x| x * gain))
            .collect();
        assert_eq!(started(&to_midi(&signal, false)), [28; 4]);
    }

    #[test]
    fn a_swelling_string_is_a_single_note() {
        for (rate, depth, attack) in
            [(2.3, 0.35, 0.002), (4.0, 0.2, 0.002), (0.0, 0.0, 0.03), (0.0, 0.0, 0.08)]
        {
            let signal: Vec<f32> = (0..72_000)
                .map(|i| {
                    let t = i as f32 / SR;
                    let swell = 1.0 - depth + depth * Shape::Sine.value((rate * t + 0.25).fract(), 0.0);
                    let x = Shape::Saw.value((55.0 * t).fract(), 0.0);
                    0.2 * x * swell * (t / attack).min(1.0) * (-0.5 * t).exp()
                })
                .collect();
            assert_eq!(started(&to_midi(&signal, false)), [33], "{rate} Hz, {attack} s");
            assert_eq!(starts(&play_adsr(&signal, 0.05)), 1, "{rate} Hz, {attack} s");
        }
    }

    #[test]
    fn midi_reset_releases_the_held_note() {
        let mut midi = MidiConverter::new(SR);
        let mut events = Vec::new();
        for _ in 0..4_800 {
            midi.process(Some(33.0), false, 0.5, false, |e| events.push(e));
        }
        midi.reset(44_100.0);
        midi.process(None, false, 0.0, false, |e| events.push(e));
        assert_eq!(started(&events), [33]);
        assert_eq!(events.last(), Some(&Event::Off { note: 33 }));
    }

    #[test]
    fn midi_notes_start_with_their_own_bend() {
        let mut midi = MidiConverter::new(SR);
        let mut events = Vec::new();
        for pitch in [33.4, 40.0] {
            for _ in 0..4_800 {
                midi.process(Some(pitch), false, 0.5, true, |e| events.push(e));
            }
        }
        let second = events.iter().rposition(|e| matches!(e, Event::On { note: 40, .. })).unwrap();
        assert_eq!(events[second - 1], Event::Bend(0.0));
        assert_eq!(events[second - 2], Event::Off { note: 33 });
    }

    /// A note left to die for several seconds, over hum, hiss, an uneven
    /// vibration and two other strings ringing in sympathy.
    #[test]
    fn a_dying_note_does_not_start_again() {
        for freq in [30.87, 41.2, 55.0, 73.42, 98.0] {
            for gain in [0.1, 0.4] {
                let mut noise = crate::modulation::Noise::new(7);
                let sine = |f: f32, i: usize| {
                    Shape::Sine.value((f as f64 * i as f64 / SR as f64).fract() as f32, 0.0)
                };
                let signal: Vec<f32> = (0..6 * 48_000)
                    .map(|i| {
                        let t = i as f32 / SR;
                        let uneven = 0.8 + 0.2 * sine(0.9, i + 13_000);
                        let string: f32 = (1..=7)
                            .map(|h| {
                                let h = h as f32;
                                sine(freq * h, i) / h * (-t * 0.4 * (1.0 + h)).exp()
                            })
                            .sum();
                        let others = 0.015 * (sine(55.0, i) + sine(73.42, i));
                        gain * (string * uneven + others)
                            + 0.001 * sine(60.0, i)
                            + 0.0005 * noise.next()
                    })
                    .collect();
                assert_eq!(started(&to_midi(&signal, false)).len(), 1, "{freq} Hz, gain {gain}");
                assert_eq!(starts(&play_adsr(&signal, 0.05)), 1, "{freq} Hz, gain {gain}");
            }
        }
    }

    /// Requiring real plucks must not swallow quiet playing.
    #[test]
    fn hears_a_soft_note_after_a_loud_one() {
        for gain in [0.5, 0.25, 0.15] {
            let mut signal = pluck(41.2, 0.5, SR);
            for (i, x) in signal[21_600..].iter_mut().enumerate() {
                *x *= (-(i as f32) / 480.0).exp();
            }
            signal.extend(pluck(73.42, 0.4, SR).iter().map(|x| x * gain));
            assert_eq!(started(&to_midi(&signal, false)), [28, 38], "gain {gain}");
        }
    }

    /// Legato playing: the old string is muted 60 ms after the new one is
    /// plucked. The blur between them must not start other notes.
    #[test]
    fn overlapping_notes_do_not_add_others() {
        let hz = |note: u8| 440.0 * 2.0_f32.powf((note as f32 - 69.0) / 12.0);
        for (from, to) in [(28, 33), (33, 40), (40, 45)] {
            let (start, muted) = (12_000, 12_000 + 2_880);
            let mut signal = pluck(hz(from), 0.5, SR);
            for (i, x) in signal[muted..].iter_mut().enumerate() {
                *x *= (-(i as f32) / 576.0).exp();
            }
            for (x, new) in signal[start..].iter_mut().zip(pluck(hz(to), 0.5, SR)) {
                *x += new;
            }
            assert_eq!(started(&to_midi(&signal, false)), [from, to], "{from} to {to}");
        }
    }

    #[test]
    fn tracking_modes_trade_speed_for_tolerance() {
        // Average time to find each open string, in seconds.
        let lock_time = |tracking| {
            let settings = Settings { tracking, ..Settings::DEFAULT };
            let strings = [30.87, 41.2, 55.0, 73.42, 98.0];
            let samples: usize = strings
                .iter()
                .map(|&freq| {
                    let mut synth = BassSynth::new(SR);
                    let found = pluck(freq, 0.5, SR).iter().position(|&x| {
                        synth.process(x, &settings);
                        synth.playing_note().is_some()
                    });
                    found.unwrap()
                })
                .sum();
            samples as f32 / strings.len() as f32 / SR
        };
        let [fast, normal, tolerant] =
            [Tracking::Fast, Tracking::Normal, Tracking::Tolerant].map(lock_time);
        assert!(fast < normal - 0.003, "{fast} {normal}");
        assert!(normal < tolerant && tolerant < normal + 0.01, "{normal} {tolerant}");
    }

    #[test]
    fn every_tracking_mode_plays_separate_notes_once() {
        for tracking in [Tracking::Fast, Tracking::Normal, Tracking::Tolerant] {
            let mut synth = BassSynth::new(SR);
            let mut midi = MidiConverter::new(SR);
            let settings = Settings { tracking, ..Settings::DEFAULT };
            let mut events = Vec::new();
            for freq in [41.2, 55.0, 30.87, 98.0, 98.0, 73.42] {
                let mut note = pluck(freq, 0.4, SR);
                let muted = note.len() - 1_440;
                for (i, x) in note[muted..].iter_mut().enumerate() {
                    *x *= (-(i as f32) / 288.0).exp();
                }
                for x in note {
                    synth.process(x, &settings);
                    let (note, repeated) = (synth.playing_note(), synth.repeated());
                    midi.process(note, repeated, synth.level(), false, |e| events.push(e));
                }
            }
            assert_eq!(started(&events), [28, 33, 23, 43, 43, 38], "{tracking:?}");
        }
    }
}

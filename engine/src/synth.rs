//! The synth voice: turns a bass signal into a synth signal.
//! Independent from nih-plug so it can be tested, rendered offline, or
//! ported to other hardware.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use crate::dsp::{
    EnvelopeFollower, FilterMode, PitchTracker, Shape, Strings, Svf, SvfCoeffs, Tracking,
    UnisonOscillator,
};
use crate::effects::{
    Chorus, ChorusSettings, Compressor, CompressorSettings, Distortion, DistortionMode,
    DistortionSettings, Eq, EqSettings, Reverb, ReverbSettings,
};
use crate::modulation::{
    Adsr, AdsrSettings, DESTINATION_COUNT, Destination, Lfo, LfoShape, Noise, SLOT_COUNT, SOURCE_COUNT, Slot, Source,
};
use crate::scale::Scale;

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

/// Notes played by a synth, in MIDI notes, both ends included.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoteRange {
    pub first: i32,
    pub last: i32,
}

impl NoteRange {
    pub const ALL: Self = Self { first: i32::MIN, last: i32::MAX };
    pub const NONE: Self = Self { first: 1, last: 0 };

    fn contains(self, note: i32) -> bool {
        (self.first..=self.last).contains(&note)
    }
}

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
    pub strings: Strings,
    pub glide_s: f32,
    /// Snap to the nearest semitone (loses bends and vibrato).
    pub snap: bool,
    /// Snap to the notes of this scale, even without `snap`.
    pub scale: Scale,
    /// Root of the scale, 0..=11 from C.
    pub key: i32,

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
    pub compressor: CompressorSettings,
    pub eq: EqSettings,
    pub chorus: ChorusSettings,
    pub reverb: ReverbSettings,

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
        strings: Strings::Five,
        glide_s: 0.01,
        snap: false,
        scale: Scale::Chromatic,
        key: 0,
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
        compressor: CompressorSettings {
            on: false,
            threshold_db: -24.0,
            ratio: 4.0,
            attack_s: 0.01,
            release_s: 0.15,
            makeup_db: 6.0,
        },
        eq: EqSettings {
            on: false,
            low_hz: 100.0,
            low_db: 0.0,
            mid_hz: 700.0,
            mid_db: 0.0,
            mid_q: 1.0,
            high_hz: 4000.0,
            high_db: 0.0,
        },
        chorus: ChorusSettings { on: false, rate_hz: 0.6, depth: 0.5, mix: 0.5 },
        reverb: ReverbSettings {
            on: false,
            decay_s: 1.5,
            damp_hz: 5000.0,
            low_cut_hz: 200.0,
            mix: 0.25,
        },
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
    reverb_mix: f32,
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
    compressor: Compressor,
    eq: Eq,
    chorus: Chorus,
    reverb: Reverb,
    lfos: [Lfo; 2],
    adsr: Adsr,
    /// Level at the start of the note, and seconds elapsed since.
    velocity: f32,
    note_age: f32,

    gate_open: bool,
    gate_gain: f32,
    range: NoteRange,
    /// Pitch of the string, before it is snapped.
    string_pitch: Option<f32>,
    /// Pitch heard, in MIDI notes, in the range or not. `None` until the first
    /// note.
    heard_pitch: Option<f32>,
    /// Note it started on: a slide does not leave the range.
    started: i32,
    /// Pitch played by the synth: the last one heard in the range.
    target_pitch: Option<f32>,
    /// The same after glide.
    pitch: f32,
    /// A note is heard.
    tracking: bool,
    /// It is in the range.
    sounding: bool,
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
            compressor: Compressor::new(sample_rate),
            eq: Eq::new(sample_rate),
            chorus: Chorus::new(sample_rate),
            reverb: Reverb::new(sample_rate),
            lfos: [Lfo::new(0x9E37_79B9), Lfo::new(0x7F4A_7C15)],
            adsr: Adsr::default(),
            velocity: 0.0,
            note_age: 0.0,
            gate_open: false,
            gate_gain: 0.0,
            range: NoteRange::ALL,
            string_pitch: None,
            heard_pitch: None,
            started: 0,
            target_pitch: None,
            pitch: 0.0,
            tracking: false,
            sounding: false,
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
                reverb_mix: 0.0,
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
        self.compressor.reset();
        self.eq.reset();
        self.chorus.reset();
        self.reverb.reset();
        self.adsr.reset();
        self.volume = 0.0;
        self.gate_open = false;
        self.gate_gain = 0.0;
        self.string_pitch = None;
        self.heard_pitch = None;
        self.target_pitch = None;
        self.tracking = false;
        self.sounding = false;
        self.new_note = false;
        self.skip_glide = true;
        self.env = 0.0;
        self.mod_env = 0.0;
        self.control_count = 0;
    }

    /// Notes left out are heard, but not played.
    pub fn set_range(&mut self, range: NoteRange) {
        self.range = range;
    }

    /// Note on which the one being heard started, slides aside.
    pub fn note_started(&self) -> Option<i32> {
        self.tracking.then_some(self.started)
    }

    /// Pitch heard in MIDI notes, or `None` when silent.
    pub fn playing_note(&self) -> Option<f32> {
        self.heard_pitch.filter(|_| self.tracking)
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

    /// Gain applied by the compressor, without makeup: 0 or negative.
    pub fn compression_db(&self) -> f32 {
        self.compressor.reduction_db()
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
        let mut same_after_snap = false;
        if let Some(freq) = tracked {
            let string = 69.0 + 12.0 * (freq / 440.0).log2();
            let held = self.heard_pitch.filter(|_| self.tracking);
            // Not only with `snap`, which presets change: the scale stays.
            let snap = s.snap || s.scale != Scale::Chromatic;
            let target = if snap { s.scale.snap(s.key, string, held) } else { string };
            let far = |old: Option<f32>, new: f32| {
                old.is_none_or(|old| (new - old).abs() > NEW_NOTE_SEMITONES)
            };
            // Two notes of the string can end up on the same one of the scale.
            let other_note = far(self.string_pitch, string);
            same_after_snap = other_note && held == Some(target);
            let jumped = other_note || far(self.heard_pitch, target);
            self.string_pitch = Some(string);
            let starts = !self.tracking || jumped;
            if starts {
                self.started = target.round() as i32;
            }
            self.heard_pitch = Some(target);
            if self.range.contains(self.started) {
                if starts {
                    self.new_note = true;
                    self.skip_glide |= self.gate_gain < 0.01;
                }
                self.target_pitch = Some(target);
            }
        }
        self.tracking = tracked.is_some();
        self.sounding = self.tracking && self.range.contains(self.started);
        self.repeated = (self.tracker.take_repeated() || same_after_snap) && self.tracking;
        self.new_note |= self.repeated && self.sounding;

        if self.control_count == 0 {
            self.update_controls(s);
        }
        self.control_count = (self.control_count + 1) % CONTROL_INTERVAL;

        // Stay silent until the pitch is known rather than play a wrong note.
        let (gate_target, gate_time) = if self.sounding {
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

        // They run in silence too, to let their tails ring.
        let wet = self.compressor.process(voice, &s.compressor);
        let wet = self.eq.process(wet, &s.eq);
        let wet = self.chorus.process(wet, &s.chorus, self.controls.chorus_mix);
        let wet = self.reverb.process(wet, &s.reverb, self.controls.reverb_mix);
        // tanh tames the resonance peaks and adds a little warmth.
        wet.map(|y| (y + direct_sub).tanh())
    }

    fn update_controls(&mut self, s: &Settings) {
        let dt = CONTROL_INTERVAL as f32 / self.sample_rate;
        self.tracker.set_repeat_sensitivity(s.repeat);
        self.tracker.set_tracking(s.tracking);
        self.tracker.set_strings(s.strings);

        self.update_note(s, dt);
        self.update_sources(s, dt);
        self.apply_modulations(s);
    }

    /// Follows the level and the pitch, and starts new notes.
    fn update_note(&mut self, s: &Settings, dt: f32) {
        let time = if self.env > self.mod_env { s.env_attack_s } else { s.env_release_s };
        self.mod_env += (self.env - self.mod_env) * approach(dt, time);

        if let Some(target) = self.target_pitch {
            let step = if self.skip_glide { 1.0 } else { approach(dt, s.glide_s) };
            self.skip_glide = false;
            self.pitch += (target - self.pitch) * step;
        }
        self.note_age += dt;
        if core::mem::take(&mut self.new_note) {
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
    }

    /// Computes the current value of every modulation source.
    fn update_sources(&mut self, s: &Settings, dt: f32) {
        // The LFOs still see the previous sources, so that they can modulate
        // each other's rate.
        let rate_1 = self.modulated(s, Destination::Lfo1Rate, s.lfos[0].rate_hz);
        let rate_2 = self.modulated(s, Destination::Lfo2Rate, s.lfos[1].rate_hz);
        self.sources[Source::Envelope as usize] = self.mod_env;
        self.sources[Source::Lfo1 as usize] = self.lfos[0].process(s.lfos[0].shape, rate_1, dt);
        self.sources[Source::Lfo2 as usize] = self.lfos[1].process(s.lfos[1].shape, rate_2, dt);
        self.sources[Source::Note as usize] = ((self.pitch - 38.0) / 24.0).clamp(-1.0, 1.0);

        self.sources[Source::Adsr as usize] = self.adsr.process(&s.adsr, self.sounding, dt);
    }

    /// Computes every modulated setting of the voice.
    fn apply_modulations(&mut self, s: &Settings) {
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
        if s.eq.on {
            self.eq.configure(&s.eq);
        }
        if s.reverb.on {
            self.reverb.configure(&s.reverb);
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
            reverb_mix: m(Destination::ReverbMix, s.reverb.mix),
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

        let mut out = core::array::from_fn(|ch| {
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
mod tests;

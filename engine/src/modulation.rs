//! Modulation: LFOs, and the matrix routing sources to destinations.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    None,
    /// How hard you play, 0..=1.
    Envelope,
    Lfo1,
    Lfo2,
    /// Pitch played, -1..=1 over two octaves around the open D string.
    Note,
    /// Envelope restarted on each note, 0..=1.
    Adsr,
}

pub const SOURCE_COUNT: usize = 6;

impl Source {
    pub fn is_bipolar(self) -> bool {
        matches!(self, Source::Lfo1 | Source::Lfo2 | Source::Note)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Destination {
    None,
    Pitch,
    PitchB,
    LevelA,
    DetuneA,
    LevelB,
    DetuneB,
    Fm,
    Sub,
    Noise,
    Drive,
    Cutoff,
    Resonance,
    Lfo1Rate,
    Lfo2Rate,
    Volume,
    DistortionMid,
    DistortionHigh,
    ChorusMix,
    ReverbMix,
}

pub const DESTINATION_COUNT: usize = 20;

impl Destination {
    pub const ALL: [Self; DESTINATION_COUNT] = [
        Self::None,
        Self::Pitch,
        Self::PitchB,
        Self::LevelA,
        Self::DetuneA,
        Self::LevelB,
        Self::DetuneB,
        Self::Fm,
        Self::Sub,
        Self::Noise,
        Self::Drive,
        Self::Cutoff,
        Self::Resonance,
        Self::Lfo1Rate,
        Self::Lfo2Rate,
        Self::Volume,
        Self::DistortionMid,
        Self::DistortionHigh,
        Self::ChorusMix,
        Self::ReverbMix,
    ];

    /// Applies a modulation of -1..=1 to a parameter value. Shared by the
    /// engine and the UI, so that the knob rings show what is really heard.
    pub fn apply(self, base: f32, modulation: f32) -> f32 {
        match self {
            Destination::None => base,
            Destination::Pitch | Destination::PitchB => base + 12.0 * modulation,
            Destination::DetuneA | Destination::DetuneB => (base + 50.0 * modulation).max(0.0),
            Destination::Cutoff => base * (5.0 * modulation).exp2(),
            Destination::Lfo1Rate | Destination::Lfo2Rate => base * (4.0 * modulation).exp2(),
            Destination::Volume => base * (1.0 + modulation).clamp(0.0, 2.0),
            Destination::LevelA
            | Destination::LevelB
            | Destination::Fm
            | Destination::Sub
            | Destination::Noise
            | Destination::Drive
            | Destination::Resonance
            | Destination::DistortionMid
            | Destination::DistortionHigh
            | Destination::ChorusMix
            | Destination::ReverbMix => (base + modulation).clamp(0.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Slot {
    pub source: Source,
    pub destination: Destination,
    /// -1..=1
    pub amount: f32,
}

pub const SLOT_COUNT: usize = 8;

impl Slot {
    pub const EMPTY: Self = Self {
        source: Source::None,
        destination: Destination::None,
        amount: 0.0,
    };

    pub const fn new(source: Source, destination: Destination, amount: f32) -> Self {
        Self { source, destination, amount }
    }
}

// ─── LFO ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LfoShape {
    Sine,
    Triangle,
    Saw,
    Square,
    /// Sample & hold: a new random value on every cycle.
    Random,
}

impl LfoShape {
    /// Value in -1..=1 for a phase in 0..=1. `Random` has no fixed shape.
    pub fn value(self, phase: f32) -> f32 {
        match self {
            LfoShape::Sine => (TAU * phase).sin(),
            LfoShape::Triangle => 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs(),
            LfoShape::Saw => 1.0 - 2.0 * phase,
            LfoShape::Square => if phase < 0.5 { 1.0 } else { -1.0 },
            LfoShape::Random => 0.0,
        }
    }
}

/// Rounds off the jumps of square, saw and random shapes, which would click.
const LFO_SMOOTH_S: f32 = 0.002;

pub struct Lfo {
    phase: f32,
    held: f32,
    out: f32,
    noise: Noise,
}

impl Lfo {
    pub fn new(seed: u32) -> Self {
        let mut noise = Noise::new(seed);
        Self { phase: 0.0, held: noise.next(), out: 0.0, noise }
    }

    pub fn retrigger(&mut self) {
        self.phase = 0.0;
        self.held = self.noise.next();
    }

    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Advances by `dt` seconds.
    pub fn process(&mut self, shape: LfoShape, rate_hz: f32, dt: f32) -> f32 {
        self.phase += rate_hz * dt;
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
            self.held = self.noise.next();
        }
        let target = match shape {
            LfoShape::Random => self.held,
            _ => shape.value(self.phase),
        };
        self.out += (target - self.out) * (dt / LFO_SMOOTH_S).min(1.0);
        self.out
    }
}

// ─── ADSR ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct AdsrSettings {
    pub attack_s: f32,
    pub decay_s: f32,
    /// 0..=1
    pub sustain: f32,
    pub release_s: f32,
    /// Shapes the volume, instead of the level of the string.
    pub amp: bool,
}

/// Decay and release times are given for this distance to the target (-40 dB).
const SETTLED: f32 = 0.01;

#[derive(Default)]
pub struct Adsr {
    value: f32,
    attacking: bool,
}

impl Adsr {
    /// Restarts from the current value: no click on fast notes.
    pub fn trigger(&mut self) {
        self.attacking = true;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    /// Advances by `dt` seconds. `held` is false once the note is over.
    pub fn process(&mut self, s: &AdsrSettings, held: bool, dt: f32) -> f32 {
        let toward = |value: f32, target: f32, time: f32| {
            target + (value - target) * SETTLED.powf(dt / time.max(0.001))
        };
        if !held {
            self.attacking = false;
            self.value = toward(self.value, 0.0, s.release_s);
        } else if self.attacking {
            self.value += dt / s.attack_s.max(0.0005);
            if self.value >= 1.0 {
                self.value = 1.0;
                self.attacking = false;
            }
        } else {
            self.value = toward(self.value, s.sustain, s.decay_s);
        }
        self.value
    }
}

/// White noise in -1..1 (xorshift).
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as i32) as f32 / 2_147_483_648.0
    }
}

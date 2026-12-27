//! Anti-aliased oscillator with unison.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Saw,
    Square,
    Triangle,
    Sine,
}

impl Shape {
    /// Value in -1..=1 for a phase in 0..=1, anti-aliased for a phase
    /// increment of `dt` per sample (0 = exact shape).
    pub fn value(self, t: f32, dt: f32) -> f32 {
        match self {
            Shape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Shape::Square => {
                let naive = if t < 0.5 { 1.0 } else { -1.0 };
                naive + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt)
            }
            // Harmonics fall fast enough to need no correction at bass pitch.
            Shape::Triangle => 1.0 - 4.0 * ((t + 0.25).fract() - 0.5).abs(),
            Shape::Sine => (TAU * t).sin(),
        }
    }
}

pub const MAX_UNISON: usize = 7;

/// Oscillator made of up to `MAX_UNISON` detuned copies spread in stereo.
pub struct UnisonOscillator {
    phases: [f32; MAX_UNISON],
    increments: [f32; MAX_UNISON],
    /// Left and right gains.
    pans: [[f32; 2]; MAX_UNISON],
    voices: usize,
}

impl UnisonOscillator {
    pub fn new() -> Self {
        Self {
            // Golden-ratio phases: the copies never start all in phase.
            phases: core::array::from_fn(|i| (i as f32 * 0.618_034).fract()),
            increments: [0.0; MAX_UNISON],
            pans: [[1.0; 2]; MAX_UNISON],
            voices: 1,
        }
    }

    /// `detune_cents` separates the lowest and highest copies; `width` 0..=1.
    pub fn configure(
        &mut self,
        freq: f32,
        voices: usize,
        detune_cents: f32,
        width: f32,
        sample_rate: f32,
    ) {
        self.voices = voices.clamp(1, MAX_UNISON);
        // Constant power whatever the number of copies.
        let gain = 1.0 / (self.voices as f32).sqrt();
        for i in 0..self.voices {
            // -1 for the lowest copy, +1 for the highest.
            let position = if self.voices == 1 {
                0.0
            } else {
                2.0 * i as f32 / (self.voices - 1) as f32 - 1.0
            };
            let ratio = (position * detune_cents / 2400.0).exp2();
            self.increments[i] = (freq * ratio / sample_rate).clamp(0.0, 0.45);
            self.pans[i] = [
                gain * (1.0 - width * position.max(0.0)),
                gain * (1.0 - width * (-position).max(0.0)),
            ];
        }
    }

    /// `phase_mod` is in cycles.
    pub fn process(&mut self, shape: Shape, phase_mod: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for i in 0..self.voices {
            let dt = self.increments[i];
            let t = self.phases[i] + phase_mod;
            let y = shape.value(t - t.floor(), dt);
            out[0] += y * self.pans[i][0];
            out[1] += y * self.pans[i][1];
            self.phases[i] = (self.phases[i] + dt).fract();
        }
        out
    }
}

/// Rounds off the discontinuity at phase 0 to reduce aliasing.
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        2.0 * x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + 2.0 * x + 1.0
    } else {
        0.0
    }
}

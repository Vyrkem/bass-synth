//! Effects that change the grain: bit crusher and phaser.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::{PI, TAU};

use crate::dsp::{FilterMode, Svf, SvfCoeffs};

// ─── Crusher ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct CrusherSettings {
    pub on: bool,
    /// Resolution kept; fewer is grittier.
    pub bits: f32,
    /// Sample rate kept; lower is more metallic.
    pub rate_hz: f32,
    pub mix: f32,
}

pub struct Crusher {
    sample_rate: f32,
    phase: f32,
    held: [f32; 2],
}

impl Crusher {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, phase: 1.0, held: [0.0; 2] }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.sample_rate);
    }

    /// `rate_hz` is the rate after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &CrusherSettings, rate_hz: f32) -> [f32; 2] {
        if !s.on {
            return input;
        }
        self.phase += rate_hz / self.sample_rate;
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
            let steps = (s.bits - 1.0).exp2();
            self.held = input.map(|x| (x * steps).round() / steps);
        }
        core::array::from_fn(|ch| input[ch] + s.mix * (self.held[ch] - input[ch]))
    }
}

// ─── Phaser ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct PhaserSettings {
    pub on: bool,
    pub rate_hz: f32,
    /// Sharpens the notches.
    pub feedback: f32,
    pub mix: f32,
}

const STAGES: usize = 6;
/// Everything below is left alone, or the sweep would hollow out the lows.
const SPLIT_HZ: f32 = 150.0;
const SWEEP_LOW_HZ: f32 = 250.0;
const SWEEP_OCTAVES: f32 = 3.5;

pub struct Phaser {
    sample_rate: f32,
    phase: f32,
    splits: [[Svf; 2]; 2],
    split: SvfCoeffs,
    stages: [[f32; STAGES]; 2],
    last: [f32; 2],
}

impl Phaser {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            phase: 0.0,
            splits: Default::default(),
            // With this Q, the lows minus the highs have a flat response.
            split: SvfCoeffs::new(SPLIT_HZ, 0.5, sample_rate),
            stages: Default::default(),
            last: [0.0; 2],
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.sample_rate);
    }

    /// `mix` is the amount after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &PhaserSettings, mix: f32) -> [f32; 2] {
        if !s.on {
            return input;
        }
        self.phase = (self.phase + s.rate_hz / self.sample_rate).fract();
        core::array::from_fn(|ch| {
            // A quarter cycle apart between left and right.
            let sweep = 0.5 + 0.5 * (TAU * (self.phase + 0.25 * ch as f32)).sin();
            let hz = SWEEP_LOW_HZ * (SWEEP_OCTAVES * sweep).exp2();
            let t = (PI * hz / self.sample_rate).min(1.5).tan();
            let a = (t - 1.0) / (t + 1.0);

            let [low, high] = &mut self.splits[ch];
            let low = low.process(input[ch], &self.split, FilterMode::Lowpass);
            let high = -high.process(input[ch], &self.split, FilterMode::Highpass);

            let mut x = high + 0.7 * s.feedback * self.last[ch];
            for state in &mut self.stages[ch] {
                let y = a * x + *state;
                *state = x - a * y;
                x = y;
            }
            self.last[ch] = x;
            low + high + 0.5 * mix * (x - high)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, i: usize) -> f32 {
        0.5 * (TAU * (freq as f64 * i as f64 / SR as f64).fract() as f32).sin()
    }

    #[test]
    fn crusher_reduces_levels_and_rate() {
        let settings = CrusherSettings { on: true, bits: 3.0, rate_hz: 4000.0, mix: 1.0 };
        let mut crusher = Crusher::new(SR);
        let out: Vec<f32> =
            (0..4800).map(|i| crusher.process([sine(100.0, i); 2], &settings, 4000.0)[0]).collect();
        assert!(out.iter().all(|y| (y * 4.0).fract() == 0.0));
        let changes = out.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes > 20 && changes <= 400, "{changes}");
    }

    #[test]
    fn phaser_moves_the_mids_and_leaves_the_lows() {
        let settings = PhaserSettings { on: true, rate_hz: 1.0, feedback: 1.0, mix: 1.0 };
        let levels = |freq: f32| {
            let mut phaser = Phaser::new(SR);
            let out: Vec<f32> = (0..96_000)
                .map(|i| phaser.process([sine(freq, i); 2], &settings, 1.0)[0])
                .collect();
            let level = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            let levels: Vec<f32> = out[4800..].chunks(2400).map(level).collect();
            let low = levels.iter().copied().fold(f32::MAX, f32::min);
            let high = levels.iter().copied().fold(0.0, f32::max);
            assert!(high < 2.0, "{freq} Hz: {high}");
            (low, high)
        };
        let (low, high) = levels(800.0);
        assert!(low < 0.5 * high, "{low} {high}");
        let (low, high) = levels(41.2);
        assert!(low > 0.6 * high, "{low} {high}");
    }
}

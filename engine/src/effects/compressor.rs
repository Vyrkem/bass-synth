//! Compressor: evens out the level of the notes.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use crate::dsp::one_pole_coeff;

#[derive(Clone, Copy, Debug)]
pub struct CompressorSettings {
    pub on: bool,
    pub threshold_db: f32,
    /// Decibels in for one decibel out, above the threshold.
    pub ratio: f32,
    pub attack_s: f32,
    pub release_s: f32,
    pub makeup_db: f32,
}

/// The ratio sets in gradually over this range around the threshold.
const KNEE_DB: f32 = 6.0;

impl CompressorSettings {
    /// Gain applied to a steady level, without makeup: 0 or negative.
    pub fn gain_db(&self, level_db: f32) -> f32 {
        let slope = 1.0 / self.ratio - 1.0;
        let over = level_db - self.threshold_db;
        if over <= -KNEE_DB / 2.0 {
            0.0
        } else if over < KNEE_DB / 2.0 {
            let into = over + KNEE_DB / 2.0;
            slope * into * into / (2.0 * KNEE_DB)
        } else {
            slope * over
        }
    }
}

pub struct Compressor {
    sample_rate: f32,
    /// Gain that drops at once and comes back at the release speed.
    held_db: f32,
    /// The same after the attack: the gain really applied.
    gain_db: f32,
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, held_db: 0.0, gain_db: 0.0 }
    }

    pub fn reset(&mut self) {
        self.held_db = 0.0;
        self.gain_db = 0.0;
    }

    /// Current gain without makeup: 0 or negative.
    pub fn reduction_db(&self) -> f32 {
        self.gain_db
    }

    pub fn process(&mut self, input: [f32; 2], s: &CompressorSettings) -> [f32; 2] {
        if !s.on {
            self.reset();
            return input;
        }
        // The same gain on both sides, or the stereo image would move.
        let level = input[0].abs().max(input[1].abs()).max(1e-6);
        let target = s.gain_db(20.0 * level.log10());
        let released =
            self.held_db + (target - self.held_db) * one_pole_coeff(s.release_s, self.sample_rate);
        self.held_db = target.min(released);
        self.gain_db +=
            (self.held_db - self.gain_db) * one_pole_coeff(s.attack_s, self.sample_rate);

        let gain = 10.0_f32.powf((self.gain_db + s.makeup_db) / 20.0);
        input.map(|x| x * gain)
    }
}

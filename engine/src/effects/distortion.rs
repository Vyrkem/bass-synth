//! Three-band distortion that leaves the lows clean.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

use crate::dsp::{FilterMode, Svf, SvfCoeffs};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DistortionMode {
    Soft,
    Hard,
    /// Folds the peaks back: metallic, vocal harmonics.
    Fold,
}

impl DistortionMode {
    /// Distorts one sample; `amount` 0 is exactly clean, 1 is extreme.
    pub fn shape(self, x: f32, amount: f32) -> f32 {
        let pushed = x * (1.0 + 30.0 * amount * amount);
        let shaped = match self {
            DistortionMode::Soft => pushed.tanh(),
            DistortionMode::Hard => pushed.clamp(-1.0, 1.0),
            DistortionMode::Fold => (pushed * FRAC_PI_2).sin(),
        };
        x + (0.6 * shaped - x) * (4.0 * amount).min(1.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DistortionSettings {
    pub on: bool,
    pub mode: DistortionMode,
    pub mid: f32,
    pub high: f32,
    /// Everything below stays clean.
    pub low_split_hz: f32,
    pub high_split_hz: f32,
}

/// Butterworth section; two in a row make a Linkwitz-Riley crossover, whose
/// bands add up to a flat response.
#[derive(Clone, Copy, Default)]
struct Steep([Svf; 2]);

impl Steep {
    fn process(&mut self, x: f32, c: &SvfCoeffs, mode: FilterMode) -> f32 {
        let x = self.0[0].process(x, c, mode);
        self.0[1].process(x, c, mode)
    }
}

#[derive(Clone, Copy, Default)]
struct Bands {
    low: Steep,
    above: Steep,
    mid: Steep,
    high: Steep,
    /// Gives the low band the same phase shift as the other two.
    align: Svf,
}

pub struct Distortion {
    sample_rate: f32,
    channels: [Bands; 2],
    splits: [SvfCoeffs; 2],
}

impl Distortion {
    pub fn new(sample_rate: f32) -> Self {
        let split = |hz| SvfCoeffs::new(hz, FRAC_1_SQRT_2, sample_rate);
        Self {
            sample_rate,
            channels: Default::default(),
            splits: [split(150.0), split(2000.0)],
        }
    }

    pub fn reset(&mut self) {
        self.channels = Default::default();
    }

    pub fn configure(&mut self, s: &DistortionSettings) {
        self.splits = [s.low_split_hz, s.high_split_hz]
            .map(|hz| SvfCoeffs::new(hz, FRAC_1_SQRT_2, self.sample_rate));
    }

    /// `mid` and `high` are the amounts after modulation.
    pub fn process(&mut self, input: [f32; 2], mode: DistortionMode, mid: f32, high: f32) -> [f32; 2] {
        let [split_low, split_high] = &self.splits;
        core::array::from_fn(|ch| {
            let b = &mut self.channels[ch];
            let low = b.low.process(input[ch], split_low, FilterMode::Lowpass);
            let low = b.align.allpass(low, split_high);
            let above = b.above.process(input[ch], split_low, FilterMode::Highpass);
            let mid_band = b.mid.process(above, split_high, FilterMode::Lowpass);
            let high_band = b.high.process(above, split_high, FilterMode::Highpass);
            low + mode.shape(mid_band, mid) + mode.shape(high_band, high)
        })
    }
}

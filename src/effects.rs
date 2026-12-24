//! Effects placed after the filter: multiband distortion and chorus.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

use crate::dsp::{FilterMode, Svf, SvfCoeffs};

// ─── Multiband distortion ──────────────────────────────────────────────────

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
        std::array::from_fn(|ch| {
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

// ─── Chorus ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct ChorusSettings {
    pub on: bool,
    pub rate_hz: f32,
    pub depth: f32,
    pub mix: f32,
}

const CENTER_S: f32 = 0.012;
const SWING_S: f32 = 0.006;
/// Keeps the low end mono and solid.
const CHORUS_LOW_CUT_HZ: f32 = 150.0;
/// Copies per channel.
const TAPS: usize = 2;

pub struct Chorus {
    sample_rate: f32,
    /// One delay line per channel; the length is a power of two.
    lines: [Vec<f32>; 2],
    write_pos: usize,
    phase: f32,
    low_cut: [Svf; 2],
    low_cut_coeffs: SvfCoeffs,
    running: bool,
}

impl Chorus {
    pub fn new(sample_rate: f32) -> Self {
        let length = ((CENTER_S + SWING_S) * sample_rate) as usize + 4;
        let line = vec![0.0; length.next_power_of_two()];
        Self {
            sample_rate,
            lines: [line.clone(), line],
            write_pos: 0,
            phase: 0.0,
            low_cut: Default::default(),
            low_cut_coeffs: SvfCoeffs::new(CHORUS_LOW_CUT_HZ, FRAC_1_SQRT_2, sample_rate),
            running: false,
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(|line| line.fill(0.0));
        self.low_cut = Default::default();
        self.running = false;
    }

    /// `mix` is the amount after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &ChorusSettings, mix: f32) -> [f32; 2] {
        if !s.on {
            self.running = false;
            return input;
        }
        if !self.running {
            // Do not replay what was in the lines when it was switched off.
            self.reset();
            self.running = true;
        }

        self.phase = (self.phase + s.rate_hz / self.sample_rate).fract();
        let mask = self.lines[0].len() - 1;
        let out = std::array::from_fn(|ch| {
            let line = &mut self.lines[ch];
            line[self.write_pos] =
                self.low_cut[ch].process(input[ch], &self.low_cut_coeffs, FilterMode::Highpass);

            let mut wet = 0.0;
            for tap in 0..TAPS {
                // Copies a quarter cycle apart between left and right.
                let offset = tap as f32 / TAPS as f32 + ch as f32 * 0.25;
                let swing = (TAU * (self.phase + offset)).sin();
                let delay = (CENTER_S + SWING_S * s.depth * swing) * self.sample_rate;
                let whole = delay as usize;
                let fraction = delay - whole as f32;
                let read = |d: usize| line[self.write_pos.wrapping_sub(d) & mask];
                wet += read(whole) + (read(whole + 1) - read(whole)) * fraction;
            }
            // Roughly constant loudness.
            (input[ch] + mix * wet) / (1.0 + 0.6 * mix)
        });
        self.write_pos = (self.write_pos + 1) & mask;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, i: usize) -> f32 {
        0.5 * (TAU * (freq as f64 * i as f64 / SR as f64).fract() as f32).sin()
    }

    /// Amplitude of `freq` in the second half of one second of signal.
    fn amplitude(signal: &[f32], freq: f32) -> f32 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, x) in signal.iter().enumerate().skip(24_000) {
            let angle = TAU * (freq as f64 * i as f64 / SR as f64).fract() as f32;
            re += x * angle.cos();
            im += x * angle.sin();
        }
        2.0 * (re * re + im * im).sqrt() / 24_000.0
    }

    fn distort(freq: f32, mode: DistortionMode, amount: f32) -> Vec<f32> {
        let mut distortion = Distortion::new(SR);
        (0..48_000)
            .map(|i| distortion.process([sine(freq, i); 2], mode, amount, amount)[0])
            .collect()
    }

    #[test]
    fn bands_add_up_to_a_flat_response() {
        for freq in [40.0, 150.0, 600.0, 2000.0, 8000.0] {
            let level = amplitude(&distort(freq, DistortionMode::Soft, 0.0), freq);
            assert!((level - 0.5).abs() < 0.01, "{freq} Hz: {level}");
        }
    }

    #[test]
    fn distorts_the_mids_but_not_the_lows() {
        for mode in [DistortionMode::Soft, DistortionMode::Hard, DistortionMode::Fold] {
            let low = distort(40.0, mode, 0.5);
            assert!((amplitude(&low, 40.0) - 0.5).abs() < 0.05, "{mode:?}");
            assert!(amplitude(&low, 120.0) < 0.02, "{mode:?}");
            let mid = distort(600.0, mode, 0.5);
            assert!(amplitude(&mid, 1800.0) > 0.05, "{mode:?}");
        }
    }

    #[test]
    fn chorus_widens_the_mids_only_and_dies_out() {
        let settings = ChorusSettings { on: true, rate_hz: 0.8, depth: 1.0, mix: 1.0 };
        let side = |freq: f32| {
            let mut chorus = Chorus::new(SR);
            let mut side = 0.0f32;
            for i in 0..48_000 {
                let [l, r] = chorus.process([sine(freq, i); 2], &settings, 1.0);
                side = side.max((l - r).abs());
            }
            for _ in 0..4800 {
                chorus.process([0.0; 2], &settings, 1.0);
            }
            let tail = chorus.process([0.0; 2], &settings, 1.0);
            assert!(tail.iter().all(|y| y.abs() < 1e-3), "{tail:?}");
            side
        };
        assert!(side(800.0) > 0.2);
        assert!(side(41.2) < 0.1);
    }
}

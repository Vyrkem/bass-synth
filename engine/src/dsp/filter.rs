//! State-variable filter.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterMode {
    Lowpass,
    Bandpass,
    Highpass,
    Notch,
}

/// Integrator gain that puts the cutoff at the right frequency.
fn warp(cutoff_hz: f32, sample_rate: f32) -> f32 {
    (PI * cutoff_hz.clamp(10.0, sample_rate * 0.45) / sample_rate).tan()
}

/// Filter tuning, separate from its state so that channels can share it.
#[derive(Clone, Copy)]
pub struct SvfCoeffs {
    g: f32,
    k: f32,
    a1: f32,
}

impl SvfCoeffs {
    /// `q` = 0.707 is flat; higher values resonate.
    pub fn new(cutoff_hz: f32, q: f32, sample_rate: f32) -> Self {
        Self::from_gain(warp(cutoff_hz, sample_rate), 1.0 / q)
    }

    fn from_gain(g: f32, k: f32) -> Self {
        Self { g, k, a1: 1.0 / (1.0 + g * (g + k)) }
    }
}

/// Zero-delay-feedback state-variable filter (Zavalishin / Simper form).
/// Stays stable when the cutoff is modulated quickly.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// Returns the band-pass and low-pass outputs.
    fn step(&mut self, input: f32, c: &SvfCoeffs) -> (f32, f32) {
        let a2 = c.g * c.a1;
        let v3 = input - self.ic2;
        let band = c.a1 * self.ic1 + a2 * v3;
        let low = self.ic2 + a2 * self.ic1 + c.g * a2 * v3;
        self.ic1 = 2.0 * band - self.ic1;
        self.ic2 = 2.0 * low - self.ic2;
        (band, low)
    }

    /// Changes the phase only.
    pub fn allpass(&mut self, input: f32, c: &SvfCoeffs) -> f32 {
        let (band, _) = self.step(input, c);
        input - 2.0 * c.k * band
    }

    pub fn process(&mut self, input: f32, c: &SvfCoeffs, mode: FilterMode) -> f32 {
        let (band, low) = self.step(input, c);
        match mode {
            FilterMode::Lowpass => low,
            FilterMode::Bandpass => c.k * band,
            FilterMode::Highpass => input - c.k * band - low,
            FilterMode::Notch => input - c.k * band,
        }
    }

    pub fn equalize(&mut self, input: f32, b: &EqBand) -> f32 {
        let (band, low) = self.step(input, &b.coeffs);
        b.direct * input + b.band * band + b.low * low
    }
}

/// Band of an equalizer: a mix of the filter outputs (Simper).
#[derive(Clone, Copy)]
pub struct EqBand {
    coeffs: SvfCoeffs,
    direct: f32,
    band: f32,
    low: f32,
}

impl EqBand {
    pub fn bell(hz: f32, q: f32, gain_db: f32, sample_rate: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let k = 1.0 / (q * a);
        let coeffs = SvfCoeffs::from_gain(warp(hz, sample_rate), k);
        Self { coeffs, direct: 1.0, band: k * (a * a - 1.0), low: 0.0 }
    }

    pub fn low_shelf(hz: f32, q: f32, gain_db: f32, sample_rate: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let k = 1.0 / q;
        let coeffs = SvfCoeffs::from_gain(warp(hz, sample_rate) / a.sqrt(), k);
        Self { coeffs, direct: 1.0, band: k * (a - 1.0), low: a * a - 1.0 }
    }

    pub fn high_shelf(hz: f32, q: f32, gain_db: f32, sample_rate: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let k = 1.0 / q;
        let coeffs = SvfCoeffs::from_gain(warp(hz, sample_rate) * a.sqrt(), k);
        Self { coeffs, direct: a * a, band: k * (1.0 - a) * a, low: 1.0 - a * a }
    }

    pub fn response_db(&self, hz: f32, sample_rate: f32) -> f32 {
        // Transfer function at s = jx: (direct (s² + ks + 1) + band s + low)
        // / (s² + ks + 1).
        let x = (PI * hz / sample_rate).tan() / self.coeffs.g;
        let (re, im) = (1.0 - x * x, self.coeffs.k * x);
        let (top_re, top_im) = (self.direct * re + self.low, self.direct * im + self.band * x);
        10.0 * ((top_re * top_re + top_im * top_im) / (re * re + im * im)).log10()
    }
}

//! State-variable filter.

use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterMode {
    Lowpass,
    Bandpass,
    Highpass,
    Notch,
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
        let g = (PI * cutoff_hz.clamp(10.0, sample_rate * 0.45) / sample_rate).tan();
        let k = 1.0 / q;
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
}

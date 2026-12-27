//! Three-band equalizer: low shelf, mid bell, high shelf.

use core::f32::consts::FRAC_1_SQRT_2;

use crate::dsp::{EqBand, Svf};

#[derive(Clone, Copy, Debug)]
pub struct EqSettings {
    pub on: bool,
    pub low_hz: f32,
    pub low_db: f32,
    pub mid_hz: f32,
    pub mid_db: f32,
    /// Higher = narrower.
    pub mid_q: f32,
    pub high_hz: f32,
    pub high_db: f32,
}

impl EqSettings {
    fn bands(&self, sample_rate: f32) -> [EqBand; 3] {
        [
            EqBand::low_shelf(self.low_hz, FRAC_1_SQRT_2, self.low_db, sample_rate),
            EqBand::bell(self.mid_hz, self.mid_q, self.mid_db, sample_rate),
            EqBand::high_shelf(self.high_hz, FRAC_1_SQRT_2, self.high_db, sample_rate),
        ]
    }

    /// Gain in dB for a frequency in Hz, for display.
    pub fn response(&self, sample_rate: f32) -> impl Fn(f32) -> f32 {
        let bands = self.bands(sample_rate);
        move |hz| bands.iter().map(|band| band.response_db(hz, sample_rate)).sum()
    }
}

pub struct Eq {
    sample_rate: f32,
    bands: [EqBand; 3],
    /// Per channel, then per band.
    filters: [[Svf; 3]; 2],
}

impl Eq {
    pub fn new(sample_rate: f32) -> Self {
        let flat = EqBand::bell(1000.0, 1.0, 0.0, sample_rate);
        Self { sample_rate, bands: [flat; 3], filters: Default::default() }
    }

    pub fn reset(&mut self) {
        self.filters = Default::default();
    }

    pub fn configure(&mut self, s: &EqSettings) {
        self.bands = s.bands(self.sample_rate);
    }

    pub fn process(&mut self, input: [f32; 2], s: &EqSettings) -> [f32; 2] {
        if !s.on {
            self.reset();
            return input;
        }
        core::array::from_fn(|ch| {
            self.filters[ch]
                .iter_mut()
                .zip(&self.bands)
                .fold(input[ch], |x, (filter, band)| filter.equalize(x, band))
        })
    }
}

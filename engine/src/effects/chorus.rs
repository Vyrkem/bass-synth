//! Stereo chorus.

use alloc::{vec, vec::Vec};
#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::{FRAC_1_SQRT_2, TAU};

use crate::dsp::{FilterMode, Svf, SvfCoeffs};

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
        let out = core::array::from_fn(|ch| {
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

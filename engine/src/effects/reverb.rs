//! Reverb: eight delay lines feeding each other (feedback delay network),
//! behind short all-pass filters that blur the attacks.

use alloc::{vec, vec::Vec};
#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::FRAC_1_SQRT_2;

use crate::dsp::{FilterMode, Svf, SvfCoeffs, one_pole_coeff_hz};

#[derive(Clone, Copy, Debug)]
pub struct ReverbSettings {
    pub on: bool,
    /// Time to fall by 60 dB.
    pub decay_s: f32,
    /// Highs above this die out faster.
    pub damp_hz: f32,
    /// Lows below this get no reverb: they would turn to mud.
    pub low_cut_hz: f32,
    pub mix: f32,
}

const LINES: usize = 8;
/// Unrelated lengths, so that the echoes never pile up.
const LINE_S: [f32; LINES] =
    [0.031_23, 0.037_03, 0.042_77, 0.049_10, 0.055_41, 0.062_53, 0.070_97, 0.078_37];
/// Signs of each line in the left and right outputs: makes them differ.
const LEFT: [f32; LINES] = [1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0];
const RIGHT: [f32; LINES] = [1.0, 1.0, -1.0, -1.0, -1.0, 1.0, 1.0, -1.0];

const DIFFUSERS: usize = 4;
const DIFFUSER_S: [[f32; DIFFUSERS]; 2] =
    [[0.004_77, 0.003_60, 0.012_73, 0.009_31], [0.005_03, 0.003_41, 0.012_19, 0.009_89]];
const DIFFUSION: f32 = 0.6;
/// Brings the reverb to about the level of the direct sound.
const WET_GAIN: f32 = 1.4;

struct Delay {
    line: Vec<f32>,
    position: usize,
}

impl Delay {
    fn new(seconds: f32, sample_rate: f32) -> Self {
        Self { line: vec![0.0; (seconds * sample_rate) as usize + 1], position: 0 }
    }

    fn read(&self) -> f32 {
        self.line[self.position]
    }

    fn write(&mut self, x: f32) {
        self.line[self.position] = x;
        self.position += 1;
        if self.position == self.line.len() {
            self.position = 0;
        }
    }

    fn allpass(&mut self, x: f32) -> f32 {
        let delayed = self.read();
        let fed = x - DIFFUSION * delayed;
        self.write(fed);
        delayed + DIFFUSION * fed
    }
}

pub struct Reverb {
    sample_rate: f32,
    low_cut: [Svf; 2],
    low_cut_coeffs: SvfCoeffs,
    diffusers: [[Delay; DIFFUSERS]; 2],
    lines: [Delay; LINES],
    /// What each line keeps at each turn.
    feedback: [f32; LINES],
    damping: [f32; LINES],
    damp: f32,
    /// Keeps the level the same whatever the decay.
    level: f32,
    running: bool,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            low_cut: Default::default(),
            low_cut_coeffs: SvfCoeffs::new(200.0, FRAC_1_SQRT_2, sample_rate),
            diffusers: DIFFUSER_S.map(|channel| channel.map(|s| Delay::new(s, sample_rate))),
            lines: LINE_S.map(|s| Delay::new(s, sample_rate)),
            feedback: [0.0; LINES],
            damping: [0.0; LINES],
            damp: 1.0,
            level: 0.0,
            running: false,
        }
    }

    pub fn reset(&mut self) {
        let delays = self.diffusers.iter_mut().flatten().chain(&mut self.lines);
        delays.for_each(|delay| delay.line.fill(0.0));
        self.low_cut = Default::default();
        self.damping = [0.0; LINES];
        self.running = false;
    }

    pub fn configure(&mut self, s: &ReverbSettings) {
        self.low_cut_coeffs = SvfCoeffs::new(s.low_cut_hz, FRAC_1_SQRT_2, self.sample_rate);
        self.damp = one_pole_coeff_hz(s.damp_hz, self.sample_rate);
        self.feedback = LINE_S.map(|length| 10.0_f32.powf(-3.0 * length / s.decay_s));
        let kept = self.feedback.iter().map(|g| g * g).sum::<f32>() / LINES as f32;
        self.level = WET_GAIN * ((1.0 - kept) / LINES as f32).sqrt();
    }

    /// `mix` is the amount after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &ReverbSettings, mix: f32) -> [f32; 2] {
        if !s.on {
            self.running = false;
            return input;
        }
        if !self.running {
            // Do not replay the tail left when it was switched off.
            self.reset();
            self.running = true;
        }

        let fed: [f32; 2] = core::array::from_fn(|ch| {
            let x = self.low_cut[ch].process(input[ch], &self.low_cut_coeffs, FilterMode::Highpass);
            self.diffusers[ch].iter_mut().fold(x, |x, diffuser| diffuser.allpass(x))
        });

        let mut wet = [0.0; 2];
        let mut kept = [0.0; LINES];
        for i in 0..LINES {
            let out = self.lines[i].read();
            wet[0] += LEFT[i] * out;
            wet[1] += RIGHT[i] * out;
            self.damping[i] += self.damp * (out - self.damping[i]);
            kept[i] = self.feedback[i] * self.damping[i];
        }
        // Householder matrix: spreads each line over all the others without
        // adding or losing energy.
        let shared = kept.iter().sum::<f32>() * 2.0 / LINES as f32;
        for i in 0..LINES {
            self.lines[i].write(fed[i % 2] + kept[i] - shared);
        }
        core::array::from_fn(|ch| input[ch] * (1.0 - 0.5 * mix) + mix * self.level * wet[ch])
    }
}

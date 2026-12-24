//! DSP building blocks. Nothing here allocates outside of the constructors.

use std::f32::consts::{PI, TAU};

/// One-pole smoothing coefficient for a given time constant.
fn one_pole_coeff(time_s: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (time_s * sample_rate)).exp()
}

// ─── State-variable filter ─────────────────────────────────────────────────

/// Zero-delay-feedback state-variable low-pass (Zavalishin / Simper form).
/// Stays stable when the cutoff is modulated on every sample.
#[derive(Default)]
pub struct Lowpass {
    ic1: f32,
    ic2: f32,
}

impl Lowpass {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `q` = 0.707 is flat; higher values resonate.
    pub fn process(&mut self, input: f32, cutoff_hz: f32, q: f32, sample_rate: f32) -> f32 {
        let g = (PI * cutoff_hz.clamp(10.0, sample_rate * 0.45) / sample_rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let v3 = input - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + g * a2 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2
    }
}

// ─── Envelope follower ─────────────────────────────────────────────────────

const ENV_ATTACK_S: f32 = 0.001;
const ENV_RELEASE_S: f32 = 0.08;
/// Second stage that removes the ripple left at twice the note frequency.
const ENV_SMOOTH_S: f32 = 0.004;

pub struct EnvelopeFollower {
    attack: f32,
    release: f32,
    smooth: f32,
    peak: f32,
    out: f32,
}

impl EnvelopeFollower {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            attack: one_pole_coeff(ENV_ATTACK_S, sample_rate),
            release: one_pole_coeff(ENV_RELEASE_S, sample_rate),
            smooth: one_pole_coeff(ENV_SMOOTH_S, sample_rate),
            peak: 0.0,
            out: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.peak = 0.0;
        self.out = 0.0;
    }

    pub fn process(&mut self, input: f32) -> f32 {
        let x = input.abs();
        let coeff = if x > self.peak { self.attack } else { self.release };
        self.peak += coeff * (x - self.peak);
        self.out += self.smooth * (self.peak - self.out);
        self.out
    }
}

// ─── Oscillator ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Saw,
    Square,
    Sine,
}

/// Phase-accumulator oscillator, anti-aliased with PolyBLEP.
#[derive(Default)]
pub struct Oscillator {
    phase: f32,
}

impl Oscillator {
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    pub fn process(&mut self, freq: f32, shape: Shape, sample_rate: f32) -> f32 {
        let dt = (freq / sample_rate).clamp(0.0, 0.45);
        let t = self.phase;
        self.phase = (t + dt).fract();
        match shape {
            Shape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Shape::Square => {
                let naive = if t < 0.5 { 1.0 } else { -1.0 };
                naive + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt)
            }
            Shape::Sine => (TAU * t).sin(),
        }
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

// ─── Pitch tracker ─────────────────────────────────────────────────────────

/// YIN runs at roughly this rate; the bass fundamental needs no more.
const ANALYSIS_RATE_HZ: f32 = 6000.0;
const ANTI_ALIAS_HZ: f32 = 1000.0;
/// Below the low B of a 5-string (30.9 Hz).
const MIN_FREQ_HZ: f32 = 28.0;
const MAX_FREQ_HZ: f32 = 500.0;
/// Length of signal compared with its delayed copy.
const WINDOW_S: f32 = 0.030;
/// Decimated samples between two analyses (~2.7 ms).
const HOP: usize = 16;
const YIN_THRESHOLD: f32 = 0.15;
/// Agreeing estimates required before jumping to a new note.
/// Higher = fewer glitches, but one more hop of latency each.
const CONFIRMATIONS: u32 = 3;
const SAME_NOTE_SEMITONES: f32 = 0.5;

/// Low-latency monophonic pitch tracker, cheap enough for the audio thread.
pub struct PitchTracker {
    sample_rate: f32,
    decimation: usize,
    decimation_count: usize,
    anti_alias: [Lowpass; 2],

    /// Every sample is written twice, `len` apart, so the latest `len`
    /// samples are always available as one contiguous slice.
    history: Vec<f32>,
    len: usize,
    write_pos: usize,
    hop_count: usize,

    window: usize,
    diff: Vec<f32>,

    candidate: f32,
    confirmations: u32,
    current: Option<f32>,
}

impl PitchTracker {
    pub fn new(sample_rate: f32) -> Self {
        let decimation = (sample_rate / ANALYSIS_RATE_HZ).round().max(1.0) as usize;
        let rate = sample_rate / decimation as f32;
        let tau_max = (rate / MIN_FREQ_HZ).ceil() as usize;
        let window = (rate * WINDOW_S) as usize;
        let len = window + tau_max;
        Self {
            sample_rate,
            decimation,
            decimation_count: 0,
            anti_alias: Default::default(),
            history: vec![0.0; len * 2],
            len,
            write_pos: 0,
            hop_count: 0,
            window,
            diff: vec![0.0; tau_max + 1],
            candidate: 0.0,
            confirmations: 0,
            current: None,
        }
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.anti_alias.iter_mut().for_each(Lowpass::reset);
        self.forget_note();
    }

    /// Drops the tracked note, e.g. when a new note starts after a silence.
    pub fn forget_note(&mut self) {
        self.current = None;
        self.confirmations = 0;
    }

    /// Feeds one full-rate sample; returns the note currently held, in Hz.
    pub fn process(&mut self, input: f32) -> Option<f32> {
        // Butterworth 4th order = two 2nd-order sections with these Qs.
        let x = self.anti_alias[0].process(input, ANTI_ALIAS_HZ, 0.541, self.sample_rate);
        let x = self.anti_alias[1].process(x, ANTI_ALIAS_HZ, 1.307, self.sample_rate);

        self.decimation_count += 1;
        if self.decimation_count >= self.decimation {
            self.decimation_count = 0;
            self.history[self.write_pos] = x;
            self.history[self.write_pos + self.len] = x;
            self.write_pos = (self.write_pos + 1) % self.len;

            self.hop_count += 1;
            if self.hop_count >= HOP {
                self.hop_count = 0;
                if let Some(freq) = self.detect() {
                    self.confirm(freq);
                }
            }
        }
        self.current
    }

    /// YIN (de Cheveigné & Kawahara 2002) anchored on the newest samples, so
    /// that high notes lock faster than low ones.
    fn detect(&mut self) -> Option<f32> {
        let x = &self.history[self.write_pos..self.write_pos + self.len];
        let recent = &x[self.len - self.window..];
        let tau_max = self.diff.len() - 1;
        let rate = self.sample_rate / self.decimation as f32;

        // Cumulative mean normalized difference.
        self.diff[0] = 1.0;
        let mut running = 0.0;
        for tau in 1..=tau_max {
            let start = self.len - self.window - tau;
            let delayed = &x[start..start + self.window];
            let d: f32 = recent.iter().zip(delayed).map(|(a, b)| (a - b) * (a - b)).sum();
            running += d;
            self.diff[tau] = if running > 0.0 { d * tau as f32 / running } else { 1.0 };
        }

        // First dip below the threshold, followed down to its minimum.
        let tau_min = ((rate / MAX_FREQ_HZ) as usize).max(2);
        let mut tau = (tau_min..tau_max).find(|&t| self.diff[t] < YIN_THRESHOLD)?;
        while tau < tau_max && self.diff[tau + 1] < self.diff[tau] {
            tau += 1;
        }
        if tau == tau_max {
            return None;
        }

        // Parabolic interpolation: essential at this low rate, where one
        // sample of period is more than a semitone on high notes.
        let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let curvature = a - 2.0 * b + c;
        let offset = if curvature > 0.0 {
            (0.5 * (a - c) / curvature).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        Some(rate / (tau as f32 + offset))
    }

    /// Follows small moves (bends, vibrato) at once, but asks for several
    /// agreeing estimates before jumping, which rejects octave glitches.
    fn confirm(&mut self, freq: f32) {
        let near = |other: f32| (12.0 * (freq / other).log2()).abs() < SAME_NOTE_SEMITONES;

        if self.current.is_some_and(near) {
            self.current = Some(freq);
            self.confirmations = 0;
            return;
        }
        if self.confirmations > 0 && near(self.candidate) {
            self.confirmations += 1;
        } else {
            self.confirmations = 1;
        }
        self.candidate = freq;
        if self.confirmations >= CONFIRMATIONS {
            self.current = Some(freq);
            self.confirmations = 0;
        }
    }
}

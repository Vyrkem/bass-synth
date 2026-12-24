//! DSP building blocks. Nothing here allocates outside of the constructors.

use std::f32::consts::{PI, TAU};

/// One-pole smoothing coefficient for a given time constant.
fn one_pole_coeff(time_s: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (time_s * sample_rate)).exp()
}

// ─── State-variable filter ─────────────────────────────────────────────────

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
    pub fn process(&mut self, input: f32, c: &SvfCoeffs, mode: FilterMode) -> f32 {
        let a2 = c.g * c.a1;
        let v3 = input - self.ic2;
        let band = c.a1 * self.ic1 + a2 * v3;
        let low = self.ic2 + a2 * self.ic1 + c.g * a2 * v3;
        self.ic1 = 2.0 * band - self.ic1;
        self.ic2 = 2.0 * low - self.ic2;
        match mode {
            FilterMode::Lowpass => low,
            FilterMode::Bandpass => c.k * band,
            FilterMode::Highpass => input - c.k * band - low,
            FilterMode::Notch => input - c.k * band,
        }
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
    Triangle,
    Sine,
}

impl Shape {
    /// Value in -1..=1 for a phase in 0..=1, anti-aliased for a phase
    /// increment of `dt` per sample (0 = exact shape).
    pub fn value(self, t: f32, dt: f32) -> f32 {
        match self {
            Shape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Shape::Square => {
                let naive = if t < 0.5 { 1.0 } else { -1.0 };
                naive + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt)
            }
            // Harmonics fall fast enough to need no correction at bass pitch.
            Shape::Triangle => 1.0 - 4.0 * ((t + 0.25).fract() - 0.5).abs(),
            Shape::Sine => (TAU * t).sin(),
        }
    }
}

pub const MAX_UNISON: usize = 7;

/// Oscillator made of up to `MAX_UNISON` detuned copies spread in stereo.
pub struct UnisonOscillator {
    phases: [f32; MAX_UNISON],
    increments: [f32; MAX_UNISON],
    /// Left and right gains.
    pans: [[f32; 2]; MAX_UNISON],
    voices: usize,
}

impl UnisonOscillator {
    pub fn new() -> Self {
        Self {
            // Golden-ratio phases: the copies never start all in phase.
            phases: std::array::from_fn(|i| (i as f32 * 0.618_034).fract()),
            increments: [0.0; MAX_UNISON],
            pans: [[1.0; 2]; MAX_UNISON],
            voices: 1,
        }
    }

    /// `detune_cents` separates the lowest and highest copies; `width` 0..=1.
    pub fn configure(
        &mut self,
        freq: f32,
        voices: usize,
        detune_cents: f32,
        width: f32,
        sample_rate: f32,
    ) {
        self.voices = voices.clamp(1, MAX_UNISON);
        // Constant power whatever the number of copies.
        let gain = 1.0 / (self.voices as f32).sqrt();
        for i in 0..self.voices {
            // -1 for the lowest copy, +1 for the highest.
            let position = if self.voices == 1 {
                0.0
            } else {
                2.0 * i as f32 / (self.voices - 1) as f32 - 1.0
            };
            let ratio = (position * detune_cents / 2400.0).exp2();
            self.increments[i] = (freq * ratio / sample_rate).clamp(0.0, 0.45);
            self.pans[i] = [
                gain * (1.0 - width * position.max(0.0)),
                gain * (1.0 - width * (-position).max(0.0)),
            ];
        }
    }

    /// `phase_mod` is in cycles.
    pub fn process(&mut self, shape: Shape, phase_mod: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for i in 0..self.voices {
            let dt = self.increments[i];
            let t = self.phases[i] + phase_mod;
            let y = shape.value(t - t.floor(), dt);
            out[0] += y * self.pans[i][0];
            out[1] += y * self.pans[i][1];
            self.phases[i] = (self.phases[i] + dt).fract();
        }
        out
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
    anti_alias: [(Svf, SvfCoeffs); 2],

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
            // Butterworth 4th order = two 2nd-order sections with these Qs.
            anti_alias: [0.541, 1.307]
                .map(|q| (Svf::default(), SvfCoeffs::new(ANTI_ALIAS_HZ, q, sample_rate))),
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
        self.anti_alias.iter_mut().for_each(|(filter, _)| *filter = Svf::default());
        self.forget_note();
    }

    /// Drops the tracked note, e.g. when a new note starts after a silence.
    pub fn forget_note(&mut self) {
        self.current = None;
        self.confirmations = 0;
    }

    /// Feeds one full-rate sample; returns the note currently held, in Hz.
    pub fn process(&mut self, input: f32) -> Option<f32> {
        let mut x = input;
        for (filter, coeffs) in &mut self.anti_alias {
            x = filter.process(x, coeffs, FilterMode::Lowpass);
        }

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

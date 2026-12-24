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
/// Covers the natural harmonics above the last fret.
const MAX_FREQ_HZ: f32 = 800.0;
/// Length of signal compared with its delayed copy.
const WINDOW_S: f32 = 0.030;
/// Decimated samples between two analyses (~2.7 ms).
const HOP: usize = 16;
const YIN_THRESHOLD: f32 = 0.15;
/// Agreeing estimates required before jumping to a new note.
/// Higher = fewer glitches, but one more hop of latency each.
const CONFIRMATIONS: u32 = 3;
const SAME_NOTE_SEMITONES: f32 = 0.5;

/// A YIN dip this deep is trusted at once; shallower ones are averaged, which
/// steadies the end of the notes, where hum and noise catch up.
const CLEAN_DIP: f32 = 0.03;
const SLOWEST_FOLLOW: f32 = 0.08;

/// Level rise over the recent minimum that counts as a new attack.
const ATTACK_RATIO: f32 = 1.5;
const VALLEY_RISE_S: f32 = 0.15;
/// How long an attack makes a new note plausible.
const ATTACK_S: f32 = 0.15;
/// Without attack, below this fraction of the note's peak, another pitch is
/// hum or another string heard behind a finished note, not a new note.
const FADED: f32 = 0.25;
const PEAK_DECAY_S: f32 = 2.0;
/// The note is over once another pitch has been heard this long behind it.
const OVER_S: f32 = 0.03;

/// Behind a faded note, an attack must also exceed the average level by this
/// much. Two tones beating against each other peak at 1.41 times their
/// average at most, so hum beating with a dying string is not an attack.
const EMERGE_RATIO: f32 = 1.6;
const AVERAGE_S: f32 = 0.15;
/// Doubtful estimates may not move a note further than this.
const DOUBTFUL_DRIFT_SEMITONES: f32 = 0.25;

/// When a new note rings over an old one, no dip is deep. Past this delay
/// after the attack, settle for the best dip that is not the old note.
const MIXED_DELAY_S: f32 = 0.05;
const MIXED_THRESHOLD: f32 = 0.5;
const MIXED_CONFIRMATIONS: u32 = 6;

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
    /// Last estimate of this note worth trusting.
    anchor: f32,

    level: f32,
    peak: f32,
    valley: f32,
    /// Seconds since the last attack.
    since_attack: f32,
    /// Seconds without any clear pitch.
    unclear_for: f32,
    /// Seconds during which another pitch was refused.
    refused_for: f32,
    /// The note has faded into something else: wait for an attack.
    over: bool,
    /// Mean square of the level.
    average_power: f32,
    /// `detect_mixed` has already found a note since the last attack.
    mixed_found: bool,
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
            anchor: 0.0,
            level: 0.0,
            peak: 0.0,
            valley: 0.0,
            since_attack: 0.0,
            unclear_for: 0.0,
            refused_for: 0.0,
            over: false,
            average_power: 0.0,
            mixed_found: false,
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
        self.peak = 0.0;
        self.valley = 0.0;
        self.since_attack = 0.0;
        self.unclear_for = 0.0;
        self.refused_for = 0.0;
        self.over = false;
        self.average_power = 0.0;
        self.mixed_found = false;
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
                self.analyze();
            }
        }
        self.current
    }

    fn analyze(&mut self) {
        let elapsed = (HOP * self.decimation) as f32 / self.sample_rate;
        self.follow_level(elapsed);

        // Always run: it also fills `diff` for `detect_mixed`.
        let clear = self.detect();
        if self.over {
            return;
        }
        if let Some((freq, dip)) = clear {
            self.unclear_for = 0.0;
            self.confirm(freq, dip, CONFIRMATIONS, elapsed);
        } else {
            self.unclear_for += elapsed;
            let attacked = (MIXED_DELAY_S..ATTACK_S).contains(&self.since_attack);
            // Only over a held note: alone, an unclear sound is a dead note.
            if self.current.is_some()
                && attacked
                && !self.mixed_found
                && self.unclear_for >= MIXED_DELAY_S
                && let Some(freq) = self.detect_mixed()
            {
                let before = self.current;
                self.confirm(freq, MIXED_THRESHOLD, MIXED_CONFIRMATIONS, elapsed);
                self.mixed_found = self.current != before;
            }
        }
    }

    /// Tracks the level of the analyzed signal, to tell attacks from tails.
    fn follow_level(&mut self, elapsed: f32) {
        let end = self.write_pos + self.len;
        let recent = &self.history[end - self.window..end];
        let level = (recent.iter().map(|x| x * x).sum::<f32>() / recent.len() as f32).sqrt();

        self.since_attack += elapsed;
        let faded = self.over || level < self.peak * FADED;
        let emerges = !faded || level > self.average_power.sqrt() * EMERGE_RATIO;
        self.average_power += (level * level - self.average_power) * (elapsed / AVERAGE_S);
        if level > self.valley * ATTACK_RATIO && emerges {
            self.since_attack = 0.0;
            self.mixed_found = false;
            // Rearm, so that one attack is only counted once.
            self.valley = level;
            if self.over {
                self.over = false;
                self.current = None;
                self.confirmations = 0;
                self.peak = 0.0;
            }
        } else if level < self.valley {
            self.valley = level;
        } else {
            self.valley += (level - self.valley) * (elapsed / VALLEY_RISE_S);
        }
        self.peak = level.max(self.peak * (1.0 - elapsed / PEAK_DECAY_S));
        self.level = level;
    }

    /// YIN (de Cheveigné & Kawahara 2002) anchored on the newest samples, so
    /// that high notes lock faster than low ones. Returns the frequency and
    /// the depth of the dip (0 = perfectly periodic).
    fn detect(&mut self) -> Option<(f32, f32)> {
        let x = &self.history[self.write_pos..self.write_pos + self.len];
        let recent = &x[self.len - self.window..];
        let tau_max = self.diff.len() - 1;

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
        let mut tau = (self.tau_min()..tau_max).find(|&t| self.diff[t] < YIN_THRESHOLD)?;
        while tau < tau_max && self.diff[tau + 1] < self.diff[tau] {
            tau += 1;
        }
        if tau == tau_max {
            return None;
        }

        Some((self.refine(tau), self.diff[tau]))
    }

    /// Deepest dip that is not the note already held.
    fn detect_mixed(&self) -> Option<f32> {
        let d = &self.diff;
        (self.tau_min()..d.len() - 1)
            .filter(|&t| d[t] < MIXED_THRESHOLD && d[t] <= d[t - 1] && d[t] < d[t + 1])
            .map(|t| (self.refine(t), d[t]))
            .filter(|&(freq, _)| self.current.is_none_or(|held| !same_note(freq, held)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(freq, _)| freq)
    }

    fn tau_min(&self) -> usize {
        ((self.sample_rate / self.decimation as f32 / MAX_FREQ_HZ) as usize).max(2)
    }

    /// Frequency of the dip at `tau`.
    fn refine(&self, tau: usize) -> f32 {
        // Parabolic interpolation: essential at this low rate, where one
        // sample of period is more than a semitone on high notes.
        let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let curvature = a - 2.0 * b + c;
        let offset = if curvature > 0.0 {
            (0.5 * (a - c) / curvature).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        self.sample_rate / self.decimation as f32 / (tau as f32 + offset)
    }

    /// Follows small moves (bends, vibrato) at once, but asks for several
    /// agreeing estimates before jumping, which rejects octave glitches.
    fn confirm(&mut self, freq: f32, dip: f32, required: u32, elapsed: f32) {
        // 0 = trust this estimate fully, 1 = barely.
        let shallow = (dip - CLEAN_DIP) / (YIN_THRESHOLD - CLEAN_DIP);
        let quiet = 2.0 - self.level / (self.peak * FADED);
        let doubt = shallow.max(quiet).clamp(0.0, 1.0);
        // A doubtful estimate must be further away to be another note, but
        // never as far as the next fret.
        let reach = SAME_NOTE_SEMITONES + 0.3 * doubt;

        if let Some(held) = self.current.filter(|&held| semitones(freq, held) < reach) {
            let follow = 1.0 + (SLOWEST_FOLLOW - 1.0) * doubt;
            let moved = held + (freq - held) * follow;
            if doubt < 0.5 {
                self.anchor = moved;
            }
            // Doubtful estimates must not walk away, step by step.
            if doubt < 0.5 || semitones(moved, self.anchor) < DOUBTFUL_DRIFT_SEMITONES {
                self.current = Some(moved);
            }
            self.confirmations = 0;
            self.refused_for = 0.0;
            return;
        }

        let faded = self.level < self.peak * FADED && self.since_attack > ATTACK_S;
        if self.current.is_some() && faded {
            self.confirmations = 0;
            self.refused_for += elapsed;
            if self.refused_for >= OVER_S {
                self.over = true;
                self.current = None;
            }
            return;
        }

        if self.confirmations > 0 && same_note(freq, self.candidate) {
            self.confirmations += 1;
        } else {
            self.confirmations = 1;
        }
        self.candidate = freq;
        if self.confirmations >= required {
            self.current = Some(freq);
            self.anchor = freq;
            self.confirmations = 0;
            self.refused_for = 0.0;
            self.peak = self.level;
        }
    }
}

/// Distance between two frequencies.
fn semitones(a: f32, b: f32) -> f32 {
    (12.0 * (a / b).log2()).abs()
}

fn same_note(a: f32, b: f32) -> bool {
    semitones(a, b) < SAME_NOTE_SEMITONES
}

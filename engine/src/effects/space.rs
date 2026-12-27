//! Effects that place the sound in a space: delay and reverb. Both cut the
//! lows of what they add, to keep the low end dry and solid.

use alloc::{vec, vec::Vec};
#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use core::f32::consts::FRAC_1_SQRT_2;

use crate::dsp::{FilterMode, Svf, SvfCoeffs};

const LOW_CUT_HZ: f32 = 180.0;

// ─── Delay ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct DelaySettings {
    pub on: bool,
    pub time_s: f32,
    pub feedback: f32,
    /// Low-pass on the echoes, each one darker than the last.
    pub tone_hz: f32,
    pub mix: f32,
    /// Echoes alternate between left and right.
    pub ping_pong: bool,
}

pub const LONGEST_DELAY_S: f32 = 4.0;
/// Changing the time bends the pitch of the echoes, like a tape.
const TIME_GLIDE_S: f32 = 0.08;

pub struct Delay {
    sample_rate: f32,
    /// One line per channel; the length is a power of two.
    lines: [Vec<f32>; 2],
    write_pos: usize,
    /// Samples written since it was last started. What is older is ignored:
    /// clearing such long lines would take too long on the audio thread.
    written: usize,
    /// Current delay in samples.
    time: f32,
    low_cut: [Svf; 2],
    low_cut_coeffs: SvfCoeffs,
    tone: [Svf; 2],
    tone_coeffs: SvfCoeffs,
}

impl Delay {
    pub fn new(sample_rate: f32) -> Self {
        let length = (LONGEST_DELAY_S * sample_rate) as usize + 4;
        let line = vec![0.0; length.next_power_of_two()];
        Self {
            sample_rate,
            lines: [line.clone(), line],
            write_pos: 0,
            written: 0,
            time: 0.0,
            low_cut: Default::default(),
            low_cut_coeffs: SvfCoeffs::new(LOW_CUT_HZ, FRAC_1_SQRT_2, sample_rate),
            tone: Default::default(),
            tone_coeffs: SvfCoeffs::new(4000.0, FRAC_1_SQRT_2, sample_rate),
        }
    }

    pub fn reset(&mut self) {
        self.written = 0;
        self.low_cut = Default::default();
        self.tone = Default::default();
    }

    /// At control rate.
    pub fn configure(&mut self, s: &DelaySettings) {
        self.tone_coeffs = SvfCoeffs::new(s.tone_hz, FRAC_1_SQRT_2, self.sample_rate);
    }

    /// `mix` is the amount after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &DelaySettings, mix: f32) -> [f32; 2] {
        if !s.on {
            if self.written > 0 {
                self.reset();
            }
            return input;
        }
        let target = s.time_s.clamp(0.001, LONGEST_DELAY_S) * self.sample_rate;
        if self.written == 0 {
            self.time = target;
        }
        self.time += (target - self.time) / (TIME_GLIDE_S * self.sample_rate);

        let mask = self.lines[0].len() - 1;
        let whole = self.time as usize;
        let fraction = self.time - whole as f32;
        let echo: [f32; 2] = core::array::from_fn(|ch| {
            let read = |d: usize| {
                if d > self.written { 0.0 } else { self.lines[ch][self.write_pos.wrapping_sub(d) & mask] }
            };
            read(whole) + (read(whole + 1) - read(whole)) * fraction
        });

        let entering = if s.ping_pong { [0.5 * (input[0] + input[1]), 0.0] } else { input };
        for ch in 0..2 {
            let back = echo[if s.ping_pong { 1 - ch } else { ch }];
            // The right side of a ping-pong only repeats the left one: its
            // first echo is as loud.
            let feedback = if s.ping_pong && ch == 1 { 1.0 } else { s.feedback };
            let x = self.low_cut[ch].process(entering[ch], &self.low_cut_coeffs, FilterMode::Highpass);
            let x = x + self.tone[ch].process(back, &self.tone_coeffs, FilterMode::Lowpass) * feedback;
            self.lines[ch][self.write_pos] = x;
        }
        self.write_pos = (self.write_pos + 1) & mask;
        self.written = (self.written + 1).min(mask);
        core::array::from_fn(|ch| input[ch] + mix * echo[ch])
    }
}

// ─── Reverb ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct ReverbSettings {
    pub on: bool,
    /// Time to fade by 60 dB.
    pub decay_s: f32,
    /// 0 = dark, 1 = bright.
    pub tone: f32,
    pub mix: f32,
}

const LINES: usize = 8;
/// Without common factors, so that the echoes do not pile up.
const LINE_MS: [f32; LINES] = [29.7, 37.1, 41.1, 43.7, 53.3, 59.9, 67.7, 73.1];
const DIFFUSER_MS: [f32; 3] = [4.8, 3.6, 1.7];

struct Line {
    samples: Vec<f32>,
    pos: usize,
}

impl Line {
    fn new(ms: f32, sample_rate: f32) -> Self {
        Self { samples: vec![0.0; ((ms * 0.001 * sample_rate) as usize).max(1)], pos: 0 }
    }

    /// Sample written one full length ago.
    fn read(&self) -> f32 {
        self.samples[self.pos]
    }

    fn write(&mut self, x: f32) {
        self.samples[self.pos] = x;
        self.pos = (self.pos + 1) % self.samples.len();
    }
}

/// Feedback delay network: eight delays feeding each other.
pub struct Reverb {
    sample_rate: f32,
    low_cut: [Svf; 2],
    low_cut_coeffs: SvfCoeffs,
    diffusers: [[Line; DIFFUSER_MS.len()]; 2],
    lines: [Line; LINES],
    /// Low-pass in each loop.
    damped: [f32; LINES],
    gains: [f32; LINES],
    damping: f32,
    running: bool,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        // The two sides differ a little, for width.
        let diffusers = [1.0, 1.13].map(|side| DIFFUSER_MS.map(|ms| Line::new(ms * side, sample_rate)));
        Self {
            sample_rate,
            low_cut: Default::default(),
            low_cut_coeffs: SvfCoeffs::new(LOW_CUT_HZ, FRAC_1_SQRT_2, sample_rate),
            diffusers,
            lines: LINE_MS.map(|ms| Line::new(ms, sample_rate)),
            damped: [0.0; LINES],
            gains: [0.0; LINES],
            damping: 0.0,
            running: false,
        }
    }

    pub fn reset(&mut self) {
        let lines = self.lines.iter_mut().chain(self.diffusers.iter_mut().flatten());
        lines.for_each(|line| line.samples.fill(0.0));
        self.damped = [0.0; LINES];
        self.low_cut = Default::default();
        self.running = false;
    }

    /// At control rate.
    pub fn configure(&mut self, s: &ReverbSettings) {
        for (gain, ms) in self.gains.iter_mut().zip(LINE_MS) {
            *gain = 0.001_f32.powf(ms * 0.001 / s.decay_s.max(0.05));
        }
        let cutoff = 800.0 * (4.0 * s.tone).exp2();
        self.damping = (-core::f32::consts::TAU * cutoff / self.sample_rate).exp();
    }

    /// `mix` is the amount after modulation.
    pub fn process(&mut self, input: [f32; 2], s: &ReverbSettings, mix: f32) -> [f32; 2] {
        if !s.on {
            self.running = false;
            return input;
        }
        if !self.running {
            // Do not replay what was ringing when it was switched off.
            self.reset();
            self.running = true;
        }

        let entering: [f32; 2] = core::array::from_fn(|ch| {
            let x = self.low_cut[ch].process(input[ch], &self.low_cut_coeffs, FilterMode::Highpass);
            self.diffusers[ch].iter_mut().fold(x, |x, line| {
                let late = line.read();
                let stored = x + 0.6 * late;
                line.write(stored);
                late - 0.6 * stored
            })
        });

        let mut wet = [0.0; 2];
        for i in 0..LINES {
            let out = self.lines[i].read();
            self.damped[i] = out + (self.damped[i] - out) * self.damping;
            // Alternate signs: the two sides are unrelated.
            wet[i % 2] += if i % 4 < 2 { out } else { -out };
        }
        // Householder reflection: mixes the lines without changing the energy.
        let shared = self.damped.iter().sum::<f32>() * 2.0 / LINES as f32;
        for i in 0..LINES {
            let back = (self.damped[i] - shared) * self.gains[i];
            self.lines[i].write(entering[i % 2] + back);
        }
        core::array::from_fn(|ch| input[ch] * (1.0 - 0.4 * mix) + 0.5 * mix * wet[ch])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn delay_of(ping_pong: bool) -> DelaySettings {
        DelaySettings { on: true, time_s: 0.1, feedback: 0.5, tone_hz: 8000.0, mix: 1.0, ping_pong }
    }

    /// A short burst of 1 kHz, then silence.
    fn burst(i: usize) -> [f32; 2] {
        let x = if i < 480 { (std::f32::consts::TAU * i as f32 / 48.0).sin() } else { 0.0 };
        [x; 2]
    }

    fn peak(out: &[[f32; 2]], ch: usize, from_ms: usize, to_ms: usize) -> f32 {
        out[from_ms * 48..to_ms * 48].iter().map(|y| y[ch].abs()).fold(0.0, f32::max)
    }

    #[test]
    fn echoes_come_on_time_and_fade() {
        let settings = delay_of(false);
        let mut delay = Delay::new(SR);
        delay.configure(&settings);
        let out: Vec<_> = (0..48_000).map(|i| delay.process(burst(i), &settings, 1.0)).collect();
        assert!(peak(&out, 0, 15, 98) < 0.01);
        let (first, second) = (peak(&out, 0, 99, 115), peak(&out, 0, 199, 215));
        assert!(first > 0.7 && second < 0.7 * first && second > 0.2 * first, "{first} {second}");
        assert!(peak(&out, 0, 950, 1000) < 0.02);
    }

    #[test]
    fn ping_pong_alternates_sides() {
        let settings = delay_of(true);
        let mut delay = Delay::new(SR);
        delay.configure(&settings);
        let out: Vec<_> = (0..24_000).map(|i| delay.process(burst(i), &settings, 1.0)).collect();
        assert!(peak(&out, 0, 99, 115) > 0.7 && peak(&out, 1, 99, 115) < 0.01);
        assert!(peak(&out, 1, 199, 215) > 0.5 && peak(&out, 0, 199, 215) < 0.01);
    }

    #[test]
    fn delay_forgets_the_past_when_switched_off() {
        let on = delay_of(false);
        let off = DelaySettings { on: false, ..on };
        let mut delay = Delay::new(SR);
        for i in 0..2400 {
            delay.process(burst(i), &on, 1.0);
        }
        delay.process([0.0; 2], &off, 1.0);
        for _ in 0..9600 {
            assert_eq!(delay.process([0.0; 2], &on, 1.0), [0.0; 2]);
        }
    }

    #[test]
    fn reverb_fades_in_the_given_time_and_never_grows() {
        for decay_s in [0.3, 2.0, 8.0] {
            let settings = ReverbSettings { on: true, decay_s, tone: 1.0, mix: 1.0 };
            let mut reverb = Reverb::new(SR);
            reverb.configure(&settings);
            let length = (decay_s * SR) as usize;
            let out: Vec<f32> = (0..length + 9600)
                .map(|i| reverb.process(burst(i), &settings, 1.0)[0])
                .collect();
            let level = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            let start = level(&out[4800..9600]);
            let end = level(&out[length + 4800..]);
            let fall = 20.0 * (end / start).log10();
            assert!((-85.0..-45.0).contains(&fall), "{decay_s} s: {fall} dB");
        }
    }

    #[test]
    fn space_keeps_the_lows_dry() {
        let settings = ReverbSettings { on: true, decay_s: 3.0, tone: 0.5, mix: 1.0 };
        let mut reverb = Reverb::new(SR);
        reverb.configure(&settings);
        let mut wet = 0.0f32;
        for i in 0..96_000 {
            let x = 0.5 * (std::f32::consts::TAU * (41.2 * i as f32 / SR).fract()).sin();
            wet = wet.max((reverb.process([x; 2], &settings, 1.0)[0] - 0.6 * x).abs());
        }
        assert!(wet < 0.15, "{wet}");
    }
}

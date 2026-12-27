//! Pitch measurement by YIN (de Cheveigné & Kawahara 2002): a note repeats
//! itself every period, so the signal is compared with delayed copies of
//! itself, and the delay with the smallest difference is the period.

use alloc::{vec, vec::Vec};
#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

use super::same_note;

/// Lowest note that can be asked for: below the low B of a 5-string (30.9 Hz).
pub const MIN_FREQ_HZ: f32 = 28.0;
/// Covers the natural harmonics above the last fret.
const MAX_FREQ_HZ: f32 = 800.0;
/// A difference below this is a clear pitch.
pub const YIN_THRESHOLD: f32 = 0.15;
/// The same when two notes ring together.
pub const MIXED_THRESHOLD: f32 = 0.5;

/// Two strings together repeat at a lower common pitch, often an octave under
/// the new note. A dip that is not clean, with another one this deep at half
/// the period, is such a mix. A single string has a clean dip.
pub const MIX_DIP: f32 = 0.05;
const MIX_HALF_DIP: f32 = 0.35;

pub struct Estimate {
    pub freq: f32,
    /// Difference left at this period: 0 = perfectly periodic.
    pub dip: f32,
}

pub struct Yin {
    /// Sample rate of the analyzed signal.
    rate: f32,
    /// Normalized difference for each delay, in samples.
    diff: Vec<f32>,
    /// Longest delay compared, in samples.
    longest: usize,
}

impl Yin {
    pub fn new(rate: f32) -> Self {
        let longest = Self::longest_period(rate);
        Self { rate, diff: vec![0.0; longest + 1], longest }
    }

    /// Ignores the notes below this, down to `MIN_FREQ_HZ`.
    pub fn set_lowest(&mut self, freq: f32) {
        self.longest = ((self.rate / freq).ceil() as usize).min(self.diff.len() - 1);
    }

    /// In samples. `compare` needs this much signal before its window.
    pub fn longest_period(rate: f32) -> usize {
        (rate / MIN_FREQ_HZ).ceil() as usize
    }

    fn shortest_period(&self) -> usize {
        ((self.rate / MAX_FREQ_HZ) as usize).max(2)
    }

    /// Compares the last `window` samples with their past, for every period.
    /// To be called before the methods below. Anchored on the newest samples,
    /// so that high notes lock faster than low ones.
    pub fn compare(&mut self, signal: &[f32], window: usize) {
        let newest = signal.len() - window;
        let recent = &signal[newest..];

        // Cumulative mean normalized difference.
        self.diff[0] = 1.0;
        let mut running = 0.0;
        for tau in 1..=self.longest {
            let start = newest - tau;
            let delayed = &signal[start..start + window];
            let d: f32 = recent.iter().zip(delayed).map(|(a, b)| (a - b) * (a - b)).sum();
            running += d;
            self.diff[tau] = if running > 0.0 { d * tau as f32 / running } else { 1.0 };
        }
    }

    /// The pitch, if there is a clear one. `holding` tells that a note was
    /// already ringing, and may be mixed with a new one.
    pub fn clear_pitch(&self, holding: bool) -> Option<Estimate> {
        let tau_max = self.longest;
        // First dip below the threshold, followed down to its minimum.
        let mut tau =
            (self.shortest_period()..tau_max).find(|&t| self.diff[t] < YIN_THRESHOLD)?;
        while tau < tau_max && self.diff[tau + 1] < self.diff[tau] {
            tau += 1;
        }
        if tau == tau_max {
            return None;
        }

        if holding && self.diff[tau] > MIX_DIP {
            let half = tau / 2;
            let around = half.saturating_sub(1).max(self.shortest_period())..=half + 1;
            if let Some(t) = around.min_by(|&a, &b| self.diff[a].total_cmp(&self.diff[b]))
                && self.diff[t] < MIX_HALF_DIP
            {
                tau = t;
            }
        }
        Some(Estimate { freq: self.refine(tau), dip: self.diff[tau] })
    }

    /// The deepest dip that is not the held note, however unclear.
    pub fn mixed_pitch(&self, held: Option<f32>) -> Option<f32> {
        let d = &self.diff;
        (self.shortest_period()..self.longest)
            .filter(|&t| d[t] < MIXED_THRESHOLD && d[t] <= d[t - 1] && d[t] < d[t + 1])
            .map(|t| (self.refine(t), d[t]))
            .filter(|&(freq, _)| held.is_none_or(|held| !same_note(freq, held)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(freq, _)| freq)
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
        self.rate / (tau as f32 + offset)
    }
}

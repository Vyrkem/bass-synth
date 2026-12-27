//! Finds the note being played. Every few milliseconds:
//!
//! 1. `follow_level` tells attacks from fading notes;
//! 2. `Yin` measures the pitch;
//! 3. `confirm` decides whether it is the held note, a new one, or noise;
//! 4. `explain_attack` recognizes the same note played again.
//!
//! The constants below are the settings to experiment with. The tests in
//! `synth/tests.rs` tell what a change breaks.

use alloc::{vec, vec::Vec};
#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

mod yin;

use super::filter::{FilterMode, Svf, SvfCoeffs};
use yin::{Estimate, MIN_FREQ_HZ, MIX_DIP, MIXED_THRESHOLD, YIN_THRESHOLD, Yin};

/// YIN runs at roughly this rate; the bass fundamental needs no more.
const ANALYSIS_RATE_HZ: f32 = 6000.0;
const ANTI_ALIAS_HZ: f32 = 1000.0;
/// Length of signal compared with its delayed copy.
const WINDOW_S: f32 = 0.030;
/// The longest a `Tuning` may ask for.
const LONGEST_WINDOW_S: f32 = 0.035;
/// Decimated samples between two analyses (~2.7 ms).
const HOP: usize = 16;
const SAME_NOTE_SEMITONES: f32 = 0.5;
/// Without a pluck (hammer-on, slide), a new note must also be steady: hum
/// drags the pitch of a dying note around, a fretted note stays in place.
const UNPLUCKED_CONFIRMATIONS: u32 = 8;
const STEADY_SEMITONES: f32 = 0.12;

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
/// Slower than a string fades, or the end of a note would look loud.
const PEAK_DECAY_S: f32 = 5.0;
/// A pluck raises the level by at least this fraction of the recent peak.
/// Under a dying note, hum and sympathetic strings fluctuate a lot compared
/// to themselves, but not compared to what was just played.
const SIGNIFICANT: f32 = 0.1;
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
const MIXED_CONFIRMATIONS: u32 = 6;

/// Time needed to lock on a note: a fixed part, and some periods of it. An
/// attack that has not changed the pitch by then is the same note again.
const LOCK_FIXED_S: f32 = 0.022;
const LOCK_PERIODS: f32 = 1.35;
/// A pluck raises the level within this many analyses (~35 ms); the swell of
/// a string beating with itself or another takes several times longer.
const PLUCK_HOPS: usize = 13;
/// A swell was already rising before that; a pluck comes out of a steady or
/// falling level.
const PLUCK_STEADY_RATIO: f32 = 1.15;
/// Two plucks are separated by at least this much without a sharp rise.
const PLUCK_GAP_S: f32 = 0.02;
/// If the pitch is still blurred by then, by two strings ringing together,
/// give up: playing the old note again would be worse than nothing.
const LOCK_LONGEST_S: f32 = 0.15;

/// How the tracker trades speed for tolerance to untidy playing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tracking {
    Fast,
    Normal,
    Tolerant,
}

/// Number of strings of the bass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Strings {
    Four,
    Five,
    Six,
}

impl Strings {
    /// Open strings, in MIDI notes, lowest first.
    pub fn open_notes(self) -> &'static [i32] {
        const ALL: [i32; 6] = [23, 28, 33, 38, 43, 48];
        match self {
            Strings::Four => &ALL[1..5],
            Strings::Five => &ALL[..5],
            Strings::Six => &ALL,
        }
    }

    /// Nothing below this is a note.
    fn lowest_hz(self) -> f32 {
        match self {
            // Leaves room for a drop D (36.7 Hz).
            Strings::Four => 34.0,
            Strings::Five | Strings::Six => MIN_FREQ_HZ,
        }
    }
}

struct Tuning {
    /// Length of signal compared with its past.
    window_s: f32,
    /// Agreeing estimates needed to start a note. Higher = fewer glitches, but
    /// one more hop of latency each.
    confirmations: u32,
    /// Same, when two strings ring together.
    blurred: u32,
}

impl Tracking {
    fn tuning(self) -> Tuning {
        match self {
            Tracking::Fast => Tuning { window_s: 0.024, confirmations: 2, blurred: 2 },
            Tracking::Normal => Tuning { window_s: WINDOW_S, confirmations: 3, blurred: 3 },
            Tracking::Tolerant => {
                Tuning { window_s: LONGEST_WINDOW_S, confirmations: 3, blurred: 8 }
            }
        }
    }
}

/// Low-latency monophonic pitch tracker, cheap enough for the audio thread.
pub struct PitchTracker {
    tuning: Tuning,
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
    yin: Yin,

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
    /// Latest levels, oldest first, to measure how fast they rise.
    recent_levels: [f32; 2 * PLUCK_HOPS],
    /// Seconds since the level last rose sharply.
    since_rise: f32,
    /// Sharp rise that counts as a pluck; `None` ignores repeated notes.
    repeat_ratio: Option<f32>,
    /// Seconds since a pluck over a held note, until it is explained.
    pending_attack: Option<f32>,
    /// The held note has been played again.
    repeated: bool,
    /// Seconds without any clear pitch.
    unclear_for: f32,
    /// Seconds during which another pitch was refused.
    refused_for: f32,
    /// The note has faded into something else: wait for an attack.
    over: bool,
    /// Mean square of the level.
    average_power: f32,
    /// `Yin::mixed_pitch` has already found a note since the last attack.
    mixed_found: bool,
}

impl PitchTracker {
    pub fn new(sample_rate: f32) -> Self {
        let decimation = (sample_rate / ANALYSIS_RATE_HZ).round().max(1.0) as usize;
        let rate = sample_rate / decimation as f32;
        let window = (rate * WINDOW_S) as usize;
        let len = (rate * LONGEST_WINDOW_S) as usize + Yin::longest_period(rate);
        Self {
            tuning: Tracking::Normal.tuning(),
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
            yin: Yin::new(rate),
            candidate: 0.0,
            confirmations: 0,
            current: None,
            anchor: 0.0,
            level: 0.0,
            peak: 0.0,
            valley: 0.0,
            since_attack: 0.0,
            recent_levels: [0.0; 2 * PLUCK_HOPS],
            since_rise: 0.0,
            repeat_ratio: None,
            pending_attack: None,
            repeated: false,
            unclear_for: 0.0,
            refused_for: 0.0,
            over: false,
            average_power: 0.0,
            mixed_found: false,
        }
    }

    pub fn reset(&mut self) {
        // In place: this runs on the audio thread, which must not allocate.
        self.history.fill(0.0);
        self.anti_alias.iter_mut().for_each(|(filter, _)| *filter = Svf::default());
        self.end_note();
        self.over = false;
        self.level = 0.0;
        self.peak = 0.0;
        self.valley = 0.0;
        self.average_power = 0.0;
        self.since_attack = 0.0;
        self.recent_levels = [0.0; 2 * PLUCK_HOPS];
        self.since_rise = 0.0;
        self.unclear_for = 0.0;
        self.refused_for = 0.0;
        self.mixed_found = false;
    }

    /// Call when the level becomes audible: forgets the hum heard until then.
    pub fn begin_note(&mut self) {
        self.end_note();
        self.over = self.since_attack > ATTACK_S;
    }

    /// Ends the tracked note. Only a new pluck can start another one, not what
    /// is left ringing or humming behind it.
    pub fn end_note(&mut self) {
        self.over = true;
        self.current = None;
        self.confirmations = 0;
        self.pending_attack = None;
        self.repeated = false;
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

        let rate = self.sample_rate / self.decimation as f32;
        let window = (rate * self.tuning.window_s) as usize;
        self.yin.compare(&self.history[self.write_pos..self.write_pos + self.len], window);
        if self.over {
            return;
        }
        if let Some(Estimate { freq, dip }) = self.yin.clear_pitch(self.current.is_some()) {
            self.unclear_for = 0.0;
            self.confirm(freq, dip, self.tuning.confirmations, elapsed);
        } else {
            self.unclear_for += elapsed;
            let attacked = (MIXED_DELAY_S..ATTACK_S).contains(&self.since_attack);
            // Only over a held note: alone, an unclear sound is a dead note.
            if self.current.is_some()
                && attacked
                && !self.mixed_found
                && self.unclear_for >= MIXED_DELAY_S
                && let Some(freq) = self.yin.mixed_pitch(self.current)
            {
                let before = self.current;
                self.confirm(freq, MIXED_THRESHOLD, MIXED_CONFIRMATIONS, elapsed);
                self.mixed_found = self.current != before;
            }
        }
        self.explain_attack(elapsed);
    }

    /// Looks for a string being plucked, and notes it when a note is held.
    fn detect_pluck(&mut self, elapsed: f32) -> bool {
        // Whole periods of the held note: cutting one in the middle would make
        // the level of a steady note wobble.
        let rate = self.sample_rate / self.decimation as f32;
        let length = self.current.map_or(self.window, |freq| {
            let period = rate / freq;
            let periods = (self.window as f32 / period).floor().max(1.0);
            ((periods * period).round() as usize).min(self.len)
        });
        let end = self.write_pos + self.len;
        let level = rms(&self.history[end - length..end]);

        let (before, during) = self.recent_levels.split_at(PLUCK_HOPS);
        let lowest = during.iter().copied().fold(f32::INFINITY, f32::min);
        let steady = lowest <= before[0] * PLUCK_STEADY_RATIO;
        self.recent_levels.rotate_left(1);
        self.recent_levels[2 * PLUCK_HOPS - 1] = level;

        self.since_rise += elapsed;
        let significant = level - lowest > self.peak * SIGNIFICANT;
        let first = self.since_rise > PLUCK_GAP_S;
        if significant && self.repeat_ratio.is_some_and(|ratio| level > lowest * ratio) {
            // Only the start of the rise counts, however long it lasts.
            if steady && first && self.current.is_some() && !self.over {
                self.pending_attack = Some(0.0);
            }
            self.since_rise = 0.0;
        }
        significant && steady && first && level > lowest * ATTACK_RATIO
    }

    pub fn set_strings(&mut self, strings: Strings) {
        self.yin.set_lowest(strings.lowest_hz());
    }

    pub fn set_tracking(&mut self, tracking: Tracking) {
        self.tuning = tracking.tuning();
    }

    /// 0 = never detect repeated notes, 1 = on the slightest pluck.
    pub fn set_repeat_sensitivity(&mut self, sensitivity: f32) {
        let distance = 1.0 - sensitivity;
        self.repeat_ratio = (sensitivity > 0.0).then_some(1.2 + 1.2 * distance * distance);
    }

    /// Decides whether the last attack repeats the held note. A new note
    /// clears `pending_attack` before this has to choose.
    fn explain_attack(&mut self, elapsed: f32) {
        let (Some(held), Some(age)) = (self.current, &mut self.pending_attack) else {
            self.pending_attack = None;
            return;
        };
        *age += elapsed;
        // While the pitch is unclear, a lower note may still be coming.
        let settled = self.unclear_for == 0.0
            && self.confirmations == 0
            && *age >= LOCK_FIXED_S + LOCK_PERIODS / held;
        if settled {
            self.repeated = true;
        }
        if settled || *age >= LOCK_LONGEST_S {
            self.pending_attack = None;
        }
    }

    /// True once each time the held note is played again.
    pub fn take_repeated(&mut self) -> bool {
        core::mem::take(&mut self.repeated)
    }

    /// Tracks the level of the analyzed signal, to tell attacks from tails.
    fn follow_level(&mut self, elapsed: f32) {
        let end = self.write_pos + self.len;
        let level = rms(&self.history[end - self.window..end]);

        self.since_attack += elapsed;
        let faded = self.over || level < self.peak * FADED;
        let emerges = level - self.valley > self.peak * SIGNIFICANT
            && (!faded || level > self.average_power.sqrt() * EMERGE_RATIO);
        self.average_power += (level * level - self.average_power) * (elapsed / AVERAGE_S);
        // A sharp rise is an attack even if the average is still high from a
        // louder note.
        let plucked = self.detect_pluck(elapsed);
        if plucked || (level > self.valley * ATTACK_RATIO && emerges) {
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
        let faded = self.level < self.peak * FADED && self.since_attack > ATTACK_S;

        match self.current {
            Some(held) if semitones(freq, held) < reach => self.follow(held, freq, doubt),
            Some(_) if faded => self.refuse(elapsed),
            _ => self.consider(freq, dip, required),
        }
    }

    /// Same note: moves the held pitch towards the new estimate.
    fn follow(&mut self, held: f32, freq: f32, doubt: f32) {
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
    }

    /// Another pitch behind a faded note: not a new note, but if it lasts, the
    /// held one is over.
    fn refuse(&mut self, elapsed: f32) {
        self.confirmations = 0;
        self.refused_for += elapsed;
        if self.refused_for >= OVER_S {
            self.end_note();
        }
    }

    /// Another pitch that may be a new note: starts it after enough agreeing
    /// estimates.
    fn consider(&mut self, freq: f32, dip: f32, required: u32) {
        let plucked = self.current.is_none() || self.since_attack < ATTACK_S;
        let (required, tolerance) = if plucked {
            // Two strings ringing together: what they add up to seldom lasts.
            let blurred = self.current.is_some() && dip > MIX_DIP;
            let required = if blurred { required.max(self.tuning.blurred) } else { required };
            (required, SAME_NOTE_SEMITONES)
        } else {
            (required.max(UNPLUCKED_CONFIRMATIONS), STEADY_SEMITONES)
        };
        if self.confirmations > 0 && semitones(freq, self.candidate) < tolerance {
            self.confirmations += 1;
            // Compare a steady note with its start, to notice a slow drift.
            if plucked {
                self.candidate = freq;
            }
        } else {
            self.confirmations = 1;
            self.candidate = freq;
        }
        if self.confirmations >= required {
            self.current = Some(freq);
            self.anchor = freq;
            self.pending_attack = None;
            self.confirmations = 0;
            self.refused_for = 0.0;
        }
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}

/// Distance between two frequencies.
fn semitones(a: f32, b: f32) -> f32 {
    (12.0 * (a / b).log2()).abs()
}

fn same_note(a: f32, b: f32) -> bool {
    semitones(a, b) < SAME_NOTE_SEMITONES
}

//! Converts the tracked bass into note events. Independent from nih-plug.

/// Pitch bend range assumed on the receiving synth (the usual default).
pub const BEND_RANGE_SEMITONES: f32 = 2.0;

/// A pitch must hold this long before it becomes a note: a wrong MIDI note is
/// far more noticeable than a short glitch of the internal synth.
const STABLE_S: f32 = 0.008;
/// Without bend, a note holds until the pitch is this far from it.
const HOLD_SEMITONES: f32 = 0.6;
const BEND_INTERVAL_S: f32 = 0.005;
/// Silence between two notes. Sent at the same instant, the end of a note can
/// be mistaken for the end of the next one when both have the same pitch.
const GAP_S: f32 = 0.001;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    /// Velocity in 0..=1.
    On { note: u8, velocity: f32 },
    Off { note: u8 },
    /// Semitones from the current note.
    Bend(f32),
}

pub struct MidiConverter {
    sample_rate: f32,
    active: Option<u8>,
    /// Note and velocity to start once this many samples have passed.
    upcoming: Option<(u8, f32, usize)>,
    candidate: Option<u8>,
    candidate_age: usize,
    last_pitch: f32,
    jumped: bool,
    bend: f32,
    bend_age: usize,
}

impl MidiConverter {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            active: None,
            upcoming: None,
            candidate: None,
            candidate_age: 0,
            last_pitch: 0.0,
            jumped: false,
            bend: 0.0,
            bend_age: 0,
        }
    }

    /// Forgets everything but the note being held by the receiving synth, which
    /// still has to be released: `process` does it on the next silent sample.
    pub fn reset(&mut self, sample_rate: f32) {
        *self = Self { active: self.active, bend: self.bend, ..Self::new(sample_rate) };
    }

    /// Call once per sample. `pitch` is `None` when nothing is played, or when
    /// the conversion is off: the last note is then released.
    /// `repeated` tells that the held note is played again.
    pub fn process(
        &mut self,
        pitch: Option<f32>,
        repeated: bool,
        level: f32,
        bends: bool,
        mut emit: impl FnMut(Event),
    ) {
        let samples = |seconds: f32| (seconds * self.sample_rate) as usize;
        let (stable, bend_interval) = (samples(STABLE_S), samples(BEND_INTERVAL_S));

        let Some(pitch) = pitch else {
            if let Some(note) = self.active.take() {
                emit(Event::Off { note });
            }
            self.candidate = None;
            self.upcoming = None;
            return;
        };

        if let Some((note, velocity, wait)) = self.upcoming {
            if wait > 0 {
                self.upcoming = Some((note, velocity, wait - 1));
                return;
            }
            self.upcoming = None;
            // First, so that the note does not start with the previous bend.
            self.send_bend(pitch, note, bends, &mut emit);
            emit(Event::On { note, velocity });
            self.active = Some(note);
            self.last_pitch = pitch;
        }

        // With bends, only a sudden move is a new note; a slide is a bend, up
        // to the bend range.
        self.jumped |= (pitch - self.last_pitch).abs() > HOLD_SEMITONES;
        self.last_pitch = pitch;
        let wanted = pitch.round().clamp(0.0, 127.0) as u8;
        let leaves = self.active.is_none_or(|note| {
            let distance = (pitch - note as f32).abs();
            let limit = if bends && !self.jumped { BEND_RANGE_SEMITONES } else { HOLD_SEMITONES };
            distance > limit
        });

        if leaves {
            if self.candidate == Some(wanted) {
                self.candidate_age += 1;
            } else {
                self.candidate = Some(wanted);
                self.candidate_age = 0;
            }
            if self.candidate_age >= stable {
                self.start(wanted, level, &mut emit);
            }
        } else {
            self.candidate = None;
            self.jumped = false;
            if let Some(note) = self.active.filter(|_| repeated) {
                self.start(note, level, &mut emit);
            }
        }

        self.bend_age += 1;
        if let Some(note) = self.active.filter(|_| self.bend_age >= bend_interval) {
            self.send_bend(pitch, note, bends, &mut emit);
        }
    }

    fn send_bend(&mut self, pitch: f32, note: u8, bends: bool, emit: &mut impl FnMut(Event)) {
        let bend = if bends {
            (pitch - note as f32).clamp(-BEND_RANGE_SEMITONES, BEND_RANGE_SEMITONES)
        } else {
            0.0
        };
        if (bend - self.bend).abs() > 0.01 || (bend == 0.0 && self.bend != 0.0) {
            self.bend = bend;
            self.bend_age = 0;
            emit(Event::Bend(bend));
        }
    }

    fn start(&mut self, note: u8, level: f32, emit: &mut impl FnMut(Event)) {
        let mut wait = 0;
        if let Some(note) = self.active.take() {
            emit(Event::Off { note });
            wait = (GAP_S * self.sample_rate) as usize;
        }
        // Square root: usable velocities at ordinary playing levels.
        let velocity = level.clamp(0.0, 1.0).sqrt();
        self.upcoming = Some((note, velocity, wait));
        self.candidate = None;
        self.jumped = false;
    }
}

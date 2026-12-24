//! Converts the tracked bass into note events. Independent from nih-plug.

/// Pitch bend range assumed on the receiving synth (the usual default).
pub const BEND_RANGE_SEMITONES: f32 = 2.0;

/// A pitch must hold this long before it becomes a note: a wrong MIDI note is
/// far more noticeable than a short glitch of the internal synth.
const STABLE_S: f32 = 0.008;
/// Without bend, a note holds until the pitch is this far from it.
const HOLD_SEMITONES: f32 = 0.6;
/// After a new attack, time left to the tracker to report another pitch
/// before concluding that the same note was played again.
const REPEAT_DELAY_S: f32 = 0.065;
/// Level rise over the recent minimum that counts as a new attack.
const ATTACK_RATIO: f32 = 1.6;
const VALLEY_RISE_S: f32 = 0.15;
const BEND_INTERVAL_S: f32 = 0.005;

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
    candidate: Option<u8>,
    candidate_age: usize,
    last_pitch: f32,
    jumped: bool,
    /// Follows the level down at once, and up slowly.
    valley: f32,
    /// Samples since an attack not yet explained by a new note.
    attack_age: Option<usize>,
    bend: f32,
    bend_age: usize,
}

impl MidiConverter {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            active: None,
            candidate: None,
            candidate_age: 0,
            last_pitch: 0.0,
            jumped: false,
            valley: 0.0,
            attack_age: None,
            bend: 0.0,
            bend_age: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.sample_rate);
    }

    /// Call once per sample. `pitch` is `None` when nothing is played, or when
    /// the conversion is off: the last note is then released.
    pub fn process(&mut self, pitch: Option<f32>, level: f32, bends: bool, mut emit: impl FnMut(Event)) {
        let samples = |seconds: f32| (seconds * self.sample_rate) as usize;
        let (stable, repeat, bend_interval) =
            (samples(STABLE_S), samples(REPEAT_DELAY_S), samples(BEND_INTERVAL_S));

        if level < self.valley {
            self.valley = level;
        } else {
            self.valley += (level - self.valley) / (VALLEY_RISE_S * self.sample_rate);
        }

        let Some(pitch) = pitch else {
            if let Some(note) = self.active.take() {
                emit(Event::Off { note });
            }
            self.candidate = None;
            self.attack_age = None;
            return;
        };

        if let Some(age) = &mut self.attack_age {
            *age += 1;
        } else if self.active.is_some() && level > self.valley * ATTACK_RATIO {
            self.attack_age = Some(0);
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
            if self.attack_age.is_some_and(|age| age >= repeat) {
                self.start(wanted, level, &mut emit);
            }
        }

        self.bend_age += 1;
        if let Some(note) = self.active.filter(|_| self.bend_age >= bend_interval) {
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
    }

    fn start(&mut self, note: u8, level: f32, emit: &mut impl FnMut(Event)) {
        if let Some(note) = self.active.take() {
            emit(Event::Off { note });
        }
        // Square root: usable velocities at ordinary playing levels.
        emit(Event::On { note, velocity: level.clamp(0.0, 1.0).sqrt() });
        self.active = Some(note);
        self.candidate = None;
        self.jumped = false;
        self.attack_age = None;
        self.valley = level;
    }
}

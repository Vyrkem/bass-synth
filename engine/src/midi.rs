//! Converts the tracked bass into note events. Independent from nih-plug.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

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
    On { channel: u8, note: u8, velocity: f32 },
    Off { channel: u8, note: u8 },
    /// -1..=1, over the bend range.
    Bend { channel: u8, amount: f32 },
}

/// Where the notes of a part of the neck are sent.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Zone {
    /// 0..=15, shown as 1 to 16.
    pub channel: u8,
    pub octave: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct MidiSettings {
    /// The whole neck, or its low part when it is split.
    pub low: Zone,
    /// First note of the high part, and where it goes.
    pub split: Option<(u8, Zone)>,
    /// Sends slides as bends, for a receiving synth set to this many semitones.
    pub bend_range: Option<f32>,
    /// 0 = every note equally loud, 1 = follows the playing.
    pub velocity: f32,
}

/// Velocity of all the notes when it does not follow the playing.
const FIXED_VELOCITY: f32 = 0.8;
const SMALLEST_VELOCITY: f32 = 1.0 / 127.0;

impl MidiSettings {
    /// Channel and note sent for a note played.
    fn route(&self, played: u8) -> (u8, u8) {
        let zone = match self.split {
            Some((from, high)) if played >= from => high,
            _ => self.low,
        };
        let note = (played as i32 + 12 * zone.octave).clamp(0, 127) as u8;
        (zone.channel, note)
    }
}

/// Note being held by the receiving synth.
#[derive(Clone, Copy)]
struct Held {
    /// As played on the bass.
    played: u8,
    /// Channel and note sent, to release the same ones whatever changes.
    sent: (u8, u8),
}

pub struct MidiConverter {
    sample_rate: f32,
    active: Option<Held>,
    /// Note played and velocity to start once this many samples have passed.
    upcoming: Option<(u8, f32, usize)>,
    candidate: Option<u8>,
    candidate_age: usize,
    last_pitch: f32,
    jumped: bool,
    /// Last bend sent on each channel.
    bends: [f32; 16],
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
            bends: [0.0; 16],
            bend_age: 0,
        }
    }

    /// Forgets everything but the note being held by the receiving synth, which
    /// still has to be released: `process` does it on the next silent sample.
    pub fn reset(&mut self, sample_rate: f32) {
        *self = Self { active: self.active, bends: self.bends, ..Self::new(sample_rate) };
    }

    /// Call once per sample. `pitch` is `None` when nothing is played, or when
    /// the conversion is off: the last note is then released.
    /// `repeated` tells that the held note is played again.
    pub fn process(
        &mut self,
        pitch: Option<f32>,
        repeated: bool,
        level: f32,
        s: &MidiSettings,
        mut emit: impl FnMut(Event),
    ) {
        let samples = |seconds: f32| (seconds * self.sample_rate) as usize;
        let (stable, bend_interval) = (samples(STABLE_S), samples(BEND_INTERVAL_S));

        let Some(pitch) = pitch else {
            self.release(&mut emit);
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
            let held = Held { played: note, sent: s.route(note) };
            self.send_bend(pitch, held, s, &mut emit);
            let (channel, sent) = held.sent;
            emit(Event::On { channel, note: sent, velocity });
            self.active = Some(held);
            self.last_pitch = pitch;
        }

        // With bends, only a sudden move is a new note; a slide is a bend, up
        // to the bend range.
        self.jumped |= (pitch - self.last_pitch).abs() > HOLD_SEMITONES;
        self.last_pitch = pitch;
        let wanted = pitch.round().clamp(0.0, 127.0) as u8;
        let leaves = self.active.is_none_or(|held| {
            let distance = (pitch - held.played as f32).abs();
            let limit = s.bend_range.filter(|_| !self.jumped).unwrap_or(HOLD_SEMITONES);
            // The settings may also have changed under a held note.
            distance > limit || s.route(held.played) != held.sent
        });

        if leaves {
            if self.candidate == Some(wanted) {
                self.candidate_age += 1;
            } else {
                self.candidate = Some(wanted);
                self.candidate_age = 0;
            }
            if self.candidate_age >= stable {
                self.start(wanted, level, s, &mut emit);
            }
        } else {
            self.candidate = None;
            self.jumped = false;
            if let Some(held) = self.active.filter(|_| repeated) {
                self.start(held.played, level, s, &mut emit);
            }
        }

        self.bend_age += 1;
        // Not while leaving: the old note would dive towards the next one.
        let due = !leaves && self.bend_age >= bend_interval;
        if let Some(held) = self.active.filter(|_| due) {
            self.send_bend(pitch, held, s, &mut emit);
        }
    }

    fn send_bend(
        &mut self,
        pitch: f32,
        held: Held,
        s: &MidiSettings,
        emit: &mut impl FnMut(Event),
    ) {
        let channel = held.sent.0;
        let range = s.bend_range.unwrap_or(1.0);
        let amount = match s.bend_range {
            Some(range) => ((pitch - held.played as f32) / range).clamp(-1.0, 1.0),
            None => 0.0,
        };
        let last = &mut self.bends[channel as usize];
        if (amount - *last).abs() * range > 0.01 || (amount == 0.0 && *last != 0.0) {
            *last = amount;
            self.bend_age = 0;
            emit(Event::Bend { channel, amount });
        }
    }

    /// Returns whether a note was held.
    fn release(&mut self, emit: &mut impl FnMut(Event)) -> bool {
        let Some(held) = self.active.take() else { return false };
        let (channel, note) = held.sent;
        emit(Event::Off { channel, note });
        true
    }

    fn start(&mut self, played: u8, level: f32, s: &MidiSettings, emit: &mut impl FnMut(Event)) {
        let wait = if self.release(emit) { (GAP_S * self.sample_rate) as usize } else { 0 };
        // Square root: usable velocities at ordinary playing levels.
        let follows = level.clamp(0.0, 1.0).sqrt();
        let velocity = FIXED_VELOCITY + (follows - FIXED_VELOCITY) * s.velocity;
        self.upcoming = Some((played, velocity.clamp(SMALLEST_VELOCITY, 1.0), wait));
        self.candidate = None;
        self.jumped = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPLIT: MidiSettings = MidiSettings {
        low: Zone { channel: 0, octave: 1 },
        split: Some((40, Zone { channel: 4, octave: -1 })),
        bend_range: None,
        velocity: 1.0,
    };

    /// Holds each pitch for a tenth of second, then stops.
    fn play(midi: &mut MidiConverter, pitches: &[f32], s: &MidiSettings) -> Vec<Event> {
        let mut events = Vec::new();
        for &pitch in pitches {
            for _ in 0..4_800 {
                midi.process(Some(pitch), false, 0.25, s, |e| events.push(e));
            }
        }
        events
    }

    fn stop(midi: &mut MidiConverter, s: &MidiSettings) -> Vec<Event> {
        let mut events = Vec::new();
        midi.process(None, false, 0.0, s, |e| events.push(e));
        events
    }

    #[test]
    fn each_part_of_the_neck_has_its_channel_and_octave() {
        let mut midi = MidiConverter::new(48_000.0);
        let events = play(&mut midi, &[39.0, 40.0], &SPLIT);
        assert_eq!(
            events,
            [
                Event::On { channel: 0, note: 51, velocity: 0.5 },
                Event::Off { channel: 0, note: 51 },
                Event::On { channel: 4, note: 28, velocity: 0.5 },
            ]
        );
        assert_eq!(stop(&mut midi, &SPLIT), [Event::Off { channel: 4, note: 28 }]);
    }

    #[test]
    fn a_slide_across_the_split_stays_on_its_channel() {
        let s = MidiSettings { bend_range: Some(12.0), ..SPLIT };
        let mut midi = MidiConverter::new(48_000.0);
        let mut events = Vec::new();
        for i in 0..48_000 {
            let pitch = 38.0 + 6.0 * i as f32 / 48_000.0;
            midi.process(Some(pitch), false, 0.25, &s, |e| events.push(e));
        }
        let (bends, notes): (Vec<Event>, Vec<Event>) =
            events.iter().partition(|e| matches!(e, Event::Bend { .. }));
        assert!(matches!(notes[..], [Event::On { channel: 0, note: 50, .. }]), "{notes:?}");
        assert!(bends.iter().all(|e| matches!(e, Event::Bend { channel: 0, .. })));
        let Some(Event::Bend { amount, .. }) = events.last() else { panic!("no bend") };
        assert!((amount - 0.5).abs() < 0.01, "{amount}");

        // The next note of that channel must not keep the bend.
        stop(&mut midi, &s);
        let events = play(&mut midi, &[45.0, 38.0], &s);
        assert!(matches!(events[0], Event::On { channel: 4, .. }), "{events:?}");
        assert_eq!(events[2], Event::Bend { channel: 0, amount: 0.0 });
        assert!(matches!(events[3], Event::On { channel: 0, note: 50, .. }), "{events:?}");
    }

    #[test]
    fn changing_the_channel_under_a_note_does_not_leave_it_stuck() {
        let mut midi = MidiConverter::new(48_000.0);
        play(&mut midi, &[45.0], &SPLIT);
        let whole = MidiSettings { split: None, ..SPLIT };
        let events = play(&mut midi, &[45.0], &whole);
        assert_eq!(events[0], Event::Off { channel: 4, note: 33 });
        assert!(matches!(events[1], Event::On { channel: 0, note: 57, .. }));
    }

    #[test]
    fn velocity_can_ignore_the_playing() {
        let s = MidiSettings { velocity: 0.0, ..SPLIT };
        let events = play(&mut MidiConverter::new(48_000.0), &[39.0], &s);
        assert_eq!(events, [Event::On { channel: 0, note: 51, velocity: FIXED_VELOCITY }]);
    }
}

//! Musical scales, to snap the played notes to.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scale {
    Chromatic,
    Major,
    Minor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    Dorian,
    Phrygian,
    HarmonicMinor,
}

/// The held note is kept until another one is closer by this much. Otherwise a
/// note played halfway between two notes of the scale would jump between them.
const STICKINESS: f32 = 0.3;

impl Scale {
    fn degrees(self) -> &'static [i32] {
        match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
        }
    }

    /// Note of the scale closest to `pitch`, in MIDI notes. `key` is the root,
    /// 0 for C; `held` the note being played, if any.
    pub fn snap(self, key: i32, pitch: f32, held: Option<f32>) -> f32 {
        let distance = |note: f32| (pitch - note).abs();
        let center = pitch.round() as i32;
        // No scale here has a gap wider than 3 semitones.
        let nearest = (center - 3..=center + 3)
            .filter(|note| self.contains(key, *note))
            .map(|note| note as f32)
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
            .unwrap_or(center as f32);
        held.filter(|&held| {
            held == held.round()
                && self.contains(key, held as i32)
                && distance(held) < distance(nearest) + STICKINESS
        })
        .unwrap_or(nearest)
    }

    fn contains(self, key: i32, note: i32) -> bool {
        self.degrees().contains(&(note - key).rem_euclid(12))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Scale; 9] = [
        Scale::Chromatic,
        Scale::Major,
        Scale::Minor,
        Scale::MajorPentatonic,
        Scale::MinorPentatonic,
        Scale::Blues,
        Scale::Dorian,
        Scale::Phrygian,
        Scale::HarmonicMinor,
    ];

    #[test]
    fn every_note_lands_on_the_scale() {
        for scale in ALL {
            for key in 0..12 {
                for note in 20..70 {
                    let snapped = scale.snap(key, note as f32 + 0.2, None);
                    assert!(scale.contains(key, snapped as i32), "{scale:?} {key} {note}");
                    if scale.contains(key, note) {
                        assert_eq!(snapped, note as f32);
                    }
                }
            }
        }
    }

    #[test]
    fn a_note_between_two_others_does_not_flicker() {
        // C# in C major, slightly shaky.
        let mut held = None;
        let mut heard = Vec::new();
        for pitch in [37.02, 36.95, 37.08, 36.9, 37.1] {
            let note = Scale::Major.snap(0, pitch, held);
            held = Some(note);
            heard.push(note);
        }
        assert!(heard.iter().all(|note| *note == heard[0]), "{heard:?}");
        // The next note of the scale is still reached.
        assert_eq!(Scale::Major.snap(0, 40.0, held), 40.0);
        assert_eq!(Scale::Chromatic.snap(0, 34.0, Some(33.0)), 34.0);
    }
}

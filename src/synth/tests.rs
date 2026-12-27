//! Plays synthetic strings through the whole synth, tracker included.

use nih_plug::prelude::Enum;

use super::*;
use crate::midi::{Event, MidiConverter, MidiSettings, Zone};
use crate::modulation::DESTINATION_COUNT;

const SR: f32 = 48_000.0;
const TARGET_DB: f32 = -17.0;

/// Rough plucked string: decaying harmonics, brighter at the attack.
fn pluck(freq: f32, seconds: f32, sr: f32) -> Vec<f32> {
    (0..(seconds * sr) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let sum: f32 = (1..=8)
                .map(|h| {
                    let h = h as f32;
                    let phase = std::f32::consts::TAU * (freq * h * t).fract();
                    phase.sin() / h * (-t * (1.0 + h)).exp()
                })
                .sum();
            0.3 * sum
        })
        .collect()
}

#[test]
fn presets_have_matched_loudness() {
    for preset in crate::presets::PRESETS {
        // Average over the open strings, long enough for slow beatings.
        let mut synth = BassSynth::new(SR);
        let mut energy = 0.0;
        let mut peak = 0.0f32;
        let mut count = 0;
        let strings = [30.87, 41.2, 55.0, 73.42, 98.0];
        for freq in strings.into_iter().cycle().take(60) {
            for x in pluck(freq, 0.5, SR) {
                for y in synth.process(x, &preset.settings) {
                    let y = y * preset.synth_level;
                    assert!(y.is_finite());
                    energy += y * y;
                    peak = peak.max(y.abs());
                    count += 1;
                }
            }
        }
        let rms_db = 10.0 * (energy / count as f32).log10();
        println!("{}: {rms_db:.1} dB rms, peak {peak:.2}", preset.name);
        // A short sound is as loud as a long one with less energy.
        let adsr = preset.settings.adsr;
        let short = adsr.amp && adsr.sustain == 0.0;
        let target = if short { TARGET_DB - 4.0 } else { TARGET_DB };
        assert!((rms_db - target).abs() < 0.5, "{} at {rms_db:.1} dB", preset.name);
    }
}

fn midi(freq: f32) -> f32 {
    69.0 + 12.0 * (freq / 440.0).log2()
}

#[test]
fn locks_on_open_strings_quickly_and_in_tune() {
    for sr in [44_100.0, 48_000.0, 96_000.0] {
        for freq in [30.87, 41.2, 55.0, 73.42, 98.0, 196.0, 392.0] {
            let mut synth = BassSynth::new(sr);
            let mut locked_at = None;
            let mut worst = 0.0f32;
            let settings = Settings { glide_s: 0.0, ..Default::default() };
            for (i, x) in pluck(freq, 0.5, sr).into_iter().enumerate() {
                let out = synth.process(x, &settings);
                assert!(out.iter().all(|y| y.is_finite() && y.abs() <= 1.0));
                if let Some(note) = synth.playing_note() {
                    locked_at.get_or_insert(i);
                    worst = worst.max((note - midi(freq)).abs());
                }
            }
            let ms = locked_at.expect("never locked") as f32 / sr * 1000.0;
            println!("{sr} Hz, {freq} Hz: {ms:.1} ms, worst {:.1} cents", worst * 100.0);
            assert!(ms < 80.0, "{freq} Hz locked after {ms} ms");
            assert!(worst < 0.5, "{freq} Hz off by {worst} semitones");
        }
    }
}

#[test]
fn follows_a_note_change_without_passing_through_silence() {
    let mut synth = BassSynth::new(SR);
    let settings = Settings { glide_s: 0.0, ..Default::default() };
    for freq in [41.2, 61.74, 82.41, 55.0] {
        for x in pluck(freq, 0.4, SR) {
            synth.process(x, &settings);
        }
        let note = synth.playing_note().expect("note lost");
        assert!((note - midi(freq)).abs() < 0.2, "{freq} Hz tracked as {note}");
    }
}

/// Every routing at full depth: the output must stay finite and bounded.
#[test]
fn survives_every_modulation_at_full_depth() {
    for source in [Source::Envelope, Source::Lfo1, Source::Lfo2, Source::Note, Source::Adsr] {
        for index in 1..DESTINATION_COUNT {
            let destination = Destination::from_index(index);
            for amount in [-1.0, 1.0] {
                let mut settings = Settings::DEFAULT;
                settings.osc_b.level = 1.0;
                settings.fm = 0.5;
                settings.drive = 1.0;
                settings.resonance = 1.0;
                settings.distortion.on = true;
                settings.compressor.on = true;
                settings.eq.on = true;
                settings.chorus.on = true;
                settings.reverb.on = true;
                settings.mods[0] = Slot::new(source, destination, amount);
                let mut synth = BassSynth::new(SR);
                for x in pluck(55.0, 0.2, SR) {
                    let out = synth.process(x, &settings);
                    assert!(
                        out.iter().all(|y| y.is_finite() && y.abs() <= 1.0),
                        "{source:?} > {destination:?}: {out:?}"
                    );
                }
            }
        }
    }
}

/// A modulation must be audible, i.e. really wired to the engine.
#[test]
fn every_destination_changes_the_sound() {
    let render = |slot| {
        let mut settings = Settings::DEFAULT;
        // Not at their limits, so that they can move both ways.
        settings.osc_a.level = 0.5;
        settings.osc_b.level = 0.5;
        settings.osc_b.unison = 3;
        settings.fm = 0.3;
        settings.distortion.on = true;
        settings.compressor.on = true;
        settings.eq.on = true;
        settings.chorus.on = true;
        settings.reverb.on = true;
        // Makes both LFO rates audible.
        settings.mods[1] = Slot::new(Source::Lfo1, Destination::Cutoff, 0.3);
        settings.mods[2] = Slot::new(Source::Lfo2, Destination::Cutoff, 0.3);
        settings.mods[0] = slot;
        let mut synth = BassSynth::new(SR);
        pluck(55.0, 0.5, SR).into_iter().map(|x| synth.process(x, &settings)[0]).collect::<Vec<_>>()
    };
    let reference = render(Slot::EMPTY);
    for index in 1..DESTINATION_COUNT {
        let destination = Destination::from_index(index);
        let changed = render(Slot::new(Source::Envelope, destination, 0.5));
        let difference: f32 = reference.iter().zip(&changed).map(|(a, b)| (a - b).abs()).sum();
        assert!(difference > 1.0, "{destination:?} has no effect");
    }
}

#[test]
fn silence_and_nan_produce_silence() {
    let mut synth = BassSynth::new(SR);
    for i in 0..48_000 {
        let x = if i == 100 { f32::NAN } else { 0.0 };
        assert_eq!(synth.process(x, &Settings::default()), [0.0; 2]);
    }
}

#[test]
fn goes_silent_after_the_note() {
    let mut synth = BassSynth::new(SR);
    for x in pluck(55.0, 0.5, SR) {
        synth.process(x, &Settings::default());
    }
    let tail: Vec<f32> = (0..48_000).map(|_| synth.process(0.0, &Settings::default())[0]).collect();
    assert!(tail[47_000..].iter().all(|x| x.abs() < 1e-4));
    assert!(synth.playing_note().is_none());
}

fn midi_settings(bends: bool) -> MidiSettings {
    MidiSettings {
        low: Zone { channel: 0, octave: 0 },
        split: None,
        bend_range: bends.then_some(2.0),
        velocity: 1.0,
    }
}

/// Plays `notes` one after the other, then silence; returns the events.
fn to_midi(signal: &[f32], bends: bool) -> Vec<Event> {
    let mut synth = BassSynth::new(SR);
    let mut midi = MidiConverter::new(SR);
    let mut events = Vec::new();
    for &x in signal.iter().chain(&[0.0; 48_000]) {
        synth.process(x, &Settings::DEFAULT);
        midi.process(synth.playing_note(), synth.repeated(), synth.level(), &midi_settings(bends), |e| events.push(e));
    }
    events
}

fn started(events: &[Event]) -> Vec<u8> {
    events
        .iter()
        .filter_map(|e| if let Event::On { note, .. } = e { Some(*note) } else { None })
        .collect()
}

#[test]
fn midi_plays_each_note_once_including_repeats() {
    // Low B, E, E again, A, A again, D.
    let signal: Vec<f32> = [30.87, 41.2, 41.2, 55.0, 55.0, 73.42]
        .into_iter()
        .flat_map(|f| pluck(f, 0.5, SR))
        .collect();
    for bends in [false, true] {
        let events = to_midi(&signal, bends);
        assert_eq!(started(&events), [23, 28, 28, 33, 33, 38], "bends: {bends}");

        let mut held = None;
        for event in events {
            match event {
                Event::On { note, velocity, .. } => {
                    assert!(held.replace(note).is_none(), "overlapping notes");
                    assert!((0.1..=1.0).contains(&velocity));
                }
                Event::Off { note, .. } => assert_eq!(held.take(), Some(note)),
                Event::Bend { .. } => {}
            }
        }
        assert!(held.is_none(), "stuck note");
    }
}

#[test]
fn midi_bend_follows_a_slide_without_new_note() {
    // A1 bent up by one and a half semitone.
    let mut phase = 0.0f32;
    let signal: Vec<f32> = (0..48_000)
        .map(|i| {
            let up = ((i as f32 - 12_000.0) / 24_000.0).clamp(0.0, 1.0);
            phase = (phase + 55.0 * (1.5 * up / 12.0).exp2() / SR).fract();
            0.3 * Shape::Sine.value(phase, 0.0)
        })
        .collect();
    let events = to_midi(&signal, true);
    assert_eq!(started(&events), [33]);
    let highest = events
        .iter()
        .filter_map(|e| if let Event::Bend { amount, .. } = e { Some(2.0 * amount) } else { None })
        .fold(0.0, f32::max);
    assert!((highest - 1.5).abs() < 0.1, "bent to {highest}");
}

/// Rounded notes heard one after the other; `None` is silence.
fn heard(signal: &[f32]) -> Vec<Option<i32>> {
    let mut synth = BassSynth::new(SR);
    let mut heard = vec![None];
    for &x in signal {
        synth.process(x, &Settings::DEFAULT);
        let note = synth.playing_note().map(|n| n.round() as i32);
        if heard.last() != Some(&note) {
            heard.push(note);
        }
    }
    heard
}

fn hum(i: usize) -> f32 {
    0.004 * Shape::Sine.value((i as f32 * 60.0 / SR).fract(), 0.0)
}

#[test]
fn hum_does_not_shake_the_end_of_a_note() {
    let signal: Vec<f32> =
        pluck(41.2, 2.2, SR).iter().enumerate().map(|(i, x)| x + hum(i)).collect();
    // It may end early, but on the right pitch.
    let notes: Vec<i32> = heard(&signal).into_iter().flatten().collect();
    assert_eq!(notes, [28]);
}

#[test]
fn hum_is_not_a_note_after_a_muted_string() {
    let signal: Vec<f32> = pluck(41.2, 1.5, SR)
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let muted = (i as f32 / SR - 0.6).max(0.0);
            x * (-muted / 0.03).exp() + hum(i)
        })
        .collect();
    assert_eq!(heard(&signal), [None, Some(28), None]);
}

#[test]
fn hears_a_new_note_over_a_ringing_string() {
    let mut signal = pluck(55.0, 1.0, SR);
    for (x, new) in signal[14_400..].iter_mut().zip(pluck(73.42, 0.7, SR)) {
        *x += new;
    }
    assert_eq!(heard(&signal), [None, Some(33), Some(38)]);
}

#[test]
fn high_harmonics_are_not_an_octave_low() {
    let signal: Vec<f32> = (0..24_000)
        .map(|i| 0.2 * Shape::Sine.value((i as f32 * 587.33 / SR).fract(), 0.0))
        .collect();
    assert_eq!(heard(&signal), [None, Some(74)]);
}

/// Runs the ADSR as a short pluck; returns its value and the output.
fn play_adsr(signal: &[f32], release_s: f32) -> Vec<(f32, f32)> {
    let mut settings = Settings::DEFAULT;
    settings.adsr =
        AdsrSettings { attack_s: 0.002, decay_s: 0.1, sustain: 0.0, release_s, amp: true };
    let mut synth = BassSynth::new(SR);
    signal
        .iter()
        .map(|&x| {
            let out = synth.process(x, &settings)[0];
            (synth.sources()[Source::Adsr as usize], out)
        })
        .collect()
}

fn starts(run: &[(f32, f32)]) -> usize {
    run.windows(2).filter(|w| w[0].0 < 0.9 && w[1].0 >= 0.9).count()
}

#[test]
fn adsr_starts_once_per_note_including_repeats() {
    for freq in [30.87, 41.2, 55.0, 73.42, 98.0, 196.0] {
        assert_eq!(starts(&play_adsr(&pluck(freq, 1.0, SR), 0.05)), 1, "{freq} Hz held");
        let repeated: Vec<f32> = (0..4).flat_map(|_| pluck(freq, 0.4, SR)).collect();
        assert_eq!(starts(&play_adsr(&repeated, 0.05)), 4, "{freq} Hz repeated");
    }
    // Large leaps both ways must not fire on the old note first.
    let leaps: Vec<f32> =
        [196.0, 30.87, 98.0, 41.2, 196.0].iter().flat_map(|&f| pluck(f, 0.4, SR)).collect();
    assert_eq!(starts(&play_adsr(&leaps, 0.05)), 5);
}

#[test]
fn adsr_shapes_the_volume_whatever_the_string_does() {
    // Short although the string rings.
    let run = play_adsr(&pluck(55.0, 0.6, SR), 0.05);
    let peak = run.iter().map(|y| y.1.abs()).fold(0.0, f32::max);
    assert!(peak > 0.1);
    assert!(run[24_000..].iter().all(|y| y.1.abs() < 0.001));

    // Still ringing 0.2 s after the string is muted, then silent.
    let mut signal = pluck(55.0, 0.08, SR);
    signal.resize(96_000, 0.0);
    let mut settings = Settings::DEFAULT;
    settings.adsr = AdsrSettings {
        attack_s: 0.002,
        decay_s: 0.1,
        sustain: 1.0,
        release_s: 1.0,
        amp: true,
    };
    let mut synth = BassSynth::new(SR);
    let out: Vec<f32> = signal.iter().map(|&x| synth.process(x, &settings)[0]).collect();
    assert!(out[14_000..18_000].iter().any(|y| y.abs() > 0.03));
    assert!(out[95_000..].iter().all(|y| y.abs() < 0.001));
}

/// Same string again, but softer and softer.
#[test]
fn midi_hears_softer_repeats() {
    let signal: Vec<f32> = [1.0, 0.6, 0.4, 0.25]
        .iter()
        .flat_map(|gain| pluck(41.2, 0.5, SR).into_iter().map(move |x| x * gain))
        .collect();
    assert_eq!(started(&to_midi(&signal, false)), [28; 4]);
}

#[test]
fn a_swelling_string_is_a_single_note() {
    for (rate, depth, attack) in
        [(2.3, 0.35, 0.002), (4.0, 0.2, 0.002), (0.0, 0.0, 0.03), (0.0, 0.0, 0.08)]
    {
        let signal: Vec<f32> = (0..72_000)
            .map(|i| {
                let t = i as f32 / SR;
                let swell = 1.0 - depth + depth * Shape::Sine.value((rate * t + 0.25).fract(), 0.0);
                let x = Shape::Saw.value((55.0 * t).fract(), 0.0);
                0.2 * x * swell * (t / attack).min(1.0) * (-0.5 * t).exp()
            })
            .collect();
        assert_eq!(started(&to_midi(&signal, false)), [33], "{rate} Hz, {attack} s");
        assert_eq!(starts(&play_adsr(&signal, 0.05)), 1, "{rate} Hz, {attack} s");
    }
}

#[test]
fn midi_reset_releases_the_held_note() {
    let mut midi = MidiConverter::new(SR);
    let mut events = Vec::new();
    for _ in 0..4_800 {
        midi.process(Some(33.0), false, 0.5, &midi_settings(false), |e| events.push(e));
    }
    midi.reset(44_100.0);
    midi.process(None, false, 0.0, &midi_settings(false), |e| events.push(e));
    assert_eq!(started(&events), [33]);
    assert_eq!(events.last(), Some(&Event::Off { channel: 0, note: 33 }));
}

#[test]
fn midi_notes_start_with_their_own_bend() {
    let mut midi = MidiConverter::new(SR);
    let mut events = Vec::new();
    for pitch in [33.4, 40.0] {
        for _ in 0..4_800 {
            midi.process(Some(pitch), false, 0.5, &midi_settings(true), |e| events.push(e));
        }
    }
    let second = events.iter().rposition(|e| matches!(e, Event::On { note: 40, .. })).unwrap();
    assert_eq!(events[second - 1], Event::Bend { channel: 0, amount: 0.0 });
    assert_eq!(events[second - 2], Event::Off { channel: 0, note: 33 });
}

/// A note left to die for several seconds, over hum, hiss, an uneven
/// vibration and two other strings ringing in sympathy.
#[test]
fn a_dying_note_does_not_start_again() {
    for freq in [30.87, 41.2, 55.0, 73.42, 98.0] {
        for gain in [0.1, 0.4] {
            let mut noise = crate::modulation::Noise::new(7);
            let sine = |f: f32, i: usize| {
                Shape::Sine.value((f as f64 * i as f64 / SR as f64).fract() as f32, 0.0)
            };
            let signal: Vec<f32> = (0..6 * 48_000)
                .map(|i| {
                    let t = i as f32 / SR;
                    let uneven = 0.8 + 0.2 * sine(0.9, i + 13_000);
                    let string: f32 = (1..=7)
                        .map(|h| {
                            let h = h as f32;
                            sine(freq * h, i) / h * (-t * 0.4 * (1.0 + h)).exp()
                        })
                        .sum();
                    let others = 0.015 * (sine(55.0, i) + sine(73.42, i));
                    gain * (string * uneven + others)
                        + 0.001 * sine(60.0, i)
                        + 0.0005 * noise.next()
                })
                .collect();
            assert_eq!(started(&to_midi(&signal, false)).len(), 1, "{freq} Hz, gain {gain}");
            assert_eq!(starts(&play_adsr(&signal, 0.05)), 1, "{freq} Hz, gain {gain}");
        }
    }
}

/// Requiring real plucks must not swallow quiet playing.
#[test]
fn hears_a_soft_note_after_a_loud_one() {
    for gain in [0.5, 0.25, 0.15] {
        let mut signal = pluck(41.2, 0.5, SR);
        for (i, x) in signal[21_600..].iter_mut().enumerate() {
            *x *= (-(i as f32) / 480.0).exp();
        }
        signal.extend(pluck(73.42, 0.4, SR).iter().map(|x| x * gain));
        assert_eq!(started(&to_midi(&signal, false)), [28, 38], "gain {gain}");
    }
}

/// Legato playing: the old string is muted 60 ms after the new one is
/// plucked. The blur between them must not start other notes.
#[test]
fn overlapping_notes_do_not_add_others() {
    let hz = |note: u8| 440.0 * 2.0_f32.powf((note as f32 - 69.0) / 12.0);
    for (from, to) in [(28, 33), (33, 40), (40, 45)] {
        let (start, muted) = (12_000, 12_000 + 2_880);
        let mut signal = pluck(hz(from), 0.5, SR);
        for (i, x) in signal[muted..].iter_mut().enumerate() {
            *x *= (-(i as f32) / 576.0).exp();
        }
        for (x, new) in signal[start..].iter_mut().zip(pluck(hz(to), 0.5, SR)) {
            *x += new;
        }
        assert_eq!(started(&to_midi(&signal, false)), [from, to], "{from} to {to}");
    }
}

#[test]
fn tracking_modes_trade_speed_for_tolerance() {
    // Average time to find each open string, in seconds.
    let lock_time = |tracking| {
        let settings = Settings { tracking, ..Settings::DEFAULT };
        let strings = [30.87, 41.2, 55.0, 73.42, 98.0];
        let samples: usize = strings
            .iter()
            .map(|&freq| {
                let mut synth = BassSynth::new(SR);
                let found = pluck(freq, 0.5, SR).iter().position(|&x| {
                    synth.process(x, &settings);
                    synth.playing_note().is_some()
                });
                found.unwrap()
            })
            .sum();
        samples as f32 / strings.len() as f32 / SR
    };
    let [fast, normal, tolerant] =
        [Tracking::Fast, Tracking::Normal, Tracking::Tolerant].map(lock_time);
    assert!(fast < normal - 0.003, "{fast} {normal}");
    assert!(normal < tolerant && tolerant < normal + 0.01, "{normal} {tolerant}");
}

#[test]
fn every_tracking_mode_plays_separate_notes_once() {
    for tracking in [Tracking::Fast, Tracking::Normal, Tracking::Tolerant] {
        let mut synth = BassSynth::new(SR);
        let mut midi = MidiConverter::new(SR);
        let settings = Settings { tracking, ..Settings::DEFAULT };
        let mut events = Vec::new();
        for freq in [41.2, 55.0, 30.87, 98.0, 98.0, 73.42] {
            let mut note = pluck(freq, 0.4, SR);
            let muted = note.len() - 1_440;
            for (i, x) in note[muted..].iter_mut().enumerate() {
                *x *= (-(i as f32) / 288.0).exp();
            }
            for x in note {
                synth.process(x, &settings);
                let (note, repeated) = (synth.playing_note(), synth.repeated());
                midi.process(note, repeated, synth.level(), &midi_settings(false), |e| events.push(e));
            }
        }
        assert_eq!(started(&events), [28, 33, 23, 43, 43, 38], "{tracking:?}");
    }
}

#[test]
fn four_strings_reach_drop_d_but_nothing_lower() {
    let settings = Settings { strings: Strings::Four, ..Settings::DEFAULT };
    let lowest_heard = |freq: f32| {
        let mut synth = BassSynth::new(SR);
        pluck(freq, 0.5, SR)
            .into_iter()
            .filter_map(|x| {
                synth.process(x, &settings);
                synth.playing_note()
            })
            .reduce(f32::min)
    };
    for freq in [36.71, 41.2, 98.0] {
        let note = lowest_heard(freq).expect("not heard");
        assert!((note - midi(freq)).abs() < 0.5, "{freq} Hz heard as {note}");
    }
    // The low B only exists on basses with more strings.
    let low_b = lowest_heard(30.87);
    assert!(low_b.is_none_or(|note| note > 25.0), "{low_b:?}");
}

#[test]
fn a_scale_corrects_wrong_notes_but_plays_them_all() {
    // C, C#, D, in C major: the C# is played as a second C or D.
    let settings = Settings { scale: Scale::Major, key: 0, ..Settings::DEFAULT };
    for bends in [false, true] {
        let mut synth = BassSynth::new(SR);
        let mut converter = MidiConverter::new(SR);
        let mut events = Vec::new();
        for x in [65.41, 69.3, 73.42].into_iter().flat_map(|freq| pluck(freq, 0.4, SR)) {
            synth.process(x, &settings);
            let (note, repeated) = (synth.playing_note(), synth.repeated());
            converter.process(note, repeated, synth.level(), &midi_settings(bends), |e| events.push(e));
        }
        let notes = started(&events);
        assert!(notes == [36, 36, 38] || notes == [36, 38, 38], "bends {bends}: {notes:?}");
    }
}

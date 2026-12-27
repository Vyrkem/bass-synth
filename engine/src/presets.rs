//! Factory presets.
//!
//! A preset changes the sound only. Sensitivity, gate, repeat, tracking, strings and scale
//! depend on the bass and the player, and the dry level on the routing, so they are left alone.

use crate::dsp::{FilterMode, Shape};
use crate::effects::{ChorusSettings, DistortionMode, DistortionSettings};
use crate::modulation::{AdsrSettings, Destination as To, LfoShape, SLOT_COUNT, Slot, Source as From};
use crate::synth::{LfoSettings, OscSettings, Settings};

pub struct Preset {
    pub name: &'static str,
    /// `sensitivity`, `gate`, `repeat`, `tracking`, `strings`, `scale` and
    /// `key` are ignored.
    pub settings: Settings,
    /// Also compensates for the loudness differences between presets.
    pub synth_level: f32,
}

const INIT: Settings = Settings::DEFAULT;

const fn mods<const N: usize>(used: [Slot; N]) -> [Slot; SLOT_COUNT] {
    let mut slots = [Slot::EMPTY; SLOT_COUNT];
    let mut i = 0;
    while i < N {
        slots[i] = used[i];
        i += 1;
    }
    slots
}

const fn lfo(shape: LfoShape, rate_hz: f32, retrigger: bool) -> LfoSettings {
    LfoSettings { shape, rate_hz, retrigger }
}

/// Two detuned saws beating against each other, over a clean mono sub.
const REESE: Settings = Settings {
    osc_a: OscSettings { detune_cents: 24.0, width: 0.4, ..INIT.osc_a },
    osc_b: OscSettings {
        fine_cents: -9.0,
        unison: 2,
        detune_cents: 34.0,
        width: 0.7,
        level: 0.7,
        ..INIT.osc_b
    },
    glide_s: 0.03,
    sub: 0.6,
    sub_octave: 0,
    sub_direct: true,
    drive: 0.25,
    cutoff_hz: 420.0,
    resonance: 0.15,
    env_amount: 0.25,
    lfos: [lfo(LfoShape::Sine, 0.25, false), lfo(LfoShape::Triangle, 0.11, false)],
    mods: mods([
        Slot::new(From::Lfo1, To::Cutoff, 0.12),
        Slot::new(From::Lfo2, To::DetuneA, 0.15),
    ]),
    dynamics: 0.4,
    ..INIT
};

pub const PRESETS: [Preset; 15] = [
    Preset { name: "Init", settings: INIT, synth_level: 0.7 },
    Preset {
        name: "Sub",
        settings: Settings {
            osc_a: OscSettings { shape: Shape::Sine, unison: 1, detune_cents: 0.0, ..INIT.osc_a },
            sub: 0.25,
            cutoff_hz: 300.0,
            resonance: 0.0,
            env_amount: 0.2,
            dynamics: 0.6,
            ..INIT
        },
        synth_level: 0.631,
    },
    Preset {
        name: "Acid",
        settings: Settings {
            osc_a: OscSettings { unison: 1, detune_cents: 0.0, ..INIT.osc_a },
            glide_s: 0.06,
            snap: true,
            sub: 0.0,
            drive: 0.2,
            cutoff_hz: 150.0,
            resonance: 0.85,
            env_amount: 0.75,
            ..INIT
        },
        synth_level: 0.617,
    },
    Preset {
        name: "Funk",
        settings: Settings {
            osc_a: OscSettings { shape: Shape::Square, detune_cents: 4.0, ..INIT.osc_a },
            glide_s: 0.0,
            sub: 0.3,
            cutoff_hz: 90.0,
            resonance: 0.6,
            env_amount: 0.9,
            dynamics: 0.9,
            ..INIT
        },
        synth_level: 0.513,
    },
    Preset {
        name: "Lead",
        settings: Settings {
            osc_a: OscSettings {
                octave: 1,
                unison: 5,
                detune_cents: 18.0,
                width: 0.6,
                ..INIT.osc_a
            },
            glide_s: 0.04,
            sub: 0.3,
            cutoff_hz: 900.0,
            resonance: 0.25,
            env_amount: 0.5,
            dynamics: 0.4,
            ..INIT
        },
        synth_level: 0.716,
    },
    Preset {
        name: "Reese",
        settings: REESE,
        synth_level: 0.437,
    },
    // Heavier: more copies, more drive, and a moving notch.
    Preset {
        name: "Neuro Reese",
        settings: Settings {
            osc_a: OscSettings { unison: 5, detune_cents: 38.0, width: 0.8, ..INIT.osc_a },
            osc_b: OscSettings {
                shape: Shape::Square,
                unison: 3,
                detune_cents: 26.0,
                width: 0.6,
                level: 0.5,
                ..INIT.osc_b
            },
            fm: 0.15,
            sub: 0.7,
            sub_octave: 0,
            sub_direct: true,
            drive: 0.65,
            filter_mode: FilterMode::Notch,
            cutoff_hz: 350.0,
            resonance: 0.05,
            env_amount: 0.3,
            lfos: [lfo(LfoShape::Triangle, 0.45, false), lfo(LfoShape::Sine, 0.17, false)],
            mods: mods([
                Slot::new(From::Lfo1, To::Cutoff, 0.35),
                Slot::new(From::Envelope, To::Fm, 0.3),
                Slot::new(From::Lfo2, To::DetuneB, 0.2),
            ]),
            dynamics: 0.3,
            ..INIT
        },
        synth_level: 0.376,
    },
    // The LFO speeds up when you dig in.
    Preset {
        name: "Wobble",
        settings: Settings {
            osc_a: OscSettings { unison: 3, detune_cents: 16.0, width: 0.4, ..INIT.osc_a },
            osc_b: OscSettings { shape: Shape::Square, level: 0.5, ..INIT.osc_b },
            sub: 0.6,
            sub_octave: 0,
            sub_direct: true,
            drive: 0.35,
            cutoff_hz: 350.0,
            resonance: 0.45,
            env_amount: 0.1,
            lfos: [lfo(LfoShape::Sine, 3.0, true), INIT.lfos[1]],
            mods: mods([
                Slot::new(From::Lfo1, To::Cutoff, 0.4),
                Slot::new(From::Envelope, To::Lfo1Rate, 0.4),
            ]),
            dynamics: 0.2,
            ..INIT
        },
        synth_level: 0.237,
    },
    // Playing harder adds FM, hence harmonics.
    Preset {
        name: "FM Growl",
        settings: Settings {
            osc_a: OscSettings { shape: Shape::Sine, unison: 1, ..INIT.osc_a },
            osc_b: OscSettings { shape: Shape::Sine, octave: 1, ..INIT.osc_b },
            fm: 0.25,
            sub: 0.3,
            sub_octave: 0,
            sub_direct: true,
            drive: 0.3,
            cutoff_hz: 1800.0,
            resonance: 0.2,
            env_amount: 0.3,
            lfos: [lfo(LfoShape::Sine, 5.0, true), INIT.lfos[1]],
            mods: mods([
                Slot::new(From::Envelope, To::Fm, 0.7),
                Slot::new(From::Lfo1, To::Fm, 0.12),
            ]),
            dynamics: 0.5,
            ..INIT
        },
        synth_level: 0.367,
    },
    // Slow swell: the filter opens long after the attack.
    Preset {
        name: "Swell Pad",
        settings: Settings {
            osc_a: OscSettings { unison: 7, detune_cents: 26.0, width: 1.0, ..INIT.osc_a },
            osc_b: OscSettings {
                shape: Shape::Triangle,
                octave: 1,
                unison: 3,
                width: 1.0,
                level: 0.5,
                ..INIT.osc_b
            },
            glide_s: 0.05,
            sub: 0.3,
            noise: 0.05,
            cutoff_hz: 180.0,
            resonance: 0.2,
            env_amount: 0.8,
            env_attack_s: 0.35,
            env_release_s: 0.8,
            mods: mods([Slot::new(From::Lfo2, To::Cutoff, 0.1)]),
            dynamics: 0.2,
            ..INIT
        },
        synth_level: 0.596,
    },
    // Growls more when you dig in, over an untouched low end.
    Preset {
        name: "Dirty Reese",
        settings: Settings {
            cutoff_hz: 700.0,
            distortion: DistortionSettings {
                on: true,
                mid: 0.35,
                high: 0.3,
                ..INIT.distortion
            },
            mods: mods([
                Slot::new(From::Lfo1, To::Cutoff, 0.15),
                Slot::new(From::Lfo2, To::DetuneA, 0.15),
                Slot::new(From::Envelope, To::DistortionMid, 0.4),
            ]),
            ..REESE
        },
        synth_level: 0.355,
    },
    Preset {
        name: "Wide Reese",
        settings: Settings {
            chorus: ChorusSettings { on: true, rate_hz: 0.35, depth: 0.7, mix: 0.7 },
            ..REESE
        },
        synth_level: 0.49,
    },
    // Folded mids swept by the LFO sound close to vowels.
    Preset {
        name: "Fold Talker",
        settings: Settings {
            cutoff_hz: 600.0,
            resonance: 0.4,
            distortion: DistortionSettings {
                on: true,
                mode: DistortionMode::Fold,
                mid: 0.35,
                high: 0.15,
                ..INIT.distortion
            },
            chorus: ChorusSettings { on: true, mix: 0.3, ..INIT.chorus },
            lfos: [lfo(LfoShape::Triangle, 1.5, true), REESE.lfos[1]],
            mods: mods([
                Slot::new(From::Lfo1, To::DistortionMid, 0.2),
                Slot::new(From::Lfo1, To::Cutoff, 0.2),
            ]),
            ..REESE
        },
        synth_level: 0.412,
    },
    // Hollow and metallic: B on the third harmonic, FM only on the attack.
    // Short even when the string rings.
    Preset {
        name: "FM Stab",
        settings: Settings {
            osc_a: OscSettings {
                shape: Shape::Sine,
                unison: 2,
                detune_cents: 10.0,
                width: 0.5,
                ..INIT.osc_a
            },
            osc_b: OscSettings {
                shape: Shape::Sine,
                octave: 1,
                semitones: 7,
                ..INIT.osc_b
            },
            glide_s: 0.0,
            snap: true,
            fm: 0.1,
            sub: 0.6,
            sub_octave: 0,
            sub_direct: true,
            drive: 0.15,
            cutoff_hz: 900.0,
            resonance: 0.15,
            env_amount: 0.15,
            chorus: ChorusSettings { on: true, rate_hz: 0.5, depth: 0.4, mix: 0.35 },
            adsr: AdsrSettings {
                attack_s: 0.001,
                decay_s: 0.45,
                sustain: 0.0,
                release_s: 0.12,
                amp: true,
            },
            mods: mods([
                Slot::new(From::Adsr, To::Fm, 0.5),
                Slot::new(From::Adsr, To::Cutoff, 0.35),
                Slot::new(From::Envelope, To::Fm, 0.2),
            ]),
            dynamics: 0.3,
            ..INIT
        },
        synth_level: 0.851,
    },
    // House and UK garage organ: harmonics 1, 2 and 3 as drawbars, with a
    // knock of third harmonic and FM on the attack. Mono and tight.
    Preset {
        name: "Organ Bass",
        settings: Settings {
            osc_a: OscSettings {
                shape: Shape::Sine,
                octave: 1,
                unison: 1,
                level: 0.3,
                ..INIT.osc_a
            },
            osc_b: OscSettings {
                shape: Shape::Sine,
                octave: 1,
                semitones: 7,
                level: 0.06,
                ..INIT.osc_b
            },
            glide_s: 0.0,
            snap: true,
            fm: 0.12,
            sub: 0.95,
            sub_octave: -1,
            sub_direct: true,
            drive: 0.3,
            cutoff_hz: 700.0,
            resonance: 0.1,
            env_amount: 0.1,
            adsr: AdsrSettings {
                attack_s: 0.001,
                decay_s: 0.4,
                sustain: 0.3,
                release_s: 0.07,
                amp: true,
            },
            mods: mods([
                Slot::new(From::Adsr, To::LevelA, 0.4),
                Slot::new(From::Adsr, To::LevelB, 0.5),
                Slot::new(From::Adsr, To::Fm, 0.35),
                Slot::new(From::Adsr, To::Cutoff, 0.35),
            ]),
            dynamics: 0.3,
            ..INIT
        },
        synth_level: 0.617,
    },
];

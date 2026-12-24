//! Factory presets.
//!
//! A preset changes the sound only. Sensitivity and gate depend on the bass
//! and the player, and the dry level on the routing, so they are left alone.

use crate::dsp::Shape;
use crate::synth::Settings;

pub struct Preset {
    pub name: &'static str,
    /// `sensitivity` and `gate` are ignored.
    pub settings: Settings,
    /// Also compensates for the loudness differences between presets.
    pub synth_level: f32,
}

pub const PRESETS: [Preset; 5] = [
    Preset {
        name: "Init",
        settings: Settings::DEFAULT,
        synth_level: 0.7,
    },
    Preset {
        name: "Sub",
        settings: Settings {
            shape: Shape::Sine,
            detune_cents: 0.0,
            sub: 0.25,
            cutoff_hz: 300.0,
            resonance: 0.0,
            env_amount: 0.2,
            dynamics: 0.6,
            ..Settings::DEFAULT
        },
        synth_level: 0.56,
    },
    Preset {
        name: "Acid",
        settings: Settings {
            glide_s: 0.06,
            snap: true,
            detune_cents: 0.0,
            sub: 0.0,
            cutoff_hz: 150.0,
            resonance: 0.85,
            env_amount: 0.75,
            ..Settings::DEFAULT
        },
        synth_level: 0.6,
    },
    Preset {
        name: "Funk",
        settings: Settings {
            glide_s: 0.0,
            shape: Shape::Square,
            detune_cents: 4.0,
            sub: 0.3,
            cutoff_hz: 90.0,
            resonance: 0.6,
            env_amount: 0.9,
            dynamics: 0.9,
            ..Settings::DEFAULT
        },
        synth_level: 0.47,
    },
    Preset {
        name: "Lead",
        settings: Settings {
            glide_s: 0.04,
            octave: 1,
            detune_cents: 12.0,
            sub: 0.3,
            cutoff_hz: 900.0,
            resonance: 0.25,
            env_amount: 0.5,
            dynamics: 0.4,
            ..Settings::DEFAULT
        },
        synth_level: 0.67,
    },
];

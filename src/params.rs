//! Parameters exposed to the host, and state shared with the UI.

use std::sync::Arc;
use std::sync::atomic::AtomicI32;

use atomic_float::AtomicF32;
use nih_plug::prelude::*;
use nih_plug_egui::EguiState;

use crate::dsp::Shape;
use crate::presets::Preset;
use crate::synth::Settings;

#[derive(Enum, PartialEq, Eq, Debug, Clone, Copy)]
pub enum ShapeParam {
    #[id = "saw"]
    Saw,
    #[id = "square"]
    Square,
    #[id = "sine"]
    Sine,
}

impl From<ShapeParam> for Shape {
    fn from(value: ShapeParam) -> Self {
        match value {
            ShapeParam::Saw => Shape::Saw,
            ShapeParam::Square => Shape::Square,
            ShapeParam::Sine => Shape::Sine,
        }
    }
}

impl From<Shape> for ShapeParam {
    fn from(value: Shape) -> Self {
        match value {
            Shape::Saw => ShapeParam::Saw,
            Shape::Square => ShapeParam::Square,
            Shape::Sine => ShapeParam::Sine,
        }
    }
}

#[derive(Params)]
pub struct SynthParams {
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,

    #[id = "sens"]
    pub sensitivity: FloatParam,
    #[id = "gate"]
    pub gate: FloatParam,
    #[id = "glide"]
    pub glide: FloatParam,
    #[id = "snap"]
    pub snap: BoolParam,

    #[id = "shape"]
    pub shape: EnumParam<ShapeParam>,
    #[id = "octave"]
    pub octave: IntParam,
    #[id = "detune"]
    pub detune: FloatParam,
    #[id = "sub"]
    pub sub: FloatParam,

    #[id = "cutoff"]
    pub cutoff: FloatParam,
    #[id = "reso"]
    pub resonance: FloatParam,
    #[id = "envamt"]
    pub env_amount: FloatParam,

    #[id = "dyn"]
    pub dynamics: FloatParam,
    #[id = "synth"]
    pub synth_level: FloatParam,
    #[id = "dry"]
    pub dry_level: FloatParam,
}

fn percent(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" %")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

fn decibels(name: &str, default_gain: f32, min_db: f32, max_db: f32) -> FloatParam {
    FloatParam::new(
        name,
        default_gain,
        FloatRange::Skewed {
            min: util::db_to_gain(min_db),
            max: util::db_to_gain(max_db),
            factor: FloatRange::gain_skew_factor(min_db, max_db),
        },
    )
    .with_smoother(SmoothingStyle::Logarithmic(20.0))
    .with_unit(" dB")
    .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

impl Default for SynthParams {
    fn default() -> Self {
        let d = Settings::default();
        Self {
            editor_state: EguiState::from_size(460, 560),

            sensitivity: decibels("Sensitivity", d.sensitivity, -12.0, 30.0),
            gate: decibels("Gate", d.gate, -60.0, -10.0),
            glide: FloatParam::new(
                "Glide",
                d.glide_s * 1000.0,
                FloatRange::Skewed {
                    min: 0.0,
                    max: 500.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_unit(" ms")
            .with_step_size(0.1),
            snap: BoolParam::new("Snap to semitone", d.snap),

            shape: EnumParam::new("Shape", ShapeParam::Saw),
            octave: IntParam::new("Octave", d.octave, IntRange::Linear { min: -1, max: 2 }),
            detune: FloatParam::new(
                "Detune",
                d.detune_cents,
                FloatRange::Linear { min: 0.0, max: 50.0 },
            )
            .with_smoother(SmoothingStyle::Linear(20.0))
            .with_unit(" ct")
            .with_step_size(0.1),
            sub: percent("Sub", d.sub),

            cutoff: FloatParam::new(
                "Cutoff",
                d.cutoff_hz,
                FloatRange::Skewed {
                    min: 40.0,
                    max: 12_000.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(20.0))
            .with_value_to_string(formatters::v2s_f32_hz_then_khz(0))
            .with_string_to_value(formatters::s2v_f32_hz_then_khz()),
            resonance: percent("Resonance", d.resonance),
            env_amount: percent("Touch > filter", d.env_amount),

            dynamics: percent("Dynamics", d.dynamics),
            synth_level: percent("Synth level", 0.7),
            // Some dry signal hides the time the tracker needs to lock.
            dry_level: percent("Dry level", 0.3),
        }
    }
}

impl SynthParams {
    /// Applies a preset through the host, so that it can be undone, saved and
    /// automated like any manual change. UI thread only.
    pub fn load_preset(&self, setter: &ParamSetter, preset: &Preset) {
        fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, value);
            setter.end_set_parameter(param);
        }

        // Exhaustive on purpose: a new setting must be handled here to compile.
        let Settings {
            sensitivity: _,
            gate: _,
            glide_s,
            snap,
            shape,
            octave,
            detune_cents,
            sub,
            cutoff_hz,
            resonance,
            env_amount,
            dynamics,
        } = preset.settings;
        set(setter, &self.glide, glide_s * 1000.0);
        set(setter, &self.snap, snap);
        set(setter, &self.shape, shape.into());
        set(setter, &self.octave, octave);
        set(setter, &self.detune, detune_cents);
        set(setter, &self.sub, sub);
        set(setter, &self.cutoff, cutoff_hz);
        set(setter, &self.resonance, resonance);
        set(setter, &self.env_amount, env_amount);
        set(setter, &self.dynamics, dynamics);
        set(setter, &self.synth_level, preset.synth_level);
    }

    /// Advances the smoothers by one sample. Audio thread only.
    pub fn next_settings(&self) -> Settings {
        Settings {
            sensitivity: self.sensitivity.smoothed.next(),
            gate: self.gate.smoothed.next(),
            glide_s: self.glide.value() / 1000.0,
            snap: self.snap.value(),
            shape: self.shape.value().into(),
            octave: self.octave.value(),
            detune_cents: self.detune.smoothed.next(),
            sub: self.sub.smoothed.next(),
            cutoff_hz: self.cutoff.smoothed.next(),
            resonance: self.resonance.smoothed.next(),
            env_amount: self.env_amount.smoothed.next(),
            dynamics: self.dynamics.smoothed.next(),
        }
    }
}

/// Written by the audio thread, read by the UI.
/// `midi_note == i32::MIN` means "no note".
pub struct SynthStatus {
    pub midi_note: AtomicI32,
    pub level: AtomicF32,
}

impl Default for SynthStatus {
    fn default() -> Self {
        Self {
            midi_note: AtomicI32::new(i32::MIN),
            level: AtomicF32::new(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::PRESETS;

    /// The host would silently clamp a preset value outside of its range.
    #[test]
    fn presets_fit_in_the_parameter_ranges() {
        fn check(preset: &str, param: &FloatParam, value: f32) {
            let kept = param.preview_plain(param.preview_normalized(value));
            let name = param.name();
            assert!((kept - value).abs() <= 0.01 * value.abs() + 1e-3, "{preset}/{name}: {value} -> {kept}");
        }

        let p = SynthParams::default();
        for preset in &PRESETS {
            let s = preset.settings;
            check(preset.name, &p.glide, s.glide_s * 1000.0);
            check(preset.name, &p.detune, s.detune_cents);
            check(preset.name, &p.sub, s.sub);
            check(preset.name, &p.cutoff, s.cutoff_hz);
            check(preset.name, &p.resonance, s.resonance);
            check(preset.name, &p.env_amount, s.env_amount);
            check(preset.name, &p.dynamics, s.dynamics);
            check(preset.name, &p.synth_level, preset.synth_level);
            assert_eq!(p.octave.preview_plain(p.octave.preview_normalized(s.octave)), s.octave);
        }
    }
}

//! Parameters exposed to the host, and state shared with the UI.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, RwLock};

use atomic_float::AtomicF32;
use nih_plug::prelude::*;
use nih_plug_egui::EguiState;

use crate::dsp::{FilterMode, MAX_UNISON, Shape, Strings, Tracking};
use crate::effects::{
    ChorusSettings, CompressorSettings, DistortionMode, DistortionSettings, EqSettings,
    ReverbSettings,
};
use crate::midi::{MidiSettings, Zone};
use crate::modulation::{AdsrSettings, Destination, LfoShape, SLOT_COUNT, SOURCE_COUNT, Slot, Source};
use crate::presets::Preset;
use crate::synth::{BassSynth, LfoSettings, OscSettings, Settings};
use crate::user_presets::Values;

pub const EDITOR_SIZE: (u32, u32) = (980, 492);

// ─── Enums ─────────────────────────────────────────────────────────────────

/// Makes engine enums usable as parameters, without nih-plug in the engine.
/// The ids are saved in projects, and the positions in the presets of the
/// player: never change them, and add new variants at the end.
macro_rules! param_enum {
    ($type:ident { $($variant:ident = $id:literal, $name:literal;)* }) => {
        impl Enum for $type {
            fn variants() -> &'static [&'static str] {
                &[$($name),*]
            }
            fn ids() -> Option<&'static [&'static str]> {
                Some(&[$($id),*])
            }
            fn to_index(self) -> usize {
                self as usize
            }
            fn from_index(index: usize) -> Self {
                const ALL: &[$type] = &[$($type::$variant),*];
                ALL.get(index).copied().unwrap_or(ALL[0])
            }
        }
    };
}

param_enum!(Shape {
    Saw = "saw", "Saw";
    Square = "square", "Square";
    Triangle = "triangle", "Triangle";
    Sine = "sine", "Sine";
});

param_enum!(Tracking {
    Fast = "fast", "Fast";
    Normal = "normal", "Normal";
    Tolerant = "tolerant", "Tolerant";
});

param_enum!(Strings {
    Four = "4", "4";
    Five = "5", "5";
    Six = "6", "6";
});

param_enum!(FilterMode {
    Lowpass = "lp", "Low";
    Bandpass = "bp", "Band";
    Highpass = "hp", "High";
    Notch = "notch", "Notch";
});

param_enum!(DistortionMode {
    Soft = "soft", "Soft";
    Hard = "hard", "Hard";
    Fold = "fold", "Fold";
});

param_enum!(LfoShape {
    Sine = "sine", "Sine";
    Triangle = "triangle", "Triangle";
    Saw = "saw", "Saw";
    Square = "square", "Square";
    Random = "random", "Random";
});

param_enum!(Source {
    None = "none", "-";
    Envelope = "env", "Follower";
    Lfo1 = "lfo1", "LFO 1";
    Lfo2 = "lfo2", "LFO 2";
    Note = "note", "Note";
    Adsr = "adsr", "ADSR";
});

param_enum!(Destination {
    None = "none", "-";
    Pitch = "pitch", "Pitch";
    PitchB = "pitch-b", "B Pitch";
    LevelA = "level-a", "A Level";
    DetuneA = "detune-a", "A Detune";
    LevelB = "level-b", "B Level";
    DetuneB = "detune-b", "B Detune";
    Fm = "fm", "FM";
    Sub = "sub", "Sub";
    Noise = "noise", "Noise";
    Drive = "drive", "Drive";
    Cutoff = "cutoff", "Cutoff";
    Resonance = "reso", "Resonance";
    Lfo1Rate = "lfo1-rate", "LFO 1 Rate";
    Lfo2Rate = "lfo2-rate", "LFO 2 Rate";
    Volume = "volume", "Volume";
    DistortionMid = "dist-mid", "Dist Mid";
    DistortionHigh = "dist-high", "Dist High";
    ChorusMix = "chorus-mix", "Chorus Mix";
    ReverbMix = "reverb-mix", "Reverb Mix";
});

/// LFO rate: free, or locked to the tempo of the project.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sync {
    Free,
    Bars2,
    Bar,
    Half,
    Quarter,
    QuarterTriplet,
    Eighth,
    EighthTriplet,
    Sixteenth,
}

param_enum!(Sync {
    Free = "free", "Free";
    Bars2 = "2bar", "2 bars";
    Bar = "1bar", "1 bar";
    Half = "1-2", "1/2";
    Quarter = "1-4", "1/4";
    QuarterTriplet = "1-4t", "1/4 T";
    Eighth = "1-8", "1/8";
    EighthTriplet = "1-8t", "1/8 T";
    Sixteenth = "1-16", "1/16";
});

impl Sync {
    fn rate_hz(self, free_hz: f32, tempo: f32) -> f32 {
        let beats = match self {
            Sync::Free => return free_hz,
            Sync::Bars2 => 8.0,
            Sync::Bar => 4.0,
            Sync::Half => 2.0,
            Sync::Quarter => 1.0,
            Sync::QuarterTriplet => 2.0 / 3.0,
            Sync::Eighth => 0.5,
            Sync::EighthTriplet => 1.0 / 3.0,
            Sync::Sixteenth => 0.25,
        };
        tempo / 60.0 / beats
    }
}

// ─── Parameter constructors ────────────────────────────────────────────────

fn percent(name: impl Into<String>, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" %")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

fn cents(name: impl Into<String>, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" ct")
        .with_step_size(0.1)
}

/// `default_s` is in seconds, the parameter in milliseconds.
fn milliseconds(name: impl Into<String>, default_s: f32, max: f32) -> FloatParam {
    let factor = FloatRange::skew_factor(-2.0);
    FloatParam::new(name, default_s * 1000.0, FloatRange::Skewed { min: 0.0, max, factor })
        .with_unit(" ms")
        .with_step_size(0.1)
}

fn hertz(name: impl Into<String>, default: f32, min: f32, max: f32) -> FloatParam {
    let factor = FloatRange::skew_factor(-2.0);
    FloatParam::new(name, default, FloatRange::Skewed { min, max, factor })
        .with_smoother(SmoothingStyle::Logarithmic(20.0))
        .with_value_to_string(formatters::v2s_f32_hz_then_khz(0))
        .with_string_to_value(formatters::s2v_f32_hz_then_khz())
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

/// For values kept in decibels, unlike `decibels`.
fn gain_db(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" dB")
        .with_step_size(0.1)
}

fn skewed(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    let factor = FloatRange::skew_factor(-1.5);
    FloatParam::new(name, default, FloatRange::Skewed { min, max, factor })
        .with_smoother(SmoothingStyle::Logarithmic(20.0))
        .with_step_size(0.01)
}

fn seconds(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    skewed(name, default, min, max).with_unit(" s")
}

fn ratio(name: &str, default: f32) -> FloatParam {
    skewed(name, default, 1.0, 20.0)
        .with_value_to_string(formatters::v2s_compression_ratio(1))
        .with_string_to_value(formatters::s2v_compression_ratio())
}

fn quality(name: &str, default: f32) -> FloatParam {
    skewed(name, default, 0.3, 8.0)
}

// ─── Parameter groups ──────────────────────────────────────────────────────

#[derive(Params)]
pub struct OscParams {
    #[id = "shape"]
    pub shape: EnumParam<Shape>,
    #[id = "octave"]
    pub octave: IntParam,
    #[id = "semi"]
    pub semitones: IntParam,
    #[id = "fine"]
    pub fine: FloatParam,
    #[id = "unison"]
    pub unison: IntParam,
    #[id = "detune"]
    pub detune: FloatParam,
    #[id = "width"]
    pub width: FloatParam,
    #[id = "level"]
    pub level: FloatParam,
}

impl OscParams {
    fn new(osc: &str, d: &OscSettings) -> Self {
        let name = |param: &str| format!("{osc} {param}");
        Self {
            shape: EnumParam::new(name("Shape"), d.shape),
            octave: IntParam::new(name("Octave"), d.octave, IntRange::Linear { min: -2, max: 3 }),
            semitones: IntParam::new(
                name("Semitones"),
                d.semitones,
                IntRange::Linear { min: -12, max: 12 },
            ),
            fine: cents(name("Fine"), d.fine_cents, -50.0, 50.0),
            unison: IntParam::new(
                name("Unison"),
                d.unison as i32,
                IntRange::Linear { min: 1, max: MAX_UNISON as i32 },
            ),
            detune: cents(name("Detune"), d.detune_cents, 0.0, 50.0),
            width: percent(name("Width"), d.width),
            level: percent(name("Level"), d.level),
        }
    }

    fn next(&self, steps: u32) -> OscSettings {
        OscSettings {
            shape: self.shape.value(),
            octave: self.octave.value(),
            semitones: self.semitones.value(),
            fine_cents: self.fine.smoothed.next_step(steps),
            unison: self.unison.value() as usize,
            detune_cents: self.detune.smoothed.next_step(steps),
            width: self.width.smoothed.next_step(steps),
            level: self.level.smoothed.next_step(steps),
        }
    }

    fn load(&self, setter: &ParamSetter, osc: OscSettings) {
        let OscSettings {
            shape,
            octave,
            semitones,
            fine_cents,
            unison,
            detune_cents,
            width,
            level,
        } = osc;
        set(setter, &self.shape, shape);
        set(setter, &self.octave, octave);
        set(setter, &self.semitones, semitones);
        set(setter, &self.fine, fine_cents);
        set(setter, &self.unison, unison as i32);
        set(setter, &self.detune, detune_cents);
        set(setter, &self.width, width);
        set(setter, &self.level, level);
    }
}

#[derive(Params)]
pub struct AdsrParams {
    #[id = "adatk"]
    pub attack: FloatParam,
    #[id = "addec"]
    pub decay: FloatParam,
    #[id = "adsus"]
    pub sustain: FloatParam,
    #[id = "adrel"]
    pub release: FloatParam,
    #[id = "adamp"]
    pub amp: BoolParam,
}

impl AdsrParams {
    fn new(d: &AdsrSettings) -> Self {
        Self {
            attack: milliseconds("ADSR attack", d.attack_s, 2000.0),
            decay: milliseconds("ADSR decay", d.decay_s, 4000.0),
            sustain: percent("ADSR sustain", d.sustain),
            release: milliseconds("ADSR release", d.release_s, 4000.0),
            amp: BoolParam::new("ADSR to volume", d.amp),
        }
    }

    fn next(&self, steps: u32) -> AdsrSettings {
        AdsrSettings {
            attack_s: self.attack.value() / 1000.0,
            decay_s: self.decay.value() / 1000.0,
            sustain: self.sustain.smoothed.next_step(steps),
            release_s: self.release.value() / 1000.0,
            amp: self.amp.value(),
        }
    }

    fn load(&self, setter: &ParamSetter, adsr: AdsrSettings) {
        let AdsrSettings { attack_s, decay_s, sustain, release_s, amp } = adsr;
        set(setter, &self.attack, attack_s * 1000.0);
        set(setter, &self.decay, decay_s * 1000.0);
        set(setter, &self.sustain, sustain);
        set(setter, &self.release, release_s * 1000.0);
        set(setter, &self.amp, amp);
    }
}

#[derive(Params)]
pub struct LfoParams {
    #[id = "lshape"]
    pub shape: EnumParam<LfoShape>,
    #[id = "lrate"]
    pub rate: FloatParam,
    #[id = "lsync"]
    pub sync: EnumParam<Sync>,
    #[id = "lretrg"]
    pub retrigger: BoolParam,
}

impl LfoParams {
    fn new(number: usize, d: &LfoSettings) -> Self {
        let name = |param: &str| format!("LFO {number} {param}");
        let factor = FloatRange::skew_factor(-2.0);
        Self {
            shape: EnumParam::new(name("Shape"), d.shape),
            rate: FloatParam::new(
                name("Rate"),
                d.rate_hz,
                FloatRange::Skewed { min: 0.02, max: 20.0, factor },
            )
            .with_smoother(SmoothingStyle::Logarithmic(20.0))
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),
            sync: EnumParam::new(name("Sync"), Sync::Free),
            retrigger: BoolParam::new(name("Retrigger"), d.retrigger),
        }
    }

    fn next(&self, steps: u32, tempo: f32) -> LfoSettings {
        LfoSettings {
            shape: self.shape.value(),
            rate_hz: self.sync.value().rate_hz(self.rate.smoothed.next_step(steps), tempo),
            retrigger: self.retrigger.value(),
        }
    }

    fn load(&self, setter: &ParamSetter, lfo: LfoSettings) {
        let LfoSettings { shape, rate_hz, retrigger } = lfo;
        set(setter, &self.shape, shape);
        set(setter, &self.rate, rate_hz);
        set(setter, &self.sync, Sync::Free);
        set(setter, &self.retrigger, retrigger);
    }
}

#[derive(Params)]
pub struct SlotParams {
    #[id = "msrc"]
    pub source: EnumParam<Source>,
    #[id = "mdst"]
    pub destination: EnumParam<Destination>,
    #[id = "mamt"]
    pub amount: FloatParam,
}

impl SlotParams {
    fn new(number: usize, d: &Slot) -> Self {
        let name = |param: &str| format!("Mod {number} {param}");
        Self {
            source: EnumParam::new(name("Source"), d.source),
            destination: EnumParam::new(name("Destination"), d.destination),
            amount: FloatParam::new(
                name("Amount"),
                d.amount,
                FloatRange::Linear { min: -1.0, max: 1.0 },
            )
            .with_smoother(SmoothingStyle::Linear(20.0))
            .with_unit(" %")
            .with_value_to_string(formatters::v2s_f32_percentage(0))
            .with_string_to_value(formatters::s2v_f32_percentage()),
        }
    }

    /// Current value, without smoothing.
    pub fn slot(&self) -> Slot {
        Slot {
            source: self.source.value(),
            destination: self.destination.value(),
            amount: self.amount.value(),
        }
    }

    pub fn load(&self, setter: &ParamSetter, slot: Slot) {
        let Slot { source, destination, amount } = slot;
        set(setter, &self.source, source);
        set(setter, &self.destination, destination);
        set(setter, &self.amount, amount);
    }
}

#[derive(Params)]
pub struct DistortionParams {
    #[id = "diston"]
    pub on: BoolParam,
    #[id = "dmode"]
    pub mode: EnumParam<DistortionMode>,
    #[id = "dmid"]
    pub mid: FloatParam,
    #[id = "dhigh"]
    pub high: FloatParam,
    #[id = "dsplit"]
    pub low_split: FloatParam,
    #[id = "dsplt2"]
    pub high_split: FloatParam,
}

impl DistortionParams {
    fn new(d: &DistortionSettings) -> Self {
        Self {
            on: BoolParam::new("Distortion", d.on),
            mode: EnumParam::new("Distortion mode", d.mode),
            mid: percent("Distortion mid", d.mid),
            high: percent("Distortion high", d.high),
            // The ranges do not overlap: the mid band always exists.
            low_split: hertz("Distortion low split", d.low_split_hz, 60.0, 600.0),
            high_split: hertz("Distortion high split", d.high_split_hz, 800.0, 6000.0),
        }
    }

    fn next(&self, steps: u32) -> DistortionSettings {
        DistortionSettings {
            on: self.on.value(),
            mode: self.mode.value(),
            mid: self.mid.smoothed.next_step(steps),
            high: self.high.smoothed.next_step(steps),
            low_split_hz: self.low_split.smoothed.next_step(steps),
            high_split_hz: self.high_split.smoothed.next_step(steps),
        }
    }

    fn load(&self, setter: &ParamSetter, distortion: DistortionSettings) {
        let DistortionSettings { on, mode, mid, high, low_split_hz, high_split_hz } = distortion;
        set(setter, &self.on, on);
        set(setter, &self.mode, mode);
        set(setter, &self.mid, mid);
        set(setter, &self.high, high);
        set(setter, &self.low_split, low_split_hz);
        set(setter, &self.high_split, high_split_hz);
    }
}

#[derive(Params)]
pub struct CompressorParams {
    #[id = "cmpon"]
    pub on: BoolParam,
    #[id = "cmpthr"]
    pub threshold: FloatParam,
    #[id = "cmprat"]
    pub ratio: FloatParam,
    #[id = "cmpatk"]
    pub attack: FloatParam,
    #[id = "cmprel"]
    pub release: FloatParam,
    #[id = "cmpgn"]
    pub makeup: FloatParam,
}

impl CompressorParams {
    fn new(d: &CompressorSettings) -> Self {
        Self {
            on: BoolParam::new("Compressor", d.on),
            threshold: gain_db("Compressor threshold", d.threshold_db, -48.0, 0.0),
            ratio: ratio("Compressor ratio", d.ratio),
            attack: milliseconds("Compressor attack", d.attack_s, 100.0),
            release: milliseconds("Compressor release", d.release_s, 1000.0),
            makeup: gain_db("Compressor gain", d.makeup_db, 0.0, 24.0),
        }
    }

    fn next(&self, steps: u32) -> CompressorSettings {
        CompressorSettings {
            on: self.on.value(),
            threshold_db: self.threshold.smoothed.next_step(steps),
            ratio: self.ratio.smoothed.next_step(steps),
            attack_s: self.attack.value() / 1000.0,
            release_s: self.release.value() / 1000.0,
            makeup_db: self.makeup.smoothed.next_step(steps),
        }
    }

    /// As set now, for display.
    pub fn settings(&self) -> CompressorSettings {
        CompressorSettings {
            on: self.on.value(),
            threshold_db: self.threshold.value(),
            ratio: self.ratio.value(),
            attack_s: self.attack.value() / 1000.0,
            release_s: self.release.value() / 1000.0,
            makeup_db: self.makeup.value(),
        }
    }

    fn load(&self, setter: &ParamSetter, compressor: CompressorSettings) {
        let CompressorSettings { on, threshold_db, ratio, attack_s, release_s, makeup_db } = compressor;
        set(setter, &self.on, on);
        set(setter, &self.threshold, threshold_db);
        set(setter, &self.ratio, ratio);
        set(setter, &self.attack, attack_s * 1000.0);
        set(setter, &self.release, release_s * 1000.0);
        set(setter, &self.makeup, makeup_db);
    }
}

#[derive(Params)]
pub struct EqParams {
    #[id = "eqon"]
    pub on: BoolParam,
    #[id = "eqlhz"]
    pub low_freq: FloatParam,
    #[id = "eqldb"]
    pub low_gain: FloatParam,
    #[id = "eqmhz"]
    pub mid_freq: FloatParam,
    #[id = "eqmdb"]
    pub mid_gain: FloatParam,
    #[id = "eqmq"]
    pub mid_q: FloatParam,
    #[id = "eqhhz"]
    pub high_freq: FloatParam,
    #[id = "eqhdb"]
    pub high_gain: FloatParam,
}

impl EqParams {
    fn new(d: &EqSettings) -> Self {
        Self {
            on: BoolParam::new("EQ", d.on),
            low_freq: hertz("EQ low frequency", d.low_hz, 40.0, 400.0),
            low_gain: gain_db("EQ low gain", d.low_db, -15.0, 15.0),
            mid_freq: hertz("EQ mid frequency", d.mid_hz, 150.0, 6000.0),
            mid_gain: gain_db("EQ mid gain", d.mid_db, -15.0, 15.0),
            mid_q: quality("EQ mid width", d.mid_q),
            high_freq: hertz("EQ high frequency", d.high_hz, 1500.0, 12_000.0),
            high_gain: gain_db("EQ high gain", d.high_db, -15.0, 15.0),
        }
    }

    fn next(&self, steps: u32) -> EqSettings {
        EqSettings {
            on: self.on.value(),
            low_hz: self.low_freq.smoothed.next_step(steps),
            low_db: self.low_gain.smoothed.next_step(steps),
            mid_hz: self.mid_freq.smoothed.next_step(steps),
            mid_db: self.mid_gain.smoothed.next_step(steps),
            mid_q: self.mid_q.smoothed.next_step(steps),
            high_hz: self.high_freq.smoothed.next_step(steps),
            high_db: self.high_gain.smoothed.next_step(steps),
        }
    }

    /// As set now, for display.
    pub fn settings(&self) -> EqSettings {
        EqSettings {
            on: self.on.value(),
            low_hz: self.low_freq.value(),
            low_db: self.low_gain.value(),
            mid_hz: self.mid_freq.value(),
            mid_db: self.mid_gain.value(),
            mid_q: self.mid_q.value(),
            high_hz: self.high_freq.value(),
            high_db: self.high_gain.value(),
        }
    }

    fn load(&self, setter: &ParamSetter, eq: EqSettings) {
        let EqSettings { on, low_hz, low_db, mid_hz, mid_db, mid_q, high_hz, high_db } = eq;
        set(setter, &self.on, on);
        set(setter, &self.low_freq, low_hz);
        set(setter, &self.low_gain, low_db);
        set(setter, &self.mid_freq, mid_hz);
        set(setter, &self.mid_gain, mid_db);
        set(setter, &self.mid_q, mid_q);
        set(setter, &self.high_freq, high_hz);
        set(setter, &self.high_gain, high_db);
    }
}

#[derive(Params)]
pub struct ChorusParams {
    #[id = "choon"]
    pub on: BoolParam,
    #[id = "chrate"]
    pub rate: FloatParam,
    #[id = "chdep"]
    pub depth: FloatParam,
    #[id = "chmix"]
    pub mix: FloatParam,
}

impl ChorusParams {
    fn new(d: &ChorusSettings) -> Self {
        let factor = FloatRange::skew_factor(-1.0);
        Self {
            on: BoolParam::new("Chorus", d.on),
            rate: FloatParam::new(
                "Chorus rate",
                d.rate_hz,
                FloatRange::Skewed { min: 0.05, max: 5.0, factor },
            )
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),
            depth: percent("Chorus depth", d.depth),
            mix: percent("Chorus mix", d.mix),
        }
    }

    fn next(&self, steps: u32) -> ChorusSettings {
        ChorusSettings {
            on: self.on.value(),
            rate_hz: self.rate.value(),
            depth: self.depth.smoothed.next_step(steps),
            mix: self.mix.smoothed.next_step(steps),
        }
    }

    fn load(&self, setter: &ParamSetter, chorus: ChorusSettings) {
        let ChorusSettings { on, rate_hz, depth, mix } = chorus;
        set(setter, &self.on, on);
        set(setter, &self.rate, rate_hz);
        set(setter, &self.depth, depth);
        set(setter, &self.mix, mix);
    }
}

#[derive(Params)]
pub struct ReverbParams {
    #[id = "revon"]
    pub on: BoolParam,
    #[id = "revdec"]
    pub decay: FloatParam,
    #[id = "revdmp"]
    pub damp: FloatParam,
    #[id = "revcut"]
    pub low_cut: FloatParam,
    #[id = "revmix"]
    pub mix: FloatParam,
}

impl ReverbParams {
    fn new(d: &ReverbSettings) -> Self {
        Self {
            on: BoolParam::new("Reverb", d.on),
            decay: seconds("Reverb decay", d.decay_s, 0.2, 10.0),
            damp: hertz("Reverb damping", d.damp_hz, 500.0, 16_000.0),
            low_cut: hertz("Reverb low cut", d.low_cut_hz, 20.0, 1000.0),
            mix: percent("Reverb mix", d.mix),
        }
    }

    fn next(&self, steps: u32) -> ReverbSettings {
        ReverbSettings {
            on: self.on.value(),
            decay_s: self.decay.smoothed.next_step(steps),
            damp_hz: self.damp.smoothed.next_step(steps),
            low_cut_hz: self.low_cut.smoothed.next_step(steps),
            mix: self.mix.smoothed.next_step(steps),
        }
    }

    fn load(&self, setter: &ParamSetter, reverb: ReverbSettings) {
        let ReverbSettings { on, decay_s, damp_hz, low_cut_hz, mix } = reverb;
        set(setter, &self.on, on);
        set(setter, &self.decay, decay_s);
        set(setter, &self.damp, damp_hz);
        set(setter, &self.low_cut, low_cut_hz);
        set(setter, &self.mix, mix);
    }
}

#[derive(Params)]
pub struct MidiParams {
    #[id = "midi"]
    pub on: BoolParam,
    /// Of the whole neck, or of its low part when it is split.
    #[id = "midch"]
    pub channel: IntParam,
    #[id = "midoct"]
    pub octave: IntParam,
    #[id = "midspl"]
    pub split: BoolParam,
    #[id = "midnot"]
    pub split_note: IntParam,
    #[id = "midch2"]
    pub high_channel: IntParam,
    #[id = "midoc2"]
    pub high_octave: IntParam,
    #[id = "midbnd"]
    pub bend: BoolParam,
    #[id = "midrng"]
    pub bend_range: IntParam,
    #[id = "midvel"]
    pub velocity: FloatParam,
}

impl Default for MidiParams {
    fn default() -> Self {
        let channel = |name: &str, default| {
            IntParam::new(name, default, IntRange::Linear { min: 1, max: 16 })
        };
        let octave =
            |name: &str| IntParam::new(name, 0, IntRange::Linear { min: -3, max: 4 });
        Self {
            on: BoolParam::new("MIDI out", false),
            channel: channel("MIDI channel", 1),
            octave: octave("MIDI octave"),
            split: BoolParam::new("MIDI split", false),
            split_note: IntParam::new(
                "MIDI split note",
                40,
                // From the low B of a 5-string to the last fret of a high C.
                IntRange::Linear { min: 24, max: 72 },
            )
            .with_value_to_string(formatters::v2s_i32_note_formatter())
            .with_string_to_value(formatters::s2v_i32_note_formatter()),
            high_channel: channel("MIDI high channel", 2),
            high_octave: octave("MIDI high octave"),
            bend: BoolParam::new("MIDI pitch bend", false),
            bend_range: IntParam::new(
                "MIDI bend range",
                2,
                IntRange::Linear { min: 1, max: 48 },
            )
            .with_unit(" st"),
            velocity: percent("MIDI velocity", 1.0),
        }
    }
}

impl MidiParams {
    pub fn settings(&self) -> MidiSettings {
        let zone = |channel: &IntParam, octave: &IntParam| Zone {
            channel: (channel.value() - 1) as u8,
            octave: octave.value(),
        };
        let high = zone(&self.high_channel, &self.high_octave);
        MidiSettings {
            low: zone(&self.channel, &self.octave),
            split: self.split.value().then(|| (self.split_note.value() as u8, high)),
            bend_range: self.bend.value().then(|| self.bend_range.value() as f32),
            velocity: self.velocity.value(),
        }
    }
}

// ─── All parameters ────────────────────────────────────────────────────────

#[derive(Params)]
pub struct SynthParams {
    // The window size is saved in projects: change the key along with
    // `EDITOR_SIZE`, or old projects open a window too small.
    #[persist = "editor-state-4"]
    pub editor_state: Arc<EguiState>,
    /// Name of the last preset loaded, for display.
    #[persist = "preset"]
    pub preset_name: RwLock<String>,

    #[id = "sens"]
    pub sensitivity: FloatParam,
    #[id = "gate"]
    pub gate: FloatParam,
    #[id = "repeat"]
    pub repeat: FloatParam,
    #[id = "track"]
    pub tracking: EnumParam<Tracking>,
    #[id = "string"]
    pub strings: EnumParam<Strings>,
    #[id = "glide"]
    pub glide: FloatParam,
    #[id = "snap"]
    pub snap: BoolParam,

    // No prefix for A: keeps the ids of the single-oscillator version.
    #[nested(group = "Oscillator A")]
    pub osc_a: OscParams,
    #[nested(id_prefix = "b", group = "Oscillator B")]
    pub osc_b: OscParams,
    #[id = "fm"]
    pub fm: FloatParam,
    #[id = "sub"]
    pub sub: FloatParam,
    #[id = "suboct"]
    pub sub_octave: IntParam,
    #[id = "subdir"]
    pub sub_direct: BoolParam,
    #[id = "noise"]
    pub noise: FloatParam,

    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "fmode"]
    pub filter_mode: EnumParam<FilterMode>,
    #[id = "cutoff"]
    pub cutoff: FloatParam,
    #[id = "reso"]
    pub resonance: FloatParam,
    #[id = "envamt"]
    pub env_amount: FloatParam,

    #[nested(group = "Distortion")]
    pub distortion: DistortionParams,
    #[nested(group = "Compressor")]
    pub compressor: CompressorParams,
    #[nested(group = "EQ")]
    pub eq: EqParams,
    #[nested(group = "Chorus")]
    pub chorus: ChorusParams,
    #[nested(group = "Reverb")]
    pub reverb: ReverbParams,

    #[id = "envatk"]
    pub env_attack: FloatParam,
    #[id = "envrel"]
    pub env_release: FloatParam,
    #[nested(group = "ADSR")]
    pub adsr: AdsrParams,
    #[nested(array, group = "LFO")]
    pub lfos: [LfoParams; 2],
    #[nested(array, group = "Modulation")]
    pub mods: [SlotParams; SLOT_COUNT],

    #[id = "dyn"]
    pub dynamics: FloatParam,
    #[id = "synth"]
    pub synth_level: FloatParam,
    #[id = "dry"]
    pub dry_level: FloatParam,

    #[nested(group = "MIDI")]
    pub midi: MidiParams,
}

impl Default for SynthParams {
    fn default() -> Self {
        let d = Settings::DEFAULT;
        Self {
            editor_state: EguiState::from_size(EDITOR_SIZE.0, EDITOR_SIZE.1),
            preset_name: RwLock::new("Init".to_string()),

            sensitivity: decibels("Sensitivity", d.sensitivity, -12.0, 30.0),
            gate: decibels("Gate", d.gate, -60.0, -10.0),
            repeat: percent("Repeat sensitivity", d.repeat),
            tracking: EnumParam::new("Tracking", d.tracking),
            strings: EnumParam::new("Strings", d.strings),
            glide: milliseconds("Glide", d.glide_s, 500.0),
            snap: BoolParam::new("Snap to semitone", d.snap),

            osc_a: OscParams::new("A", &d.osc_a),
            osc_b: OscParams::new("B", &d.osc_b),
            fm: percent("FM (B > A)", d.fm),
            sub: percent("Sub", d.sub),
            sub_octave: IntParam::new(
                "Sub octave",
                d.sub_octave,
                IntRange::Linear { min: -2, max: 0 },
            ),
            sub_direct: BoolParam::new("Sub direct", d.sub_direct),
            noise: percent("Noise", d.noise),

            drive: percent("Drive", d.drive),
            filter_mode: EnumParam::new("Filter mode", d.filter_mode),
            cutoff: hertz("Cutoff", d.cutoff_hz, 40.0, 12_000.0),
            resonance: percent("Resonance", d.resonance),
            env_amount: percent("Touch > filter", d.env_amount),

            distortion: DistortionParams::new(&d.distortion),
            compressor: CompressorParams::new(&d.compressor),
            eq: EqParams::new(&d.eq),
            chorus: ChorusParams::new(&d.chorus),
            reverb: ReverbParams::new(&d.reverb),

            env_attack: milliseconds("Follower attack", d.env_attack_s, 1000.0),
            env_release: milliseconds("Follower release", d.env_release_s, 3000.0),
            adsr: AdsrParams::new(&d.adsr),
            lfos: std::array::from_fn(|i| LfoParams::new(i + 1, &d.lfos[i])),
            mods: std::array::from_fn(|i| SlotParams::new(i + 1, &d.mods[i])),

            dynamics: percent("Dynamics", d.dynamics),
            synth_level: percent("Synth level", 0.7),
            // Some dry signal hides the time the tracker needs to lock.
            dry_level: percent("Dry level", 0.3),

            midi: MidiParams::default(),
        }
    }
}

/// Changes a parameter through the host, so that it can be undone, saved and
/// automated like any manual change. UI thread only.
fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}

/// Depend on the bass, the player or the routing: not part of a preset.
const NOT_IN_PRESETS: [&str; 16] = [
    "sens", "gate", "repeat", "track", "string", "dry", "midi", "midch", "midoct", "midspl", "midnot",
    "midch2", "midoc2", "midbnd", "midrng", "midvel",
];

impl SynthParams {
    fn sound_params(&self) -> impl Iterator<Item = (String, ParamPtr)> {
        self.param_map()
            .into_iter()
            .filter(|(id, _, _)| !NOT_IN_PRESETS.contains(&id.as_str()))
            .map(|(id, param, _)| (id, param))
    }

    /// The current sound, to save it as a preset.
    pub fn sound(&self) -> Values {
        self.sound_params()
            // SAFETY: the pointers come from `self`, which is still borrowed.
            .map(|(id, param)| (id, unsafe { param.unmodulated_plain_value() }))
            .collect()
    }

    /// Normalized value of each parameter of a saved sound. Those it does not
    /// know, being older than them, take their default value.
    fn normalized(&self, sound: &Values) -> Vec<(ParamPtr, f32)> {
        self.sound_params()
            .map(|(id, param)| {
                // SAFETY: as above.
                let value = unsafe {
                    match sound.get(&id).filter(|value| value.is_finite()) {
                        Some(&plain) => param.preview_normalized(plain),
                        None => param.default_normalized_value(),
                    }
                };
                (param, value.clamp(0.0, 1.0))
            })
            .collect()
    }

    /// UI thread only.
    pub fn load_sound(&self, setter: &ParamSetter, name: &str, sound: &Values) {
        for (param, value) in self.normalized(sound) {
            // SAFETY: as above, and each change is opened and closed.
            unsafe {
                setter.raw_context.raw_begin_set_parameter(param);
                setter.raw_context.raw_set_parameter_normalized(param, value);
                setter.raw_context.raw_end_set_parameter(param);
            }
        }
        self.set_preset_name(name);
    }

    pub fn set_preset_name(&self, name: &str) {
        if let Ok(mut current) = self.preset_name.write() {
            *current = name.to_string();
        }
    }

    pub fn load_preset(&self, setter: &ParamSetter, preset: &Preset) {
        // Exhaustive on purpose: a new setting must be handled here to compile.
        let Settings {
            sensitivity: _,
            gate: _,
            repeat: _,
            tracking: _,
            strings: _,
            glide_s,
            snap,
            osc_a,
            osc_b,
            fm,
            sub,
            sub_octave,
            sub_direct,
            noise,
            drive,
            filter_mode,
            cutoff_hz,
            resonance,
            env_amount,
            distortion,
            compressor,
            eq,
            chorus,
            reverb,
            env_attack_s,
            env_release_s,
            adsr,
            lfos,
            mods,
            dynamics,
        } = preset.settings;
        set(setter, &self.glide, glide_s * 1000.0);
        set(setter, &self.snap, snap);
        self.osc_a.load(setter, osc_a);
        self.osc_b.load(setter, osc_b);
        set(setter, &self.fm, fm);
        set(setter, &self.sub, sub);
        set(setter, &self.sub_octave, sub_octave);
        set(setter, &self.sub_direct, sub_direct);
        set(setter, &self.noise, noise);
        set(setter, &self.drive, drive);
        set(setter, &self.filter_mode, filter_mode);
        set(setter, &self.cutoff, cutoff_hz);
        set(setter, &self.resonance, resonance);
        set(setter, &self.env_amount, env_amount);
        self.distortion.load(setter, distortion);
        self.compressor.load(setter, compressor);
        self.eq.load(setter, eq);
        self.chorus.load(setter, chorus);
        self.reverb.load(setter, reverb);
        set(setter, &self.env_attack, env_attack_s * 1000.0);
        set(setter, &self.env_release, env_release_s * 1000.0);
        self.adsr.load(setter, adsr);
        for (params, lfo) in self.lfos.iter().zip(lfos) {
            params.load(setter, lfo);
        }
        for (params, slot) in self.mods.iter().zip(mods) {
            params.load(setter, slot);
        }
        set(setter, &self.dynamics, dynamics);
        set(setter, &self.synth_level, preset.synth_level);
        self.set_preset_name(preset.name);
    }

    /// Routes a source to a destination in the first free slot. Does nothing
    /// if they are already connected or if the matrix is full.
    pub fn connect(&self, setter: &ParamSetter, source: Source, destination: Destination) {
        let connected = self
            .mods
            .iter()
            .map(SlotParams::slot)
            .any(|slot| slot.source == source && slot.destination == destination);
        if connected {
            return;
        }
        let free = self.mods.iter().find(|params| {
            let slot = params.slot();
            slot.source == Source::None || slot.destination == Destination::None
        });
        if let Some(params) = free {
            params.load(setter, Slot::new(source, destination, 0.3));
        }
    }

    /// Advances the smoothers by `steps` samples. Audio thread only.
    pub fn next_settings(&self, steps: u32, tempo: f32) -> Settings {
        // Smoothers do not accept a step of zero.
        let steps = steps.max(1);
        Settings {
            sensitivity: self.sensitivity.smoothed.next_step(steps),
            gate: self.gate.smoothed.next_step(steps),
            repeat: self.repeat.value(),
            tracking: self.tracking.value(),
            strings: self.strings.value(),
            glide_s: self.glide.value() / 1000.0,
            snap: self.snap.value(),
            osc_a: self.osc_a.next(steps),
            osc_b: self.osc_b.next(steps),
            fm: self.fm.smoothed.next_step(steps),
            sub: self.sub.smoothed.next_step(steps),
            sub_octave: self.sub_octave.value(),
            sub_direct: self.sub_direct.value(),
            noise: self.noise.smoothed.next_step(steps),
            drive: self.drive.smoothed.next_step(steps),
            filter_mode: self.filter_mode.value(),
            cutoff_hz: self.cutoff.smoothed.next_step(steps),
            resonance: self.resonance.smoothed.next_step(steps),
            env_amount: self.env_amount.smoothed.next_step(steps),
            distortion: self.distortion.next(steps),
            compressor: self.compressor.next(steps),
            eq: self.eq.next(steps),
            chorus: self.chorus.next(steps),
            reverb: self.reverb.next(steps),
            env_attack_s: self.env_attack.value() / 1000.0,
            env_release_s: self.env_release.value() / 1000.0,
            adsr: self.adsr.next(steps),
            lfos: std::array::from_fn(|i| self.lfos[i].next(steps, tempo)),
            mods: std::array::from_fn(|i| Slot {
                amount: self.mods[i].amount.smoothed.next_step(steps),
                ..self.mods[i].slot()
            }),
            dynamics: self.dynamics.smoothed.next_step(steps),
        }
    }
}

// ─── Status ────────────────────────────────────────────────────────────────

/// Written by the audio thread once per block, read by the UI.
pub struct SynthStatus {
    /// `i32::MIN` means "no note".
    pub midi_note: AtomicI32,
    pub level: AtomicF32,
    pub cutoff_hz: AtomicF32,
    /// Gain of the compressor, 0 or negative.
    pub compression_db: AtomicF32,
    pub lfo_phases: [AtomicF32; 2],
    /// Indexed by `Source`.
    pub sources: [AtomicF32; SOURCE_COUNT],
}

impl Default for SynthStatus {
    fn default() -> Self {
        Self {
            midi_note: AtomicI32::new(i32::MIN),
            level: AtomicF32::new(0.0),
            cutoff_hz: AtomicF32::new(0.0),
            compression_db: AtomicF32::new(0.0),
            lfo_phases: Default::default(),
            sources: Default::default(),
        }
    }
}

impl SynthStatus {
    pub fn publish(&self, synth: &BassSynth) {
        let note = synth.playing_note().map_or(i32::MIN, |n| n.round() as i32);
        self.midi_note.store(note, Ordering::Relaxed);
        self.level.store(synth.level(), Ordering::Relaxed);
        self.cutoff_hz.store(synth.cutoff_hz(), Ordering::Relaxed);
        self.compression_db.store(synth.compression_db(), Ordering::Relaxed);
        for (shared, phase) in self.lfo_phases.iter().zip(synth.lfo_phases()) {
            shared.store(phase, Ordering::Relaxed);
        }
        for (shared, value) in self.sources.iter().zip(synth.sources()) {
            shared.store(*value, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modulation::DESTINATION_COUNT;
    use crate::presets::PRESETS;

    /// The host would silently clamp a preset value outside of its range.
    #[test]
    fn presets_fit_in_the_parameter_ranges() {
        fn check(preset: &str, param: &FloatParam, value: f32) {
            let kept = param.preview_plain(param.preview_normalized(value));
            let name = param.name();
            assert!(
                (kept - value).abs() <= 0.01 * value.abs() + 1e-3,
                "{preset}/{name}: {value} -> {kept}"
            );
        }
        fn check_int(preset: &str, param: &IntParam, value: i32) {
            let kept = param.preview_plain(param.preview_normalized(value));
            assert_eq!(kept, value, "{preset}/{}", param.name());
        }
        fn check_osc(preset: &str, p: &OscParams, s: &OscSettings) {
            check_int(preset, &p.octave, s.octave);
            check_int(preset, &p.semitones, s.semitones);
            check_int(preset, &p.unison, s.unison as i32);
            check(preset, &p.fine, s.fine_cents);
            check(preset, &p.detune, s.detune_cents);
            check(preset, &p.width, s.width);
            check(preset, &p.level, s.level);
        }

        let p = SynthParams::default();
        for Preset { name, settings: s, synth_level } in &PRESETS {
            check_osc(name, &p.osc_a, &s.osc_a);
            check_osc(name, &p.osc_b, &s.osc_b);
            check_int(name, &p.sub_octave, s.sub_octave);
            for (param, value) in [
                (&p.glide, s.glide_s * 1000.0),
                (&p.fm, s.fm),
                (&p.sub, s.sub),
                (&p.noise, s.noise),
                (&p.drive, s.drive),
                (&p.cutoff, s.cutoff_hz),
                (&p.resonance, s.resonance),
                (&p.env_amount, s.env_amount),
                (&p.distortion.mid, s.distortion.mid),
                (&p.distortion.high, s.distortion.high),
                (&p.distortion.low_split, s.distortion.low_split_hz),
                (&p.distortion.high_split, s.distortion.high_split_hz),
                (&p.compressor.threshold, s.compressor.threshold_db),
                (&p.compressor.ratio, s.compressor.ratio),
                (&p.compressor.attack, s.compressor.attack_s * 1000.0),
                (&p.compressor.release, s.compressor.release_s * 1000.0),
                (&p.compressor.makeup, s.compressor.makeup_db),
                (&p.eq.low_freq, s.eq.low_hz),
                (&p.eq.low_gain, s.eq.low_db),
                (&p.eq.mid_freq, s.eq.mid_hz),
                (&p.eq.mid_gain, s.eq.mid_db),
                (&p.eq.mid_q, s.eq.mid_q),
                (&p.eq.high_freq, s.eq.high_hz),
                (&p.eq.high_gain, s.eq.high_db),
                (&p.reverb.decay, s.reverb.decay_s),
                (&p.reverb.damp, s.reverb.damp_hz),
                (&p.reverb.low_cut, s.reverb.low_cut_hz),
                (&p.reverb.mix, s.reverb.mix),
                (&p.chorus.rate, s.chorus.rate_hz),
                (&p.chorus.depth, s.chorus.depth),
                (&p.chorus.mix, s.chorus.mix),
                (&p.env_attack, s.env_attack_s * 1000.0),
                (&p.env_release, s.env_release_s * 1000.0),
                (&p.adsr.attack, s.adsr.attack_s * 1000.0),
                (&p.adsr.decay, s.adsr.decay_s * 1000.0),
                (&p.adsr.sustain, s.adsr.sustain),
                (&p.adsr.release, s.adsr.release_s * 1000.0),
                (&p.lfos[0].rate, s.lfos[0].rate_hz),
                (&p.lfos[1].rate, s.lfos[1].rate_hz),
                (&p.dynamics, s.dynamics),
                (&p.synth_level, *synth_level),
            ] {
                check(name, param, value);
            }
            for (param, slot) in p.mods.iter().zip(&s.mods) {
                check(name, &param.amount, slot.amount);
            }
        }
    }

    /// `param_enum!` lists the variants by hand: catch a wrong order.
    #[test]
    fn enum_lists_match_their_declaration() {
        fn check<T: Enum + Copy>() {
            for i in 0..T::variants().len() {
                assert_eq!(T::from_index(i).to_index(), i);
            }
        }
        check::<Shape>();
        check::<FilterMode>();
        check::<Tracking>();
        check::<Strings>();
        check::<DistortionMode>();
        check::<LfoShape>();
        check::<Source>();
        check::<Destination>();
        check::<Sync>();
        assert_eq!(Source::variants().len(), SOURCE_COUNT);
        assert_eq!(Destination::variants().len(), DESTINATION_COUNT);
    }

    /// Projects saved with the first version must keep their settings.
    #[test]
    fn ids_of_the_first_version_still_exist_and_are_unique() {
        let ids: Vec<String> =
            SynthParams::default().param_map().into_iter().map(|(id, _, _)| id).collect();
        for id in [
            "sens", "gate", "glide", "snap", "shape", "octave", "detune", "sub", "cutoff", "reso",
            "envamt", "dyn", "synth", "dry",
        ] {
            assert!(ids.iter().any(|other| other == id), "{id} is gone");
        }
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn a_saved_sound_comes_back_whole() {
        let p = SynthParams::default();
        let mut sound = p.sound();
        for id in NOT_IN_PRESETS {
            assert!(p.param_map().iter().any(|(other, _, _)| other == id), "{id} is gone");
            assert!(!sound.contains_key(id), "{id} depends on the player");
        }
        // Far from the defaults, with every kind of parameter.
        let changes =
            [("cutoff", 1234.0), ("shape", 2.0), ("b_octave", -1.0), ("adamp", 1.0), ("glide", 80.0)];
        for (id, value) in changes {
            assert!(sound.insert(id.to_string(), value).is_some(), "{id} is not saved");
        }
        let normalized = p.normalized(&sound);
        assert_eq!(normalized.len(), sound.len());
        let ids: Vec<String> = p.sound_params().map(|(id, _)| id).collect();
        for (id, (param, value)) in ids.iter().zip(normalized) {
            let plain = unsafe { param.preview_plain(value) };
            let expected = sound[id];
            assert!((plain - expected).abs() <= 0.001 * expected.abs() + 1e-3, "{id}: {plain}");
        }
    }

    #[test]
    fn a_strange_sound_stays_in_range() {
        let p = SynthParams::default();
        let sound = [("cutoff", f32::NAN), ("sub", 99.0), ("shape", 50.0), ("gone", 1.0)]
            .map(|(id, value)| (id.to_string(), value))
            .into();
        let defaults = p.normalized(&Values::new());
        for ((_, value), (_, default)) in p.normalized(&sound).iter().zip(&defaults) {
            assert!((0.0..=1.0).contains(value));
            assert!((0.0..=1.0).contains(default));
        }
    }
}

//! Graphs. They use the engine's own functions, so they show the real sound.

use std::collections::VecDeque;

use nih_plug::prelude::{FloatParam, Param};
use nih_plug_egui::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2};

use super::{DIM, HISTORY, INSET, LINE, TEXT, View, note_name, source_color};
use crate::dsp::FilterMode;
use crate::modulation::{Destination, LfoShape, Source};
use crate::params::{AdsrParams, ChorusParams, EqParams, OscParams, ReverbParams};

fn screen(ui: &mut Ui, size: Vec2, sense: Sense) -> (Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    ui.painter().rect_filled(rect, 4.0, INSET);
    (rect.shrink2(egui::vec2(4.0, 6.0)), response)
}

/// Plots `f`, from 0..=1 to -1..=1.
fn plot(ui: &Ui, rect: Rect, stroke: Stroke, f: impl Fn(f32) -> f32) {
    let steps = rect.width() as usize * 2;
    let points: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            pos2(
                rect.left() + x * rect.width(),
                rect.center().y - f(x).clamp(-1.0, 1.0) * rect.height() / 2.0,
            )
        })
        .collect();
    ui.painter().add(egui::Shape::line(points, stroke));
}

/// Two cycles of the waveform. For oscillator A, FM by B is included.
pub fn oscillator(ui: &mut Ui, size: Vec2, view: &View, osc: &OscParams, is_a: bool, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let p = view.params;
    let shape = osc.shape.value();
    let note = |o: &OscParams| (12 * o.octave.value() + o.semitones.value()) as f32;

    let fm = if is_a { view.live(&p.fm, Destination::Fm) } else { 0.0 };
    let ratio = ((note(&p.osc_b) - note(&p.osc_a)) / 12.0).exp2();
    let modulator = p.osc_b.shape.value();
    let wave = |x: f32, offset: f32| {
        let t = 2.0 * x;
        let modulated = t + offset + fm * fm * modulator.value((t * ratio).fract(), 0.0);
        // A little width on the edges keeps the jumps drawable.
        shape.value(modulated - modulated.floor(), 0.01)
    };

    let (level, detune) = if is_a {
        (Destination::LevelA, Destination::DetuneA)
    } else {
        (Destination::LevelB, Destination::DetuneB)
    };
    let level = 0.25 + 0.75 * view.live(&osc.level, level);
    let muted = osc.level.value() == 0.0;
    let color = if muted { color.gamma_multiply(0.45) } else { color };

    // Faint shifted copies suggest the unison.
    let voices = osc.unison.value();
    let spread = view.live(&osc.detune, detune) / 50.0 * 0.12;
    for i in 1..voices {
        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
        let offset = side * spread * ((i + 1) / 2) as f32 / 3.0;
        plot(ui, rect, Stroke::new(1.0_f32, color.gamma_multiply(0.3)), |x| level * wave(x, offset + 1.0));
    }
    plot(ui, rect, Stroke::new(1.8_f32, color), |x| level * wave(x, 0.0));
}

/// Output against input for both distorted bands; the high band is fainter.
pub fn distortion(ui: &mut Ui, size: Vec2, view: &View, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let d = &view.params.distortion;
    let color = if d.on.value() { color } else { color.gamma_multiply(0.4) };
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, LINE));
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0_f32, LINE));
    let curve = |amount: f32, stroke: Stroke| {
        let mode = d.mode.value();
        plot(ui, rect, stroke, |x| mode.shape(2.0 * x - 1.0, amount));
    };
    let high = view.live(&d.high, Destination::DistortionHigh);
    let mid = view.live(&d.mid, Destination::DistortionMid);
    curve(high, Stroke::new(1.2_f32, color.gamma_multiply(0.45)));
    curve(mid, Stroke::new(1.8_f32, color));
}

/// Output level against input level, both from -60 to 0 dB. The bar on the
/// right is how much the sound is being turned down.
pub fn compressor(ui: &mut Ui, size: Vec2, view: &View, color: Color32) {
    const RANGE_DB: f32 = 60.0;
    let (rect, _) = screen(ui, size, Sense::hover());
    let settings = view.params.compressor.settings();
    let color = if settings.on { color } else { color.gamma_multiply(0.4) };
    let curve = Rect::from_min_max(rect.min, pos2(rect.right() - 12.0, rect.bottom()));
    let line = |stroke: Stroke, gain_db: &dyn Fn(f32) -> f32| {
        plot(ui, curve, stroke, |x| {
            let level_db = (x - 1.0) * RANGE_DB;
            1.0 + 2.0 * (level_db + gain_db(level_db)) / RANGE_DB
        });
    };
    line(Stroke::new(1.0_f32, LINE), &|_| 0.0);
    line(Stroke::new(1.8_f32, color), &|level_db| settings.gain_db(level_db));

    let bar = Rect::from_min_max(pos2(rect.right() - 6.0, rect.top()), rect.max);
    ui.painter().rect_filled(bar, 1.0, LINE);
    // Full at -24 dB.
    let depth = (-view.compression_db / 24.0).clamp(0.0, 1.0);
    let reduced = Rect::from_min_size(bar.min, Vec2::new(bar.width(), depth * bar.height()));
    ui.painter().rect_filled(reduced, 1.0, color);
}

/// Gain from 20 Hz to 20 kHz, within +/-18 dB.
pub fn eq(ui: &mut Ui, size: Vec2, eq: &EqParams, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let settings = eq.settings();
    let color = if settings.on { color } else { color.gamma_multiply(0.4) };
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, LINE));
    let gain_db = settings.response(48_000.0);
    plot(ui, rect, Stroke::new(1.8_f32, color), |x| gain_db(20.0 * 1000.0_f32.powf(x)) / 18.0);
}

/// Fading of the reverb over four seconds.
pub fn reverb(ui: &mut Ui, size: Vec2, reverb: &ReverbParams, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let color = if reverb.on.value() { color } else { color.gamma_multiply(0.4) };
    let decay = reverb.decay.value();
    // The square root of the amplitude: shows more of the tail.
    let level = |x: f32| 10.0_f32.powf(-1.5 * 4.0 * x / decay);
    for side in [1.0, -1.0] {
        plot(ui, rect, Stroke::new(1.8_f32, color), |x| side * level(x));
    }
}

/// The notes of the neck, colored by the part they belong to. The bright one
/// is being played.
pub fn neck(ui: &mut Ui, size: Vec2, view: &View, low: Color32, high: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let m = &view.params.midi;
    let split = m.split.value().then(|| m.split_note.value());
    let open = view.params.strings.value().open_notes();
    const FRETS: i32 = 24;
    let notes = open[0]..=open[open.len() - 1] + FRETS;
    let width = rect.width() / notes.clone().count() as f32;
    for (i, note) in notes.enumerate() {
        let cell = Rect::from_min_size(
            pos2(rect.left() + i as f32 * width, rect.top()),
            Vec2::new(width, rect.height() - 14.0),
        );
        let color = if split.is_some_and(|from| note >= from) { high } else { low };
        let opacity = match (view.note == Some(note), m.on.value()) {
            (true, _) => 1.0,
            (false, true) => 0.4,
            (false, false) => 0.15,
        };
        ui.painter().rect_filled(cell.shrink(1.0), 2.0, color.gamma_multiply(opacity));
        // Names of the open strings, and of the split.
        let is_split = split == Some(note);
        if is_split || open.contains(&note) && split.is_none_or(|s| (s - note).abs() > 1) {
            ui.painter().text(
                pos2(cell.center().x, rect.bottom() + 3.0),
                Align2::CENTER_BOTTOM,
                note_name(note),
                FontId::proportional(10.0),
                if is_split { TEXT } else { DIM },
            );
        }
    }
}

/// Swing of the delay on the left and right channels over two seconds.
pub fn chorus(ui: &mut Ui, size: Vec2, chorus: &ChorusParams, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let color = if chorus.on.value() { color } else { color.gamma_multiply(0.4) };
    let (rate, depth) = (chorus.rate.value(), chorus.depth.value());
    for (channel, opacity) in [(0.0, 1.0), (0.25, 0.5)] {
        plot(ui, rect, Stroke::new(1.8_f32, color.gamma_multiply(opacity)), |x| {
            depth * LfoShape::Sine.value((2.0 * x * rate + channel).fract())
        });
    }
}

pub fn lfo(ui: &mut Ui, size: Vec2, shape: LfoShape, phase: f32, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    // Random values have no fixed curve: draw a typical one.
    const STEPS: [f32; 6] = [0.3, -0.7, 0.9, -0.2, 0.6, -0.9];
    let value = |x: f32| match shape {
        LfoShape::Random => STEPS[((x * 6.0) as usize).min(5)],
        _ => shape.value(x.min(0.9999)),
    };
    plot(ui, rect, Stroke::new(1.8_f32, color), value);
    let x = rect.left() + phase * rect.width();
    ui.painter().vline(x, rect.y_range(), Stroke::new(1.0_f32, color.gamma_multiply(0.5)));
    if shape != LfoShape::Random {
        let y = rect.center().y - value(phase) * rect.height() / 2.0;
        ui.painter().circle_filled(pos2(x, y), 3.5, color);
    }
}

/// Shape of the envelope; the line is its current value.
pub fn adsr(ui: &mut Ui, size: Vec2, a: &AdsrParams, live: f32, color: Color32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let part = |param: &FloatParam| 0.02 + 0.26 * param.unmodulated_normalized_value();
    let (attack, decay, release) = (part(&a.attack), part(&a.decay), part(&a.release));
    let sustain = a.sustain.value();
    // Same curve as the engine, over the drawn duration.
    let fall = |x: f32, length: f32| 0.01_f32.powf((x / length).min(1.0));
    let released = 1.0 - release;
    plot(ui, rect, Stroke::new(1.8_f32, color), |x| {
        let level = if x < attack {
            x / attack
        } else if x < released {
            sustain + (1.0 - sustain) * fall(x - attack, decay)
        } else {
            sustain * fall(x - released, release)
        };
        2.0 * level - 1.0
    });
    let y = rect.bottom() - live.clamp(0.0, 1.0) * rect.height();
    ui.painter().hline(rect.x_range(), y, Stroke::new(1.0_f32, color.gamma_multiply(0.5)));
}

/// Recent history of the envelope, with the gate threshold.
pub fn envelope(ui: &mut Ui, size: Vec2, history: &VecDeque<f32>, gate: f32) {
    let (rect, _) = screen(ui, size, Sense::hover());
    let color = source_color(Source::Envelope);
    // Square root: quiet playing stays visible.
    let y = |level: f32| rect.bottom() - level.clamp(0.0, 1.0).sqrt() * rect.height();
    ui.painter().hline(rect.x_range(), y(gate), Stroke::new(1.0_f32, LINE));
    let missing = HISTORY - history.len();
    let points = history
        .iter()
        .enumerate()
        .map(|(i, &level)| {
            let x = (missing + i) as f32 / (HISTORY - 1) as f32;
            pos2(rect.left() + x * rect.width(), y(level))
        })
        .collect();
    ui.painter().add(egui::Shape::line(points, Stroke::new(1.8_f32, color)));
}

/// Gain in dB of the engine's filter.
fn response_db(mode: FilterMode, frequency_ratio: f32, q: f32) -> f32 {
    let x2 = frequency_ratio * frequency_ratio;
    let band = frequency_ratio / q;
    let denominator = ((1.0 - x2) * (1.0 - x2) + band * band).sqrt();
    let numerator = match mode {
        FilterMode::Lowpass => 1.0,
        FilterMode::Bandpass => band,
        FilterMode::Highpass => x2,
        FilterMode::Notch => (1.0 - x2).abs(),
    };
    20.0 * (numerator / denominator).max(1e-5).log10()
}

/// Response curve; drag it to set cutoff (across) and resonance (up).
pub fn filter(ui: &mut Ui, size: Vec2, view: &View, color: Color32) {
    const LOW_HZ: f32 = 20.0;
    const OCTAVES: f32 = 10.0;
    let p = view.params;
    let (rect, response) = screen(ui, size, Sense::drag());

    if response.drag_started_by(PointerButton::Primary) {
        view.setter.begin_set_parameter(&p.cutoff);
        view.setter.begin_set_parameter(&p.resonance);
    }
    if response.dragged_by(PointerButton::Primary) {
        let delta = response.drag_delta();
        if delta != Vec2::ZERO {
            let cutoff = p.cutoff.value() * (delta.x / rect.width() * OCTAVES).exp2();
            view.setter.set_parameter(&p.cutoff, cutoff.clamp(40.0, 12_000.0));
            let resonance = p.resonance.value() - delta.y / rect.height();
            view.setter.set_parameter(&p.resonance, resonance.clamp(0.0, 1.0));
        }
    }
    if response.drag_stopped_by(PointerButton::Primary) {
        view.setter.end_set_parameter(&p.cutoff);
        view.setter.end_set_parameter(&p.resonance);
    }
    response.on_hover_cursor(egui::CursorIcon::Move);

    let curve = |cutoff: f32, resonance: f32, stroke: Stroke| {
        let q = 0.707 * (4.0 * resonance).exp2();
        plot(ui, rect, stroke, |x| {
            let ratio = LOW_HZ * (x * OCTAVES).exp2() / cutoff;
            // From -36 dB at the bottom to +24 dB at the top.
            (response_db(p.filter_mode.value(), ratio, q) + 6.0) / 30.0
        });
    };
    let playing = view.playing;
    let set_color = if playing { color.gamma_multiply(0.35) } else { color };
    curve(p.cutoff.value(), p.resonance.value(), Stroke::new(1.8_f32, set_color));
    if playing {
        let resonance = view.live(&p.resonance, Destination::Resonance);
        curve(view.cutoff_hz.max(20.0), resonance, Stroke::new(1.8_f32, color));
    }
}

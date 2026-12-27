//! Tabs that adapt the plugin to the bass, the player and the other
//! instruments: GLOBAL and MIDI.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use nih_plug_egui::egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::widgets::{choice_row, combo, knob, toggle};
use super::{DIM, FILTER, GAP, INSET, LINE, NEUTRAL, TEXT, View, note_name, panel, source_color, split_columns, split_rows};
use crate::dsp::Tracking;
use crate::modulation::{Destination, Source};
use crate::params::{SynthStatus, set};
use crate::synth::calibrate;

const WARNING: Color32 = Color32::from_rgb(240, 90, 80);
const SENT_NOTES: usize = 14;
const QUIET_TIME: Duration = Duration::from_secs(3);
const LOUD_TIME: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct SetupMemory {
    calibration: Calibration,
    /// Steadied cents of the tuner, and the note they refer to.
    tuner: Option<(i32, f32)>,
    /// Latest notes sent with their velocity, newest first.
    sent: VecDeque<(i32, f32)>,
    sent_count: u32,
}

#[derive(Default)]
enum Calibration {
    #[default]
    Idle,
    /// Measures the hum: highest level so far.
    Quiet { since: Instant, noise: f32 },
    Loud { since: Instant, noise: f32, peak: f32 },
    Done { success: bool },
}

fn help(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(DIM));
}

// ─── GLOBAL ────────────────────────────────────────────────────────────────

pub fn draw_global(ui: &mut Ui, rect: Rect, view: &View, status: &SynthStatus, memory: &mut SetupMemory) {
    let p = view.params;
    let columns = split_columns(rect, &[478.0, 478.0]);
    let right = split_rows(columns[1], &[118.0, rect.height() - 118.0 - GAP]);

    panel(ui, columns[0], "TRACKING", NEUTRAL, |ui| {
        ui.add_space(6.0);
        choice_row(ui, view, &p.tracking, 240.0, NEUTRAL);
        help(ui, match p.tracking.value() {
            Tracking::Fast => "Quickest response. Mute each string before the next note.",
            Tracking::Normal => "Balance between response and tolerance.",
            Tracking::Tolerant => "Fewer stray notes when strings overlap, but a little later.",
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            toggle(ui, view, &p.snap, "Snap");
            ui.add_space(16.0);
            ui.label(RichText::new("Scale").size(12.0));
            ui.push_id("key", |ui| combo(ui, view, &p.key, 60.0));
            ui.push_id("scale", |ui| combo(ui, view, &p.scale, 170.0));
        });
        help(ui, "Snap plays exact semitones. A scale also corrects wrong notes, whatever\nthe preset. Both lose bends and slides.");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            knob(ui, view, &p.repeat, "Repeat", NEUTRAL, Destination::None);
            help(
                ui,
                "How easily playing the same note again restarts it.\n\
                 Lower it if notes trigger twice, raise it if some are missed.",
            );
        });
    });
    panel(ui, right[0], "TUNER", NEUTRAL, |ui| {
        draw_tuner(ui, status.string_pitch.load(Ordering::Relaxed), &mut memory.tuner);
    });
    panel(ui, right[1], "CALIBRATION", NEUTRAL, |ui| {
        draw_calibration(ui, view, status.loudness.load(Ordering::Relaxed), &mut memory.calibration);
    });
}

fn draw_tuner(ui: &mut Ui, pitch: f32, shown: &mut Option<(i32, f32)>) {
    if pitch.is_finite() {
        // Stays on the same note until the next one is really closer.
        let note = match *shown {
            Some((note, _)) if (pitch - note as f32).abs() < 0.6 => note,
            _ => pitch.round() as i32,
        };
        let cents = 100.0 * (pitch - note as f32);
        let steadied = match *shown {
            Some((old, before)) if old == note => before + 0.15 * (cents - before),
            _ => cents,
        };
        *shown = Some((note, steadied));
    } else {
        *shown = None;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(460.0, 84.0), Sense::hover());
    let painter = ui.painter();
    let scale = Rect::from_min_max(rect.min + vec2(110.0, 26.0), rect.max - vec2(20.0, 26.0));
    painter.rect_filled(scale, 4.0, INSET);
    let x = |cents: f32| scale.center().x + cents.clamp(-50.0, 50.0) / 50.0 * scale.width() / 2.0;
    for cents in [-50.0, -25.0, 0.0, 25.0, 50.0] {
        let long = if cents == 0.0 { 6.0 } else { 0.0 };
        let range = scale.top() - long..=scale.bottom() + long;
        painter.vline(x(cents), range, Stroke::new(1.0_f32, LINE));
    }
    let middle = pos2(rect.left() + 50.0, rect.center().y);
    let write = |at, text: String, size, color| {
        painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(size), color);
    };
    let Some((note, cents)) = *shown else {
        write(middle, "--".to_string(), 30.0, DIM);
        return;
    };
    let color = if cents.abs() < 5.0 { FILTER } else { source_color(Source::Envelope) };
    write(middle, note_name(note), 30.0, color);
    painter.vline(x(cents), scale.top() - 4.0..=scale.bottom() + 4.0, Stroke::new(4.0_f32, color));
    write(pos2(scale.center().x, rect.bottom() - 8.0), format!("{:+} cents", cents.round() as i32), 12.0, DIM);
}

/// Finds the gate from the hum, then the sensitivity from the loudest notes.
fn draw_calibration(ui: &mut Ui, view: &View, loudness: f32, state: &mut Calibration) {
    let p = view.params;
    let mut progress = None;
    match state {
        Calibration::Quiet { since, noise } => {
            // The end of a note played just before must not count.
            if since.elapsed() > QUIET_TIME / 3 {
                *noise = noise.max(loudness);
            }
            progress = Some(since.elapsed().as_secs_f32() / QUIET_TIME.as_secs_f32());
            if since.elapsed() >= QUIET_TIME {
                *state = Calibration::Loud { since: Instant::now(), noise: *noise, peak: 0.0 };
            }
        }
        Calibration::Loud { since, noise, peak } => {
            *peak = peak.max(loudness);
            progress = Some(since.elapsed().as_secs_f32() / LOUD_TIME.as_secs_f32());
            if since.elapsed() >= LOUD_TIME {
                let result = calibrate(p.sensitivity.value(), *noise, *peak);
                if let Some((sensitivity, gate)) = result {
                    set(view.setter, &p.sensitivity, sensitivity);
                    set(view.setter, &p.gate, gate);
                }
                *state = Calibration::Done { success: result.is_some() };
            }
        }
        _ => {}
    }

    ui.add_space(6.0);
    let (text, color) = match state {
        Calibration::Idle => ("Sets Sensitivity and Gate for your bass, in 8 seconds.", DIM),
        Calibration::Quiet { .. } => ("1/2  Mute the strings and do not play...", TEXT),
        Calibration::Loud { .. } => ("2/2  Now play your loudest notes!", TEXT),
        Calibration::Done { success: true } => ("Done: Sensitivity and Gate are set.", FILTER),
        Calibration::Done { success: false } => {
            ("Your notes were not louder than the noise. Nothing was changed.", WARNING)
        }
    };
    ui.label(RichText::new(text).size(13.0).color(color));
    ui.add_space(6.0);
    let (bar, _) = ui.allocate_exact_size(vec2(440.0, 8.0), Sense::hover());
    ui.painter().rect_filled(bar, 3.0, INSET);
    if let Some(progress) = progress {
        let mut filled = bar;
        filled.set_width(bar.width() * progress.clamp(0.0, 1.0));
        ui.painter().rect_filled(filled, 3.0, NEUTRAL);
    }
    ui.add_space(8.0);
    let label = if progress.is_some() { "Cancel" } else { "Calibrate" };
    if ui.button(label).clicked() {
        *state = if progress.is_some() {
            Calibration::Idle
        } else {
            Calibration::Quiet { since: Instant::now(), noise: 0.0 }
        };
    }
}

// ─── MIDI ──────────────────────────────────────────────────────────────────

pub fn draw_midi(ui: &mut Ui, rect: Rect, view: &View, status: &SynthStatus, memory: &mut SetupMemory) {
    let p = view.params;
    let on = p.midi_out.value();
    let columns = split_columns(rect, &[478.0, 478.0]);
    let right = split_rows(columns[1], &[100.0, rect.height() - 100.0 - GAP]);

    panel(ui, columns[0], "NOTES", NEUTRAL, |ui| {
        ui.add_space(6.0);
        toggle(ui, view, &p.midi_out, "MIDI out");
        help(ui, "Sends the notes you play to other instruments.");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            knob(ui, view, &p.midi_octave, "Octave", NEUTRAL, Destination::None)
                .on_hover_text("Shifts the notes sent, not the sound of this synth");
            knob(ui, view, &p.midi_channel, "Channel", NEUTRAL, Destination::None);
            knob(ui, view, &p.midi_velocity, "Velocity", NEUTRAL, Destination::None);
            help(ui, "Velocity: 100% follows how hard you play,\n0% sends every note as loud.");
        });
        ui.add_space(12.0);
        toggle(ui, view, &p.midi_bend, "Bends");
        help(ui, "Sends slides as pitch bend. Set the other synth to +/-2 semitones.");
    });
    panel(ui, right[0], "CONTROLLER", NEUTRAL, |ui| {
        ui.add_space(4.0);
        combo(ui, view, &p.midi_control, 200.0);
        help(ui, "Follows how loud the bass is, to open a filter for example.");
    });
    panel(ui, right[1], "MONITOR", NEUTRAL, |ui| draw_monitor(ui, on, status, memory));
}

fn draw_monitor(ui: &mut Ui, on: bool, status: &SynthStatus, memory: &mut SetupMemory) {
    let count = status.sent_count.load(Ordering::Relaxed);
    if count != memory.sent_count {
        memory.sent_count = count;
        let note = status.sent_note.load(Ordering::Relaxed);
        memory.sent.push_front((note, status.sent_velocity.load(Ordering::Relaxed)));
        memory.sent.truncate(SENT_NOTES);
    }

    let (rect, _) = ui.allocate_exact_size(vec2(460.0, 76.0), Sense::hover());
    ui.painter().rect_filled(rect, 4.0, INSET);
    if memory.sent.is_empty() {
        let text = if on { "Play a note..." } else { "Turn on MIDI out to send notes" };
        let font = FontId::proportional(12.0);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, DIM);
    }
    // One bar per note, as high as its velocity.
    let width = rect.width() / SENT_NOTES as f32;
    for (i, &(note, velocity)) in memory.sent.iter().enumerate() {
        let color = NEUTRAL.gamma_multiply(if i == 0 { 1.0 } else { 0.45 });
        let left = rect.right() - width * (i + 1) as f32;
        let floor = rect.bottom() - 18.0;
        let bar = Rect::from_min_max(
            pos2(left + 6.0, floor - 52.0 * velocity.clamp(0.0, 1.0)),
            pos2(left + width - 6.0, floor),
        );
        ui.painter().rect_filled(bar, 2.0, color);
        let at = pos2(bar.center().x, rect.bottom() - 9.0);
        ui.painter().text(at, Align2::CENTER_CENTER, note_name(note), FontId::proportional(11.0), color);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("All notes off").clicked() {
            status.silence_all.store(true, Ordering::Relaxed);
        }
        help(ui, "If a note stays stuck in the other instrument.");
    });
}

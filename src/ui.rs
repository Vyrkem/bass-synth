//! Prototype editor: tracked note, input level, and one slider per parameter.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui, widgets::ParamSlider};

use crate::params::{SynthParams, SynthStatus};
use crate::presets::PRESETS;

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub fn create_editor(
    params: Arc<SynthParams>,
    status: Arc<SynthStatus>,
) -> Option<Box<dyn Editor>> {
    create_egui_editor(
        params.editor_state.clone(),
        (),
        |_, _| {},
        move |ctx, setter, _state| {
            egui::CentralPanel::default().show(ctx, |ui| {
                draw_status(ui, &status);
                draw_presets(ui, setter, &params);
                egui::ScrollArea::vertical().show(ui, |ui| draw_params(ui, setter, &params));
            });
        },
    )
}

fn draw_status(ui: &mut egui::Ui, status: &SynthStatus) {
    let midi = status.midi_note.load(Ordering::Relaxed);
    let text = if midi == i32::MIN {
        "--".to_string()
    } else {
        let name = NOTE_NAMES[midi.rem_euclid(12) as usize];
        format!("{}{}", name, midi.div_euclid(12) - 1)
    };
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(text).size(48.0).strong());
        ui.add(egui::ProgressBar::new(status.level.load(Ordering::Relaxed)).text("Input"));
    });
    ui.add_space(8.0);
}

fn draw_presets(ui: &mut egui::Ui, setter: &ParamSetter, params: &SynthParams) {
    ui.horizontal(|ui| {
        ui.strong("Presets");
        for preset in &PRESETS {
            if ui.button(preset.name).clicked() {
                params.load_preset(setter, preset);
            }
        }
    });
    ui.add_space(8.0);
}

fn draw_params(ui: &mut egui::Ui, setter: &ParamSetter, p: &SynthParams) {
    section(ui, "Tracking", |ui| {
        row(ui, setter, &p.sensitivity);
        row(ui, setter, &p.gate);
        row(ui, setter, &p.glide);
        row(ui, setter, &p.snap);
    });
    section(ui, "Oscillators", |ui| {
        row(ui, setter, &p.shape);
        row(ui, setter, &p.octave);
        row(ui, setter, &p.detune);
        row(ui, setter, &p.sub);
    });
    section(ui, "Filter", |ui| {
        row(ui, setter, &p.cutoff);
        row(ui, setter, &p.resonance);
        row(ui, setter, &p.env_amount);
    });
    section(ui, "Output", |ui| {
        row(ui, setter, &p.dynamics);
        row(ui, setter, &p.synth_level);
        row(ui, setter, &p.dry_level);
    });
}

fn section(ui: &mut egui::Ui, title: &str, rows: impl FnOnce(&mut egui::Ui)) {
    ui.strong(title);
    egui::Grid::new(title).num_columns(2).show(ui, rows);
    ui.add_space(6.0);
}

fn row<P: Param>(ui: &mut egui::Ui, setter: &ParamSetter, param: &P) {
    ui.label(param.name());
    ui.add(ParamSlider::for_param(param, setter).with_width(220.0));
    ui.end_row();
}

//! Editor: oscillators and filter on top, modulation sources in the middle,
//! matrix at the bottom. Sources are dragged onto the knobs they modulate.

mod displays;
mod widgets;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Align2, Color32, FontId, Rect, Sense, Ui, pos2, vec2};
use nih_plug_egui::create_egui_editor;

use crate::modulation::{Destination, SLOT_COUNT, SOURCE_COUNT, Slot, Source};
use crate::params::{EDITOR_SIZE, LfoParams, OscParams, SlotParams, SynthParams, SynthStatus};
use crate::presets::PRESETS;
use widgets::{amount_bar, choice_row, combo, knob, source_chip, toggle};

pub const BACKGROUND: Color32 = Color32::from_rgb(18, 20, 24);
pub const PANEL: Color32 = Color32::from_rgb(30, 33, 39);
pub const INSET: Color32 = Color32::from_rgb(15, 17, 20);
pub const LINE: Color32 = Color32::from_rgb(58, 63, 73);
pub const TEXT: Color32 = Color32::from_rgb(222, 226, 232);
pub const DIM: Color32 = Color32::from_rgb(146, 153, 166);
pub const OSC_A: Color32 = Color32::from_rgb(94, 176, 255);
pub const OSC_B: Color32 = Color32::from_rgb(186, 142, 255);
pub const FILTER: Color32 = Color32::from_rgb(120, 220, 160);
pub const NEUTRAL: Color32 = Color32::from_rgb(196, 202, 212);

pub fn source_color(source: Source) -> Color32 {
    match source {
        Source::None => DIM,
        Source::Envelope => Color32::from_rgb(255, 178, 66),
        Source::Lfo1 => Color32::from_rgb(64, 214, 208),
        Source::Lfo2 => Color32::from_rgb(255, 112, 158),
        Source::Note => Color32::from_rgb(178, 214, 90),
    }
}

const HISTORY: usize = 160;
const GAP: f32 = 8.0;
const TITLE_HEIGHT: f32 = 22.0;

#[derive(Default)]
struct EditorMemory {
    envelope: VecDeque<f32>,
}

/// Everything the widgets need, read once per frame.
pub struct View<'a> {
    pub setter: &'a ParamSetter<'a>,
    pub params: &'a SynthParams,
    pub slots: [Slot; SLOT_COUNT],
    pub sources: [f32; SOURCE_COUNT],
    pub playing: bool,
    pub cutoff_hz: f32,
    pub lfo_phases: [f32; 2],
}

impl View<'_> {
    /// Sum of the modulations currently reaching a destination.
    pub fn modulation(&self, destination: Destination) -> f32 {
        self.slots
            .iter()
            .filter(|slot| slot.destination == destination)
            .map(|slot| slot.amount * self.sources[slot.source as usize])
            .sum()
    }

    /// Value of a parameter as heard now.
    pub fn live(&self, param: &FloatParam, destination: Destination) -> f32 {
        destination.apply(param.value(), self.modulation(destination))
    }
}

pub fn create_editor(
    params: Arc<SynthParams>,
    status: Arc<SynthStatus>,
) -> Option<Box<dyn Editor>> {
    create_egui_editor(
        params.editor_state.clone(),
        EditorMemory::default(),
        |ctx, _| apply_style(ctx),
        move |ctx, setter, memory| {
            let load = |value: &atomic_float::AtomicF32| value.load(Ordering::Relaxed);
            let note = status.midi_note.load(Ordering::Relaxed);
            let view = View {
                setter,
                params: &params,
                slots: std::array::from_fn(|i| params.mods[i].slot()),
                sources: std::array::from_fn(|i| load(&status.sources[i])),
                playing: note != i32::MIN,
                cutoff_hz: load(&status.cutoff_hz),
                lfo_phases: std::array::from_fn(|i| load(&status.lfo_phases[i])),
            };
            memory.envelope.push_back(view.sources[Source::Envelope as usize]);
            while memory.envelope.len() > HISTORY {
                memory.envelope.pop_front();
            }

            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BACKGROUND))
                .show(ctx, |ui| draw(ui, &view, memory, note, load(&status.level)));
            widgets::draw_dragged_source(ctx);
        },
    )
}

fn apply_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = PANEL;
    visuals.selection.bg_fill = Color32::from_rgb(52, 84, 122);
    for widget in [&mut visuals.widgets.inactive, &mut visuals.widgets.open] {
        widget.weak_bg_fill = INSET;
        widget.bg_fill = INSET;
    }
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(4.0, 4.0);
        style.interaction.selectable_labels = false;
    });
}

fn draw(ui: &mut Ui, view: &View, memory: &EditorMemory, note: i32, level: f32) {
    let p = view.params;
    let full = Rect::from_min_size(
        ui.max_rect().min,
        vec2(EDITOR_SIZE.0 as f32, EDITOR_SIZE.1 as f32),
    )
    .shrink(GAP);

    let mut rows = split_rows(full, &[40.0, 268.0, 160.0, 142.0]).into_iter();
    let mut next = |widths: &[f32]| split_columns(rows.next().unwrap(), widths);

    let top = next(&[964.0]);
    draw_top_bar(ui, top[0], view, note, level);

    let row = next(&[278.0, 278.0, 134.0, 250.0]);
    draw_oscillator(ui, row[0], view, "OSC A", OSC_A, &p.osc_a);
    draw_oscillator(ui, row[1], view, "OSC B", OSC_B, &p.osc_b);
    panel(ui, row[2], "MIX", NEUTRAL, |ui| {
        ui.horizontal(|ui| {
            knob(ui, view, &p.fm, "FM B>A", OSC_B, Destination::Fm);
            knob(ui, view, &p.noise, "Noise", NEUTRAL, Destination::Noise);
        });
        ui.horizontal(|ui| {
            knob(ui, view, &p.sub, "Sub", OSC_A, Destination::Sub);
            knob(ui, view, &p.sub_octave, "Sub oct", OSC_A, Destination::None);
        });
        toggle(ui, view, &p.sub_direct, "Sub direct")
            .on_hover_text("The sub skips drive and filter: clean, mono low end");
    });
    draw_filter(ui, row[3], view);

    let row = next(&[278.0, 206.0, 206.0, 250.0]);
    let title = source_panel(ui, row[0], view, "ENVELOPE", Source::Envelope, |ui| {
        displays::envelope(ui, vec2(262.0, 44.0), &memory.envelope, p.gate.value());
        ui.horizontal(|ui| {
            let color = source_color(Source::Envelope);
            knob(ui, view, &p.sensitivity, "Sensitivity", color, Destination::None);
            knob(ui, view, &p.gate, "Gate", color, Destination::None);
            knob(ui, view, &p.env_attack, "Attack", color, Destination::None);
            knob(ui, view, &p.env_release, "Release", color, Destination::None);
        });
    });
    // The played note has no panel of its own: its chip sits next to this one.
    let chip = Rect::from_min_size(title.right_top() + vec2(6.0, 0.0), vec2(52.0, title.height()));
    source_chip(ui, chip, "NOTE", Source::Note);
    for (i, source) in [Source::Lfo1, Source::Lfo2].into_iter().enumerate() {
        draw_lfo(ui, row[i + 1], view, i, source, &p.lfos[i]);
    }
    panel(ui, row[3], "VOICE", NEUTRAL, |ui| {
        ui.horizontal(|ui| {
            knob(ui, view, &p.glide, "Glide", NEUTRAL, Destination::None);
            knob(ui, view, &p.dynamics, "Dynamics", NEUTRAL, Destination::None);
        });
        ui.horizontal(|ui| {
            toggle(ui, view, &p.snap, "Snap")
                .on_hover_text("Snaps to the nearest semitone: no bends or vibrato");
            toggle(ui, view, &p.midi_out, "MIDI out")
                .on_hover_text("Sends the notes you play to other instruments");
            toggle(ui, view, &p.midi_bend, "Bends")
                .on_hover_text("MIDI pitch bend. Set the other synth to +/-2 semitones");
        });
    });

    let row = next(&[706.0, 250.0]);
    panel(ui, row[0], "MATRIX", NEUTRAL, |ui| {
        ui.horizontal(|ui| {
            for half in p.mods.chunks(SLOT_COUNT / 2) {
                ui.vertical(|ui| {
                    for slot in half {
                        draw_slot(ui, view, slot);
                    }
                });
                ui.add_space(8.0);
            }
        });
    });
    panel(ui, row[1], "OUTPUT", NEUTRAL, |ui| {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            knob(ui, view, &p.synth_level, "Synth", NEUTRAL, Destination::Volume);
            knob(ui, view, &p.dry_level, "Dry", NEUTRAL, Destination::None);
        });
    });
}

fn split_rows(rect: Rect, heights: &[f32]) -> Vec<Rect> {
    let mut y = rect.top();
    heights
        .iter()
        .map(|&h| {
            let row = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), h));
            y += h + GAP;
            row
        })
        .collect()
}

fn split_columns(rect: Rect, widths: &[f32]) -> Vec<Rect> {
    let mut x = rect.left();
    widths
        .iter()
        .map(|&w| {
            let column = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
            x += w + GAP;
            column
        })
        .collect()
}

fn panel(ui: &mut Ui, rect: Rect, title: &str, color: Color32, contents: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(rect, 5.0, PANEL);
    ui.painter().text(
        rect.left_top() + vec2(8.0, 6.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(12.0),
        color,
    );
    let inner = Rect::from_min_max(
        rect.left_top() + vec2(8.0, TITLE_HEIGHT + 2.0),
        rect.right_bottom() - vec2(6.0, 4.0),
    );
    ui.allocate_new_ui(egui::UiBuilder::new().id_salt(title).max_rect(inner), contents);
}

/// Panel whose title is a chip to drag onto knobs. Returns the chip's rect.
fn source_panel(
    ui: &mut Ui,
    rect: Rect,
    _view: &View,
    title: &str,
    source: Source,
    contents: impl FnOnce(&mut Ui),
) -> Rect {
    panel(ui, rect, "", NEUTRAL, |ui| {
        ui.push_id(title, contents);
    });
    let width = 24.0 + 7.5 * title.len() as f32;
    let chip = Rect::from_min_size(rect.left_top() + vec2(6.0, 4.0), vec2(width, 18.0));
    source_chip(ui, chip, title, source);
    chip
}

fn draw_top_bar(ui: &mut Ui, rect: Rect, view: &View, note: i32, level: f32) {
    const NOTE_NAMES: [&str; 12] =
        ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, PANEL);
    painter.text(
        rect.left_center() + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        "BASS SYNTH",
        FontId::proportional(18.0),
        TEXT,
    );

    // Input meter, red when the detection saturates.
    let meter = Rect::from_center_size(rect.right_center() - vec2(150.0, 0.0), vec2(150.0, 10.0));
    painter.rect_filled(meter, 3.0, INSET);
    let mut filled = meter;
    filled.set_width(meter.width() * level.clamp(0.0, 1.0));
    let color = if level >= 0.99 {
        Color32::from_rgb(240, 90, 80)
    } else {
        source_color(Source::Envelope)
    };
    painter.rect_filled(filled, 3.0, color);
    painter.text(
        meter.left_center() - vec2(8.0, 0.0),
        Align2::RIGHT_CENTER,
        "Input",
        FontId::proportional(12.0),
        DIM,
    );
    let name = if note == i32::MIN {
        "--".to_string()
    } else {
        format!("{}{}", NOTE_NAMES[note.rem_euclid(12) as usize], note.div_euclid(12) - 1)
    };
    painter.text(
        rect.right_center() - vec2(14.0, 0.0),
        Align2::RIGHT_CENTER,
        name,
        FontId::proportional(24.0),
        TEXT,
    );

    let browser = Rect::from_center_size(rect.center() - vec2(20.0, 0.0), vec2(270.0, 26.0));
    ui.allocate_new_ui(egui::UiBuilder::new().id_salt("presets").max_rect(browser), |ui| {
        ui.horizontal_centered(|ui| {
            let current = view.params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
            let index = PRESETS.iter().position(|preset| preset.name == current).unwrap_or(0);
            let load = |index: usize| view.params.load_preset(view.setter, &PRESETS[index]);

            if ui.add_sized([26.0, 24.0], egui::Button::new("<")).clicked() {
                load((index + PRESETS.len() - 1) % PRESETS.len());
            }
            egui::ComboBox::from_id_salt("preset")
                .selected_text(&current)
                .width(190.0)
                .height(400.0)
                .show_ui(ui, |ui| {
                    for (i, preset) in PRESETS.iter().enumerate() {
                        if ui.selectable_label(i == index, preset.name).clicked() {
                            load(i);
                        }
                    }
                });
            if ui.add_sized([26.0, 24.0], egui::Button::new(">")).clicked() {
                load((index + 1) % PRESETS.len());
            }
        });
    });
}

fn draw_oscillator(ui: &mut Ui, rect: Rect, view: &View, title: &str, color: Color32, osc: &OscParams) {
    let is_a = std::ptr::eq(osc, &view.params.osc_a);
    let (level, detune, pitch) = if is_a {
        (Destination::LevelA, Destination::DetuneA, Destination::None)
    } else {
        (Destination::LevelB, Destination::DetuneB, Destination::PitchB)
    };
    panel(ui, rect, title, color, |ui| {
        displays::oscillator(ui, vec2(262.0, 72.0), view, osc, is_a, color);
        choice_row(ui, view, &osc.shape, 262.0, color);
        ui.horizontal(|ui| {
            knob(ui, view, &osc.octave, "Octave", color, Destination::None);
            knob(ui, view, &osc.semitones, "Semi", color, Destination::None);
            knob(ui, view, &osc.fine, "Fine", color, pitch);
            knob(ui, view, &osc.level, "Level", color, level);
        });
        ui.horizontal(|ui| {
            knob(ui, view, &osc.unison, "Unison", color, Destination::None);
            knob(ui, view, &osc.detune, "Detune", color, detune);
            knob(ui, view, &osc.width, "Width", color, Destination::None);
        });
    });
}

fn draw_filter(ui: &mut Ui, rect: Rect, view: &View) {
    let p = view.params;
    panel(ui, rect, "FILTER", FILTER, |ui| {
        displays::filter(ui, vec2(234.0, 72.0), view, FILTER);
        choice_row(ui, view, &p.filter_mode, 234.0, FILTER);
        ui.horizontal(|ui| {
            knob(ui, view, &p.cutoff, "Cutoff", FILTER, Destination::Cutoff);
            knob(ui, view, &p.resonance, "Reso", FILTER, Destination::Resonance);
            knob(ui, view, &p.drive, "Drive", FILTER, Destination::Drive);
        });
        ui.horizontal(|ui| {
            let color = source_color(Source::Envelope);
            knob(ui, view, &p.env_amount, "Touch", color, Destination::None)
                .on_hover_text("How much playing harder opens the filter");
        });
    });
}

fn draw_lfo(ui: &mut Ui, rect: Rect, view: &View, index: usize, source: Source, lfo: &LfoParams) {
    let color = source_color(source);
    let rate = [Destination::Lfo1Rate, Destination::Lfo2Rate][index];
    let title = ["LFO 1", "LFO 2"][index];
    source_panel(ui, rect, view, title, source, |ui| {
        displays::lfo(ui, vec2(190.0, 44.0), lfo.shape.value(), view.lfo_phases[index], color);
        ui.horizontal(|ui| {
            knob(ui, view, &lfo.rate, "Rate", color, rate);
            ui.vertical(|ui| {
                combo(ui, view, &lfo.shape, 112.0);
                combo(ui, view, &lfo.sync, 112.0).on_hover_text("Lock to the project tempo");
                toggle(ui, view, &lfo.retrigger, "Retrigger")
                    .on_hover_text("Restart on each new note");
            });
        });
    });
}

fn draw_slot(ui: &mut Ui, view: &View, slot: &SlotParams) {
    ui.horizontal(|ui| {
        combo(ui, view, &slot.source, 84.0);
        amount_bar(ui, view, &slot.amount, vec2(110.0, 18.0), source_color(slot.source.value()));
        combo(ui, view, &slot.destination, 98.0);
        let clear = ui.add_sized([20.0, 18.0], egui::Button::new("x").sense(Sense::click()));
        if clear.on_hover_text("Clear").clicked() {
            slot.load(view.setter, Slot::EMPTY);
        }
    });
}

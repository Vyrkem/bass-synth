//! Editor: one tab per part of the synth, over the modulation sources, which
//! stay visible to be dragged onto the knobs of any tab.

mod displays;
mod widgets;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Align2, Color32, FontId, Rect, Sense, Ui, pos2, vec2};
use nih_plug_egui::create_egui_editor;

use crate::modulation::{Destination, SLOT_COUNT, SOURCE_COUNT, Slot, Source};
use crate::params::{EDITOR_SIZE, OscParams, SlotParams, SynthParams, SynthStatus};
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
pub const DISTORTION: Color32 = Color32::from_rgb(255, 122, 92);
pub const CHORUS: Color32 = Color32::from_rgb(122, 162, 255);
pub const NEUTRAL: Color32 = Color32::from_rgb(196, 202, 212);

pub fn source_color(source: Source) -> Color32 {
    match source {
        Source::None => DIM,
        Source::Envelope => Color32::from_rgb(255, 178, 66),
        Source::Lfo1 => Color32::from_rgb(64, 214, 208),
        Source::Lfo2 => Color32::from_rgb(255, 112, 158),
        Source::Adsr => Color32::from_rgb(255, 236, 110),
        Source::Note => Color32::from_rgb(178, 214, 90),
    }
}

const HISTORY: usize = 160;
const GAP: f32 = 8.0;
const TITLE_HEIGHT: f32 = 22.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Osc,
    Fx,
    Matrix,
    Global,
}

#[derive(Default)]
struct EditorMemory {
    tab: Tab,
    /// LFO shown in the shared panel.
    lfo: usize,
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

fn draw(ui: &mut Ui, view: &View, memory: &mut EditorMemory, note: i32, level: f32) {
    let full = Rect::from_min_size(
        ui.max_rect().min,
        vec2(EDITOR_SIZE.0 as f32, EDITOR_SIZE.1 as f32),
    )
    .shrink(GAP);
    let rows = split_rows(full, &[40.0, 268.0, 152.0]);

    draw_top_bar(ui, rows[0], view, &mut memory.tab, note, level);
    match memory.tab {
        Tab::Osc => draw_osc_tab(ui, rows[1], view),
        Tab::Fx => draw_fx_tab(ui, rows[1], view),
        Tab::Matrix => draw_matrix_tab(ui, rows[1], view),
        Tab::Global => draw_global_tab(ui, rows[1], view),
    }
    // On every tab, so that sources can be dragged onto any knob.
    draw_sources(ui, rows[2], view, memory);
}

fn draw_osc_tab(ui: &mut Ui, rect: Rect, view: &View) {
    let p = view.params;
    let row = split_columns(rect, &[278.0, 278.0, 134.0, 250.0]);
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
            .on_hover_text("The sub skips drive, filter and effects: clean, mono low end");
    });
    draw_filter(ui, row[3], view);
}

fn draw_fx_tab(ui: &mut Ui, rect: Rect, view: &View) {
    let row = split_columns(rect, &[572.0, 384.0]);
    draw_distortion(ui, row[0], view);
    draw_chorus(ui, row[1], view);
}

fn draw_matrix_tab(ui: &mut Ui, rect: Rect, view: &View) {
    panel(ui, rect, "MATRIX", NEUTRAL, |ui| {
        for slot in &view.params.mods {
            draw_slot(ui, view, slot);
        }
    });
}

fn draw_global_tab(ui: &mut Ui, rect: Rect, view: &View) {
    let p = view.params;
    let row = split_columns(rect, &[478.0, 478.0]);
    let option = |ui: &mut Ui, param: &BoolParam, label: &str, help: &str| {
        toggle(ui, view, param, label);
        ui.label(egui::RichText::new(help).size(12.0).color(DIM));
        ui.add_space(12.0);
    };
    let knob_option = |ui: &mut Ui, knob: &dyn Fn(&mut Ui), help: &str| {
        ui.horizontal(|ui| {
            knob(ui);
            ui.label(egui::RichText::new(help).size(12.0).color(DIM));
        });
        ui.add_space(8.0);
    };
    panel(ui, row[0], "TRACKING", NEUTRAL, |ui| {
        ui.add_space(6.0);
        option(ui, &p.snap, "Snap", "Plays exact semitones. Bends, slides and vibrato are lost.");
        knob_option(
            ui,
            &|ui| {
                knob(ui, view, &p.repeat, "Repeat", NEUTRAL, Destination::None);
            },
            "How easily playing the same note again restarts it.\nLower it if notes trigger twice, raise it if some are missed.",
        );
    });
    panel(ui, row[1], "MIDI", NEUTRAL, |ui| {
        ui.add_space(6.0);
        option(ui, &p.midi_out, "MIDI out", "Sends the notes you play to other instruments.");
        knob_option(
            ui,
            &|ui| {
                knob(ui, view, &p.midi_octave, "Octave", NEUTRAL, Destination::None);
            },
            "Shifts the notes sent, not the sound of this synth.",
        );
        option(
            ui,
            &p.midi_bend,
            "Bends",
            "Sends slides as pitch bend. Set the other synth to +/-2 semitones.",
        );
    });
}

fn draw_sources(ui: &mut Ui, rect: Rect, view: &View, memory: &mut EditorMemory) {
    let p = view.params;
    let row = split_columns(rect, &[266.0, 266.0, 266.0, 142.0]);
    let title = source_panel(ui, row[0], "FOLLOWER", Source::Envelope, |ui| {
        displays::envelope(ui, vec2(252.0, 44.0), &memory.envelope, p.gate.value());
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
    draw_adsr(ui, row[1], view);
    draw_lfos(ui, row[2], view, &mut memory.lfo);
    panel(ui, row[3], "VOICE", NEUTRAL, |ui| {
        ui.horizontal(|ui| {
            knob(ui, view, &p.synth_level, "Synth", NEUTRAL, Destination::Volume);
            knob(ui, view, &p.dry_level, "Dry", NEUTRAL, Destination::None);
        });
        ui.horizontal(|ui| {
            knob(ui, view, &p.glide, "Glide", NEUTRAL, Destination::None);
            knob(ui, view, &p.dynamics, "Dynamics", NEUTRAL, Destination::None);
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

fn draw_top_bar(
    ui: &mut Ui,
    rect: Rect,
    view: &View,
    tab: &mut Tab,
    note: i32,
    level: f32,
) {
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

    let tabs = Rect::from_min_size(rect.left_top() + vec2(136.0, 0.0), vec2(272.0, rect.height()));
    draw_tabs(ui, tabs, view, tab);

    let browser = Rect::from_center_size(rect.left_center() + vec2(556.0, 0.0), vec2(250.0, 26.0));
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
                .width(170.0)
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

fn draw_tabs(ui: &mut Ui, rect: Rect, view: &View, current: &mut Tab) {
    let p = view.params;
    let effects = [&p.distortion.on, &p.chorus.on].iter().filter(|on| on.value()).count();
    let routed = view
        .slots
        .iter()
        .filter(|s| s.source != Source::None && s.destination != Destination::None)
        .count();
    let dragging = egui::DragAndDrop::has_payload_of_type::<Source>(ui.ctx());

    // The number tells what is active on a tab without opening it.
    let tabs = [
        (Tab::Osc, "OSC", 0),
        (Tab::Fx, "FX", effects),
        (Tab::Matrix, "MATRIX", routed),
        (Tab::Global, "GLOBAL", 0),
    ];
    for (rect, (tab, name, active)) in split_columns(rect, &[52.0, 52.0, 78.0, 66.0]).into_iter().zip(tabs) {
        let response = ui.interact(rect, ui.id().with(("tab", name)), Sense::click());
        // Hovering with a source in hand opens the tab, to drop it there.
        if response.clicked() || (dragging && response.contains_pointer()) {
            *current = tab;
        }
        let selected = *current == tab;
        let color = if selected || response.hovered() { TEXT } else { DIM };
        let text = if active > 0 { format!("{name} {active}") } else { name.to_string() };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(13.0),
            color,
        );
        if selected {
            let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max);
            ui.painter().rect_filled(line, 1.0, OSC_A);
        }
    }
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

fn draw_distortion(ui: &mut Ui, rect: Rect, view: &View) {
    let d = &view.params.distortion;
    panel(ui, rect, "DISTORTION", DISTORTION, |ui| {
        ui.horizontal(|ui| {
            displays::distortion(ui, vec2(280.0, 228.0), view, DISTORTION);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                toggle(ui, view, &d.on, "On");
                ui.add_space(8.0);
                choice_row(ui, view, &d.mode, 252.0, DISTORTION);
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    knob(ui, view, &d.mid, "Mid", DISTORTION, Destination::DistortionMid);
                    knob(ui, view, &d.high, "High", DISTORTION, Destination::DistortionHigh);
                    knob(ui, view, &d.low_split, "Low split", DISTORTION, Destination::None)
                        .on_hover_text("Everything below stays clean");
                    knob(ui, view, &d.high_split, "High split", DISTORTION, Destination::None);
                });
            });
        });
    });
}

fn draw_chorus(ui: &mut Ui, rect: Rect, view: &View) {
    let c = &view.params.chorus;
    panel(ui, rect, "CHORUS", CHORUS, |ui| {
        displays::chorus(ui, vec2(368.0, 100.0), c, CHORUS);
        ui.add_space(8.0);
        toggle(ui, view, &c.on, "On");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            knob(ui, view, &c.rate, "Rate", CHORUS, Destination::None);
            knob(ui, view, &c.depth, "Depth", CHORUS, Destination::None);
            knob(ui, view, &c.mix, "Mix", CHORUS, Destination::ChorusMix);
        });
    });
}

fn draw_adsr(ui: &mut Ui, rect: Rect, view: &View) {
    let a = &view.params.adsr;
    let color = source_color(Source::Adsr);
    source_panel(ui, rect, "ADSR", Source::Adsr, |ui| {
        let live = view.sources[Source::Adsr as usize];
        displays::adsr(ui, vec2(252.0, 44.0), a, live, color);
        ui.horizontal(|ui| {
            knob(ui, view, &a.attack, "Attack", color, Destination::None);
            knob(ui, view, &a.decay, "Decay", color, Destination::None);
            knob(ui, view, &a.sustain, "Sustain", color, Destination::None);
            knob(ui, view, &a.release, "Release", color, Destination::None);
        });
    });
    let corner = Rect::from_min_size(rect.right_top() + vec2(-86.0, 3.0), vec2(82.0, 20.0));
    ui.allocate_new_ui(egui::UiBuilder::new().id_salt("amp").max_rect(corner), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            toggle(ui, view, &a.amp, "To volume")
                .on_hover_text("The ADSR shapes the volume, instead of the string");
        });
    });
}

/// Both LFOs share a panel: click a chip to show one, drag it to route it.
fn draw_lfos(ui: &mut Ui, rect: Rect, view: &View, shown: &mut usize) {
    let titles = ["LFO 1", "LFO 2"];
    let sources = [Source::Lfo1, Source::Lfo2];
    let index = (*shown).min(1);
    let color = source_color(sources[index]);
    let lfo = &view.params.lfos[index];
    let rate = [Destination::Lfo1Rate, Destination::Lfo2Rate][index];

    panel(ui, rect, "", NEUTRAL, |ui| {
        ui.push_id(titles[index], |ui| {
            displays::lfo(ui, vec2(252.0, 44.0), lfo.shape.value(), view.lfo_phases[index], color);
            ui.horizontal(|ui| {
                knob(ui, view, &lfo.rate, "Rate", color, rate);
                ui.vertical(|ui| {
                    combo(ui, view, &lfo.shape, 170.0);
                    combo(ui, view, &lfo.sync, 170.0).on_hover_text("Lock to the project tempo");
                    toggle(ui, view, &lfo.retrigger, "Retrigger")
                        .on_hover_text("Restart on each note");
                });
            });
        });
    });
    for i in 0..2 {
        let left = rect.left_top() + vec2(6.0 + 66.0 * i as f32, 4.0);
        let chip = Rect::from_min_size(left, vec2(60.0, 18.0));
        if source_chip(ui, chip, titles[i], sources[i]).clicked() {
            *shown = i;
        }
        if i == index {
            let line = Rect::from_min_max(pos2(chip.left(), chip.bottom() - 2.0), chip.max);
            ui.painter().rect_filled(line, 1.0, color);
        }
    }
}

fn draw_slot(ui: &mut Ui, view: &View, slot: &SlotParams) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 24.0;
        combo(ui, view, &slot.source, 160.0);
        amount_bar(ui, view, &slot.amount, vec2(500.0, 24.0), source_color(slot.source.value()));
        combo(ui, view, &slot.destination, 180.0);
        let clear = ui.add_sized([24.0, 24.0], egui::Button::new("x").sense(Sense::click()));
        if clear.on_hover_text("Clear").clicked() {
            slot.load(view.setter, Slot::EMPTY);
        }
    });
}

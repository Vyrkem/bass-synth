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
use crate::neck::Sound;
use crate::params::{EDITOR_SIZE, OscParams, PartParams, SlotParams, SynthParams, SynthStatus};
use crate::dsp::Tracking;
use crate::presets::PRESETS;
use crate::user_presets::{Library, Values};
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
pub const COMPRESSOR: Color32 = Color32::from_rgb(240, 196, 92);
pub const EQ: Color32 = Color32::from_rgb(132, 214, 120);
pub const REVERB: Color32 = Color32::from_rgb(200, 150, 240);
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
    Midi,
    Global,
}

#[derive(Default)]
struct EditorMemory {
    tab: Tab,
    /// LFO shown in the shared panel.
    lfo: usize,
    envelope: VecDeque<f32>,
    library: Library,
    /// The window to save a preset, when open.
    saving: Option<Saving>,
}

struct Saving {
    name: String,
    /// "Delete" was clicked once.
    deleting: bool,
    just_opened: bool,
    error: String,
}

/// Everything the widgets need, read once per frame.
pub struct View<'a> {
    pub setter: &'a ParamSetter<'a>,
    pub params: &'a SynthParams,
    pub slots: [Slot; SLOT_COUNT],
    pub sources: [f32; SOURCE_COUNT],
    pub playing: bool,
    /// Note being played.
    pub note: Option<i32>,
    pub cutoff_hz: f32,
    pub compression_db: f32,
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
        |ctx, memory: &mut EditorMemory| {
            apply_style(ctx);
            memory.library.refresh();
            memory.saving = None;
        },
        move |ctx, setter, memory| {
            let load = |value: &atomic_float::AtomicF32| value.load(Ordering::Relaxed);
            let note = status.midi_note.load(Ordering::Relaxed);
            let view = View {
                setter,
                params: &params,
                slots: std::array::from_fn(|i| params.mods[i].slot()),
                sources: std::array::from_fn(|i| load(&status.sources[i])),
                playing: note != i32::MIN,
                note: (note != i32::MIN).then_some(note),
                cutoff_hz: load(&status.cutoff_hz),
                compression_db: load(&status.compression_db),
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

    draw_top_bar(ui, rows[0], view, memory, note, level);
    match memory.tab {
        Tab::Osc => draw_osc_tab(ui, rows[1], view),
        Tab::Fx => draw_fx_tab(ui, rows[1], view),
        Tab::Matrix => draw_matrix_tab(ui, rows[1], view),
        Tab::Midi => draw_midi_tab(ui, rows[1], view),
        Tab::Global => draw_global_tab(ui, rows[1], view, memory),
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
    // In the order of the signal.
    let rows = split_rows(rect, &[130.0, 130.0]);
    let row = split_columns(rows[0], &[446.0, 510.0]);
    draw_distortion(ui, row[0], view);
    draw_compressor(ui, row[1], view);
    let row = split_columns(rows[1], &[474.0, 206.0, 268.0]);
    draw_eq(ui, row[0], view);
    draw_chorus(ui, row[1], view);
    draw_reverb(ui, row[2], view);
}

fn draw_matrix_tab(ui: &mut Ui, rect: Rect, view: &View) {
    panel(ui, rect, "MATRIX", NEUTRAL, |ui| {
        for slot in &view.params.mods {
            draw_slot(ui, view, slot);
        }
    });
}

fn draw_global_tab(ui: &mut Ui, rect: Rect, view: &View, memory: &mut EditorMemory) {
    let p = view.params;
    let row = split_columns(rect, &[478.0, 478.0]);
    panel(ui, row[1], "BASS", NEUTRAL, |ui| {
        ui.add_space(6.0);
        choice_row(ui, view, &p.strings, 240.0, NEUTRAL);
        let help = "Strings of your bass. With 4, nothing below a drop D is taken for a note.";
        ui.label(egui::RichText::new(help).size(12.0).color(DIM));
        ui.add_space(8.0);
        draw_neck(ui, row[1].width() - 14.0, view, memory);
    });
    panel(ui, row[0], "TRACKING", NEUTRAL, |ui| {
        ui.add_space(6.0);
        choice_row(ui, view, &p.tracking, 240.0, NEUTRAL);
        let help = match p.tracking.value() {
            Tracking::Fast => "Quickest response. Mute each string before the next note.",
            Tracking::Normal => "Balance between response and tolerance.",
            Tracking::Tolerant => "Fewer stray notes when strings overlap, but a little later.",
        };
        ui.label(egui::RichText::new(help).size(12.0).color(DIM));
        ui.add_space(12.0);
        option(ui, view, &p.snap, "Snap", "Plays exact semitones. Bends, slides and vibrato are lost.");
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Scale").size(12.0));
            combo(ui, view, &p.key, 60.0);
            combo(ui, view, &p.scale, 170.0);
        });
        let help = "Corrects wrong notes, whatever the preset. Bends and slides are lost too.";
        ui.label(egui::RichText::new(help).size(12.0).color(DIM));
        ui.add_space(8.0);
        knob_option(
            ui,
            view,
            &p.repeat,
            "Repeat",
            "How easily playing the same note again restarts it.\nLower it if notes trigger twice, raise it if some are missed.",
        );
    });
}

/// The split of the neck, and the sound of each part.
fn draw_neck(ui: &mut Ui, width: f32, view: &View, memory: &mut EditorMemory) {
    let neck = &view.params.neck;
    let split = neck.split.value();
    toggle(ui, view, &neck.split, "Split");
    let help = "Gives each part of the neck its own sound. The pitch decides, not the string.";
    ui.label(egui::RichText::new(help).size(12.0).color(DIM));
    displays::neck(ui, vec2(width, 50.0), view, split, OSC_A, OSC_B);
    if !split {
        return;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        part_sound(ui, view, memory, "LOW", OSC_A, &neck.parts[0]);
        ui.add_space(12.0);
        knob(ui, view, &neck.split_note, "Split at", NEUTRAL, Destination::None)
            .on_hover_text("First note of the high part");
        ui.add_space(12.0);
        part_sound(ui, view, memory, "HIGH", OSC_B, &neck.parts[1]);
    });
}

/// Menu with the current sound, the dry bass, and every preset.
fn part_sound(
    ui: &mut Ui,
    view: &View,
    memory: &mut EditorMemory,
    title: &str,
    color: Color32,
    part: &PartParams,
) {
    let sound = part.sound.value();
    let patch = part.saved.read().map(|saved| saved.0.clone()).unwrap_or_default();
    let is_patch = |name: &str| sound == Sound::Patch && patch == name;
    let selected = match sound {
        Sound::Patch => patch.as_str(),
        _ => Sound::variants()[sound.to_index()],
    };
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).size(12.0).color(color));
        let list = egui::ComboBox::from_id_salt(title)
            .selected_text(selected)
            .width(160.0)
            .height(440.0)
            .truncate()
            .show_ui(ui, |ui| {
                for choice in [Sound::Current, Sound::Dry] {
                    let name = Sound::variants()[choice.to_index()];
                    if ui.selectable_label(sound == choice, name).clicked() {
                        widgets::choose(view, &part.sound, choice);
                    }
                }
                ui.separator();
                for preset in &PRESETS {
                    if ui.selectable_label(is_patch(preset.name), preset.name).clicked() {
                        let saved = (preset.name.to_string(), Values::new());
                        view.params.set_part_patch(view.setter, part, saved);
                    }
                }
                if !memory.library.names().is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new("MY PRESETS").size(11.0).color(DIM));
                }
                for name in memory.library.names() {
                    if ui.selectable_label(is_patch(name), name).clicked() {
                        match memory.library.load(name) {
                            Ok(values) => {
                                let saved = (name.clone(), values);
                                view.params.set_part_patch(view.setter, part, saved);
                            }
                            Err(error) => memory.saving = Some(Saving::new(name.clone(), error)),
                        }
                    }
                }
            });
        if list.response.clicked() {
            memory.library.refresh();
        }
    });
}

fn draw_midi_tab(ui: &mut Ui, rect: Rect, view: &View) {
    let m = &view.params.midi;
    let neck = &view.params.neck;
    let row = split_columns(rect, &[398.0, 558.0]);
    panel(ui, row[0], "OUTPUT", NEUTRAL, |ui| {
        ui.add_space(6.0);
        option(ui, view, &m.on, "MIDI out", "Sends the notes you play to other instruments.");
        option(ui, view, &m.bend, "Bends", "Sends slides as pitch bend.");
        knob_option(ui, view, &m.bend_range, "Range", "Bend range, in semitones.\nSet the same on the other instrument.");
        knob_option(ui, view, &m.velocity, "Velocity", "How much the velocity follows your playing.\nAt zero, every note is equally loud.");
    });
    panel(ui, row[1], "NECK", NEUTRAL, |ui| {
        ui.add_space(6.0);
        let help = "Sends the low and high notes to two channels. The pitch decides, not the string.";
        option(ui, view, &neck.split, "Split", help);
        displays::neck(ui, vec2(row[1].width() - 14.0, 62.0), view, m.on.value(), OSC_A, OSC_B);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let split = neck.split.value();
            zone(ui, view, if split { "LOW" } else { "ALL NOTES" }, OSC_A, &m.channel, &m.octave);
            if split {
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.add_space(20.0);
                    knob(ui, view, &neck.split_note, "Split at", NEUTRAL, Destination::None)
                        .on_hover_text("First note of the high part");
                });
                ui.add_space(24.0);
                zone(ui, view, "HIGH", OSC_B, &m.high_channel, &m.high_octave);
            }
        });
    });
}

/// Where a part of the neck is sent.
fn zone(ui: &mut Ui, view: &View, title: &str, color: Color32, channel: &IntParam, octave: &IntParam) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).size(12.0).color(color));
        ui.horizontal(|ui| {
            let label = format!("Channel {}", channel.value());
            knob(ui, view, channel, &label, color, Destination::None);
            // With its sign, except for zero.
            let label = match octave.value() {
                0 => "Octave 0".to_string(),
                shift => format!("Octave {shift:+}"),
            };
            knob(ui, view, octave, &label, color, Destination::None)
                .on_hover_text("Shifts the notes sent, not the sound of this synth");
        });
    });
}

/// Switch with its explanation below.
fn option(ui: &mut Ui, view: &View, param: &BoolParam, label: &str, help: &str) {
    toggle(ui, view, param, label);
    ui.label(egui::RichText::new(help).size(12.0).color(DIM));
    ui.add_space(12.0);
}

/// Knob with its explanation beside.
fn knob_option<P: Param>(ui: &mut Ui, view: &View, param: &P, label: &str, help: &str) {
    ui.horizontal(|ui| {
        knob(ui, view, param, label, NEUTRAL, Destination::None);
        ui.label(egui::RichText::new(help).size(12.0).color(DIM));
    });
    ui.add_space(8.0);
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

fn note_name(note: i32) -> String {
    const NAMES: [&str; 12] =
        ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[note.rem_euclid(12) as usize], note.div_euclid(12) - 1)
}

fn draw_top_bar(
    ui: &mut Ui,
    rect: Rect,
    view: &View,
    memory: &mut EditorMemory,
    note: i32,
    level: f32,
) {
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
        note_name(note)
    };
    painter.text(
        rect.right_center() - vec2(14.0, 0.0),
        Align2::RIGHT_CENTER,
        name,
        FontId::proportional(24.0),
        TEXT,
    );

    let tabs = Rect::from_min_size(rect.left_top() + vec2(126.0, 0.0), vec2(296.0, rect.height()));
    draw_tabs(ui, tabs, view, &mut memory.tab);

    let browser = Rect::from_min_size(rect.left_top() + vec2(428.0, 7.0), vec2(262.0, 26.0));
    ui.allocate_new_ui(egui::UiBuilder::new().id_salt("presets").max_rect(browser), |ui| {
        ui.horizontal_centered(|ui| draw_browser(ui, view, memory));
    });
    draw_saving(ui.ctx(), browser.left_bottom() + vec2(0.0, 6.0), view, memory);
}

/// Factory presets, then those of the player.
fn draw_browser(ui: &mut Ui, view: &View, memory: &mut EditorMemory) {
    let current = preset_name(view);
    let library = &mut memory.library;
    let count = PRESETS.len() + library.names().len();
    let index = PRESETS
        .iter()
        .map(|preset| preset.name)
        .chain(library.names().iter().map(String::as_str))
        .position(|name| name == current);

    let mut chosen = None;
    if ui.add_sized([26.0, 24.0], egui::Button::new("<")).clicked() {
        chosen = Some(index.map_or(0, |index| (index + count - 1) % count));
    }
    let list = egui::ComboBox::from_id_salt("preset")
        .selected_text(&current)
        .width(138.0)
        .height(440.0)
        .truncate()
        .show_ui(ui, |ui| {
            for (i, preset) in PRESETS.iter().enumerate() {
                if ui.selectable_label(Some(i) == index, preset.name).clicked() {
                    chosen = Some(i);
                }
            }
            if !library.names().is_empty() {
                ui.separator();
                ui.label(egui::RichText::new("MY PRESETS").size(11.0).color(DIM));
            }
            for (i, name) in (PRESETS.len()..).zip(library.names()) {
                if ui.selectable_label(Some(i) == index, name).clicked() {
                    chosen = Some(i);
                }
            }
        });
    if ui.add_sized([26.0, 24.0], egui::Button::new(">")).clicked() {
        chosen = Some(index.map_or(0, |index| (index + 1) % count));
    }

    if let Some(i) = chosen {
        memory.saving = None;
        if let Some(preset) = PRESETS.get(i) {
            view.params.load_preset(view.setter, preset);
        } else if let Some(name) = library.names().get(i - PRESETS.len()).cloned() {
            match library.load(&name) {
                Ok(sound) => view.params.load_sound(view.setter, &name, &sound),
                Err(error) => memory.saving = Some(Saving::new(name, error)),
            }
        }
    }
    // Another instance may have saved something since. After `chosen` is used,
    // since this can move the presets.
    if list.response.clicked() {
        library.refresh();
    }

    if ui.add_sized([46.0, 24.0], egui::Button::new("Save")).clicked() {
        memory.saving = match memory.saving {
            Some(_) => None,
            None if library.contains(&current) => Some(Saving::new(current, String::new())),
            None => Some(Saving::new(library.free_name(&current), String::new())),
        };
    }
}

fn preset_name(view: &View) -> String {
    view.params.preset_name.read().map(|name| name.clone()).unwrap_or_default()
}

impl Saving {
    fn new(name: String, error: String) -> Self {
        Self { name, deleting: false, just_opened: true, error }
    }
}

/// Every action works with the mouse alone: on Linux, some hosts keep the
/// keyboard for themselves.
fn draw_saving(ctx: &egui::Context, position: egui::Pos2, view: &View, memory: &mut EditorMemory) {
    let Some(saving) = &mut memory.saving else { return };
    let library = &mut memory.library;
    let mut save_as = None;
    let mut close = false;

    let area = egui::Area::new(egui::Id::new("saving")).order(egui::Order::Foreground);
    area.fixed_pos(position).show(ctx, |ui| {
        let frame = egui::Frame::popup(ui.style()).inner_margin(10.0);
        frame.show(ui, |ui| {
            ui.set_width(262.0);
            ui.label(egui::RichText::new("SAVE THIS SOUND").size(12.0).color(DIM));
            let field = ui.add(egui::TextEdit::singleline(&mut saving.name).desired_width(254.0));
            if std::mem::take(&mut saving.just_opened) {
                field.request_focus();
            }
            if field.changed() {
                saving.deleting = false;
                saving.error.clear();
            }
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));

            let name = saving.name.trim().to_string();
            let exists = library.contains(&name);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button(if exists { "Replace" } else { "Save" }).clicked() || enter {
                    save_as = Some(name.clone());
                }
                if exists {
                    if ui.button("Save a copy").clicked() {
                        save_as = Some(library.free_name(&name));
                    }
                    let label = if saving.deleting { "Really delete?" } else { "Delete" };
                    if ui.button(label).clicked() {
                        if !saving.deleting {
                            saving.deleting = true;
                        } else if let Err(error) = library.delete(&name) {
                            saving.error = error;
                        } else {
                            close = true;
                        }
                    }
                }
                close |= ui.button("Cancel").clicked();
            });
            if !saving.error.is_empty() {
                let color = Color32::from_rgb(240, 90, 80);
                ui.label(egui::RichText::new(&saving.error).size(12.0).color(color));
            }
        });
    });

    if let Some(name) = save_as {
        match library.save(&name, &view.params.sound()) {
            Ok(name) => {
                view.params.set_preset_name(&name);
                close = true;
            }
            Err(error) => saving.error = error,
        }
    }
    if close || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        memory.saving = None;
    }
}

fn draw_tabs(ui: &mut Ui, rect: Rect, view: &View, current: &mut Tab) {
    let p = view.params;
    let switches =
        [&p.distortion.on, &p.compressor.on, &p.eq.on, &p.chorus.on, &p.reverb.on];
    let effects = switches.iter().filter(|on| on.value()).count();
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
        (Tab::Midi, "MIDI", 0),
        (Tab::Global, "GLOBAL", 0),
    ];
    for (rect, (tab, name, active)) in split_columns(rect, &[44.0, 44.0, 74.0, 44.0, 58.0]).into_iter().zip(tabs) {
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

/// Panel of an effect, with its switch in the corner.
fn effect_panel(
    ui: &mut Ui,
    rect: Rect,
    view: &View,
    title: &str,
    color: Color32,
    on: &BoolParam,
    contents: impl FnOnce(&mut Ui),
) {
    panel(ui, rect, title, color, contents);
    corner(ui, rect, title, |ui| {
        toggle(ui, view, on, "On");
    });
}

/// Controls in the top right corner of a panel.
fn corner(ui: &mut Ui, panel: Rect, id: &str, contents: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_min_size(panel.right_top() + vec2(-86.0, 3.0), vec2(82.0, 20.0));
    ui.allocate_new_ui(egui::UiBuilder::new().id_salt((id, "corner")).max_rect(rect), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), contents);
    });
}

fn draw_distortion(ui: &mut Ui, rect: Rect, view: &View) {
    let d = &view.params.distortion;
    effect_panel(ui, rect, view, "DISTORTION", DISTORTION, &d.on, |ui| {
        ui.horizontal(|ui| {
            displays::distortion(ui, vec2(168.0, 100.0), view, DISTORTION);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                choice_row(ui, view, &d.mode, 252.0, DISTORTION);
                ui.add_space(12.0);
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

fn draw_compressor(ui: &mut Ui, rect: Rect, view: &View) {
    let c = &view.params.compressor;
    effect_panel(ui, rect, view, "COMPRESSOR", COMPRESSOR, &c.on, |ui| {
        ui.horizontal(|ui| {
            displays::compressor(ui, vec2(168.0, 100.0), view, COMPRESSOR);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(36.0);
                ui.horizontal(|ui| {
                    knob(ui, view, &c.threshold, "Threshold", COMPRESSOR, Destination::None)
                        .on_hover_text("Louder than this is turned down");
                    knob(ui, view, &c.ratio, "Ratio", COMPRESSOR, Destination::None);
                    knob(ui, view, &c.attack, "Attack", COMPRESSOR, Destination::None)
                        .on_hover_text("Slower lets more of the pluck through");
                    knob(ui, view, &c.release, "Release", COMPRESSOR, Destination::None);
                    knob(ui, view, &c.makeup, "Gain", COMPRESSOR, Destination::None);
                });
            });
        });
    });
}

fn draw_eq(ui: &mut Ui, rect: Rect, view: &View) {
    let e = &view.params.eq;
    effect_panel(ui, rect, view, "EQ", EQ, &e.on, |ui| {
        displays::eq(ui, vec2(rect.width() - 14.0, 40.0), e, EQ);
        ui.horizontal(|ui| {
            knob(ui, view, &e.low_gain, "Low", EQ, Destination::None);
            knob(ui, view, &e.low_freq, "Low freq", EQ, Destination::None);
            knob(ui, view, &e.mid_gain, "Mid", EQ, Destination::None);
            knob(ui, view, &e.mid_freq, "Mid freq", EQ, Destination::None);
            knob(ui, view, &e.mid_q, "Mid Q", EQ, Destination::None)
                .on_hover_text("Higher is narrower");
            knob(ui, view, &e.high_gain, "High", EQ, Destination::None);
            knob(ui, view, &e.high_freq, "High freq", EQ, Destination::None);
        });
    });
}

fn draw_chorus(ui: &mut Ui, rect: Rect, view: &View) {
    let c = &view.params.chorus;
    effect_panel(ui, rect, view, "CHORUS", CHORUS, &c.on, |ui| {
        displays::chorus(ui, vec2(rect.width() - 14.0, 40.0), c, CHORUS);
        ui.horizontal(|ui| {
            knob(ui, view, &c.rate, "Rate", CHORUS, Destination::None);
            knob(ui, view, &c.depth, "Depth", CHORUS, Destination::None);
            knob(ui, view, &c.mix, "Mix", CHORUS, Destination::ChorusMix);
        });
    });
}

fn draw_reverb(ui: &mut Ui, rect: Rect, view: &View) {
    let r = &view.params.reverb;
    effect_panel(ui, rect, view, "REVERB", REVERB, &r.on, |ui| {
        displays::reverb(ui, vec2(rect.width() - 14.0, 40.0), r, REVERB);
        ui.horizontal(|ui| {
            knob(ui, view, &r.decay, "Decay", REVERB, Destination::None);
            knob(ui, view, &r.damp, "Damp", REVERB, Destination::None)
                .on_hover_text("Highs above this die out faster");
            knob(ui, view, &r.low_cut, "Low cut", REVERB, Destination::None)
                .on_hover_text("No reverb below this: keeps the low end clear");
            knob(ui, view, &r.mix, "Mix", REVERB, Destination::ReverbMix);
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
    corner(ui, rect, "ADSR", |ui| {
        toggle(ui, view, &a.amp, "To volume")
            .on_hover_text("The ADSR shapes the volume, instead of the string");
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

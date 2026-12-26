//! Controls bound to parameters.

use std::f32::consts::PI;

use nih_plug::prelude::*;
use nih_plug_egui::egui::{
    self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2,
    pos2, vec2,
};

use super::{DIM, INSET, LINE, TEXT, View, source_color};
use crate::modulation::{Destination, Source};

const KNOB_SIZE: Vec2 = vec2(60.0, 60.0);
const RADIUS: f32 = 16.0;
/// Angles from the vertical, clockwise.
const ANGLE_MIN: f32 = -0.75 * PI;
const ANGLE_MAX: f32 = 0.75 * PI;
/// Drag distance for the full range, and with Shift held.
const DRAG_PIXELS: f32 = 180.0;
const FINE_DRAG_PIXELS: f32 = 1800.0;

/// Handles drag (Shift = fine) and double-click (reset) on a control.
/// `delta` picks the useful axis, positive upwards.
fn edit<P: Param>(ui: &Ui, view: &View, param: &P, response: &Response, delta: fn(Vec2) -> f32) {
    let setter = view.setter;
    if response.drag_started_by(PointerButton::Primary) {
        setter.begin_set_parameter(param);
        // Kept apart from the parameter, which rounds stepped values.
        let start = param.unmodulated_normalized_value();
        ui.data_mut(|data| data.insert_temp(response.id, start));
    }
    if response.dragged_by(PointerButton::Primary) {
        let fine = ui.input(|input| input.modifiers.shift);
        let range = if fine { FINE_DRAG_PIXELS } else { DRAG_PIXELS };
        let old = ui
            .data(|data| data.get_temp(response.id))
            .unwrap_or_else(|| param.unmodulated_normalized_value());
        let new = (old + delta(response.drag_delta()) / range).clamp(0.0, 1.0);
        ui.data_mut(|data| data.insert_temp(response.id, new));
        if new != old {
            setter.set_parameter_normalized(param, new);
        }
    }
    if response.drag_stopped_by(PointerButton::Primary) {
        setter.end_set_parameter(param);
    }
    if response.double_clicked() {
        setter.begin_set_parameter(param);
        setter.set_parameter_normalized(param, param.default_normalized_value());
        setter.end_set_parameter(param);
    }
}

/// Where the value arc starts: at zero for parameters that go negative.
fn zero_position<P: Param>(param: &P) -> f32 {
    // SAFETY: the pointers come from `param`, which is borrowed here.
    match param.as_ptr() {
        ParamPtr::FloatParam(p) => unsafe {
            if (*p).preview_plain(0.0) < 0.0 { (*p).preview_normalized(0.0) } else { 0.0 }
        },
        ParamPtr::IntParam(p) => unsafe {
            if (*p).preview_plain(0.0) < 0 { (*p).preview_normalized(0) } else { 0.0 }
        },
        _ => 0.0,
    }
}

fn on_circle(center: Pos2, radius: f32, normalized: f32) -> Pos2 {
    let angle = ANGLE_MIN + (ANGLE_MAX - ANGLE_MIN) * normalized;
    center + radius * vec2(angle.sin(), -angle.cos())
}

fn arc(ui: &Ui, center: Pos2, radius: f32, from: f32, to: f32, stroke: Stroke) {
    const STEPS: usize = 32;
    let points = (0..=STEPS)
        .map(|i| on_circle(center, radius, from + (to - from) * i as f32 / STEPS as f32))
        .collect();
    ui.painter().add(egui::Shape::line(points, stroke));
}

/// Knob with its modulation ring: the outer arc is the range swept by the
/// matrix, the dot the value heard now. Accepts dropped sources.
pub fn knob<P: Param>(
    ui: &mut Ui,
    view: &View,
    param: &P,
    label: &str,
    color: Color32,
    destination: Destination,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(KNOB_SIZE, Sense::click_and_drag());
    edit(ui, view, param, &response, |delta| -delta.y + 0.5 * delta.x);

    let center = pos2(rect.center().x, rect.top() + 24.0);
    let value = param.unmodulated_normalized_value();
    let origin = zero_position(param);
    arc(ui, center, RADIUS, 0.0, 1.0, Stroke::new(3.0_f32, INSET));
    arc(ui, center, RADIUS, origin, value, Stroke::new(3.0_f32, color));
    ui.painter().circle_filled(center, RADIUS - 4.0, LINE);
    ui.painter().line_segment(
        [on_circle(center, 5.0, value), on_circle(center, RADIUS - 5.0, value)],
        Stroke::new(2.0_f32, TEXT),
    );

    if destination != Destination::None {
        modulation_ring(ui, view, param, destination, center);
        accept_source(ui, view, &response, destination, center);
    }

    let active = response.hovered() || response.dragged();
    let text = if active { param.to_string() } else { label.to_string() };
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 1.0),
        Align2::CENTER_BOTTOM,
        text,
        FontId::proportional(11.0),
        if active { TEXT } else { DIM },
    );
    response
}

fn modulation_ring<P: Param>(ui: &Ui, view: &View, param: &P, destination: Destination, center: Pos2) {
    let slots = || view.slots.iter().filter(|s| s.destination == destination && s.source != Source::None);
    let Some(first) = slots().next() else { return };
    let (mut low, mut high) = (0.0f32, 0.0f32);
    for slot in slots() {
        let amount = slot.amount.abs();
        if slot.source.is_bipolar() || slot.amount < 0.0 {
            low -= amount;
        }
        if slot.source.is_bipolar() || slot.amount > 0.0 {
            high += amount;
        }
    }

    let color = source_color(first.source);
    let to_ring = |modulation: f32| normalized_after(param, destination, modulation);
    let radius = RADIUS + 4.0;
    arc(ui, center, radius, to_ring(low), to_ring(high), Stroke::new(1.5_f32, color.gamma_multiply(0.7)));
    if view.playing {
        let live = to_ring(view.modulation(destination));
        ui.painter().circle_filled(on_circle(center, radius, live), 3.0, color);
    }
}

/// Position on the knob of a parameter once modulated.
fn normalized_after<P: Param>(param: &P, destination: Destination, modulation: f32) -> f32 {
    // Only float parameters are destinations.
    let ParamPtr::FloatParam(float) = param.as_ptr() else {
        return param.unmodulated_normalized_value();
    };
    // SAFETY: the pointer comes from `param`, which is borrowed here.
    let float = unsafe { &*float };
    // The fine tuning knob is in cents, the pitch modulation in semitones.
    let scale = if destination == Destination::PitchB { 100.0 } else { 1.0 };
    let plain = destination.apply(float.value() / scale, modulation) * scale;
    float.preview_normalized(plain).clamp(0.0, 1.0)
}

/// Drop target and right-click menu.
fn accept_source(
    ui: &Ui,
    view: &View,
    response: &Response,
    destination: Destination,
    center: Pos2,
) {
    if egui::DragAndDrop::has_payload_of_type::<Source>(ui.ctx()) {
        let hovered = response.dnd_hover_payload::<Source>().is_some();
        let stroke = if hovered { Stroke::new(2.0_f32, TEXT) } else { Stroke::new(1.0_f32, DIM) };
        ui.painter().circle_stroke(center, RADIUS + 5.0, stroke);
    }
    if let Some(source) = response.dnd_release_payload::<Source>() {
        view.params.connect(view.setter, *source, destination);
    }

    response.context_menu(|ui| {
        for source in [Source::Envelope, Source::Adsr, Source::Lfo1, Source::Lfo2, Source::Note] {
            let name = Source::variants()[source.to_index()];
            if ui.button(format!("Modulate with {name}")).clicked() {
                view.params.connect(view.setter, source, destination);
                ui.close_menu();
            }
        }
        if ui.button("Remove modulations").clicked() {
            for slot in &view.params.mods {
                if slot.destination.value() == destination {
                    slot.load(view.setter, crate::modulation::Slot::EMPTY);
                }
            }
            ui.close_menu();
        }
    });
}

/// Handle to drag onto a knob.
pub fn source_chip(ui: &mut Ui, rect: Rect, title: &str, source: Source) -> Response {
    let response = ui.interact(rect, ui.id().with(("chip", title)), Sense::click_and_drag());
    response.dnd_set_drag_payload(source);
    let color = source_color(source);
    let fill = color.gamma_multiply(if response.hovered() { 0.45 } else { 0.22 });
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, title, FontId::proportional(12.0), color);
    response
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag onto a knob to modulate it")
}

/// Shows the source being dragged under the pointer.
pub fn draw_dragged_source(ctx: &egui::Context) {
    let Some(source) = egui::DragAndDrop::payload::<Source>(ctx) else { return };
    let Some(pointer) = ctx.pointer_latest_pos() else { return };
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("dragged source"));
    ctx.layer_painter(layer).text(
        pointer + vec2(12.0, 12.0),
        Align2::LEFT_TOP,
        Source::variants()[source.to_index()],
        FontId::proportional(13.0),
        source_color(*source),
    );
}

/// Bipolar horizontal bar.
pub fn amount_bar(ui: &mut Ui, view: &View, param: &FloatParam, size: Vec2, color: Color32) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    edit(ui, view, param, &response, |delta| delta.x);
    let x = rect.left() + rect.width() * param.unmodulated_normalized_value();
    let bar = Rect::from_x_y_ranges(rect.center().x.min(x)..=rect.center().x.max(x), rect.y_range());
    ui.painter().rect_filled(rect, 3.0, INSET);
    ui.painter().rect_filled(bar, 0.0, color.gamma_multiply(0.6));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        param.to_string(),
        FontId::proportional(11.0),
        TEXT,
    );
}

pub fn toggle(ui: &mut Ui, view: &View, param: &BoolParam, label: &str) -> Response {
    let on = param.value();
    let text = egui::RichText::new(label).size(12.0).color(if on { TEXT } else { DIM });
    let fill = if on { Color32::from_rgb(52, 84, 122) } else { INSET };
    let response = ui.add(egui::Button::new(text).fill(fill));
    if response.clicked() {
        choose(view, param, !param.value());
    }
    response
}

/// One button per variant, all visible.
pub fn choice_row<T: Enum + PartialEq + Copy + 'static>(
    ui: &mut Ui,
    view: &View,
    param: &EnumParam<T>,
    width: f32,
    color: Color32,
) {
    let names = T::variants();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let cell = width / names.len() as f32;
    for (i, name) in names.iter().enumerate() {
        let button = Rect::from_min_size(rect.min + vec2(cell * i as f32, 0.0), vec2(cell, 20.0));
        let response = ui.interact(button, ui.id().with(("choice", i)), Sense::click());
        let selected = param.value().to_index() == i;
        let fill = if selected { color.gamma_multiply(0.35) } else { INSET };
        ui.painter().rect_filled(button.shrink(1.0), 3.0, fill);
        ui.painter().text(
            button.center(),
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(11.5),
            if selected || response.hovered() { TEXT } else { DIM },
        );
        if response.clicked() {
            choose(view, param, T::from_index(i));
        }
    }
}

pub fn combo<T: Enum + PartialEq + Copy + 'static>(
    ui: &mut Ui,
    view: &View,
    param: &EnumParam<T>,
    width: f32,
) -> Response {
    let names = T::variants();
    let current = param.value().to_index();
    egui::ComboBox::from_id_salt(param.name())
        .selected_text(names[current])
        .width(width)
        .height(400.0)
        .show_ui(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                if ui.selectable_label(i == current, *name).clicked() {
                    choose(view, param, T::from_index(i));
                }
            }
        })
        .response
}

pub fn choose<P: Param>(view: &View, param: &P, value: P::Plain) {
    view.setter.begin_set_parameter(param);
    view.setter.set_parameter(param, value);
    view.setter.end_set_parameter(param);
}

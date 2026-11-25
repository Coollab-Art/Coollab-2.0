use egui::{Response, RichText, Ui};
use slots::prelude::*;
use slots::{ColorSpace, EditingSpec, SoftRange, ValueRange};
use utils::FloatBits;

/// A widget editing `value` as `spec` says, what it holds once edited, and
/// whether the gesture ended (a drag released, a click, the picker closed);
/// `None` for a type no widget edits yet. An Event is no value to edit: its
/// trigger button is the Inspector's (`value_grid`). `id` keys the state a widget
/// keeps between frames (a dropdown's).
// TODO(Slots) widgets for the types left (a matrix, a date, a path, a rich
// text, an image size, an encoding, a time).
pub(super) fn value_widget(
    ui: &mut Ui,
    id: egui::Id,
    value: &Value,
    spec: &EditingSpec,
) -> Option<(Value, bool)> {
    let soft_range = spec.soft_range.finite().unwrap_or(ValueRange::new(0.0, 1.0));
    let drag_ended = |response: &Response| response.drag_stopped() || response.lost_focus();
    let mut edited = value.clone();
    let released = if let Some(components) = edited.float_components_mut() {
        drag_ended(&component_sliders(ui, components, soft_range, |component| {
            spec.snapped(component)
        }))
    } else if let Some(components) = edited.integer_components_mut() {
        drag_ended(&component_sliders(ui, components, soft_range, |component| component))
    } else {
        match &mut edited {
            Value::Bool(BoolValue(checked)) => ui.checkbox(checked, "").changed(),
            Value::Text(TextValue(text)) => drag_ended(&ui.text_edit_singleline(text)),
            Value::Color(color) => color_picker(ui, color),
            Value::Radiance(radiance) => radiance_editor(ui, radiance),
            Value::Enum(selected) => enum_dropdown(ui, id, selected, spec.options()),
            // A number or a vector of them, edited above, or a type no
            // widget edits yet.
            _ => {
                ui.label(RichText::new("set by a wire only, for now").weak());
                return None;
            }
        }
    };
    Some((edited, released))
}

/// Whether [`value_widget`] edits `value` with sliders, which a soft range
/// spans.
pub(super) fn is_edited_by_sliders(value: &Value) -> bool {
    value.float_components().is_some() || value.integer_components().is_some()
}

/// A slider per component, one under the other, spanning `soft_range`, each
/// snapped to the spec's step: their responses as one. Sliding stays inside
/// the range; a value typed into the slider's field, or already set, outside
/// it is kept - it is no slider's to correct (`guidelines/editor.md`).
fn component_sliders<T: egui::emath::Numeric>(
    ui: &mut Ui,
    components: &mut [T],
    soft_range: ValueRange,
    snapped: impl Fn(T) -> T,
) -> Response {
    let range = T::from_f64(soft_range.min.0)..=T::from_f64(soft_range.max.0);
    ui.vertical(|ui| {
        let mut all: Option<Response> = None;
        for component in components {
            let response = ui.add(
                egui::Slider::new(component, range.clone())
                    .clamping(egui::SliderClamping::Never),
            );
            if response.changed() {
                *component = snapped(*component);
            }
            all = Some(match all {
                Some(all) => all.union(response),
                None => response,
            });
        }
        all
    })
    .inner
    .unwrap_or_else(|| ui.label(""))
}

/// How fast a drag over `range` moves: across it in 200 points.
fn drag_speed(range: ValueRange) -> f64 {
    ((range.max.0 - range.min.0).abs() / 200.0).max(0.001)
}

/// The picker's colour is linear, a colour value sRGB with straight alpha
/// (`ColorValue::ENCODING`): converted on the way in and out. Whether the
/// gesture ended ([`color_button_gesture`]).
// TODO(Color) the picker clamps to [0, 1]: a `Color` typed past 1 (by
// a command, a script) comes back clamped once edited with it.
fn color_picker(ui: &mut Ui, color: &mut ColorValue) -> bool {
    let space = ColorSpace::Srgb;
    let mut linear = [
        space.channel_to_linear(color.r),
        space.channel_to_linear(color.g),
        space.channel_to_linear(color.b),
        color.a,
    ];
    let (response, ended) =
        color_button_gesture(ui, |ui| ui.color_edit_button_rgba_unmultiplied(&mut linear));
    if response.changed() {
        let [r, g, b, a] = linear;
        *color = ColorValue::new(
            space.channel_from_linear(r),
            space.channel_from_linear(g),
            space.channel_from_linear(b),
            a,
        );
    }
    ended
}

/// `Radiance`, which a picker can't show past 1, edited as a colour - its
/// brightest channel 1 - and an intensity in stops: each one doubles it.
/// Whether the gesture ended.
fn radiance_editor(ui: &mut Ui, radiance: &mut RadianceValue) -> bool {
    let brightest = radiance.r.max(radiance.g).max(radiance.b);
    let (mut stops, scale) = if brightest > 0. {
        (brightest.log2(), brightest)
    } else {
        (0., 1.)
    };
    let mut tint = [
        radiance.r / scale,
        radiance.g / scale,
        radiance.b / scale,
        radiance.a,
    ];
    ui.horizontal(|ui| {
        let (picked, picker_ended) =
            color_button_gesture(ui, |ui| ui.color_edit_button_rgba_unmultiplied(&mut tint));
        let dragged = ui.add(
            egui::DragValue::new(&mut stops)
                .speed(0.05)
                .suffix(" stops"),
        );
        if picked.changed() || dragged.changed() {
            let intensity = stops.exp2();
            let [r, g, b, a] = tint;
            *radiance = RadianceValue::new(r * intensity, g * intensity, b * intensity, a);
        }
        picker_ended || dragged.drag_stopped() || dragged.lost_focus()
    })
    .inner
}

/// Shows `button`, one of egui's colour buttons, which edits in a popup and
/// reports no gesture of its own, and whether the gesture editing through it
/// ended: a drag released while its popup is open, or its popup closed (a
/// value typed into the picker's fields).
pub(super) fn color_button_gesture(
    ui: &mut Ui,
    button: impl FnOnce(&mut Ui) -> Response,
) -> (Response, bool) {
    // The id the button opens its popup under
    // (`egui::widgets::color_picker::color_edit_button_hsva`).
    let popup_id = ui.auto_id_with("popup");
    let was_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let response = button(ui);
    let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let released = ui.input(|input| input.pointer.primary_released());
    (response, (was_open && released) || (was_open && !is_open))
}

/// A dropdown of `options`, keyed by `id`, picking one into `selected`:
/// whether one was picked.
fn enum_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    selected: &mut EnumValue,
    options: &[EnumOption],
) -> bool {
    let shown = match (selected.as_str(), selected.as_int()) {
        (Some(label), _) => label.to_owned(),
        (None, Some(as_int)) => as_int.to_string(),
        (None, None) => "(none)".to_owned(),
    };
    let mut picked = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for option in options {
                // An Enum held by its integer alone (an ISF `long`'s
                // default) has no label to compare.
                let is_selected = match selected.as_str() {
                    Some(label) => label == option.as_string,
                    None => selected.as_int() == Some(option.as_int),
                };
                if ui
                    .selectable_label(is_selected, &option.as_string)
                    .clicked()
                    && !is_selected
                {
                    *selected = EnumValue::from_option(option);
                    picked = true;
                }
            }
        });
    picked
}

/// A drag per end of `range`.
pub(super) fn range_drags(ui: &mut Ui, range: &mut ValueRange, released: &mut bool) {
    let speed = drag_speed(*range);
    for end in [&mut range.min.0, &mut range.max.0] {
        let response = ui.add(egui::DragValue::new(end).speed(speed));
        *released |= response.drag_stopped() || response.lost_focus();
    }
}

/// A drag per end of `range`, each with a toggle making it infinite; an end
/// made finite starts at `value_now`. Dragging one end past the other moves
/// that one along, so the range is never empty.
pub(super) fn soft_range_ends(
    ui: &mut Ui,
    range: &mut SoftRange,
    value_now: f64,
    released: &mut bool,
) {
    let speed = drag_speed(range.finite().unwrap_or(ValueRange::new(0.0, 1.0)));
    for (end, label) in [(&mut range.min, "no min"), (&mut range.max, "no max")] {
        let mut infinite = end.is_none();
        if ui.checkbox(&mut infinite, label).changed() {
            *end = (!infinite).then_some(FloatBits(value_now));
            *released = true;
        }
        if let Some(FloatBits(end)) = end {
            let response = ui.add(egui::DragValue::new(end).speed(speed));
            *released |= response.drag_stopped() || response.lost_focus();
        }
    }
    if let (Some(min), Some(max)) = (&mut range.min, &mut range.max)
        && min.0 > max.0
    {
        *max = *min;
    }
}

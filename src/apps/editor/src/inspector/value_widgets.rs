use crate::number_widget::{NumberWidget, POINTS_PER_CM, Shown, gesture_ended};
use egui::{Response, RichText, Ui};
use slots::prelude::*;
use slots::{
    Dimension, DragSpeed, InputSlot, SoftRange, ValueRange, ValueType, srgb_channel_from_linear,
    srgb_channel_to_linear,
};
use utils::{Clamped, Milliseconds};

/// A widget editing `value`, of `slot`, as its editing spec in `dimension` says, what it
/// holds once edited, and whether the gesture ended (a drag released, a
/// click, the picker closed); `None` for a type no widget edits yet. An
/// Event is no value to edit: its trigger button is the Inspector's
/// (`value_grid`). `id` keys the state a widget keeps between frames (a
/// dropdown's).
// TODO(Slots) widgets for the types left (a matrix, a date, a path, a rich
// text, an image size, an encoding).
pub(super) fn value_widget(
    ui: &mut Ui,
    id: egui::Id,
    value: &Value,
    slot: &InputSlot,
    dimension: Dimension,
) -> Option<(Value, bool)> {
    let mut edited = value.clone();
    let released = if let Some(components) = edited.float_components_mut() {
        gesture_ended(&component_widgets(
            ui,
            components,
            value.value_type(),
            slot,
            dimension,
        ))
    } else if let Some(components) = edited.integer_components_mut() {
        gesture_ended(&component_widgets(
            ui,
            components,
            value.value_type(),
            slot,
            dimension,
        ))
    } else {
        match &mut edited {
            Value::Bool(BoolValue(checked)) => ui.checkbox(checked, "").changed(),
            Value::Text(TextValue(text)) => ui.text_edit_singleline(text).lost_focus(),
            Value::Color(color) => color_picker(ui, color),
            Value::Radiance(radiance) => radiance_editor(ui, radiance),
            Value::Enum(selected) => enum_dropdown(
                ui,
                id,
                selected,
                slot.fields(dimension).editing_spec.options(),
            ),
            Value::Rotation3D(rotation) => {
                let mut components = rotation.components();
                let response =
                    component_widgets(ui, &mut components, ValueType::Rotation3D, slot, dimension);
                // Normalized as it is edited; an edit to the zero quaternion, of no direction, is
                // not taken.
                if response.changed()
                    && let Ok(normalized) = Rotation3DValue::try_from(components)
                {
                    *rotation = normalized;
                }
                gesture_ended(&response)
            }
            Value::Duration(DurationValue(nanoseconds))
            | Value::TimePoint(TimePointValue(nanoseconds)) => {
                duration_widget(ui, nanoseconds, slot, dimension)
            }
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

/// A number widget per component, in a row sharing its width, each edited
/// as `slot`'s spec in `dimension` says, its domain and identity applying to each: their
/// responses as one.
fn component_widgets<T: egui::emath::Numeric>(
    ui: &mut Ui,
    components: &mut [T],
    value_type: ValueType,
    slot: &InputSlot,
    dimension: Dimension,
) -> Response {
    let fields = slot.fields(dimension);
    let spec = &fields.editing_spec;
    let domain = slot.domain(dimension);
    let speed = spec.drag_speed(domain.as_ref(), value_type);
    let identity = (fields.identity.as_ref())
        .and_then(Value::numeric_components)
        .unwrap_or_default();
    let count = components.len().max(1) as f32;
    let shown = Shown::of(Some(value_type));
    ui.horizontal(|ui| {
        let gaps = ui.spacing().item_spacing.x * (count - 1.0);
        let width = ((ui.available_width() - gaps) / count).clamped(48.0, 160.0);
        let mut all: Option<Response> = None;
        for (index, component) in components.iter_mut().enumerate() {
            let widget = NumberWidget::new(component)
                .speed(speed)
                .range(slot.display_range(dimension))
                .domain(domain)
                .identity(identity.get(index).copied())
                .step(spec.step)
                .precision(spec.precision)
                .shown(shown)
                .width(width);
            let response = ui.add(widget);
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

/// A duration or a point in time, of `nanoseconds`, dragged in seconds and typed with units
/// (`2m 30`), within `slot`'s domain and range in `dimension`: whether the gesture ended.
fn duration_widget(
    ui: &mut Ui,
    nanoseconds: &mut i64,
    slot: &InputSlot,
    dimension: Dimension,
) -> bool {
    let mut seconds = DurationValue(*nanoseconds).in_seconds_f64();
    let fields = slot.fields(dimension);
    let response = ui.add(
        NumberWidget::new(&mut seconds)
            // A hundredth of a second per pixel, as Coollab 1 dragged a time.
            .speed(DragSpeed::Linear {
                per_cm: 0.01 * POINTS_PER_CM,
            })
            .range(slot.display_range(dimension))
            .domain(slot.domain(dimension))
            .step(fields.editing_spec.step)
            .shown(Shown::AsDuration(Milliseconds::WhenNonZero))
            .width(ui.available_width().clamped(96.0, 200.0)),
    );
    if response.changed() {
        *nanoseconds = DurationValue::from_seconds_f64(seconds).0;
    }
    gesture_ended(&response)
}

/// The picker's colour is linear, a colour value sRGB with straight alpha
/// (`ColorValue::ENCODING`): converted on the way in and out. Whether the
/// gesture ended ([`color_button_gesture`]).
// TODO(Color) the picker clamps to [0, 1]: a `Color` typed past 1 (by
// a command, a script) comes back clamped once edited with it.
pub(super) fn color_picker(ui: &mut Ui, color: &mut ColorValue) -> bool {
    let mut linear = [
        srgb_channel_to_linear(color.r),
        srgb_channel_to_linear(color.g),
        srgb_channel_to_linear(color.b),
        color.a,
    ];
    let (response, ended) =
        color_button_gesture(ui, |ui| ui.color_edit_button_rgba_unmultiplied(&mut linear));
    if response.changed() {
        let [r, g, b, a] = linear;
        *color = ColorValue::new(
            srgb_channel_from_linear(r),
            srgb_channel_from_linear(g),
            srgb_channel_from_linear(b),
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
            NumberWidget::new(&mut stops)
                .speed(DragSpeed::Linear { per_cm: 1.0 })
                .suffix(" stops")
                .width(96.0),
        );
        if picked.changed() || dragged.changed() {
            let intensity = stops.exp2();
            let [r, g, b, a] = tint;
            *radiance = RadianceValue::new(r * intensity, g * intensity, b * intensity, a);
        }
        picker_ended || gesture_ended(&dragged)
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

/// [`enum_dropdown`] of a Rust enum's options at `current`, keyed by `id`:
/// the option picked, if one was.
pub(super) fn typed_enum_dropdown<E: EnumValueBridge>(
    ui: &mut Ui,
    id: egui::Id,
    current: E,
) -> Option<E> {
    let Value::Enum(mut selected) = current.to_value() else {
        return None;
    };
    let picked = enum_dropdown(ui, id, &mut selected, &E::dropdown_options());
    picked.then(|| E::resolve(&selected).ok()).flatten()
}

/// A dropdown of `options`, keyed by `id`, picking one into `selected`, each shown as it is to a
/// user (`EnumOption::shown`): whether one was picked.
fn enum_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    selected: &mut EnumValue,
    options: &[EnumOption],
) -> bool {
    // An Enum held by its integer alone (an ISF `long`'s default) has no label to compare.
    let is_selected = |selected: &EnumValue, option: &EnumOption| match selected.as_str() {
        Some(label) => label == option.as_string,
        None => selected.as_int() == Some(option.as_int),
    };
    let shown = match options.iter().find(|option| is_selected(selected, option)) {
        Some(option) => option.shown().to_owned(),
        None => match (selected.as_str(), selected.as_int()) {
            (Some(label), _) => label.to_owned(),
            (None, Some(as_int)) => as_int.to_string(),
            (None, None) => "(none)".to_owned(),
        },
    };
    let mut picked = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for option in options {
                let is_selected = is_selected(selected, option);
                if ui.selectable_label(is_selected, option.shown()).clicked() && !is_selected {
                    *selected = EnumValue::from_option(option);
                    picked = true;
                }
            }
        });
    picked
}

/// A number widget per end of `range`, its ends shown as `shown` says.
pub(super) fn range_drags(ui: &mut Ui, range: &mut ValueRange, shown: Shown, released: &mut bool) {
    let speed = DragSpeed::across(*range);
    for end in [&mut range.min.0, &mut range.max.0] {
        let widget = NumberWidget::new(end).speed(speed).shown(shown);
        let response = ui.add(widget.width(72.0));
        *released |= gesture_ended(&response);
    }
}

/// A number widget per end of `range`, dragged at `speed` and shown as `shown` says, each with
/// a toggle making it infinite; an end made finite
/// starts at `value_now`. Setting one end past the other takes the other along
/// ([`SoftRange::set_min`]), so the range is never empty.
pub(super) fn soft_range_ends(
    ui: &mut Ui,
    range: &mut SoftRange,
    speed: DragSpeed,
    shown: Shown,
    value_now: f64,
    released: &mut bool,
) {
    type Setter = fn(&mut SoftRange, Option<f64>);
    let ends: [(Option<f64>, &str, Setter); 2] = [
        (range.min(), "no min", SoftRange::set_min),
        (range.max(), "no max", SoftRange::set_max),
    ];
    for (end, label, set) in ends {
        let mut infinite = end.is_none();
        if ui.checkbox(&mut infinite, label).changed() {
            set(range, (!infinite).then_some(value_now));
            *released = true;
            continue;
        }
        if let Some(mut end) = end {
            let widget = NumberWidget::new(&mut end).speed(speed).shown(shown);
            let response = ui.add(widget.width(72.0));
            if response.changed() {
                set(range, Some(end));
            }
            *released |= gesture_ended(&response);
        }
    }
}

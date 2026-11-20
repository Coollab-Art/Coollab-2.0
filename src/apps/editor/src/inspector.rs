//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, and the scene picked for each of its
//! function slots; a Value UiNode its label, its value and the range a drag
//! of it spans, an Input its label, default and range, an Output its label.
//! A Value's value and an Input's default are inputs of their own nobody
//! wires (`coollab_formats::OWN_VALUE_SLOT`), edited like any other. A hint when nothing, or several
//! things, are selected.

use crate::command::commands::graph::{ResetWireConversion, scenes_fitting};
use crate::command::commands::{SceneToRun, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button;
use crate::document::{Document, NodeId, UiNode, UiNodeKind, WirePlug, input_id};
use crate::node_graph::NodeGraphState;
use crate::wire_conversion::ChoiceLabel;
use coollab_formats::own_value_slot_id;
use coollab_scenes::SceneLibrary;
use egui::ecolor::{gamma_from_linear, linear_from_gamma};
use egui::{Response, RichText, Ui};
use egui_noodle::{InPin, Wire};
use slots::prelude::*;
use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, ColorToSdrColor, Domain, DomainFit, EditingSpec,
    Exposure, FrequencyUnit, NormalizedToNumber, Rounding, SlotPath, Tempo, TimeUnit, ValueRange,
    WireReading,
};
use std::mem::discriminant;
use strum::IntoEnumIterator;

pub fn show_inspector(
    ui: &mut Ui,
    document: &Document,
    node_graph: &NodeGraphState,
    library: &SceneLibrary,
    commands: &mut CommandQueue,
) {
    let selection = node_graph.canvas.selection();
    match (selection.nodes.first(), selection.wires.first()) {
        (Some(node), None) if selection.nodes.len() == 1 => {
            show_node(ui, document, library, *node, commands);
        }
        (None, Some(wire)) if selection.wires.len() == 1 => {
            show_wire(ui, document, *wire, commands);
        }
        (None, None) => hint(ui, "Select a node or a wire to see its properties."),
        (Some(_) | None, Some(_) | None) => {
            hint(ui, "Select a single node or wire to see its properties.");
        }
    }
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

fn show_node(
    ui: &mut Ui,
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    commands: &mut CommandQueue,
) {
    let Some(node) = document.node(id) else {
        return hint(ui, "That node is gone.");
    };
    let node = &node.payload;
    ui.heading(node.name(document.callable_scenes()));
    match node.kind() {
        UiNodeKind::Scene(_) => {}
        UiNodeKind::Value(value) => {
            label_editor(ui, id, &value.label, commands);
            value_grid(ui, document, id, node, commands);
            return editing_spec_editor(ui, id, node, &value.editing_spec, commands);
        }
        UiNodeKind::Input(input) => {
            label_editor(ui, id, &input.label, commands);
            hint(
                ui,
                "An input of the scene: the nodes placing the scene show a pin for it, starting at its default.",
            );
            if !input.holds_a_default() {
                return hint(ui, "Only a wire gives it: it has no default to set.");
            }
            value_grid(ui, document, id, node, commands);
            return editing_spec_editor(ui, id, node, &input.editing_spec, commands);
        }
        UiNodeKind::Output(output) => {
            label_editor(ui, id, &output.label, commands);
            return hint(
                ui,
                "An output of the scene: what is wired into it, it gives.",
            );
        }
        UiNodeKind::InheritedInput(_) => {
            return hint(
                ui,
                "What the scene inherits from the scene placing it, unless a wire into the pin playing it on the node placing it overrides it.",
            );
        }
    }
    if node.interface().is_none() {
        return hint(ui, "Its scene does not load: nothing to set.");
    }
    show_picks(ui, document, library, id, node, commands);
    let shown = value_grid(ui, document, id, node, commands);
    if shown == 0 && node.function_slots().next().is_none() {
        hint(
            ui,
            "Nothing to set: each of its inputs is wired, or takes what only a wire gives.",
        );
    }
}

/// A widget per value input of `node` nothing is wired into, from its
/// editing spec, issuing `graph.set_pin_value`, coalesced while dragged: a
/// placed scene's inputs, a Value's value, an Input's default. Returns how
/// many it shows.
fn value_grid(
    ui: &mut Ui,
    document: &Document,
    id: NodeId,
    node: &UiNode,
    commands: &mut CommandQueue,
) -> usize {
    let mut shown = 0;
    egui::Grid::new(("inspector_values", id))
        .num_columns(2)
        .show(ui, |ui| {
            for slot in node.scene_inputs() {
                let input = input_id(slot.contract.id.as_str());
                let wired = document.graph_of(id).is_some_and(|graph| {
                    graph.sources_of(InPin { node: id, input }).next().is_some()
                });
                if wired {
                    continue;
                }
                let Some((value, _)) = node.pin_value_or_default(slot) else {
                    continue;
                };
                shown += 1;
                ui.label(slot.label());
                let pin = slot.contract.id.to_string();
                if let Some((edited, released)) = value_widget(ui, &value, &slot.editing_spec) {
                    if edited != *value {
                        commands.push(graph::SetPinValue {
                            node: id,
                            pin: pin.clone(),
                            value: Some(edited),
                        });
                    }
                    if released {
                        commands.push(history::EndEntry {
                            key: CoalesceKey::PinValue { node: id, pin },
                        });
                    }
                }
                ui.end_row();
            }
        });
    shown
}

/// The label of an Input, Output or Value UiNode, renamed with
/// `graph.set_label` once the field loses the keyboard: each keystroke
/// would rename the scene's input, and recompile.
fn label_editor(ui: &mut Ui, id: NodeId, label: &str, commands: &mut CommandQueue) {
    let typing = egui::Id::new(("inspector_label", id));
    let mut text: String = ui
        .data(|data| data.get_temp(typing))
        .unwrap_or_else(|| label.to_owned());
    let response = ui
        .horizontal(|ui| {
            ui.label("Label");
            ui.text_edit_singleline(&mut text)
        })
        .inner;
    if response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(typing));
        if text.trim() != label && !text.trim().is_empty() {
            commands.push(graph::SetLabel {
                node: id,
                label: text,
            });
        }
    } else if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(typing, text));
    }
}

/// How the value of a Value UiNode, or an Input's default, is edited: the
/// soft range of what a drag edits, each bound dragged, a button adding one
/// and another removing it, with `graph.set_editing_spec`, coalesced while
/// dragged. Nothing for a type no drag edits.
fn editing_spec_editor(
    ui: &mut Ui,
    id: NodeId,
    node: &UiNode,
    spec: &EditingSpec,
    commands: &mut CommandQueue,
) {
    let own_value = SlotPath::of_slot(own_value_slot_id());
    let dragged = node
        .authored_value(&own_value)
        .is_some_and(|(value, _)| is_dragged(&value));
    if !dragged {
        return;
    }
    let mut released = false;
    let mut edited = spec.clone();
    ui.horizontal(|ui| {
        ui.label("Range");
        match &mut edited.soft_range {
            None => {
                if ui.small_button("Add a range").clicked() {
                    edited.soft_range = Some(ValueRange::new(0.0, 1.0));
                }
            }
            Some(range) => {
                let speed = ((range.max.0 - range.min.0).abs() / 200.0).max(0.001);
                for end in [&mut range.min.0, &mut range.max.0] {
                    let drag = ui.add(egui::DragValue::new(end).speed(speed));
                    released |= drag.drag_stopped() || drag.lost_focus();
                }
                if ui.small_button("Remove").clicked() {
                    edited.soft_range = None;
                }
            }
        }
    });
    if edited != *spec {
        commands.push(graph::SetEditingSpec {
            node: id,
            editing_spec: edited,
        });
    }
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::NodeValue(id),
        });
    }
}

/// A dropdown per function slot of its scene, listing the scenes that fit
/// it: picking one issues `graph.pick_scene`.
fn show_picks(
    ui: &mut Ui,
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    node: &UiNode,
    commands: &mut CommandQueue,
) {
    for slot in node.function_slots() {
        let picked = node.picks().get(&slot.id).copied();
        let shown = match picked {
            None => "(none)".to_owned(),
            Some(scene) => document
                .scene(scene)
                .map_or_else(|| "(gone)".to_owned(), |scene| scene.name().to_owned()),
        };
        ui.horizontal(|ui| {
            ui.label(slot.label());
            egui::ComboBox::from_id_salt((id, slot.id.as_str()))
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    // Listed only while open: it reads every scene's interface.
                    let fitting = scenes_fitting(document, library, id, slot);
                    if fitting.is_empty() {
                        ui.label("No scene fits");
                    }
                    for (name, placing) in fitting {
                        let is_picked = matches!(
                            placing,
                            SceneToRun::Scene(placed) if Some(placed) == picked
                        );
                        if ui.selectable_label(is_picked, name).clicked() {
                            commands.push(graph::PickScene {
                                node: id,
                                slot: slot.id.to_string(),
                                scene: placing,
                            });
                        }
                    }
                });
        });
    }
}

/// A widget editing `value` as `spec` says, what it holds once edited, and
/// whether the gesture ended (a drag released, a click); `None` for a type no
/// widget edits yet.
// TODO(Slots) widgets for the types left (a matrix, a date, a path, a rich
// text, an image size, an encoding, a time, an event).
fn value_widget(ui: &mut Ui, value: &Value, spec: &EditingSpec) -> Option<(Value, bool)> {
    // No `range` on the drags: a value set outside it is not theirs to
    // correct (`guidelines/editor.md`).
    let speed = match spec.soft_range {
        Some(range) if range.max.0 > range.min.0 => (range.max.0 - range.min.0) / 200.0,
        _ => 0.01,
    };
    let drag_ended = |response: &Response| response.drag_stopped() || response.lost_focus();
    let mut edited = value.clone();
    let released = match &mut edited {
        Value::Number(NumberValue(scalar))
        | Value::Normalized(NormalizedValue(scalar))
        | Value::SignedNormalized(SignedNormalizedValue(scalar))
        | Value::Angle(AngleValue(scalar))
        | Value::Phase(PhaseValue(scalar))
        | Value::Length(LengthValue(scalar))
        | Value::Rotation2D(Rotation2DValue(scalar))
        | Value::Frequency(FrequencyValue(scalar))
        | Value::Depth(DepthValue(scalar))
        | Value::RelativeDepth(RelativeDepthValue(scalar)) => {
            drag_ended(&number_drags(ui, std::slice::from_mut(scalar), speed, spec))
        }
        Value::Vector2(Vector2Value(vector))
        | Value::Position2D(Position2DValue(vector))
        | Value::Displacement2D(Displacement2DValue(vector))
        | Value::Direction2D(Direction2DValue(vector))
        | Value::Size2D(Size2DValue(vector)) => {
            drag_ended(&number_drags(ui, vector.as_mut(), speed, spec))
        }
        Value::Vector3(Vector3Value(vector))
        | Value::Position3D(Position3DValue(vector))
        | Value::Direction3D(Direction3DValue(vector)) => {
            drag_ended(&number_drags(ui, vector.as_mut(), speed, spec))
        }
        Value::Vector4(Vector4Value(vector)) => {
            drag_ended(&number_drags(ui, vector.as_mut(), speed, spec))
        }
        Value::Integer(IntegerValue(integer)) => {
            drag_ended(&integer_drags(ui, std::slice::from_mut(integer)))
        }
        Value::IntVector2(IntVector2Value(vector)) => {
            drag_ended(&integer_drags(ui, vector.as_mut()))
        }
        Value::IntVector3(IntVector3Value(vector)) => {
            drag_ended(&integer_drags(ui, vector.as_mut()))
        }
        Value::IntVector4(IntVector4Value(vector)) => {
            drag_ended(&integer_drags(ui, vector.as_mut()))
        }
        Value::Bool(BoolValue(checked)) => ui.checkbox(checked, "").changed(),
        Value::Text(TextValue(text)) => drag_ended(&ui.text_edit_singleline(text)),
        // The picker's popup reports no release: its edits merge until the
        // next command closes the entry.
        Value::Color(color) | Value::SdrColor(SdrColorValue(color)) => {
            color_picker(ui, color);
            false
        }
        Value::Enum(selected) => enum_dropdown(ui, selected, spec.options()),
        Value::Event(_)
        | Value::Matrix3(_)
        | Value::Matrix4(_)
        | Value::Date(_)
        | Value::RichText(_)
        | Value::Path(_)
        | Value::ImageSize(_)
        | Value::ImageEncoding(_)
        | Value::Duration(_)
        | Value::TimePoint(_) => {
            ui.label(RichText::new("set by a wire only, for now").weak());
            return None;
        }
    };
    Some((edited, released))
}

/// Whether [`value_widget`] edits `value` with drags, which a soft range
/// spans.
fn is_dragged(value: &Value) -> bool {
    match value {
        Value::Number(_)
        | Value::Normalized(_)
        | Value::SignedNormalized(_)
        | Value::Angle(_)
        | Value::Phase(_)
        | Value::Length(_)
        | Value::Rotation2D(_)
        | Value::Frequency(_)
        | Value::Depth(_)
        | Value::RelativeDepth(_)
        | Value::Vector2(_)
        | Value::Position2D(_)
        | Value::Displacement2D(_)
        | Value::Direction2D(_)
        | Value::Size2D(_)
        | Value::Vector3(_)
        | Value::Position3D(_)
        | Value::Direction3D(_)
        | Value::Vector4(_)
        | Value::Integer(_)
        | Value::IntVector2(_)
        | Value::IntVector3(_)
        | Value::IntVector4(_) => true,
        Value::Bool(_)
        | Value::Text(_)
        | Value::Color(_)
        | Value::SdrColor(_)
        | Value::Enum(_)
        | Value::Event(_)
        | Value::Matrix3(_)
        | Value::Matrix4(_)
        | Value::Date(_)
        | Value::RichText(_)
        | Value::Path(_)
        | Value::ImageSize(_)
        | Value::ImageEncoding(_)
        | Value::Duration(_)
        | Value::TimePoint(_) => false,
    }
}

/// A drag per component, in a row, each snapped to the spec's step: their
/// responses as one.
fn number_drags(ui: &mut Ui, components: &mut [f64], speed: f64, spec: &EditingSpec) -> Response {
    ui.horizontal(|ui| {
        let mut row: Option<Response> = None;
        for component in components {
            let response = ui.add(egui::DragValue::new(component).speed(speed));
            if response.changed()
                && let Some(step) = spec.step().filter(|step| *step > 0.0)
            {
                *component = (*component / step).round() * step;
            }
            row = Some(match row {
                Some(row) => row.union(response),
                None => response,
            });
        }
        row
    })
    .inner
    .unwrap_or_else(|| ui.label(""))
}

/// [`number_drags`] for integers.
fn integer_drags(ui: &mut Ui, components: &mut [i64]) -> Response {
    ui.horizontal(|ui| {
        let mut row: Option<Response> = None;
        for component in components {
            let response = ui.add(egui::DragValue::new(component).speed(0.1));
            row = Some(match row {
                Some(row) => row.union(response),
                None => response,
            });
        }
        row
    })
    .inner
    .unwrap_or_else(|| ui.label(""))
}

/// The picker's colour is linear, a colour value sRGB with straight alpha
/// (`ColorValue::ENCODING`): converted on the way in and out.
// TODO(Color) the picker clamps to [0, 1]: an HDR colour above it comes back
// clamped once edited.
fn color_picker(ui: &mut Ui, color: &mut ColorValue) {
    let mut linear = [
        linear_from_gamma(color.r),
        linear_from_gamma(color.g),
        linear_from_gamma(color.b),
        color.a,
    ];
    if ui
        .color_edit_button_rgba_unmultiplied(&mut linear)
        .changed()
    {
        let [r, g, b, a] = linear;
        *color = ColorValue::new(
            gamma_from_linear(r),
            gamma_from_linear(g),
            gamma_from_linear(b),
            a,
        );
    }
}

/// A dropdown of `options`, picking one into `selected`: whether one was
/// picked.
fn enum_dropdown(ui: &mut Ui, selected: &mut EnumValue, options: &[EnumOption]) -> bool {
    let shown = match (selected.as_str(), selected.as_int()) {
        (Some(label), _) => label.to_owned(),
        (None, Some(as_int)) => as_int.to_string(),
        (None, None) => "(none)".to_owned(),
    };
    let mut picked = false;
    egui::ComboBox::from_id_salt(ui.next_auto_id())
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for option in options {
                let is_selected = selected.as_str() == Some(option.as_string.as_str());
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

fn show_wire(ui: &mut Ui, document: &Document, wire: Wire<NodeId>, commands: &mut CommandQueue) {
    ui.heading("Wire");
    let Some(projected) = document.projected_plug(wire) else {
        return hint(ui, "That wire is gone.");
    };
    let offer = match &projected.plug {
        WirePlug::Allowed(offer) => offer,
        WirePlug::RowsRead => {
            return hint(
                ui,
                "It applies the node it feeds to every row of what it carries: nothing to convert.",
            );
        }
        WirePlug::Refused { error, .. } => {
            ui.label(RichText::new(error.headline()).color(ui.visuals().error_fg_color));
            return;
        }
        WirePlug::Unknown => return hint(ui, "One of its nodes does not load: nothing known."),
    };
    if !offer.has_choice() {
        return hint(ui, "It converts nothing there is a choice about.");
    }
    let applied = offer.applied(document.wire_conversion(wire.to));
    if applied.fell_back() {
        hint(
            ui,
            "The conversion chosen on it no longer fits its types: it is back to its default.",
        );
    }
    let current = *applied.conversion();
    let soft_range = target_soft_range(document, wire.to);
    let mut edited = current;
    let mut released = false;
    ui.push_id(("inspector_wire", wire), |ui| {
        if let Some(reading) = &mut edited.kind {
            reading_editor(ui, reading, soft_range, &mut released);
        }
        if let Some(input_removal) = offer.alpha_removal() {
            alpha_editor(ui, &mut edited.alpha, input_removal);
        }
        if let (Some(fit), Some(domain)) = (&mut edited.domain, offer.fit_domain()) {
            domain_editor(ui, fit, domain, &mut released);
        }
    });
    if edited != current {
        commands.push(graph::SetWireConversion {
            wire: Some(wire),
            conversion: edited,
        });
    }
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::WireConversion(wire.to),
        });
    }
    command_button::<ResetWireConversion>(ui, commands, egui::Button::new("Reset to its default"));
}

/// The range the input's editing spec suggests.
fn target_soft_range(document: &Document, to: InPin<NodeId>) -> Option<ValueRange> {
    let slot = document.node(to.node)?.payload.scene_input(to.input)?;
    slot.editing_spec.soft_range
}

fn reading_editor(
    ui: &mut Ui,
    reading: &mut WireReading,
    soft_range: Option<ValueRange>,
    released: &mut bool,
) {
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            variant_dropdown(
                ui,
                "Rounding",
                rounding,
                &Rounding::iter().collect::<Vec<_>>(),
            );
        }
        WireReading::NormalizedToNumber(reading) => {
            let default_range = soft_range.unwrap_or(ValueRange::new(0.0, 1.0));
            let current_range = match reading {
                NormalizedToNumber::Remap(range) => *range,
                NormalizedToNumber::AsIs => default_range,
            };
            variant_dropdown(
                ui,
                "0-1 value",
                reading,
                &[
                    NormalizedToNumber::AsIs,
                    NormalizedToNumber::Remap(current_range),
                ],
            );
            if let NormalizedToNumber::Remap(range) = reading {
                range_editor(ui, "Onto", range, released);
                if let Some(soft_range) = soft_range {
                    if ui.button("Reset to the input's range").clicked() {
                        *range = soft_range;
                    }
                    if *range != soft_range {
                        hint(
                            ui,
                            &format!(
                                "The input usually takes {} to {}.",
                                soft_range.min.0, soft_range.max.0
                            ),
                        );
                    }
                }
            }
        }
        WireReading::ColorToSdrColor(reading) => {
            let exposure = match reading {
                ColorToSdrColor::Tonemap(exposure) => *exposure,
                ColorToSdrColor::Clamp => Exposure::NEUTRAL,
            };
            variant_dropdown(
                ui,
                "Out of 0-1",
                reading,
                &[ColorToSdrColor::Clamp, ColorToSdrColor::Tonemap(exposure)],
            );
            if let ColorToSdrColor::Tonemap(Exposure(exposure)) = reading {
                ui.horizontal(|ui| {
                    ui.label("Exposure");
                    let response = ui.add(
                        egui::DragValue::new(&mut exposure.0)
                            .speed(0.01)
                            .range(0.0..=f64::INFINITY)
                            .prefix("x"),
                    );
                    *released |= response.drag_stopped() || response.lost_focus();
                });
            }
        }
        WireReading::ColorToNumber(reading) => variant_dropdown(
            ui,
            "Read as",
            reading,
            &ColorToNumber::iter().collect::<Vec<_>>(),
        ),
        WireReading::DurationToNumber(unit) | WireReading::TimePointToNumber(unit) => {
            let tempo = match unit {
                TimeUnit::Beats(tempo) => *tempo,
                TimeUnit::Seconds | TimeUnit::Milliseconds | TimeUnit::Minutes => Tempo::DEFAULT,
            };
            variant_dropdown(
                ui,
                "In",
                unit,
                &[
                    TimeUnit::Seconds,
                    TimeUnit::Milliseconds,
                    TimeUnit::Minutes,
                    TimeUnit::Beats(tempo),
                ],
            );
            if let TimeUnit::Beats(Tempo(bpm)) = unit {
                ui.horizontal(|ui| {
                    ui.label("Tempo");
                    let response = ui.add(egui::DragValue::new(&mut bpm.0).suffix(" BPM"));
                    *released |= response.drag_stopped() || response.lost_focus();
                });
            }
        }
        WireReading::FrequencyToNumber(unit) => {
            variant_dropdown(ui, "In", unit, &FrequencyUnit::iter().collect::<Vec<_>>())
        }
    }
}

/// What "over a colour" starts at: a grey, which no transparent pixel
/// mistakes for black.
const GREY_BACKDROP: Backdrop = Backdrop::new([0.5; 3]);

/// `chosen`, the alpha removal chosen on the wire: `None` for the input's
/// own, `input_removal`, which choosing again puts it back to.
fn alpha_editor(ui: &mut Ui, chosen: &mut Option<AlphaRemoval>, input_removal: AlphaRemoval) {
    let mut removal = chosen.unwrap_or(input_removal);
    let backdrop = match removal {
        AlphaRemoval::CompositeOver(backdrop) if backdrop != Backdrop::BLACK => backdrop,
        AlphaRemoval::CompositeOver(_) | AlphaRemoval::Drop => GREY_BACKDROP,
    };
    let options = [
        AlphaRemoval::Drop,
        AlphaRemoval::CompositeOver(Backdrop::BLACK),
        AlphaRemoval::CompositeOver(backdrop),
    ];
    let selected = match removal {
        AlphaRemoval::Drop => 0,
        AlphaRemoval::CompositeOver(backdrop) if backdrop == Backdrop::BLACK => 1,
        AlphaRemoval::CompositeOver(_) => 2,
    };
    ui.horizontal(|ui| {
        ui.label("Alpha");
        egui::ComboBox::from_id_salt("alpha")
            .selected_text(removal.label())
            .show_ui(ui, |ui| {
                for (index, option) in options.iter().enumerate() {
                    if ui
                        .selectable_label(index == selected, option.label())
                        .clicked()
                    {
                        removal = *option;
                    }
                }
            });
        if let AlphaRemoval::CompositeOver(backdrop) = &mut removal
            && *backdrop != Backdrop::BLACK
        {
            let mut rgb = backdrop.channels();
            if ui.color_edit_button_rgb(&mut rgb).changed() {
                *backdrop = Backdrop::new(rgb);
            }
        }
    });
    *chosen = (removal != input_removal).then_some(removal);
}

fn domain_editor(ui: &mut Ui, fit: &mut DomainFit, domain: &Domain, released: &mut bool) {
    let bounds = domain.range();
    let current_range = match fit {
        DomainFit::Remap(range) => *range,
        DomainFit::Clamp | DomainFit::Wrap => bounds.unwrap_or(ValueRange::new(0.0, 1.0)),
    };
    variant_dropdown(
        ui,
        "Out of its range",
        fit,
        &DomainFit::suiting(domain, current_range),
    );
    if let DomainFit::Remap(range) = fit {
        range_editor(ui, "From", range, released);
        if let Some(bounds) = bounds
            && ui.button("Reset to the input's range").clicked()
        {
            *range = bounds;
        }
    }
}

fn range_editor(ui: &mut Ui, label: &str, range: &mut ValueRange, released: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(label);
        for end in [&mut range.min.0, &mut range.max.0] {
            let response = ui.add(egui::DragValue::new(end).speed(0.01));
            *released |= response.drag_stopped() || response.lost_focus();
        }
    });
}

/// A dropdown picking one of `options`, told apart by their variant: the
/// option of `current`'s variant is never picked again, so the data
/// `current` holds stays.
fn variant_dropdown<T: Copy + ChoiceLabel>(
    ui: &mut Ui,
    label: &str,
    current: &mut T,
    options: &[T],
) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for option in options {
                    let selected = discriminant(option) == discriminant(current);
                    if ui.selectable_label(selected, option.label()).clicked() && !selected {
                        *current = *option;
                    }
                }
            });
    });
}

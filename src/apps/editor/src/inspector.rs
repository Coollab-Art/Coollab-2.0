//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, and the scene picked for each of its
//! function slots; a Value UiNode its label and value, an Input its label
//! and default, an Output its label. A hint when nothing, or several
//! things, are selected.

use crate::command::commands::graph::{ResetWireConversion, scenes_fitting};
use crate::command::commands::{SceneToRun, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button;
use crate::document::{Document, NodeId, UiNode, UiNodeKind, WirePlug, input_id};
use crate::node_graph::NodeGraphState;
use crate::wire_conversion::ChoiceLabel;
use coollab_scenes::SceneLibrary;
use egui::{Response, RichText, Ui};
use egui_noodle::{InPin, Wire};
use slots::prelude::{
    BoolValue, IntegerValue, NormalizedValue, NumberMetadata, NumberValue, TextValue, Value,
    ValueMetadata,
};
use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, ColorToSdrColor, Domain, DomainFit, Exposure,
    FrequencyUnit, NormalizedToNumber, Rounding, Tempo, TimeUnit, ValueRange, WireReading,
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
            return value_editor(ui, id, "Value", &value.editing_spec, commands);
        }
        UiNodeKind::Input(input) => {
            label_editor(ui, id, &input.label, commands);
            hint(
                ui,
                "An input of the scene: the nodes placing the scene show a pin for it.",
            );
            return match &input.editing_spec {
                Some(spec) => value_editor(ui, id, "Default", spec, commands),
                None => hint(ui, "Only a wire gives it: it has no default to set."),
            };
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
    let mut shown = 0;
    egui::Grid::new(("inspector_values", id))
        .num_columns(2)
        .show(ui, |ui| {
            for slot in node.scene_inputs() {
                let input = input_id(slot.contract.id.as_str());
                let wired = document.graph_of(id).is_some_and(|graph| {
                    graph.sources_of(InPin { node: id, input }).next().is_some()
                });
                let Some(metadata) = &slot.editing_spec else {
                    continue;
                };
                if wired {
                    continue;
                }
                shown += 1;
                ui.label(slot.label());
                let (value, _) = node.pin_value_or_default(slot, metadata);
                let pin = slot.contract.id.to_string();
                if let Some((edited, response)) = value_widget(ui, &value, metadata) {
                    if edited != *value {
                        commands.push(graph::SetPinValue {
                            node: id,
                            pin: pin.clone(),
                            value: Some(edited),
                        });
                    }
                    if response.drag_stopped() || response.lost_focus() {
                        commands.push(history::EndEntry {
                            key: CoalesceKey::PinValue { node: id, pin },
                        });
                    }
                }
                ui.end_row();
            }
        });
    if shown == 0 && node.function_slots().next().is_none() {
        hint(
            ui,
            "Nothing to set: each of its inputs is wired, or takes what only a wire gives.",
        );
    }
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

/// What a Value UiNode gives, or an Input's default, in a row labelled
/// `row_label`, from its editing spec, and a number's range
/// (`number_range_editor`): `graph.set_value` and `graph.set_editing_spec`,
/// coalesced while dragged.
fn value_editor(
    ui: &mut Ui,
    id: NodeId,
    row_label: &str,
    spec: &ValueMetadata,
    commands: &mut CommandQueue,
) {
    let mut released = false;
    egui::Grid::new(("inspector_value", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(row_label);
            let value = spec.default_value();
            if let Some((edited, response)) = value_widget(ui, &value, spec) {
                if edited != value {
                    commands.push(graph::SetValue {
                        node: id,
                        value: edited,
                    });
                }
                released |= response.drag_stopped() || response.lost_focus();
            }
            ui.end_row();
            if let ValueMetadata::Number(number) = spec {
                ui.label("Range");
                released |= number_range_editor(ui, id, number, commands);
                ui.end_row();
            }
        });
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::NodeValue(id),
        });
    }
}

/// The range of the number `number` edits, each bound it has dragged, a
/// button adding each it lacks - a bound an ISF input may declare alone
/// stays as it is - and one removing both. Returns whether a drag was
/// released.
fn number_range_editor(
    ui: &mut Ui,
    id: NodeId,
    number: &NumberMetadata,
    commands: &mut CommandQueue,
) -> bool {
    let mut released = false;
    let mut ranged = number.clone();
    ui.horizontal(|ui| match (number.min, number.max) {
        (None, None) => {
            if ui.small_button("Add a range").clicked() {
                (ranged.min, ranged.max) = (Some(0.0), Some(1.0));
            }
        }
        (min, max) => {
            let speed = match (min, max) {
                (Some(min), Some(max)) => ((max - min).abs() / 200.0).max(0.001),
                _ => 0.01,
            };
            let bounds = [
                (&mut ranged.min, max.map(|max| max - 1.0), "Add a minimum"),
                (&mut ranged.max, min.map(|min| min + 1.0), "Add a maximum"),
            ];
            for (bound, added, add) in bounds {
                match bound {
                    Some(value) => {
                        let drag = ui.add(egui::DragValue::new(value).speed(speed));
                        released |= drag.drag_stopped() || drag.lost_focus();
                    }
                    None => {
                        if ui.small_button(add).clicked() {
                            *bound = added;
                        }
                    }
                }
            }
            if ui.small_button("Remove").clicked() {
                (ranged.min, ranged.max) = (None, None);
            }
        }
    });
    if ranged != *number {
        commands.push(graph::SetEditingSpec {
            node: id,
            editing_spec: ValueMetadata::Number(ranged),
        });
    }
    released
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

/// A widget editing `value`, and what it holds once edited; `None` for a
/// type no widget edits yet.
// TODO(Slots) widgets for the other value types (vectors, colours,
// enums...), built from `EditingSpec` once step 7 replaces `ValueMetadata`.
fn value_widget(ui: &mut Ui, value: &Value, metadata: &ValueMetadata) -> Option<(Value, Response)> {
    // No `range` on the drags: a value set outside it is not theirs to
    // correct (`guidelines/editor.md`).
    let speed_over = |min: Option<f64>, max: Option<f64>| match (min, max) {
        (Some(min), Some(max)) if max > min => (max - min) / 200.0,
        _ => 0.01,
    };
    Some(match value {
        Value::Number(NumberValue(number)) => {
            let mut number = *number;
            let speed = match metadata {
                ValueMetadata::Number(spec) => speed_over(spec.min, spec.max),
                _ => 0.01,
            };
            let response = ui.add(egui::DragValue::new(&mut number).speed(speed));
            (Value::Number(NumberValue(number)), response)
        }
        Value::Normalized(NormalizedValue(number)) => {
            let mut number = *number;
            let response = ui.add(egui::DragValue::new(&mut number).speed(0.005));
            (Value::Normalized(NormalizedValue(number)), response)
        }
        Value::Integer(IntegerValue(integer)) => {
            let mut integer = *integer;
            let response = ui.add(egui::DragValue::new(&mut integer).speed(0.1));
            (Value::Integer(IntegerValue(integer)), response)
        }
        Value::Bool(BoolValue(checked)) => {
            let mut checked = *checked;
            let response = ui.checkbox(&mut checked, "");
            (Value::Bool(BoolValue(checked)), response)
        }
        Value::Text(TextValue(text)) => {
            let mut text = text.clone();
            let response = ui.text_edit_singleline(&mut text);
            (Value::Text(TextValue(text)), response)
        }
        // Every other type alike: no widget yet.
        _ => {
            ui.label(RichText::new("set by a wire only, for now").weak());
            return None;
        }
    })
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

/// The range the input's editing spec suggests, a number's.
fn target_soft_range(document: &Document, to: InPin<NodeId>) -> Option<ValueRange> {
    let slot = document.node(to.node)?.payload.scene_input(to.input)?;
    match slot.editing_spec.as_ref()? {
        ValueMetadata::Number(spec) => Some(ValueRange::new(spec.min?, spec.max?)),
        _ => None,
    }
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

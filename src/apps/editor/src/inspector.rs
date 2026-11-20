//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, and the scene picked for each of its
//! function slots. A hint when nothing, or several things, are selected.

use crate::command::commands::graph::{ResetWireConversion, scenes_fitting};
use crate::command::commands::{Placing, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button;
use crate::document::{Document, GraphNode, NodeId, WirePlug, input_id};
use crate::node_graph::NodeGraphState;
use crate::wire_conversion::{domain_range, is_black, rounding_label, short_label};
use coollab_scenes::SceneLibrary;
use egui::{Response, RichText, Ui};
use egui_noodle::{InPin, Wire};
use slots::prelude::{
    BoolValue, IntegerValue, NormalizedValue, NumberValue, TextValue, Value, ValueMetadata,
};
use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, ColorToSdrColor, Domain, DomainFit, FrequencyUnit,
    KindConversion, NormalizedToNumber, Rounding, Tempo, TimeUnit, ValueRange,
};
use std::mem::discriminant;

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

/// A dropdown per function slot of its scene, listing the scenes that fit
/// it: picking one issues `graph.pick_scene`.
fn show_picks(
    ui: &mut Ui,
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    node: &GraphNode,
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
                    let fitting = scenes_fitting(document, library, node, slot);
                    if fitting.is_empty() {
                        ui.label("No scene fits");
                    }
                    for (name, placing) in fitting {
                        let is_picked = matches!(
                            placing,
                            Placing::Scene(placed) if Some(placed) == picked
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
    let Some(plug) = document.wire_plug(wire) else {
        return hint(ui, "That wire is gone.");
    };
    let target_domain = match plug {
        WirePlug::Allowed { target_domain, .. } => *target_domain,
        WirePlug::RowsRead => {
            return hint(
                ui,
                "It applies the node it feeds to every row of what it carries: nothing to convert.",
            );
        }
        WirePlug::Refused { reason, .. } => {
            ui.label(RichText::new(reason).color(ui.visuals().error_fg_color));
            return;
        }
        WirePlug::Unknown => return hint(ui, "One of its nodes does not load: nothing known."),
    };
    let Some((applied, fell_back)) = plug.applied(document.wire_conversion(wire.to)) else {
        return;
    };
    if short_label(&applied, target_domain.as_ref()).is_none() {
        return hint(ui, "It converts nothing there is a choice about.");
    }
    if fell_back {
        hint(
            ui,
            "The conversion chosen on it no longer fits its types: it is back to its default.",
        );
    }
    let soft_range = target_soft_range(document, wire.to);
    let mut edited = applied;
    let mut released = false;
    ui.push_id(("inspector_wire", wire), |ui| {
        if let Some(kind) = &mut edited.kind {
            kind_editor(ui, kind, soft_range, &mut released);
        }
        if let Some(alpha) = &mut edited.alpha {
            alpha_editor(ui, alpha);
        }
        if let (Some(fit), Some(domain)) = (&mut edited.domain, &target_domain) {
            domain_editor(ui, fit, domain, &mut released);
        }
    });
    if edited != applied {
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
        ValueMetadata::Number(spec) => Some(ValueRange {
            min: spec.min?,
            max: spec.max?,
        }),
        _ => None,
    }
}

fn kind_editor(
    ui: &mut Ui,
    kind: &mut KindConversion,
    soft_range: Option<ValueRange>,
    released: &mut bool,
) {
    match kind {
        KindConversion::Subtype | KindConversion::Stored => {}
        KindConversion::NumberToInteger(rounding) | KindConversion::Size2DToImageSize(rounding) => {
            choice(
                ui,
                "Rounding",
                rounding,
                &[Rounding::Round, Rounding::Floor, Rounding::Ceil]
                    .map(|rounding| (rounding, rounding_label(rounding))),
            );
        }
        KindConversion::NormalizedToNumber(reading) => {
            let remapped = soft_range.unwrap_or(ValueRange { min: 0.0, max: 1.0 });
            let current_range = match reading {
                NormalizedToNumber::Remap(range) => *range,
                NormalizedToNumber::AsIs => remapped,
            };
            choice(
                ui,
                "0-1 value",
                reading,
                &[
                    (NormalizedToNumber::AsIs, "as it is"),
                    (
                        NormalizedToNumber::Remap(current_range),
                        "remapped onto a range",
                    ),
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
                                soft_range.min, soft_range.max
                            ),
                        );
                    }
                }
            }
        }
        KindConversion::ColorToSdrColor(reading) => choice(
            ui,
            "Out of 0-1",
            reading,
            &[
                (ColorToSdrColor::Clamp, "clamp"),
                (ColorToSdrColor::Tonemap, "tonemap (ACES)"),
            ],
        ),
        KindConversion::ColorToNumber(reading) => choice(
            ui,
            "Read as",
            reading,
            &[
                (ColorToNumber::Luminance, "luminance"),
                (ColorToNumber::Average, "average"),
            ],
        ),
        KindConversion::DurationToNumber(unit) | KindConversion::TimePointToNumber(unit) => {
            let tempo = match unit {
                TimeUnit::Beats(tempo) => *tempo,
                TimeUnit::Seconds | TimeUnit::Milliseconds | TimeUnit::Minutes => Tempo(120.0),
            };
            choice(
                ui,
                "In",
                unit,
                &[
                    (TimeUnit::Seconds, "seconds"),
                    (TimeUnit::Milliseconds, "milliseconds"),
                    (TimeUnit::Minutes, "minutes"),
                    (TimeUnit::Beats(tempo), "beats"),
                ],
            );
            if let TimeUnit::Beats(Tempo(bpm)) = unit {
                ui.horizontal(|ui| {
                    ui.label("Tempo");
                    let response = ui.add(egui::DragValue::new(bpm).suffix(" BPM"));
                    *released |= response.drag_stopped() || response.lost_focus();
                });
            }
        }
        KindConversion::FrequencyToNumber(unit) => choice(
            ui,
            "In",
            unit,
            &[
                (FrequencyUnit::Hertz, "hertz"),
                (FrequencyUnit::Bpm, "beats per minute"),
            ],
        ),
    }
}

fn alpha_editor(ui: &mut Ui, alpha: &mut AlphaRemoval) {
    let backdrop = match alpha {
        AlphaRemoval::CompositeOver(backdrop) if !is_black(*backdrop) => *backdrop,
        AlphaRemoval::CompositeOver(_) | AlphaRemoval::Drop => Backdrop {
            red: 0.5,
            green: 0.5,
            blue: 0.5,
        },
    };
    let options = [
        (AlphaRemoval::Drop, "drop it"),
        (AlphaRemoval::CompositeOver(Backdrop::BLACK), "over black"),
        (AlphaRemoval::CompositeOver(backdrop), "over a colour"),
    ];
    let selected = match alpha {
        AlphaRemoval::Drop => 0,
        AlphaRemoval::CompositeOver(backdrop) if is_black(*backdrop) => 1,
        AlphaRemoval::CompositeOver(_) => 2,
    };
    ui.horizontal(|ui| {
        ui.label("Alpha");
        egui::ComboBox::from_id_salt("alpha")
            .selected_text(options[selected].1)
            .show_ui(ui, |ui| {
                for (index, (option, label)) in options.iter().enumerate() {
                    if ui.selectable_label(index == selected, *label).clicked() {
                        *alpha = *option;
                    }
                }
            });
        if let AlphaRemoval::CompositeOver(backdrop) = alpha
            && !is_black(*backdrop)
        {
            let mut rgb = [backdrop.red, backdrop.green, backdrop.blue];
            if ui.color_edit_button_rgb(&mut rgb).changed() {
                *backdrop = Backdrop {
                    red: rgb[0],
                    green: rgb[1],
                    blue: rgb[2],
                };
            }
        }
    });
}

fn domain_editor(ui: &mut Ui, fit: &mut DomainFit, domain: &Domain, released: &mut bool) {
    let bounds = domain_range(domain);
    let current_range = match fit {
        DomainFit::Remap(range) => Some(*range),
        DomainFit::Clamp | DomainFit::Wrap => bounds,
    };
    let mut options = vec![(DomainFit::Clamp, "clamp")];
    // A wrap and a remap need both ends (`DomainFit::suits`).
    if let Some(range) = current_range.filter(|_| domain.is_bounded()) {
        options.extend([
            (DomainFit::Wrap, "wrap"),
            (DomainFit::Remap(range), "remap a range onto it"),
        ]);
    }
    choice(ui, "Out of its range", fit, &options);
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
        for end in [&mut range.min, &mut range.max] {
            let response = ui.add(egui::DragValue::new(end).speed(0.01));
            *released |= response.drag_stopped() || response.lost_focus();
        }
    });
}

/// A dropdown picking one of `options`, told apart by their variant: an
/// option carrying data is offered with the data `current` holds, or a
/// default.
fn choice<T: Copy>(ui: &mut Ui, label: &str, current: &mut T, options: &[(T, &str)]) {
    let shown = options
        .iter()
        .find(|(option, _)| discriminant(option) == discriminant(current))
        .map_or("", |(_, name)| *name);
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (option, name) in options {
                    let selected = discriminant(option) == discriminant(current);
                    if ui.selectable_label(selected, *name).clicked() && !selected {
                        *current = *option;
                    }
                }
            });
    });
}

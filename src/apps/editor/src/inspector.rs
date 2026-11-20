//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, and the scene picked for each of its
//! function slots; a Value UiNode its label, its value and the range a drag
//! of it spans, an Input its label, default and range, an Output its label.
//! A Value's value and an Input's default are inputs of their own nobody
//! wires (`coollab_formats::VALUE_INPUT`), edited like any other. A hint
//! when nothing, or several things, are selected.

use crate::command::commands::graph::{ResetWireConversion, scenes_fitting};
use crate::command::commands::{SceneToRun, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button;
use crate::document::{Document, NodeId, UiNode, UiNodeKind, WirePlug, input_id};
use crate::node_graph::NodeGraphState;
use crate::wire_conversion::ChoiceLabel;
use coollab_scenes::SceneLibrary;
use egui::{Response, RichText, Ui};
use egui_noodle::{InputId, Wire};
use slots::prelude::*;
use slots::{
    AlphaRemoval, Backdrop, ColorSpace, ColorToNumber, ColorToSdrColor, Domain, DomainFit,
    EditingSpec, FrequencyUnit, NormalizedToNumber, Rounding, Tempo, TimeUnit, TypeKind,
    ValueRange, WireReading,
};
use std::collections::BTreeSet;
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
            if !input.takes_a_value() {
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
    let wired: BTreeSet<InputId> = document
        .graph_of(id)
        .map(|graph| {
            graph
                .wires()
                .iter()
                .filter(|wire| wire.to.node == id)
                .map(|wire| wire.to.input)
                .collect()
        })
        .unwrap_or_default();
    egui::Grid::new(("inspector_values", id))
        .num_columns(2)
        .show(ui, |ui| {
            for slot in node.scene_inputs() {
                if wired.contains(&input_id(slot.contract.id.as_str())) {
                    continue;
                }
                let Some((value, _)) = node.pin_value_or_default(slot) else {
                    continue;
                };
                shown += 1;
                ui.label(slot.label());
                let pin = slot.contract.id.to_string();
                let widget_id = egui::Id::new(("inspector_value", id, &pin));
                if let Some((edited, released)) =
                    value_widget(ui, widget_id, &value, &slot.editing_spec)
                {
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
    let Some((value, _)) = node.own_value() else {
        return;
    };
    if !is_edited_by_drags(&value) {
        return;
    }
    let mut released = false;
    let mut edited = spec.clone();
    ui.horizontal(|ui| {
        ui.label("Range");
        match &mut edited.soft_range {
            None => {
                if ui.small_button("Add a range").clicked() {
                    edited.soft_range = Some(spec.soft_range_or_fallback(value.kind()));
                }
            }
            Some(range) => {
                range_drags(ui, range, &mut released);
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
            key: CoalesceKey::EditingSpec(id),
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
/// whether the gesture ended (a drag released, a click, the picker closed);
/// `None` for a type no widget edits yet. `id` keys the state a widget
/// keeps between frames (a dropdown's).
// TODO(Slots) widgets for the types left (a matrix, a date, a path, a rich
// text, an image size, an encoding, a time, an event).
fn value_widget(
    ui: &mut Ui,
    id: egui::Id,
    value: &Value,
    spec: &EditingSpec,
) -> Option<(Value, bool)> {
    // No `range` on the drags: a value set outside it is not theirs to
    // correct (`guidelines/editor.md`).
    let speed = drag_speed(spec.soft_range_or_fallback(value.kind()));
    let drag_ended = |response: &Response| response.drag_stopped() || response.lost_focus();
    let mut edited = value.clone();
    let released = if let Some(components) = edited.float_components_mut() {
        drag_ended(&component_drags(ui, components, speed, |component| {
            spec.snapped(component)
        }))
    } else if let Some(components) = edited.integer_components_mut() {
        drag_ended(&component_drags(ui, components, 0.1, |component| component))
    } else {
        match &mut edited {
            Value::Bool(BoolValue(checked)) => ui.checkbox(checked, "").changed(),
            Value::Text(TextValue(text)) => drag_ended(&ui.text_edit_singleline(text)),
            Value::Color(color) | Value::SdrColor(SdrColorValue(color)) => color_picker(ui, color),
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

/// Whether [`value_widget`] edits `value` with drags, which a soft range
/// spans.
fn is_edited_by_drags(value: &Value) -> bool {
    value.float_components().is_some() || value.integer_components().is_some()
}

/// A drag per component, in a row, each snapped to the spec's step: their
/// responses as one.
fn component_drags<T: egui::emath::Numeric>(
    ui: &mut Ui,
    components: &mut [T],
    speed: f64,
    snapped: impl Fn(T) -> T,
) -> Response {
    ui.horizontal(|ui| {
        let mut row: Option<Response> = None;
        for component in components {
            let response = ui.add(egui::DragValue::new(component).speed(speed));
            if response.changed() {
                *component = snapped(*component);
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

/// How fast a drag over `range` moves: across it in 200 points.
fn drag_speed(range: ValueRange) -> f64 {
    ((range.max.0 - range.min.0).abs() / 200.0).max(0.001)
}

/// The picker's colour is linear, a colour value sRGB with straight alpha
/// (`ColorValue::ENCODING`): converted on the way in and out. Whether the
/// gesture ended ([`color_button_gesture`]).
// TODO(Color) the picker clamps to [0, 1]: an HDR colour above it comes back
// clamped once edited.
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

/// Shows `button`, one of egui's colour buttons, which edits in a popup and
/// reports no gesture of its own, and whether the gesture editing through it
/// ended: a drag released while its popup is open, or its popup closed (a
/// value typed into the picker's fields).
fn color_button_gesture(ui: &mut Ui, button: impl FnOnce(&mut Ui) -> Response) -> (Response, bool) {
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
    let Some(target) = document
        .node(wire.to.node)
        .and_then(|node| node.payload.scene_input(wire.to.input))
    else {
        return hint(ui, "The input it feeds is gone.");
    };
    let target_spec = &target.editing_spec;
    let mut edited = current;
    let mut released = false;
    ui.push_id(("inspector_wire", wire), |ui| {
        if let Some(reading) = &mut edited.kind {
            reading_editor(ui, reading, target_spec, &mut released);
        }
        if let Some(input_removal) = offer.alpha_removal() {
            alpha_editor(ui, &mut edited.alpha, input_removal, &mut released);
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

/// `reading`, the reading of a wire into an input edited as `target_spec`
/// says.
fn reading_editor(
    ui: &mut Ui,
    reading: &mut WireReading,
    target_spec: &EditingSpec,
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
            let soft_range = target_spec.soft_range;
            let default_range = target_spec.soft_range_or_fallback(TypeKind::Number);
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
        WireReading::ColorToSdrColor(reading) => variant_dropdown(
            ui,
            "Out of 0-1",
            reading,
            &ColorToSdrColor::iter().collect::<Vec<_>>(),
        ),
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
fn alpha_editor(
    ui: &mut Ui,
    chosen: &mut Option<AlphaRemoval>,
    input_removal: AlphaRemoval,
    released: &mut bool,
) {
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
            // The picker's colour is linear, a backdrop's sRGB.
            let mut linear = backdrop.in_linear_light();
            let (response, ended) =
                color_button_gesture(ui, |ui| ui.color_edit_button_rgb(&mut linear));
            if response.changed() {
                *backdrop = Backdrop::new(
                    linear.map(|channel| ColorSpace::Srgb.channel_from_linear(channel)),
                );
            }
            *released |= ended;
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
        range_drags(ui, range, released);
    });
}

/// A drag per end of `range`.
fn range_drags(ui: &mut Ui, range: &mut ValueRange, released: &mut bool) {
    let speed = drag_speed(*range);
    for end in [&mut range.min.0, &mut range.max.0] {
        let response = ui.add(egui::DragValue::new(end).speed(speed));
        *released |= response.drag_stopped() || response.lost_focus();
    }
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

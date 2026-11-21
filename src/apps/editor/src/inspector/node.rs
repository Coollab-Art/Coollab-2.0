use super::hint;
use super::value_widgets::{is_edited_by_drags, range_drags, value_widget};
use crate::command::commands::graph::scenes_fitting;
use crate::command::commands::{SceneToRun, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::{Document, NodeId, UiNode, UiNodeKind, input_id};
use coollab_scenes::SceneLibrary;
use egui::Ui;
use egui_noodle::InputId;
use slots::EditingSpec;
use std::collections::BTreeSet;

pub(super) fn show_node(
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
        UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => {}
        UiNodeKind::Population(_) => {
            return hint(
                ui,
                "The particles of the scene: one per row of the Table wired into it.",
            );
        }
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

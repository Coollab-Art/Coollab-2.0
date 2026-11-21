use super::hint;
use super::value_widgets::{is_edited_by_drags, range_drags, value_widget};
use crate::command::commands::graph::scenes_fitting;
use crate::command::commands::{SceneToRun, graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::{Document, NodeId, UiNode, UiNodeKind, input_id};
use crate::widgets::{self, Enabled};
use coollab_formats::ui_graph::MIN_RATE_INPUT;
use coollab_scenes::SceneLibrary;
use egui::{RichText, Ui};
use egui_noodle::InputId;
use slots::prelude::{FrequencyValue, Value};
use slots::{EditingSpec, SlotId};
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
    ui.heading(node.name(document.entries()));
    if node.may_be_disabled() {
        let mut enabled = node.enabled();
        let toggled = ui
            .checkbox(&mut enabled, "Enabled")
            .on_hover_text(
                "A disabled node is left out of its particle system, kept with its wiring.",
            )
            .changed();
        if toggled {
            commands.push(graph::SetEnabled { node: id, enabled });
        }
    }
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
/// placed scene's inputs, a Value's value, an Input's default. One its
/// `used_when` says is unused is greyed out; a particle scene's minimum
/// rate says the rate it applies. Returns how many it shows.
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
    // What a condition reads: unknown for a wired input.
    let value_of = |controller: &SlotId| -> Option<&Value> {
        let input = input_id(controller.as_str());
        if wired.contains(&input) {
            return None;
        }
        (node.pin_value(input)).or_else(|| node.scene_input(input)?.default.as_ref())
    };
    let rules_min_rate = (node.scene())
        .filter(|scene| {
            document
                .scene(*scene)
                .and_then(|scene| scene.dimension())
                .is_some()
        })
        .map(|scene| document.particle_rules_min_rate(scene));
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
                let used = (slot.contract.used_when.as_ref())
                    .is_none_or(|condition| condition.holds(&value_of));
                let enabled = Enabled::when(
                    used,
                    "Unused: what it changes is not driven. Turn on the toggle driving it to use it.",
                );
                let widget = widgets::enabled_scope(ui, enabled, |ui| {
                    value_widget(ui, widget_id, &value, &slot.editing_spec)
                });
                if let Some((edited, released)) = widget {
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
                if let (Some(rules), Value::Frequency(FrequencyValue(input))) =
                    (&rules_min_rate, &*value)
                    && slot.contract.id.as_str() == MIN_RATE_INPUT
                {
                    ui.label("");
                    let applied = min_rate_readout(*input, rules.as_ref().map(|rate| rate.0));
                    ui.label(RichText::new(format!("Applied: {applied}")).weak())
                        .on_hover_text("Its particles step at least at the higher of this and what its rules ask for.");
                    ui.end_row();
                }
            }
        });
    shown
}

/// The minimum rate a particle scene steps at, of its input at `input_hz`
/// (0: none) and the highest its rules ask for, `rules_hz`, and why.
fn min_rate_readout(input_hz: f64, rules_hz: Option<f64>) -> String {
    match (input_hz > 0.0, rules_hz) {
        (false, None) => "none".to_owned(),
        (false, Some(rules)) => format!("none (rules: {rules} Hz)"),
        (true, Some(rules)) if rules > input_hz => format!("{input_hz} Hz -> {rules} Hz (rules)"),
        (true, _) => format!("{input_hz} Hz"),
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

#[cfg(test)]
mod tests {
    use super::min_rate_readout;

    /// The readout says the rate applied, and where it comes from: the
    /// rules' only above the input's.
    #[test]
    fn the_minimum_rate_readout_says_which_rate_applies() {
        assert_eq!(min_rate_readout(0.0, None), "none");
        assert_eq!(min_rate_readout(0.0, Some(60.0)), "none (rules: 60 Hz)");
        assert_eq!(min_rate_readout(30.0, Some(60.0)), "30 Hz -> 60 Hz (rules)");
        assert_eq!(min_rate_readout(90.0, Some(60.0)), "90 Hz");
        assert_eq!(min_rate_readout(30.0, None), "30 Hz");
    }
}

use super::hint;
use super::value_widgets::{is_edited_by_drags, range_drags, value_widget};
use crate::command::commands::graph::scenes_fitting;
use crate::command::commands::{SceneToRun, graph, history, preview};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button_with;
use crate::document::{Document, NodeId, Origin, SceneId, UiNode, UiNodeKind, input_id};
use crate::widgets::{self, Enabled};
use coollab_formats::TableUse;
use coollab_formats::ui_graph::MIN_RATE_INPUT;
use coollab_scenes::SceneLibrary;
use egui::{RichText, Ui};
use slots::prelude::{FrequencyValue, Value};
use slots::{ArchetypePart, EditingSpec, SlotId};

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
    if document.takes_a_filter(id) {
        filter_editor(ui, document, id, node, commands);
    }
    match node.kind() {
        UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => {}
        UiNodeKind::TableOfParticles(table) => {
            hint(
                ui,
                match table.table_use {
                    TableUse::Population => {
                        "The particles of the scene: one per row of the Table wired into it."
                    }
                    TableUse::Spawner => {
                        "Gives birth, at each frame, to a particle per row of the Table wired into it."
                    }
                },
            );
            return overridden_columns(ui, document, id);
        }
        UiNodeKind::Value(value) => {
            label_editor(ui, id, &value.label, commands);
            value_grid(ui, document, id, node, commands);
            return editing_spec_editor(ui, id, node, &value.editing_spec, commands);
        }
        UiNodeKind::Input(input) => {
            label_editor(ui, id, &input.label, commands);
            part_hint(ui, input.archetype_part);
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
            part_hint(ui, output.archetype_part);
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

/// The part of its scene's archetype an Input or an Output plays, which
/// keeps it in its scene; nothing for one playing none.
fn part_hint(ui: &mut Ui, part: Option<ArchetypePart>) {
    if let Some(part) = part {
        hint(
            ui,
            &format!(
                "{} - one of the scene's main inputs and outputs, which stay: it can't be deleted or converted.",
                part.label()
            ),
        );
    }
}

/// A widget per value input of `node` nothing is wired into, from its
/// editing spec, issuing `graph.set_pin_value`, coalesced while dragged: a
/// placed scene's inputs, a Value's value, an Input's default. One its
/// `used_when` says is unused is greyed out; a particle scene's minimum
/// rate says the rate it applies. An Event shows a button triggering it
/// for the preview's next frame (its first step). Returns how many it
/// shows.
fn value_grid(
    ui: &mut Ui,
    document: &Document,
    id: NodeId,
    node: &UiNode,
    commands: &mut CommandQueue,
) -> usize {
    let mut shown = 0;
    let wired = document.wired_inputs(id);
    let rules_min_rate = (node.scene())
        .filter(|scene| {
            document
                .scene(*scene)
                .and_then(|scene| scene.dimension())
                .is_some()
        })
        // Unknown when its graph does not project, which its compile reports.
        .map(|scene| {
            per_compile(ui, document, scene, "rules_min_rate", || {
                document.particle_rules_min_rate(scene).ok().flatten()
            })
        });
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
                let pin = &slot.contract.id;
                if slot.contract.slot_type().is_event() {
                    trigger_button(ui, id, pin, commands);
                    ui.end_row();
                    continue;
                }
                let widget_id = egui::Id::new(("inspector_value", id, pin));
                let enabled = Enabled::when(
                    document.is_input_used(id, slot),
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
                            key: CoalesceKey::PinValue {
                                node: id,
                                pin: pin.clone(),
                            },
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

/// The button issuing `preview.trigger_event` on the input `pin` of `id`,
/// greyed while the command can't run.
fn trigger_button(ui: &mut Ui, id: NodeId, pin: &SlotId, commands: &mut CommandQueue) {
    let trigger = preview::TriggerEvent {
        node: id,
        pin: pin.clone(),
    };
    command_button_with(ui, commands, egui::Button::new("Trigger"), trigger)
        .on_hover_text("Fires the event for the preview's next frame (its first step).");
}

/// Each column of the Table into the population or the Table spawner `id` a
/// rule writes over, and that rule: a column is where its attribute starts,
/// never silently replaced.
fn overridden_columns(ui: &mut Ui, document: &Document, id: NodeId) {
    let Some(scene) = document.scene_of(id) else {
        return;
    };
    // Unknown when its graph does not project, which its compile reports.
    let overridden = per_compile(ui, document, scene, "overridden_columns", || {
        document.overridden_columns(scene).unwrap_or_default()
    });
    for column in overridden.iter().filter(|column| column.ui_node == id) {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "Its column `{}` is overridden by '{}'",
                column.column,
                document.label_of(column.rule)
            ),
        )
        .on_hover_text("The rule sets that attribute at birth, over the column's value.");
    }
}

/// Which particles the UiNode `id` runs on or draws: a checkbox per source of its
/// particle scene, and its condition, sent with `graph.set_filter` once the
/// field loses the keyboard: each keystroke would recompile.
fn filter_editor(
    ui: &mut Ui,
    document: &Document,
    id: NodeId,
    node: &UiNode,
    commands: &mut CommandQueue,
) {
    let Some(scene) = document.scene_of(id) else {
        return;
    };
    let filter = node.filter();
    let set_filter = |sources: Vec<NodeId>, condition: Option<String>| graph::SetFilter {
        node: id,
        sources,
        condition,
    };
    ui.separator();
    ui.label(RichText::new("Filter").strong())
        .on_hover_text("For the particles it leaves out, a rule's stages are skipped - a force adds nothing, an Init leaves the attribute as it was - and a renderer draws nothing.");
    // Unknown when its graph does not project, which its compile reports.
    let sources = per_compile(ui, document, scene, "particle_sources", || {
        document.particle_sources(scene).unwrap_or_default()
    });
    ui.label("Of the particles of")
        .on_hover_text("None checked: every source's.");
    for (source, label) in sources {
        let mut checked = filter.sources.contains(&source);
        if ui.checkbox(&mut checked, label).changed() {
            let mut sources = filter.sources.clone();
            match checked {
                true => sources.push(source),
                false => sources.retain(|kept| *kept != source),
            }
            commands.push(set_filter(sources, filter.condition.clone()));
        }
    }
    let typing = egui::Id::new(("inspector_filter_condition", id));
    let condition = filter.condition.clone().unwrap_or_default();
    let mut text: String = ui
        .data(|data| data.get_temp(typing))
        .unwrap_or_else(|| condition.clone());
    let response = ui
        .horizontal(|ui| {
            ui.label("When");
            widgets::text_field(
                ui,
                egui::TextEdit::singleline(&mut text),
                "always, or a condition such as age > 2.0",
            )
        })
        .inner
        .on_hover_text("A WGSL boolean expression over the particle's attributes, each named as rule code names it - position, velocity, age, lifetime, color, radius, opacity... - and over the columns its Spawn from Table nodes copy into their particles, by their name.");
    if response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(typing));
        if text.trim() != condition {
            commands.push(set_filter(filter.sources.clone(), Some(text)));
        }
    } else if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(typing, text));
    }
}

/// What `compute` tells of the particle scene `scene`, worked out once per
/// change of its compile key, which covers everything it reads: it projects
/// the scene's graph, too slow for every frame the Inspector is drawn.
/// `what` names it among the others kept so.
fn per_compile<T: Clone + Send + Sync + 'static>(
    ui: &Ui,
    document: &Document,
    scene: SceneId,
    what: &'static str,
    compute: impl FnOnce() -> T,
) -> T {
    let Ok(key) = document.compiled_scene_key(scene) else {
        return compute();
    };
    let id = egui::Id::new(("inspector_per_compile", what, scene));
    if let Some((cached_key, cached)) = ui.data(|data| data.get_temp::<(u64, T)>(id))
        && cached_key == key
    {
        return cached;
    }
    let computed = compute();
    ui.data_mut(|data| data.insert_temp(id, (key, computed.clone())));
    computed
}

/// The minimum rate a particle scene steps at, of its input at `input_hz`
/// (0: none) and the highest its rules ask for, `rules_hz`, and why; a rate
/// below 0 Hz, which its running refuses, said invalid.
fn min_rate_readout(input_hz: f64, rules_hz: Option<f64>) -> String {
    if input_hz.is_nan() || input_hz < 0.0 {
        return "invalid: a minimum rate is 0 Hz or more".to_owned();
    }
    match (input_hz > 0.0, rules_hz) {
        (false, None) => "none".to_owned(),
        (false, Some(rules)) => format!("none (rules: {})", hertz(rules)),
        (true, Some(rules)) if rules > input_hz => {
            format!("{} -> {} (rules)", hertz(input_hz), hertz(rules))
        }
        (true, _) => hertz(input_hz),
    }
}

/// `rate_hz` in hertz, to the hundredth at most: `29.97 Hz`, `60 Hz`.
fn hertz(rate_hz: f64) -> String {
    let rounded = format!("{rate_hz:.2}");
    let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
    format!("{trimmed} Hz")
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
                    // A library entry is picked through the project's copy of
                    // its version.
                    for (name, placing) in fitting {
                        let is_picked = match &placing {
                            SceneToRun::Scene(placed) => Some(*placed) == picked,
                            SceneToRun::Library(entry) => {
                                library.find(entry).is_some_and(|current| {
                                    let origin = Origin::Library {
                                        entry: entry.clone(),
                                        version_hash: current.version_hash(),
                                    };
                                    picked.is_some() && document.existing_copy(&origin) == picked
                                })
                            }
                        };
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
        let none = min_rate_readout(0.0, None);
        assert!(none.contains("none") && !none.contains("Hz"));
        let rules_alone = min_rate_readout(0.0, Some(60.0));
        assert!(rules_alone.contains("none") && rules_alone.contains("60 Hz"));
        let raised = min_rate_readout(30.0, Some(60.0));
        assert!(raised.contains("30 Hz") && raised.contains("60 Hz") && raised.contains("rules"));
        let above = min_rate_readout(90.0, Some(60.0));
        assert!(above.contains("90 Hz") && !above.contains("60"));
        assert!(min_rate_readout(30.0, None).contains("30 Hz"));
    }

    /// A rate is rounded to the hundredth, and one below 0 Hz, which the
    /// runtime refuses, never reads as none.
    #[test]
    fn the_minimum_rate_readout_rounds_and_says_a_negative_rate_is_invalid() {
        assert!(min_rate_readout(1.0 / 3.0, None).contains("0.33 Hz"));
        assert!(min_rate_readout(29.97, None).contains("29.97 Hz"));
        for invalid in [-1.0, f64::NAN] {
            let readout = min_rate_readout(invalid, Some(60.0));
            assert!(readout.contains("invalid") && !readout.contains("none"));
        }
    }
}

use super::hint;
use super::value_widgets::{is_edited_by_number_widgets, soft_range_ends, value_widget};
use crate::command::commands::graph::{PLAYS_A_PART, scenes_fitting};
use crate::command::commands::{SceneToRun, graph, history, preview};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button_with;
use crate::document::{Document, NodeId, Origin, UiNode, UiNodeKind, input_id, pin_takes};
use crate::node_graph::node_toggles;
use crate::number_widget::NumberWidget;
use crate::widgets::{self, Enabled};
use coollab_formats::TableUse;
use coollab_formats::ui_graph::MIN_RATE_INPUT;
use coollab_scenes::SceneLibrary;
use egui::{RichText, Ui};
use slots::prelude::{FrequencyValue, Value};
use slots::{ArchetypePart, Bound, Domain, DragSpeed, EditingSpec, InputSlot, Scale, SlotId, Step};
use utils::FloatBits;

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
    if node.may_be_disabled() || !node.drive_toggles().is_empty() {
        // The same toggles as on the canvas: whether it takes part, and what
        // it drives.
        ui.horizontal(|ui| {
            let ink = ui.visuals().strong_text_color();
            node_toggles(ui, id, node, ink, commands);
        });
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
        hint(ui, &format!("{} - {PLAYS_A_PART}.", part.label()));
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
        .map(|scene| document.particle_rules_min_rate(scene));
    egui::Grid::new(("inspector_values", id))
        .num_columns(2)
        .show(ui, |ui| {
            let toggles: Vec<SlotId> = (node.drive_toggles().into_iter())
                .map(|(_, pin, _)| pin)
                .collect();
            for slot in node.scene_inputs() {
                // Drawn above as icon toggles.
                if wired.contains(&input_id(slot.contract.id.as_str()))
                    || toggles.contains(&slot.contract.id)
                {
                    continue;
                }
                let Some((read, _)) = node.pin_value_or_default(slot) else {
                    continue;
                };
                // A value set outside the pin's domain is shown as set, the
                // widget outlining it, though it is read brought into it.
                let value = (node.pin_value(input_id(slot.contract.id.as_str())))
                    .filter(|set| pin_takes(slot, set))
                    .unwrap_or(&read);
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
                    value_widget(ui, widget_id, value, slot)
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
    let overridden = document.overridden_columns(scene);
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
    let sources = document.particle_sources(scene);
    ui.label("Of the particles of")
        .on_hover_text("None checked: every source's.");
    for (source, label) in sources {
        let mut checked = filter.sources.contains(&source);
        if ui.checkbox(&mut checked, label).changed() {
            let mut sources = filter.sources.clone();
            if checked {
                sources.push(source)
            } else {
                sources.retain(|kept| *kept != source)
            }
            commands.push(set_filter(sources, filter.condition.clone()));
        }
    }
    let condition = filter.condition.clone().unwrap_or_default();
    let (response, committed) = ui
        .horizontal(|ui| {
            ui.label("When");
            widgets::text_field_committed_on_blur(
                ui,
                egui::Id::new(("inspector_filter_condition", id)),
                &condition,
                widgets::Lines::One,
                "always, or a condition such as age > 2.0",
            )
        })
        .inner;
    response.on_hover_text("A WGSL boolean expression over the particle's attributes, each named as rule code names it - position, velocity, age, lifetime, color, radius, opacity... - and over the columns its Spawn from Table nodes copy into their particles, by their name.");
    if let Some(text) = committed {
        commands.push(set_filter(filter.sources.clone(), Some(text)));
    }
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
    let (_, committed) = ui
        .horizontal(|ui| {
            ui.label("Label");
            let draft_id = egui::Id::new(("inspector_label", id));
            widgets::text_field_committed_on_blur(ui, draft_id, label, widgets::Lines::One, "Label")
        })
        .inner;
    if let Some(text) = committed.filter(|text| !text.is_empty()) {
        commands.push(graph::SetLabel {
            node: id,
            label: text,
        });
    }
}

/// How the value of a Value UiNode, or an Input's default, is edited, with
/// `graph.set_editing_spec`, coalesced while dragged: the soft range its
/// control spans, each end dragged or infinite; its scale and drag speed,
/// the speed decided for it shown while it declares none; its step and
/// precision. Nothing for a type no number widget edits.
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
    if !is_edited_by_number_widgets(&value) {
        return;
    }
    let domain = (node.scene_input(input_id(coollab_formats::VALUE_INPUT))).and_then(InputSlot::domain);
    let mut released = false;
    let mut edited = spec.clone();
    // An end made finite starts at the value.
    let value_now = match (value.float_components(), value.integer_components()) {
        (Some(components), _) => components.first().copied(),
        (None, Some(components)) => components.first().map(|&component| component as f64),
        (None, None) => None,
    }
    .unwrap_or(0.0);
    let height = ui.spacing().interact_size.y;
    egui::Grid::new(("inspector_editing_spec", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Range");
            ui.horizontal(|ui| {
                let speed = spec.drag_speed(domain.as_ref(), value.kind());
                soft_range_ends(ui, &mut edited.soft_range, speed, value_now, &mut released);
            });
            ui.end_row();

            ui.label("Scale");
            ui.horizontal(|ui| {
                let logarithmic = matches!(edited.scale, Scale::Logarithmic { .. });
                if ui.selectable_label(!logarithmic, "Linear").clicked() && logarithmic {
                    edited.scale = Scale::Linear { drag_speed: None };
                    released = true;
                }
                if ui.selectable_label(logarithmic, "Logarithmic").clicked() && !logarithmic {
                    edited.scale = Scale::Logarithmic { drag_log_speed: None };
                    released = true;
                }
            });
            ui.end_row();

            ui.label("Drag speed");
            ui.horizontal(|ui| {
                let decided = match edited.drag_speed(domain.as_ref(), value.kind()) {
                    DragSpeed::Linear { per_cm } => per_cm,
                    DragSpeed::Logarithmic { decades_per_cm } => decades_per_cm,
                };
                let (declared, unit) = match &mut edited.scale {
                    Scale::Linear { drag_speed } => (drag_speed, " per cm"),
                    Scale::Logarithmic { drag_log_speed } => (drag_log_speed, " decades per cm"),
                };
                match declared {
                    Some(FloatBits(speed)) => {
                        let response = ui.add_sized(
                            [120.0, height],
                            NumberWidget::new(speed)
                                .speed(DragSpeed::Logarithmic {
                                    decades_per_cm: 0.2,
                                })
                                .domain(Domain::new(Bound::exclusive(0.0), Bound::Unbounded).ok())
                                .suffix(unit),
                        );
                        released |= response.drag_stopped() || response.lost_focus();
                        if ui.small_button("Reset").clicked() {
                            *declared = None;
                            released = true;
                        }
                    }
                    None => {
                        ui.label(RichText::new(format!("{decided:.3}{unit}")).weak())
                            .on_hover_text("Decided from its range or its type: set it to change it");
                        if ui.small_button("Set").clicked() {
                            *declared = Some(FloatBits(decided));
                            released = true;
                        }
                    }
                }
            });
            ui.end_row();

            ui.label("Step");
            ui.horizontal(|ui| {
                let mut stepped = edited.step.is_some();
                if ui.checkbox(&mut stepped, "").changed() {
                    edited.step = stepped.then_some(Step {
                        size: FloatBits(1.0),
                        origin: FloatBits(0.0),
                    });
                    released = true;
                }
                if let Some(step) = &mut edited.step {
                    let positive = Domain::new(Bound::exclusive(0.0), Bound::Unbounded).ok();
                    let size = ui.add_sized(
                        [72.0, height],
                        NumberWidget::new(&mut step.size.0)
                            .speed(DragSpeed::Logarithmic {
                                decades_per_cm: 0.2,
                            })
                            .domain(positive),
                    );
                    ui.label("from");
                    let origin = ui.add_sized([72.0, height], NumberWidget::new(&mut step.origin.0));
                    released |= [size, origin]
                        .iter()
                        .any(|response| response.drag_stopped() || response.lost_focus());
                }
            });
            ui.end_row();

            ui.label("Decimals");
            ui.horizontal(|ui| {
                let mut fixed = edited.precision.is_some();
                if ui.checkbox(&mut fixed, "").changed() {
                    edited.precision = fixed.then_some(2);
                    released = true;
                }
                if let Some(decimals) = &mut edited.precision {
                    let response = ui.add_sized(
                        [48.0, height],
                        NumberWidget::new(decimals)
                            .domain(Domain::inclusive(0.0, 12.0).ok()),
                    );
                    released |= response.drag_stopped() || response.lost_focus();
                }
            });
            ui.end_row();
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

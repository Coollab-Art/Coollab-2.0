use super::audio_levels::{band_editor, hidden_inputs};
use super::editing_spec::editing_spec_editor;
use super::hint;
use super::quality::quality_editor;
use super::table_input::table_inputs;
use super::value_widgets::value_widget;
use crate::command::CommandQueue;
use crate::command::commands::graph::{PLAYS_A_PART, SetPlacedAs, placed_as_label};
use crate::command::commands::{SceneToRun, graph, history, preview};
use crate::command_button::command_button_with;
use crate::controller_widgets::{MappingContext, learn_mode_cell, show_mappings};
use crate::document::{
    Derived, Document, EntryInProject, HolderId, InputValues, NodeId, Origin, ProjectedNode,
    SceneId, UiNodeKind, ValueAddress, input_id, is_mappable,
};
use crate::editor_state::WidgetRenders;
use crate::errors::{Errors, show_error_body};
use crate::node_graph::node_toggles;
use crate::placeable::{FittingScene, implementations};
use crate::searchable_dropdown::{DropdownEntry, searchable_dropdown};
use crate::widgets::{self, Enabled};
use compiler::BakeDecisions;
use coollab_formats::ui_graph::MIN_RATE_INPUT;
use coollab_formats::{
    AuthoredSceneKind, ExpressionDeclaration, InlineScene, PlacedAs, TableUse, places_a_function,
};
use coollab_scenes::{SceneLibrary, group_of};
use egui::{Label, RichText, Sense, Ui};
use egui_noodle::{InPin, InputId};
use scene_format::{InterfaceState, Placed};
use slots::prelude::{FrequencyValue, Value};
use slots::{ArchetypePart, SlotId};
use std::collections::BTreeSet;
use std::sync::Arc;

pub(super) fn show_node(
    ui: &mut Ui,
    context: &InspectorContext,
    id: NodeId,
    widget_renders: &mut WidgetRenders,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) {
    let document = context.document();
    let Some(node) = document.node(id) else {
        return hint(ui, "That node is gone.");
    };
    let node = &node.payload;
    let entries = document.entries();
    let wired = &document.wired_inputs(id);
    ui.heading(node.name(entries));
    if node.derived().may_be_disabled()
        || !node.input_values().drive_toggles().is_empty()
        || !node.roles_driven_inside(entries).is_empty()
    {
        // The same toggles as on the canvas: whether it takes part, and what
        // it drives.
        ui.horizontal(|ui| {
            let ink = ui.visuals().strong_text_color();
            node_toggles(ui, id, node, entries, ink, commands);
        });
    }
    if document.takes_a_filter(id) {
        filter_editor(ui, document, id, node, commands);
    }
    match node.node.kind() {
        UiNodeKind::Placement(placement) => match &placement.placed {
            Placed::Rule(_) => {}
            Placed::Scene(scene, placed_as) => {
                implementation_dropdown(ui, context, (id, node.derived()), *scene, commands);
                placed_as_editor(ui, document, id, (*scene, *placed_as), commands);
            }
            Placed::Inline(InlineScene::Expression(expression)) => {
                expression_editor(ui, id, expression, commands)
            }
            Placed::Inline(InlineScene::AudioLevels(bands)) => {
                // Errors only from deriving the bands' slots, the same every frame: shown in
                // place, where they are looked for. What a gesture failed to do went to `errors`.
                let hidden = band_editor(
                    ui,
                    (id, node),
                    bands,
                    wired,
                    widget_renders,
                    errors,
                    commands,
                )
                .and_then(|selected| hidden_inputs(bands, selected));
                match hidden {
                    Ok(hidden) => {
                        value_grid(
                            ui,
                            context,
                            (id.into(), node.input_values()),
                            wired,
                            &hidden,
                            commands,
                        );
                    }
                    Err(error) => {
                        show_error_body(ui, &error);
                    }
                }
                return;
            }
        },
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
            value_grid(
                ui,
                context,
                (id.into(), node.input_values()),
                wired,
                &BTreeSet::new(),
                commands,
            );
            return editing_spec_editor(ui, id, node, &value.editing_spec, commands);
        }
        UiNodeKind::Input(input) => {
            label_editor(ui, id, &input.label, commands);
            part_hint(ui, input.archetype_part);
            hint(
                ui,
                "An input of the scene: the nodes placing the scene show a pin for it, starting at its default. A node placed already keeps its own copy, which its Inspector edits and a controller can drive: the default only reaches the nodes placed later, and the scene shown on its own. For a value a controller drives inside the scene, use a Value node.",
            );
            if !input.takes_a_value() {
                let stand_in = (input.stand_in_function().ok().flatten())
                    .and_then(|function| Some(function.entry.path().last()?.to_string()));
                let shown = match stand_in {
                    Some(stand_in) => format!("a {stand_in}"),
                    None => "nothing (transparent)".to_owned(),
                };
                return hint(
                    ui,
                    &format!(
                        "While nothing is wired into it, it shows {shown}, here and where the scene is placed. Only a wire changes it: it has no default to set."
                    ),
                );
            }
            value_grid(
                ui,
                context,
                (id.into(), node.input_values()),
                wired,
                &BTreeSet::new(),
                commands,
            );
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
    match why_nothing_loaded(node.derived()) {
        Some(why) => hint(ui, why),
        None => {
            let shown = show_inputs(
                ui,
                context,
                (id.into(), node.input_values()),
                wired,
                widget_renders,
                commands,
            );
            if shown == 0 {
                hint(
                    ui,
                    "Nothing to set: each of its inputs is wired, or takes what only a wire gives.",
                );
            }
        }
    }
    if node.node.kind().scene().is_some()
        && let Some(placed) = document.placement(id)
    {
        quality_editor(
            ui,
            id,
            placed.placement.quality,
            context.bake_decisions,
            commands,
        );
    }
}

/// Why a UiNode of interface `derived` shows no input to set while it is not ready: still
/// loading, or its scene does not load. `None` once it is ready.
fn why_nothing_loaded(derived: &Derived) -> Option<&'static str> {
    match derived.interface_state() {
        InterfaceState::Ready(_) => None,
        InterfaceState::Pending => Some("Loading its inputs..."),
        InterfaceState::Failed(_) => Some("Its scene does not load: nothing to set."),
    }
}

/// What the inspector of a UiNode, or of one nested in it, reads.
#[derive(Clone, Copy)]
pub struct InspectorContext<'a> {
    /// The document, what this user's preview shows and the controllers, which the mappings of
    /// its values read.
    pub mapping: MappingContext<'a>,
    pub library: &'a SceneLibrary,
    pub bake_decisions: &'a BakeDecisions,
    /// How deep in [`nested_inspector`]s it is shown: 0 for a UiNode shown on its own.
    depth: usize,
}

impl<'a> InspectorContext<'a> {
    /// For a UiNode shown on its own.
    pub fn new(
        mapping: MappingContext<'a>,
        library: &'a SceneLibrary,
        bake_decisions: &'a BakeDecisions,
    ) -> Self {
        Self {
            mapping,
            library,
            bake_decisions,
            depth: 0,
        }
    }

    pub(super) fn document(&self) -> &'a Document {
        self.mapping.sources.document
    }
}

/// Each input of `node` set in the inspector: the picks of its function inputs, the inputs of
/// the UiNodes they own nested under them, its values and its tables. Returns how many it shows.
pub(super) fn show_inputs(
    ui: &mut Ui,
    context: &InspectorContext,
    (holder, values): (HolderId, InputValues<'_>),
    wired: &BTreeSet<InputId>,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> usize {
    let document = context.document();
    // What places a function or holds a table is a UiNode or a placement.
    let node = holder.node();
    let picks = node.map_or(0, |id| {
        show_picks(ui, context, (id, values), widget_renders, commands)
    });
    let shown = value_grid(
        ui,
        context,
        (holder, values),
        wired,
        &BTreeSet::new(),
        commands,
    );
    let tables = node.map_or(0, |id| {
        table_inputs(ui, document, id, values, wired, widget_renders, commands)
    });
    picks + shown + tables
}

/// For a UiNode of a group - a Blend of colours, a Transition between them - which scene
/// implements it (`coollab_scenes::group_of`); nothing for any other.
pub(super) fn implementation_dropdown(
    ui: &mut Ui,
    context: &InspectorContext,
    (id, derived): (NodeId, &Derived),
    scene: SceneId,
    commands: &mut CommandQueue,
) {
    let Some(group) = derived.interface().and_then(group_of) else {
        return;
    };
    let (document, library) = (context.document(), context.library);
    let pick = Pick {
        key: PickKey::Implementation,
        label: group.label(),
        picked: Some(scene),
        enabled: Enabled::Yes,
    };
    let chosen = pick_dropdown(ui, document, library, id, pick, || {
        implementations(document, library, id, group)
    });
    if let Some(scene) = chosen {
        commands.push(graph::PickImplementation { node: id, scene });
    }
}

/// For a particle scene placed in a particle scene: whether it runs on its
/// own, its image out, or joins the system holding it as a pack. Nothing
/// for any other scene call, which only runs.
fn placed_as_editor(
    ui: &mut Ui,
    document: &Document,
    id: NodeId,
    (scene, placed): (SceneId, PlacedAs),
    commands: &mut CommandQueue,
) {
    let in_particles = (document.scene_of(id))
        .and_then(|scene| document.scene(scene)?.authored_kind())
        == Some(AuthoredSceneKind::Particles);
    if !in_particles || !document.entries().particle_scenes.contains_key(&scene) {
        return;
    }
    ui.horizontal(|ui| {
        for (placed_as, hover) in [
            (
                PlacedAs::Scene,
                "Runs as a scene of its own, its rules acting on its particles only: its image is an image generator's.",
            ),
            (
                PlacedAs::Pack,
                "Joins the particle system of this scene, like a rule: its rules and spawners become this scene's.",
            ),
        ] {
            let is_selected = placed_as == placed;
            let button = egui::Button::selectable(is_selected, placed_as_label(placed_as)).frame(false);
            // Greyed with why where it may not be placed so.
            let response = if is_selected {
                ui.add(button)
            } else {
                command_button_with(ui, commands, button, SetPlacedAs { node: id, placed_as })
            };
            response.on_hover_text(hover);
        }
    });
}

/// The part of its scene's archetype an Input or an Output plays, which
/// keeps it in its scene; nothing for one playing none.
fn part_hint(ui: &mut Ui, part: Option<ArchetypePart>) {
    if let Some(part) = part {
        hint(ui, &format!("{} - {PLAYS_A_PART}.", part.label()));
    }
}

/// A widget per value input of `node` nothing is wired into, from its
/// editing spec, issuing `graph.set_slot_value`, coalesced while dragged: a
/// placed scene's inputs, a Value's value, an Input's default. One its
/// `used_when` says is unused is greyed out; a particle scene's minimum
/// rate says the rate it applies. An Event shows a button triggering it
/// for the preview's next step. One a controller can drive
/// says the controls mapped onto it, and its label's menu maps another; in
/// Learn mode it is selected for the next control moved instead of edited.
/// None of the inputs `hidden` holds. Returns how many it shows.
fn value_grid(
    ui: &mut Ui,
    context: &InspectorContext,
    (id, values): (HolderId, InputValues<'_>),
    wired: &BTreeSet<InputId>,
    hidden: &BTreeSet<SlotId>,
    commands: &mut CommandQueue,
) -> usize {
    let mapping_context = context.mapping;
    let (document, controllers) = (context.document(), mapping_context.controllers);
    let mut shown = 0;
    let dimension = values.derived().dimension();
    let rules_min_rate = (id.node())
        .and_then(|node| document.placement(node)?.placement.placed.scene())
        .filter(|scene| (document.scene(*scene)).is_some_and(EntryInProject::is_particle_scene))
        .map(|scene| document.particle_rules_min_rate(scene));
    egui::Grid::new(("inspector_values", id))
        .num_columns(2)
        .show(ui, |ui| {
            let toggles: Vec<SlotId> = (values.drive_toggles().into_iter())
                .map(|(_, slot, _)| slot)
                .collect();
            for slot in values.derived().scene_inputs() {
                // Drawn above as icon toggles, or as the pick of the function it places, or
                // below as the table it holds.
                if hidden.contains(&slot.contract.id)
                    || wired.contains(&input_id(slot.contract.id.as_str()))
                    || toggles.contains(&slot.contract.id)
                    || places_a_function(slot, dimension)
                    || slot.contract.slot_type().named_table().is_some()
                {
                    continue;
                }
                // A value set outside the input's domain is shown as set, the
                // widget outlining it, though it is read brought into it.
                // An input only a wire feeds has no default, and no widget.
                let Some(default) = &slot.fields(dimension).default else {
                    continue;
                };
                let held = values.slot_value_if_it_fits(slot).unwrap_or(default);
                shown += 1;
                let slot_id = &slot.contract.id;
                // A value following the dimension is held in 3D, shown in its UiNode's.
                let in_dimension = match values.derived().value_in_bound_dimension(slot, held) {
                    Ok(in_dimension) => in_dimension,
                    Err(error) => {
                        ui.label(slot.label(dimension));
                        ui.vertical(|ui| show_error_body(ui, &error));
                        ui.end_row();
                        continue;
                    }
                };
                let value: &Value = in_dimension.as_ref().unwrap_or(held);
                let mappable = is_mappable(values.derived(), slot);
                let label = slot.label(dimension);
                let target = ValueAddress::Input {
                    holder: id,
                    slot: slot_id.clone(),
                };
                let mappings = mapping_context.mappings_of(&target);
                // A mapping its input no longer suits still shows, saying why it drives nothing.
                if mappable || !mappings.is_empty() {
                    ui.horizontal(|ui| {
                        let response = (ui.add(Label::new(label).sense(Sense::click())))
                            .on_hover_text("Right-click to map a controller to it");
                        show_mappings(ui, mapping_context, &target, &mappings, response, commands);
                    });
                } else {
                    ui.label(label);
                }
                if mappable && controllers.learn_mode {
                    let mapped = !mappings.is_empty();
                    learn_mode_cell(ui, mapping_context, &target, None, mapped, commands);
                    ui.end_row();
                    continue;
                }
                if slot.contract.slot_type().is_event() {
                    trigger_button(ui, id, slot_id, commands);
                    ui.end_row();
                    continue;
                }
                let widget_id = egui::Id::unique(("inspector_value", id, slot_id));
                let enabled = Enabled::when(!values.derived().is_function_argument(slot_id), ARGUMENT_HINT)
                    .and_when(
                        document.is_input_used(id, slot),
                        "Unused: what it changes is not driven. Turn on the toggle driving it to use it.",
                    );
                let widget = widgets::enabled_scope(ui, enabled, |ui| {
                    value_widget(ui, widget_id, value, slot, dimension)
                });
                if let Some((edited, released)) = widget {
                    if edited != *value {
                        // Of the type shown, which the command sets in `held`.
                        commands.push(graph::SetSlotValue {
                            holder: id,
                            slot: slot_id.clone(),
                            value: Some(edited),
                        });
                    }
                    if released && let Some(key) = target.coalesce_key() {
                        commands.push(history::EndEntry { key });
                    }
                }
                ui.end_row();
                if let (Some(rules), Value::Frequency(FrequencyValue(input))) =
                    (&rules_min_rate, value)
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

/// The button issuing `preview.trigger_event` on the input `slot` of `holder`,
/// greyed while the command can't run.
fn trigger_button(ui: &mut Ui, holder: HolderId, slot: &SlotId, commands: &mut CommandQueue) {
    let trigger = preview::TriggerEvent {
        holder,
        slot: slot.clone(),
    };
    command_button_with(ui, commands, egui::Button::new("Trigger"), trigger).on_hover_text(
        "Fires the event at the preview's next step: paused, once it plays or its time moves.",
    );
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
    node: &ProjectedNode,
    commands: &mut CommandQueue,
) {
    let Some(scene) = document.scene_of(id) else {
        return;
    };
    let filter = node.node.filter();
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
                egui::Id::unique(("inspector_filter_condition", id)),
                &condition,
                widgets::Lines::One,
                "always, or a condition such as age > 2.0",
            )
        })
        .inner;
    response.on_hover_text("A WGSL boolean expression over the particle's attributes, each named as rule code names it - position, velocity, age, lifetime, color, size, opacity... - and over the columns its Spawn from Table nodes copy into their particles, by their name.");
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

/// A Math Expression's code, set as its field loses focus, and the type it returns: each issuing
/// `graph.set_expression`.
fn expression_editor(
    ui: &mut Ui,
    id: NodeId,
    expression: &ExpressionDeclaration,
    commands: &mut CommandQueue,
) {
    hint(
        ui,
        "WGSL: each name it reads that is no function is an input, a Number (`a * sin(b)`).",
    );
    let draft_id = egui::Id::unique(("inspector_expression", id));
    let (_, committed) = widgets::text_field_committed_on_blur(
        ui,
        draft_id,
        expression.code(),
        widgets::Lines::Several,
        "Expression",
    );
    let mut returns = expression.returns();
    ui.horizontal(|ui| {
        ui.label("Returns");
        egui::ComboBox::from_id_salt(("expression_returns", id))
            .selected_text(returns.label())
            .show_ui(ui, |ui| {
                for returnable in ExpressionDeclaration::returnable_types() {
                    ui.selectable_value(&mut returns, returnable, returnable.label());
                }
            });
    });
    let edited_code = committed.filter(|code| code != expression.code());
    if edited_code.is_some() || returns != expression.returns() {
        commands.push(graph::SetExpression {
            node: id,
            code: edited_code.unwrap_or_else(|| expression.code().to_owned()),
            returns,
        });
    }
}

/// The label of an Input, Output or Value UiNode, renamed with
/// `graph.set_label` once the field loses the keyboard: each keystroke
/// would rename the scene's input, and recompile.
fn label_editor(ui: &mut Ui, id: NodeId, label: &str, commands: &mut CommandQueue) {
    let (_, committed) = ui
        .horizontal(|ui| {
            ui.label("Label");
            let draft_id = egui::Id::unique(("inspector_label", id));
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

/// What a role input of a Brick a wire passes as a function says: its value, or its pick, is
/// not read there.
const ARGUMENT_HINT: &str = "An argument of the function a wire passes this node as, which takes it from what calls it: remove that wire to set it here.";

/// A dropdown per input of its scene taking a scene as a function, and per input placing a
/// function nothing is wired into (an Outline's shape) - showing its default until another is
/// picked - listing the scenes that fit it: picking one issues `graph.pick_scene`. Under each, the
/// inputs of the placement nested in it, one deeper; for an input a wire of the user's feeds, the
/// button collapsing what it is wired from into it. Returns how many inputs it shows.
fn show_picks(
    ui: &mut Ui,
    context: &InspectorContext,
    (id, values): (NodeId, InputValues<'_>),
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> usize {
    let (document, library) = (context.document(), context.library);
    let picked_for = |slot: &SlotId| {
        let owned = document.owned_at(id, slot)?;
        document.placement(owned)?.placed_entry()
    };
    let inputs = document.function_inputs(id);
    for input in &inputs {
        let label = input.slot.label(values.derived().dimension());
        let slot = input.id();
        let to = InPin {
            node: id,
            input: input_id(slot.as_str()),
        };
        if document.shows_wire_into(to) {
            collapse_row(ui, document, (id, slot), &label, commands);
            continue;
        }
        let pick = Pick {
            key: PickKey::Input(slot),
            label: &label,
            picked: picked_for(slot),
            enabled: Enabled::when(
                !values
                    .derived()
                    .is_function_argument(&input.slot.contract.id),
                ARGUMENT_HINT,
            ),
        };
        let chosen = pick_dropdown(ui, document, library, id, pick, || {
            input.fitting_scenes(document, library)
        });
        if let Some(scene) = chosen {
            commands.push(graph::PickScene {
                node: id,
                slot: slot.to_string(),
                scene,
            });
        }
        nested_inspector(ui, context, (id, slot), widget_renders, commands);
    }
    inputs.len()
}

/// How deep [`nested_inspector`]s nest: past it, a placement nested that deep is set expanded.
/// Arbitrary.
const MAX_NESTED_DEPTH: usize = 8;

/// The inputs of the placement nested in the input `slot` of `owner`, collapsible, one deeper
/// than `context`, and the button expanding it into a UiNode of its own; nothing when none is.
fn nested_inspector(
    ui: &mut Ui,
    context: &InspectorContext,
    (owner, slot): (NodeId, &SlotId),
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    let Some(owned) = context.document().owned_at(owner, slot) else {
        return;
    };
    owned_inspector(
        ui,
        context,
        owned,
        widget_renders,
        commands,
        |ui, commands| {
            let expand = graph::ExpandIntoNode { node: owned };
            command_button_with(
                ui,
                commands,
                egui::Button::new("Expand into a node"),
                expand,
            )
            .on_hover_text(
                "Shows it on the canvas as a node of its own, still wired into this input.",
            );
        },
    );
}

/// The inputs of the placement `owned`, nested in an input or owned by a UiNode, collapsible,
/// one deeper than `context`, below what `above` shows.
pub(super) fn owned_inspector(
    ui: &mut Ui,
    context: &InspectorContext,
    owned: NodeId,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
    above: impl FnOnce(&mut Ui, &mut CommandQueue),
) {
    let document = context.document();
    let (Some(placed), Some(name)) = (document.placement(owned), document.name_of(owned)) else {
        return;
    };
    if context.depth >= MAX_NESTED_DEPTH {
        return hint(
            ui,
            "Nested too deep to show here: expand its owner into a node.",
        );
    }
    let header = format!("Inputs of {name}");
    egui::CollapsingHeader::new(RichText::new(header).weak())
        .id_salt(("nested_inspector", owned))
        .show(ui, |ui| {
            above(ui, commands);
            if let Some(why) = why_nothing_loaded(placed.derived()) {
                return hint(ui, why);
            }
            let deeper = InspectorContext {
                depth: context.depth + 1,
                ..*context
            };
            let wired = &document.wired_inputs(owned);
            let values = placed.input_values();
            show_inputs(
                ui,
                &deeper,
                (owned.into(), values),
                wired,
                widget_renders,
                commands,
            );
        });
}

/// For the input `slot` of `id` a wire of the user's feeds: its label, and the button collapsing
/// the UiNode it is wired from into it.
fn collapse_row(
    ui: &mut Ui,
    document: &Document,
    (id, slot): (NodeId, &SlotId),
    label: &str,
    commands: &mut CommandQueue,
) {
    let into = InPin {
        node: id,
        input: input_id(slot.as_str()),
    };
    let Some(wire) = document.wire_into(into) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(label);
        let collapse = graph::CollapseIntoInput {
            node: wire.from.node,
        };
        command_button_with(
            ui,
            commands,
            egui::Button::new("Collapse into this input"),
            collapse,
        )
        .on_hover_text("Shows the node wired into it inside this input, hidden from the canvas.");
    });
}

/// What one dropdown of [`show_picks`] or [`implementation_dropdown`] picks for.
struct Pick<'a> {
    key: PickKey<'a>,
    label: &'a str,
    /// What it shows picked: the scene picked, or the default an input places.
    picked: Option<SceneId>,
    enabled: Enabled,
}

/// Tells a [`Pick`]'s dropdown from the UiNode's others.
#[derive(Debug, Hash)]
enum PickKey<'a> {
    /// The input it picks a function for.
    Input(&'a SlotId),
    /// The scene implementing the UiNode's group.
    Implementation,
}

/// The scenes a pick offers.
type FittingScenes = Vec<FittingScene>;

/// The dropdown of `pick`, listing what `fitting` gives only while open: it reads every scene's
/// interface. The scene chosen in it, if one was.
fn pick_dropdown(
    ui: &mut Ui,
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    pick: Pick,
    fitting: impl FnOnce() -> FittingScenes,
) -> Option<SceneToRun> {
    let picked = pick.picked;
    let shown = match picked {
        None => "(none)".to_owned(),
        Some(scene) => document
            .scene(scene)
            .map_or_else(|| "(gone)".to_owned(), |scene| scene.name().to_owned()),
    };
    // A library entry is picked through the project's copy of its version.
    let is_picked = |placing: &SceneToRun| match placing {
        SceneToRun::Scene(placed) => Some(*placed) == picked,
        SceneToRun::Library(entry) => library.find(entry).is_some_and(|current| {
            let origin = Origin::Library {
                entry: entry.clone(),
                version_hash: current.version_hash(),
            };
            picked.and_then(|picked| document.scene(picked)?.origin()) == Some(&origin)
        }),
    };
    // Asked each frame while open: every scene is fit again only once the document or the
    // library changed.
    let cache = egui::Id::unique(("scenes_fitting", id, pick.key));
    let revisions = (document.revision(), library.revision());
    let mut listed = None;
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.label(pick.label);
        widgets::enabled_scope(ui, pick.enabled, |ui| {
            let ctx = ui.ctx().clone();
            let clicked = searchable_dropdown(ui, cache, &shown, "No scene fits", || {
                let cached = ctx.data(|data| {
                    data.get_temp::<((u64, u64), Arc<FittingScenes>)>(cache)
                        .filter(|(at, _)| *at == revisions)
                        .map(|(_, fitting)| fitting)
                });
                let fitting = cached.unwrap_or_else(|| {
                    let fitting = Arc::new(fitting());
                    ctx.data_mut(|data| data.insert_temp(cache, (revisions, fitting.clone())));
                    fitting
                });
                let entries = (fitting.iter())
                    .map(|scene| DropdownEntry {
                        name: scene.name.clone(),
                        is_selected: is_picked(&scene.scene),
                        refused: scene.refused.as_ref().map(ToString::to_string),
                    })
                    .collect();
                listed = Some(fitting);
                entries
            });
            if let (Some(index), Some(listed)) = (clicked, &listed) {
                chosen = listed.get(index).map(|scene| scene.scene.clone());
            }
        });
    });
    chosen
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

//! The Inspector of what a Switcher's grid selects: a clip, its values and what it does while
//! hidden, or a layer, its values, its transition and its blend, and its Switcher's default
//! behaviour while hidden.

use super::hint;
use super::node::{InspectorContext, implementation_dropdown, owned_inspector, show_inputs};
use super::quality::quality_editor;
use super::value_widgets::value_widget;
use crate::command::CommandQueue;
use crate::command::commands::switcher::{SetWhileHidden, WhileHiddenOf};
use crate::command::commands::{graph, history};
use crate::document::{Document, HolderId, NodeId, SceneId, SwitcherSource, ValueAddress};
use crate::editor_state::WidgetRenders;
use crate::node_graph::GridSelection;
use coollab_formats::{LayerId, blend_input, transition_input};
use coollab_scenes::LibraryLoad;
use egui::Ui;
use runtime::operations::prelude::WhileHidden;
use slots::SlotId;
use strum::IntoEnumIterator;

/// The Inspector of what the grid of the Switcher `switcher` selects.
pub(super) fn show_in_switcher(
    ui: &mut Ui,
    context: &InspectorContext,
    (scene, switcher): (SceneId, &SwitcherSource),
    selected: GridSelection,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    let document = context.document();
    let id = match selected {
        GridSelection::Layer(layer) => {
            return show_layer(
                ui,
                context,
                (scene, switcher),
                layer,
                widget_renders,
                commands,
            );
        }
        GridSelection::Clip(clip) => clip,
    };
    let Some(placed) = document.placement(id) else {
        return hint(ui, "That clip is gone.");
    };
    if let Some(name) = document.name_of(id) {
        ui.heading(name);
    }
    let shown = show_inputs(
        ui,
        context,
        (id.into(), placed.input_values()),
        &document.wired_inputs(id),
        widget_renders,
        commands,
    );
    if shown == 0 {
        hint(ui, "Nothing to set: it has no input taking a value.");
    }
    ui.separator();
    let while_hidden = switcher.clips().get(&id).and_then(|clip| clip.while_hidden);
    let default = switcher.settings().while_hidden;
    ui.horizontal(|ui| {
        ui.label("While hidden");
        let choices = while_hidden_choices(default);
        let shown = (choices.iter())
            .find(|(choice, _)| *choice == while_hidden)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        egui::ComboBox::from_id_salt(("clip_while_hidden", id))
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (choice, label) in choices {
                    let effective = choice.unwrap_or(default);
                    if while_hidden_option(ui, choice == while_hidden, label, effective).clicked() {
                        commands.push(SetWhileHidden {
                            of: WhileHiddenOf::Clip {
                                clip: id,
                                while_hidden: choice,
                            },
                        });
                    }
                }
            });
    });
    quality_editor(
        ui,
        id,
        placed.placement.quality,
        context.bake_decisions,
        commands,
    );
}

/// What a clip can do while hidden, each with its label: `None` follows its Switcher's
/// `default`.
pub(crate) fn while_hidden_choices(default: WhileHidden) -> Vec<(Option<WhileHidden>, String)> {
    let follow_the_switcher = (None, format!("The Switcher's ({})", default.label()));
    let own = WhileHidden::iter().map(|choice| (Some(choice), choice.label().to_owned()));
    std::iter::once(follow_the_switcher).chain(own).collect()
}

/// One choice of a "While hidden" menu, labelled `label`, which makes a clip do `effective` - the
/// Switcher's own when the choice follows it: that on hover, a warning first when it costs while
/// hidden.
pub(crate) fn while_hidden_option(
    ui: &mut Ui,
    selected: bool,
    label: impl Into<egui::WidgetText>,
    effective: WhileHidden,
) -> egui::Response {
    let response = ui.selectable_label(selected, label);
    if effective.costs_while_hidden() {
        response.on_hover_ui(|ui| {
            ui.colored_label(ui.visuals().warn_fg_color, "\u{26a0} Costs while hidden");
            ui.label(effective.description());
        })
    } else {
        response.on_hover_text(effective.description())
    }
}

/// The layer `layer`: its values, its transition and its blend, each picked and its values below
/// it, and its Switcher's default behaviour while hidden.
fn show_layer(
    ui: &mut Ui,
    context: &InspectorContext,
    (scene, switcher): (SceneId, &SwitcherSource),
    layer: LayerId,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    let document = context.document();
    let id = HolderId::Layer(layer);
    let Some(values) = document.input_values(id) else {
        return hint(ui, "That layer is gone.");
    };
    if let Some(name) = document.name_of(id) {
        ui.heading(name);
    }
    show_inputs(
        ui,
        context,
        (id, values),
        &document.wired_inputs(id),
        widget_renders,
        commands,
    );
    for (slot, label) in [(transition_input(), "Transition"), (blend_input(), "Blend")] {
        let Some(nested) = document.owned_at(id, &slot) else {
            // Its default is placed once the library holds it, as a UiNode's function input's.
            let why = match context.library.load_state() {
                LibraryLoad::Loading => "waiting for the library to load its default",
                LibraryLoad::Loaded => "its default could not be placed, see the error",
            };
            hint(ui, &format!("{label}: (none), {why}."));
            continue;
        };
        nested_pick(ui, context, document, nested, widget_renders, commands);
    }
    ui.separator();
    let default = switcher.settings().while_hidden;
    ui.horizontal(|ui| {
        ui.label("Clips while hidden");
        egui::ComboBox::from_id_salt(("switcher_while_hidden", scene))
            .selected_text(default.label())
            .show_ui(ui, |ui| {
                for choice in WhileHidden::iter() {
                    if while_hidden_option(ui, choice == default, choice.label(), choice).clicked()
                    {
                        commands.push(SetWhileHidden {
                            of: WhileHiddenOf::Switcher {
                                scene,
                                while_hidden: choice,
                            },
                        });
                    }
                }
            });
    })
    .response
    .on_hover_text("What a clip of this Switcher does while hidden, unless it says otherwise.");
}

/// The scene implementing the layer's transition or its blend, `nested`, picked among its group,
/// and its values.
fn nested_pick(
    ui: &mut Ui,
    context: &InspectorContext,
    document: &Document,
    nested: NodeId,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    let Some(placed) = document.placement(nested) else {
        return;
    };
    if let Some(scene) = placed.placement.placed.scene() {
        implementation_dropdown(ui, context, (nested, placed.derived()), scene, commands);
    }
    owned_inspector(ui, context, nested, widget_renders, commands, |_, _| {});
}

/// The widget of the input `slot` of `id`, as the Inspector shows it, issuing
/// `graph.set_slot_value`, one undo entry per gesture; nothing for an input it has not, or one
/// no widget edits: `None`.
pub(crate) fn slot_value_widget(
    ui: &mut Ui,
    document: &Document,
    (id, slot): (HolderId, &SlotId),
    commands: &mut CommandQueue,
) -> Option<()> {
    let values = document.input_values(id)?;
    let input = (values.derived().scene_inputs()).find(|input| &input.contract.id == slot)?;
    let dimension = values.derived().dimension();
    let default = input.fields(dimension).default.as_ref()?;
    let held = values.slot_value_if_it_fits(input).unwrap_or(default);
    let widget_id = egui::Id::unique(("slot_value_widget", id, slot));
    let (edited, released) = value_widget(ui, widget_id, held, input, dimension)?;
    if edited != *held {
        commands.push(graph::SetSlotValue {
            holder: id,
            slot: slot.clone(),
            value: Some(edited),
        });
    }
    let target = ValueAddress::Input {
        holder: id,
        slot: slot.clone(),
    };
    if released && let Some(key) = target.coalesce_key() {
        commands.push(history::EndEntry { key });
    }
    Some(())
}

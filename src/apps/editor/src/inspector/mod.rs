//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, the scene picked for each of its
//! function inputs, and the table it holds for each Table input
//! (`table_input`); a Value UiNode its label, its value and the range a drag
//! of it spans, an Input its label, default and range, an Output its label.
//! A Value's value and an Input's default are inputs of their own nobody
//! wires (`coollab_formats::VALUE_INPUT`), edited like any other. A Switcher's clip or layer
//! selected in its grid shows its own (`switcher`). A value a
//! controller can drive shows the controls mapped onto it (`controller_widgets`). A hint
//! when several things are selected; with nothing selected, the shown
//! scene's name, categories and keywords.

mod audio_levels;
#[cfg(test)]
pub(crate) use audio_levels::{ADD_BAND_LABEL, REMOVE_BAND_LABEL, SPECTRUM_LABEL};
mod color_ramp;
#[cfg(test)]
pub(crate) use color_ramp::{ADD_LABEL, DELETE_LABEL, MARK_HALF_WIDTH, RAMP_LABEL};
mod editing_spec;
mod keyframe_editor;
mod keys;
mod node;
mod quality;
mod scene;
mod switcher;
mod table_input;
mod value_widgets;
mod wire;

use crate::command::CommandQueue;
use crate::document::HolderId;
use crate::editor_state::WidgetRenders;
use crate::errors::Errors;
use crate::node_graph::NodeGraphState;
use egui::{RichText, Ui};
pub use node::InspectorContext;
use node::show_node;
use scene::show_scene;
use switcher::show_in_switcher;
pub(crate) use switcher::slot_value_widget;
use wire::show_wire;

/// What the Inspector is named for a screen reader.
pub const INSPECTOR_LABEL: &str = "Inspector";

pub fn show_inspector(
    ui: &mut Ui,
    context: InspectorContext,
    node_graph: &NodeGraphState,
    widget_renders: &mut WidgetRenders,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) {
    let document = context.mapping.sources.document;
    // A named group, so a screen reader names it, and a test tells its widgets from the other
    // tabs'.
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Group);
        node.set_label(INSPECTOR_LABEL);
    });
    if let Some(holder) = node_graph.selected_holder() {
        let switcher = (document.scene_of(holder))
            .and_then(|scene| Some((scene, document.switcher(scene)?)));
        return match (switcher, holder) {
            (Some(switcher), holder) => {
                show_in_switcher(ui, &context, switcher, holder, widget_renders, commands);
            }
            (None, HolderId::Node(node)) => {
                show_node(ui, &context, node, widget_renders, errors, commands);
            }
            (None, HolderId::Layer(_)) => hint(ui, "That layer is gone."),
        };
    }
    let selection = node_graph.canvas.selection();
    match (selection.nodes.first(), selection.wires.first()) {
        (None, Some(wire)) if selection.wires.len() == 1 => {
            show_wire(ui, &context, *wire, widget_renders, commands);
        }
        (None, None) => match node_graph.shown_scene(document) {
            Some(scene) => show_scene(ui, document, context.library, scene, commands),
            None => hint(ui, "Select a node or a wire to see its properties."),
        },
        (Some(_) | None, Some(_) | None) => {
            hint(ui, "Select a single node or wire to see its properties.");
        }
    }
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

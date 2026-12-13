//! The Inspector tab: what the single thing selected on the canvas is set
//! to, edited through the same commands as everywhere else. A wire shows
//! the conversion it applies; a UiNode its scene's name, the values of its
//! inputs nothing is wired into, the scene picked for each of its
//! function inputs, and the table it holds for each Table input
//! (`table_input`); a Value UiNode its label, its value and the range a drag
//! of it spans, an Input its label, default and range, an Output its label.
//! A Value's value and an Input's default are inputs of their own nobody
//! wires (`coollab_formats::VALUE_INPUT`), edited like any other. A value a
//! controller can drive shows the controls mapped onto it (`controls`). A hint
//! when several things are selected; with nothing selected, the shown
//! scene's name, categories and keywords.

mod color_ramp;
mod controls;
#[cfg(test)]
pub(crate) use color_ramp::{ADD_LABEL, DELETE_LABEL, MARK_HALF_WIDTH, RAMP_LABEL};
mod editing_spec;
mod keyframe_editor;
mod keys;
mod node;
mod quality;
mod scene;
mod table_input;
mod value_widgets;
mod wire;

use crate::command::CommandQueue;
use crate::controllers::Controllers;
use crate::document::Document;
use crate::editor_state::WidgetRenders;
use crate::node_graph::NodeGraphState;
use crate::project::PreviewView;
use compiler::BakeDecisions;
use coollab_scenes::SceneLibrary;
use egui::{RichText, Ui};
use node::{InspectorContext, show_node};
use scene::show_scene;
use wire::show_wire;

/// What the Inspector is named for a screen reader.
pub const INSPECTOR_LABEL: &str = "Inspector";

#[expect(
    clippy::too_many_arguments,
    reason = "the tab viewer's handles, each independent: a struct bundling them would be built only here"
)]
pub fn show_inspector(
    ui: &mut Ui,
    document: &Document,
    controllers: &Controllers,
    preview: PreviewView,
    node_graph: &NodeGraphState,
    library: &SceneLibrary,
    widget_renders: &mut WidgetRenders,
    bake_decisions: &BakeDecisions,
    commands: &mut CommandQueue,
) {
    // A named group, so a screen reader names it, and a test tells its widgets from the other
    // tabs'.
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Group);
        node.set_label(INSPECTOR_LABEL);
    });
    let selection = node_graph.canvas.selection();
    match (selection.nodes.first(), selection.wires.first()) {
        (Some(node), None) if selection.nodes.len() == 1 => {
            let context = InspectorContext {
                document,
                controllers,
                preview,
                library,
                depth: 0,
            };
            show_node(
                ui,
                &context,
                *node,
                widget_renders,
                bake_decisions,
                commands,
            );
        }
        (None, Some(wire)) if selection.wires.len() == 1 => {
            show_wire(ui, document, *wire, commands);
        }
        (None, None) => match node_graph.shown_scene(document) {
            Some(scene) => show_scene(ui, document, library, scene, commands),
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

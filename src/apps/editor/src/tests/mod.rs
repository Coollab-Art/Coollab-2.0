//! The editor's tests: the whole editor driven headless through
//! `test_harness` - commands, clicks and keys in, the document, the history
//! and the AccessKit tree out. Each file is one area of the editor; the
//! helpers below are what they share.

mod automation;
mod canvas;
mod clipboard;
mod commands;
mod debug_options;
mod errors;
mod export_dialog;
mod feedback;
mod history;
mod keymap;
mod library_copies;
mod nodes_menu;
mod palette;
mod pin_values;
mod preview;
mod project;
mod quit;
mod scenes;
mod settings;

use crate::command::commands::graph::{AddNode, Connect};
use crate::document::test_support::{def_id, image_output, input};
use crate::document::{NodeId, SceneId};
use crate::test_harness::TestEditor;
use egui::{Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;
use egui_noodle::{Wire, testing};
use std::collections::BTreeSet;

/// Places a node of the test library, top-left corner at `pos` in graph
/// space.
fn place(editor: &mut TestEditor, name: &str, pos: Pos2) -> NodeId {
    let scene = shown_scene(editor);
    editor.node(AddNode {
        definition: def_id(name),
        scene,
        pos,
    })
}

/// The scene the Nodes tab shows.
fn shown_scene(editor: &TestEditor) -> SceneId {
    editor
        .node_graph()
        .shown_scene(editor.document())
        .expect("the project has a scene")
}

/// `from`'s image output into `to`'s input named `input_name`.
fn connect(editor: &mut TestEditor, from: NodeId, to: NodeId, input_name: &str) {
    editor
        .run_command(Connect {
            from: image_output(from),
            to: input(to, input_name),
        })
        .unwrap();
}

/// A generator feeding a post-process, side by side.
fn generator_into_post(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let generator = place(editor, "generator.fs", Pos2::new(-300.0, -50.0));
    let post = place(editor, "post.fs", Pos2::new(0.0, -50.0));
    connect(editor, generator, post, "inputImage");
    (generator, post)
}

fn undo(editor: &mut TestEditor) {
    editor
        .run_command(crate::command::commands::history::Undo)
        .unwrap();
}

fn redo(editor: &mut TestEditor) {
    editor
        .run_command(crate::command::commands::history::Redo)
        .unwrap();
}

/// A switcher with `cards` cards, each showing the test generator.
fn switcher_with_cards(editor: &mut TestEditor, cards: usize) -> NodeId {
    let scene = shown_scene(editor);
    let node = editor.node(AddNode {
        definition: compiler_frontend::scene_library::switcher_definition_id(),
        scene,
        pos: Pos2::ZERO,
    });
    for _ in 0..cards {
        editor
            .run_command(crate::command::commands::switcher::AddCard {
                node,
                definition: def_id("generator.fs"),
            })
            .unwrap();
    }
    node
}

/// `content` loaded as the node file `name`, as the watcher hands an edit on.
fn reload_node_file(editor: &mut TestEditor, name: &str, content: &str) {
    let (definition, warnings) = compiler_frontend::scene_library::NodeDefinition::parse(
        std::path::Path::new("nodes"),
        &def_id(name),
        content,
    )
    .unwrap();
    editor.apply_node_file_changes(
        vec![crate::scene_library::NodeFileChange::Upsert {
            definition,
            warnings,
        }],
        None,
    );
}

fn preview_root(editor: &TestEditor) -> Option<NodeId> {
    editor.node_graph().preview_root(editor.document())
}

fn nodes(editor: &TestEditor) -> BTreeSet<NodeId> {
    editor
        .document()
        .graph()
        .nodes()
        .map(|(id, _)| id)
        .collect()
}

/// Of every scene.
fn wires(editor: &TestEditor) -> BTreeSet<Wire<NodeId>> {
    editor
        .document()
        .scenes()
        .flat_map(|(_, scene)| scene.graph().wires().iter().copied())
        .collect()
}

fn node_pos(editor: &TestEditor, node: NodeId) -> Pos2 {
    editor.document().node(node).unwrap().pos
}

/// Graph space to where it is on screen, as the canvas last drew it.
fn on_screen(editor: &TestEditor, graph_pos: Pos2) -> Pos2 {
    editor.node_graph().canvas.layout().to_global * graph_pos
}

/// Where a node's header is on screen: what grabs it to drag it.
fn header_on_screen(editor: &TestEditor, node: NodeId) -> Pos2 {
    let layout = editor.node_graph().canvas.layout();
    on_screen(editor, layout.nodes[&node].grab_point())
}

/// A point on a wire, on screen, away from its `+` button.
fn wire_on_screen(editor: &TestEditor, wire: Wire<NodeId>) -> Pos2 {
    let layout = editor.node_graph().canvas.layout();
    let point = layout
        .wire(wire)
        .and_then(|drawn| drawn.point_off_insert_button())
        .expect("the wire was drawn");
    on_screen(editor, point)
}

/// A primary-button drag, holding `modifiers` throughout.
fn drag(editor: &mut TestEditor, from: Pos2, to: Pos2, modifiers: Modifiers) {
    send(
        editor,
        testing::drag(from, to, PointerButton::Primary, modifiers),
    );
}

fn click_at(editor: &mut TestEditor, pos: Pos2, button: PointerButton) {
    send(editor, testing::click(pos, button, Modifiers::NONE));
}

fn double_click_at(editor: &mut TestEditor, pos: Pos2) {
    send(editor, testing::double_click(pos));
}

fn send(editor: &mut TestEditor, events: Vec<egui::Event>) {
    for event in events {
        editor.ui().event(event);
    }
    editor.settle();
}

/// Clicks the one widget labelled `label`.
fn click_label(editor: &mut TestEditor, label: &str) {
    editor.ui().get_by_label(label).click();
    editor.settle();
}

fn is_shown(editor: &TestEditor, label: &str) -> bool {
    editor.ui().query_by_label(label).is_some()
}

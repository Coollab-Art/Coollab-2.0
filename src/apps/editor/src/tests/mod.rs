//! The editor's tests: the whole editor driven headless through
//! `test_harness` - commands, clicks and keys in, the document, the history
//! and the AccessKit tree out. Each file is one area of the editor; the
//! helpers below are what they share.

mod automation;
mod canvas;
mod commands;
mod debug_options;
mod export_dialog;
mod history;
mod keymap;
mod nodes_menu;
mod palette;
mod preview;

use crate::command::commands::graph::{AddNode, Connect};
use crate::document::NodeId;
use crate::document::test_support::{def_id, image_output, input};
use crate::test_harness::TestEditor;
use egui::{Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_noodle::Wire;
use std::collections::BTreeSet;

/// Places a node of the test library, top-left corner at `pos` in graph
/// space.
fn place(editor: &mut TestEditor, name: &str, pos: Pos2) -> NodeId {
    editor.node(AddNode {
        definition: def_id(name),
        pos,
    })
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

fn wires(editor: &TestEditor) -> BTreeSet<Wire<NodeId>> {
    editor.document().graph().wires().iter().copied().collect()
}

fn node_pos(editor: &TestEditor, node: NodeId) -> Pos2 {
    editor.document().graph().node(node).unwrap().pos
}

/// Graph space to where it is on screen, as the canvas last drew it.
fn on_screen(editor: &TestEditor, graph_pos: Pos2) -> Pos2 {
    editor.node_graph().canvas.layout().to_global * graph_pos
}

/// Where a node's header is on screen: what grabs it to drag it.
fn header_on_screen(editor: &TestEditor, node: NodeId) -> Pos2 {
    let rect = editor.node_graph().canvas.layout().nodes[&node].rect;
    on_screen(editor, rect.center_top() + Vec2::new(0.0, 6.0))
}

/// A point on a wire, on screen, away from the `+` button: a quarter of the
/// way along the segment whose middle holds it.
fn wire_on_screen(editor: &TestEditor, wire: Wire<NodeId>) -> Pos2 {
    let polyline = &editor
        .node_graph()
        .canvas
        .layout()
        .wire(wire)
        .expect("the wire was drawn")
        .polyline;
    let longest = polyline
        .windows(2)
        .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
        .expect("a wire has a segment");
    on_screen(editor, longest[0].lerp(longest[1], 0.25))
}

/// Press at `from`, move to `to` over a few frames, release there - holding
/// `modifiers` throughout.
fn drag(editor: &mut TestEditor, from: Pos2, to: Pos2, modifiers: Modifiers) {
    const STEPS: usize = 5;
    let ui = editor.ui();
    ui.event(egui::Event::ModifiersChanged(modifiers));
    ui.hover_at(from);
    ui.event(egui::Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers,
    });
    for step in 1..=STEPS {
        ui.hover_at(from.lerp(to, step as f32 / STEPS as f32));
    }
    ui.event(egui::Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers,
    });
    ui.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    editor.settle();
}

fn click_at(editor: &mut TestEditor, pos: Pos2, button: PointerButton) {
    let ui = editor.ui();
    ui.hover_at(pos);
    for pressed in [true, false] {
        ui.event(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    editor.settle();
}

fn double_click_at(editor: &mut TestEditor, pos: Pos2) {
    let ui = editor.ui();
    ui.hover_at(pos);
    for _ in 0..2 {
        for pressed in [true, false] {
            ui.event(egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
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

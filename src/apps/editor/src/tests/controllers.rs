//! External control: mapping a control onto a UiNode's input through the
//! virtual controller, the mappings following their UiNode in the document.

use super::{place, undo};
use crate::command::commands::controllers;
use crate::command::commands::graph::{CollapseIntoInput, Connect};
use crate::document::test_support::input;
use crate::document::{MappingId, NodeId, output_id};
use crate::test_harness::TestEditor;
use control::{ControlKind, VirtualController};
use egui::Pos2;
use slots::SlotId;

/// Maps the virtual controller's slider `index` onto the input `pin` of `node`.
fn map_slider(editor: &mut TestEditor, node: NodeId, pin: &str, index: u8) -> MappingId {
    let answer = editor.run_command_json(controllers::Map {
        node,
        pin: SlotId::new(pin).unwrap(),
        control: VirtualController::control(ControlKind::Slider(index)),
    });
    serde_json::from_value(answer["mapping"].clone()).unwrap()
}

/// The UiNode the mapping `id` drives.
fn target(editor: &TestEditor, id: MappingId) -> NodeId {
    editor.document().controller_mapping(id).unwrap().node
}

/// A Square wired into an Outline's shape alone, its size mapped, collapses into it with its
/// mapping, which undo puts back onto the Square.
#[test]
fn a_collapsed_node_keeps_its_mappings() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let square = place(
        &mut editor,
        "Bricks/Square.clbbrick",
        Pos2::new(-300.0, 0.0),
    );
    editor
        .run_command(Connect {
            from: egui_noodle::OutPin {
                node: square,
                output: output_id("main"),
            },
            to: input(outline, "shape"),
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    let mapping = map_slider(&mut editor, square, "size", 0);

    editor
        .run_command(CollapseIntoInput { node: square })
        .unwrap();
    editor.settle();
    let collapsed = (editor.document())
        .owned_at(outline, &SlotId::new("shape").unwrap())
        .unwrap();
    assert_eq!(target(&editor, mapping), collapsed);

    undo(&mut editor);
    editor.settle();
    assert_eq!(target(&editor, mapping), square);
}

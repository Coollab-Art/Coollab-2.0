//! What lands in the undo history, and what one undo takes back.

use super::{
    add_intrinsic, all_nodes, all_wires, connect, load_library_file_after_opening, node_pos, nodes,
    place, redo, selection, undo, wires,
};
use crate::command::commands;
use crate::command::{Command, CommandOutput};
use crate::document::AuthoredId;
use crate::document::test_support::{GENERATOR, entry_id, image_output, input, wire};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::{Key, Modifiers, Pos2};
use egui_noodle::Wire;
use std::collections::BTreeSet;

fn add(editor: &mut TestEditor, name: &str) -> AuthoredId {
    place(editor, name, Pos2::ZERO)
}

fn add_command(editor: &TestEditor, name: &str) -> Box<dyn Command> {
    Box::new(commands::graph::AddNode {
        placing: entry_id(name).into(),
        place_at: PlaceAt::Free {
            scene: editor.shown_scene(),
            top_left: Pos2::ZERO,
        },
        input: None,
    })
}

#[test]
fn undoing_an_added_node_removes_it_and_redo_brings_it_back() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);

    editor.run_command(commands::history::Undo).unwrap();
    assert!(nodes(&editor).is_empty());
    assert!(!editor.history().can_undo());

    editor.run_command(commands::history::Redo).unwrap();
    assert_eq!(nodes(&editor), [node].into());
}

#[test]
fn ctrl_z_undoes_and_ctrl_y_redoes() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::Z);
    editor.settle();
    assert!(nodes(&editor).is_empty());

    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::Y);
    editor.settle();
    assert_eq!(nodes(&editor).len(), 1);
}

/// Not undo, whose Ctrl+Z it holds.
#[test]
fn ctrl_shift_z_redoes() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    undo(&mut editor);

    let ctrl_shift = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    editor.ui().key_press_modifiers(ctrl_shift, Key::Z);
    editor.settle();
    assert_eq!(nodes(&editor).len(), 1);
}

/// Connect A->X, connect B->X on an input that holds one wire, undo: A->X is
/// back and B->X is gone. The displacement is the command's decomposition,
/// and this is the case that would silently lose a wire if it were wrong.
#[test]
fn undoing_a_displacing_connect_restores_the_displaced_wire() {
    let mut editor = TestEditor::new();
    let a = add(&mut editor, "generator.fs");
    let b = add(&mut editor, "generator.fs");
    let x = add(&mut editor, "post.fs");
    connect(&mut editor, a, x, "input_image");
    connect(&mut editor, b, x, "input_image");
    assert_eq!(wires(&editor), [wire(b, x, "input_image")].into());

    undo(&mut editor);
    assert_eq!(wires(&editor), [wire(a, x, "input_image")].into());
    redo(&mut editor);
    assert_eq!(wires(&editor), [wire(b, x, "input_image")].into());
}

/// The UiNodes of the shown scene and the wires of every scene.
type GraphState = (BTreeSet<AuthoredId>, BTreeSet<Wire<AuthoredId>>);

/// `A -> B -> C`, then `B` deleted out of it, which reconnects `A -> C`. Returns
/// `B`, the reconnection, and the graph before the delete.
fn delete_the_middle_of_a_chain(editor: &mut TestEditor) -> (AuthoredId, Wire<AuthoredId>, GraphState) {
    let a = add(editor, "generator.fs");
    let b = add(editor, "float_then_image.fs");
    let c = add(editor, "post.fs");
    connect(editor, a, b, "input_image");
    connect(editor, b, c, "input_image");
    let before = (all_nodes(editor), all_wires(editor));
    let reconnection = wire(a, c, "input_image");
    editor
        .run_command(commands::graph::Delete {
            nodes: vec![b],
            wires: vec![],
            reconnections: vec![reconnection],
        })
        .unwrap();
    (b, reconnection, before)
}

/// Deleting the middle of a chain reconnects its ends; undoing puts the UiNode
/// back under its own id with every wire it had, and drops the reconnection.
#[test]
fn undoing_a_delete_restores_the_node_under_its_id_with_its_wires() {
    let mut editor = TestEditor::new();
    let (b, reconnection, before) = delete_the_middle_of_a_chain(&mut editor);
    assert!(!nodes(&editor).contains(&b));
    assert_eq!(wires(&editor), [reconnection].into());

    undo(&mut editor);
    assert_eq!((all_nodes(&editor), all_wires(&editor)), before);
    // And a UiNode added afterwards is a fresh one, not the restored id.
    let d = add(&mut editor, "generator.fs");
    assert_ne!(d, b);
}

/// Not the ends it was rewired to as well.
#[test]
fn undoing_a_delete_in_a_chain_selects_the_node_brought_back_alone() {
    let mut editor = TestEditor::new();
    let (b, _, _) = delete_the_middle_of_a_chain(&mut editor);
    undo(&mut editor);
    assert_eq!(selection(&editor), [b].into());
}

/// Undoing an edit of a scene placed in another shows that scene, not the
/// one placing it, whose UiNode's pins the undo changed too.
#[test]
fn an_undo_shows_the_scene_it_edited_not_one_placing_it() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let child = editor.add_blank_graph_scene();
    add_intrinsic(&mut editor, child, "output.number", Pos2::ZERO);
    editor
        .run_command(commands::scene::Show { scene: parent })
        .unwrap();
    editor.node(commands::graph::AddNode {
        placing: commands::Placing::Scene(commands::SceneToRun::Scene(child)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    add_intrinsic(&mut editor, child, "input.number", Pos2::ZERO);
    editor
        .run_command(commands::scene::Show { scene: parent })
        .unwrap();

    // Undoes adding the Input: it only deletes, so no UiNode it edited is
    // left to say where it was.
    undo(&mut editor);
    assert_eq!(editor.shown_scene(), child);
}

/// Connecting a wire that is already there must not cost an undo step: the
/// next Ctrl+Z has to reach the previous real edit.
#[test]
fn a_command_that_changes_nothing_records_no_entry() {
    let mut editor = TestEditor::new();
    let a = add(&mut editor, "generator.fs");
    let x = add(&mut editor, "post.fs");
    // The wire from the image `x` places while nothing is wired into it.
    let before = wires(&editor);
    connect(&mut editor, a, x, "input_image");
    connect(&mut editor, a, x, "input_image");

    undo(&mut editor);
    assert_eq!(
        wires(&editor),
        before,
        "the undo reached the connect itself"
    );
}

/// An insert is one entry: undoing it removes the UiNode *and* puts the wire
/// back, in one press.
#[test]
fn inserting_a_node_into_a_wire_undoes_in_one_step() {
    let mut editor = TestEditor::new();
    let a = add(&mut editor, "generator.fs");
    let c = add(&mut editor, "post.fs");
    connect(&mut editor, a, c, "input_image");
    let before = (all_nodes(&editor), all_wires(&editor));

    let b = editor.node(commands::graph::AddNode {
        placing: entry_id("float_then_image.fs").into(),
        place_at: PlaceAt::IntoWire {
            wire: wire(a, c, "input_image"),
            center: Pos2::new(100.0, 0.0),
        },
        input: None,
    });
    assert_eq!(
        wires(&editor),
        [wire(a, b, "input_image"), wire(b, c, "input_image")].into()
    );

    undo(&mut editor);
    assert_eq!((all_nodes(&editor), all_wires(&editor)), before);
}

/// A drag arrives as one `MoveNodes` per frame; they coalesce, and the
/// `EndEntry` on release closes the entry so the next drag is its own.
#[test]
fn moves_coalesce_until_the_entry_is_ended() {
    let mut editor = TestEditor::new();
    let a = add(&mut editor, "generator.fs");
    let moves = |x: f32| commands::graph::MoveNodes {
        moves: vec![egui_noodle::NodeMove {
            id: a,
            to: Pos2::new(x, 0.0),
        }],
    };
    let key = moves(0.0).coalesce_key();
    for x in [10.0, 20.0, 30.0] {
        editor.run_command(moves(x)).unwrap();
    }
    editor
        .run_command(commands::history::EndEntry { key: key.clone() })
        .unwrap();
    for x in [40.0, 50.0] {
        editor.run_command(moves(x)).unwrap();
    }
    editor
        .run_command(commands::history::EndEntry { key })
        .unwrap();

    undo(&mut editor);
    assert_eq!(node_pos(&editor, a).x, 30.0);
    undo(&mut editor);
    assert_eq!(node_pos(&editor, a).x, 0.0);
}

/// A composite nested in a composite is still one entry - the case a bool
/// "in a group" flag would get wrong by closing the outer entry early.
#[test]
fn a_batch_of_batches_is_one_undo_entry() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    editor
        .run_command(commands::history::Batch {
            label: "outer".to_owned(),
            commands: vec![
                add_command(&editor, "generator.fs"),
                Box::new(commands::history::Batch {
                    label: "inner".to_owned(),
                    commands: vec![
                        add_command(&editor, "generator.fs"),
                        add_command(&editor, "generator.fs"),
                    ],
                }),
            ],
        })
        .unwrap();
    assert_eq!(nodes(&editor).len(), 3);

    undo(&mut editor);
    assert!(nodes(&editor).is_empty(), "one press undid all three");
}

/// A batch whose step cannot run leaves the document as it was.
#[test]
fn a_failing_batch_leaves_the_document_untouched() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let a = add(&mut editor, "generator.fs");
    let before = (all_nodes(&editor), all_wires(&editor));

    let outcome = editor.run_command(commands::history::Batch {
        label: "broken".to_owned(),
        commands: vec![
            add_command(&editor, "generator.fs"),
            // Connecting a UiNode to itself is refused.
            Box::new(commands::graph::Connect {
                from: image_output(a),
                to: input(a, "input_image"),
                quick_fix: None,
            }),
        ],
    });
    assert!(outcome.is_err());
    assert_eq!((all_nodes(&editor), all_wires(&editor)), before);
    // And nothing was left on the undo stack from the failed attempt.
    undo(&mut editor);
    assert!(
        nodes(&editor).is_empty(),
        "the undo reached the earlier add"
    );
}

/// Each step answers in its own slot, so a script adding several UiNodes
/// learns every id, not just the last.
#[test]
fn a_batch_answers_one_output_per_step() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let outcome = editor
        .run_command(commands::history::Batch {
            label: "add two".to_owned(),
            commands: vec![
                add_command(&editor, "generator.fs"),
                add_command(&editor, "generator.fs"),
            ],
        })
        .unwrap();
    let CommandOutput::Batch(outputs) = outcome else {
        panic!("expected a batch's outputs, got {outcome:?}");
    };
    let [CommandOutput::Node(first), CommandOutput::Node(second)] = outputs.as_slice() else {
        panic!("expected two nodes, got {outputs:?}");
    };
    assert_eq!(nodes(&editor), [*first, *second].into());
}

/// An undo inside a batch would step the history outside the batch's own
/// entry; a screenshot would show the editor from before the batch. Refused
/// before anything runs.
#[test]
fn a_batch_refuses_every_step_that_is_not_an_edit() {
    let mut editor = TestEditor::new();
    add(&mut editor, "generator.fs");
    let before = nodes(&editor);
    for refused in [
        Box::new(commands::history::Undo) as Box<dyn Command>,
        Box::new(commands::window::Screenshot),
        Box::new(commands::document::Dump),
        Box::new(commands::palette::Open),
    ] {
        let outcome = editor.run_command(commands::history::Batch {
            label: "refused".to_owned(),
            commands: vec![add_command(&editor, "generator.fs"), refused],
        });
        assert!(outcome.is_err());
        assert_eq!(nodes(&editor), before);
    }
}

/// Redo must not recreate a wire into an input the shader has since lost.
#[test]
fn an_update_that_loses_an_input_hides_its_wire_and_undo_brings_it_back() {
    let mut editor = TestEditor::new();
    let a = add(&mut editor, "generator.fs");
    let x = add(&mut editor, "float_then_image.fs");
    connect(&mut editor, a, x, "input_image");
    let wired = wires(&editor);
    // Its image input is gone from the shader.
    load_library_file_after_opening(&mut editor, "float_then_image.fs", GENERATOR);
    editor
        .run_command(commands::scene::UpdateAllFromOrigin)
        .unwrap();
    assert!(wires(&editor).is_empty());

    undo(&mut editor);
    assert_eq!(wires(&editor), wired);
}

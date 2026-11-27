//! Commands nothing else here runs: each does what it says, and undo takes
//! it back.

use super::{generator_into_post, node_pos, nodes, place, previewed_ui_node, undo, wires};
use crate::command::commands::{canvas, graph, history, preview, tasks};
use crate::command::{CommandCompletion, CommandOutput, Refusal};
use crate::document::test_support::{entry_id, image_output, wire};
use crate::document::{input_id, output_id};
use crate::placeable::{DanglingWire, PlaceAt};
use crate::test_harness::TestEditor;
use egui::{Pos2, Vec2};
use std::collections::BTreeSet;

#[test]
fn moving_a_node_into_a_wire_routes_the_wire_through_it_in_one_undo() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let middle = place(&mut editor, "post.fs", Pos2::new(0.0, 300.0));

    editor
        .run_command(graph::MoveNodeIntoWire {
            node: middle,
            wire: wire(generator, post, "input_image"),
            input: input_id("input_image"),
            output: output_id("image"),
        })
        .unwrap();
    assert_eq!(
        wires(&editor),
        [
            wire(generator, middle, "input_image"),
            wire(middle, post, "input_image"),
        ]
        .into()
    );

    undo(&mut editor);
    assert_eq!(
        wires(&editor),
        [wire(generator, post, "input_image")].into()
    );
}

#[test]
fn a_node_added_on_a_dangling_wire_is_wired_to_it() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);

    let added = editor.node(graph::AddNode {
        placing: entry_id("post.fs").into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::FromOutput(image_output(generator)),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });

    assert_eq!(
        wires(&editor),
        [wire(generator, added, "input_image")].into()
    );
    undo(&mut editor);
    assert_eq!(nodes(&editor), [generator].into());
}

#[test]
fn nudging_moves_by_the_delta_and_undoes() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let start = node_pos(&editor, node);

    editor
        .run_command(graph::MoveNodesBy {
            nodes: BTreeSet::from([node]),
            delta: Vec2::new(10.0, -20.0),
        })
        .unwrap();
    assert_eq!(node_pos(&editor, node), start + Vec2::new(10.0, -20.0));

    undo(&mut editor);
    assert_eq!(node_pos(&editor, node), start);
}

/// Selecting and previewing are view state: the preview does not follow a
/// selection, previewing a node moves it, and nothing lands in the history.
#[test]
fn selecting_and_previewing_a_node_leave_no_undo_entry() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let second = place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));

    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([generator]),
            wires: Default::default(),
        })
        .unwrap();
    assert_eq!(previewed_ui_node(&editor), Some(second));
    editor
        .run_command(preview::ShowNode {
            node: Some(generator),
        })
        .unwrap();
    assert_eq!(previewed_ui_node(&editor), Some(generator));

    undo(&mut editor);
    assert_eq!(
        nodes(&editor),
        [generator].into(),
        "the undo took the last node placed"
    );
}

#[test]
fn a_cancelled_task_ends_cancelled() {
    let mut editor = TestEditor::new();
    let CommandCompletion::Done(CommandOutput::Json(started)) = editor
        .run_command(tasks::StartDummy {
            seconds: 60.0,
            fail: false,
        })
        .unwrap()
    else {
        panic!("a dummy task answers with its id");
    };
    let id = started["task"].as_u64().unwrap();

    editor.run_command(tasks::Cancel { id }).unwrap();
    editor.settle();
    let CommandCompletion::Done(CommandOutput::Json(info)) =
        editor.run_command(tasks::Get { id }).unwrap()
    else {
        panic!("a task is described as JSON");
    };
    assert_eq!(info["state"], "Cancelled");
}

/// The JSON form is what an agent sends over MCP: the same command, parsed
/// the way the server parses it.
#[test]
fn a_command_spelled_as_json_runs_like_the_typed_one() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));

    editor
        .run_command_from_json(
            "graph.connect",
            serde_json::json!({
                "from": { "node": generator, "output": output_id("image") },
                "to": { "node": post, "input": input_id("input_image") },
            }),
        )
        .unwrap();
    assert_eq!(
        wires(&editor),
        [wire(generator, post, "input_image")].into()
    );
}

/// An unavailable command is a routine answer with a reason, not an error,
/// and it does nothing.
#[test]
fn an_unavailable_command_is_refused_with_a_reason() {
    let mut editor = TestEditor::new();
    let a = place(&mut editor, "generator.fs", Pos2::ZERO);
    let outcome = editor.run_command(graph::Connect {
        from: image_output(a),
        to: crate::document::test_support::input(a, "input_image"),
        quick_fix: None,
    });
    assert!(matches!(outcome, Ok(CommandCompletion::Unavailable { .. })));
    assert!(wires(&editor).is_empty());
}

/// Nothing to act on is its own kind of refusal, which the editor keeps
/// silent; an agent still gets the reason.
#[test]
fn undo_and_an_empty_duplicate_have_nothing_to_do() {
    let mut editor = TestEditor::new();
    for outcome in [
        editor.run_command(history::Undo),
        editor.run_command(graph::Duplicate::default()),
    ] {
        assert!(matches!(
            outcome,
            Ok(CommandCompletion::Unavailable {
                refusal: Refusal::NothingToDo,
                ..
            })
        ));
    }
}

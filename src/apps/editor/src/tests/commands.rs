//! Commands nothing else here runs: each does what it says, and undo takes
//! it back.

use super::{generator_into_post, node_pos, nodes, place, preview_root, undo, wires};
use crate::command::commands::{canvas, graph, switcher, tasks};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::test_support::{def_id, image_output, wire};
use crate::document::{NodeId, input_id, output_id};
use crate::node_graph::{DanglingWire, SwitcherNode};
use crate::test_harness::TestEditor;
use compiler_frontend::nodeslib::switcher_definition_id;
use egui::{Pos2, Vec2};
use std::collections::BTreeSet;

#[test]
fn splicing_a_node_into_a_wire_routes_the_wire_through_it_in_one_undo() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let middle = place(&mut editor, "post.fs", Pos2::new(0.0, 300.0));

    editor
        .run_command(graph::SpliceNodeIntoWire {
            node: middle,
            wire: wire(generator, post, "inputImage"),
            input: input_id("inputImage"),
            output: output_id("image"),
        })
        .unwrap();
    assert_eq!(
        wires(&editor),
        [
            wire(generator, middle, "inputImage"),
            wire(middle, post, "inputImage"),
        ]
        .into()
    );

    undo(&mut editor);
    assert_eq!(wires(&editor), [wire(generator, post, "inputImage")].into());
}

#[test]
fn a_node_added_on_a_dangling_wire_is_wired_to_it() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);

    let added = editor.node(graph::AddNodeCompletingWire {
        definition: def_id("post.fs"),
        pos: Pos2::new(300.0, 0.0),
        dangling: DanglingWire::FromOutputs(vec![image_output(generator)]),
    });

    assert_eq!(
        wires(&editor),
        [wire(generator, added, "inputImage")].into()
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

/// Selecting is view state: the preview follows a single selection, and
/// nothing lands in the history.
#[test]
fn selecting_a_single_node_previews_it_without_an_undo_entry() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));

    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([generator]),
        })
        .unwrap();
    assert_eq!(preview_root(&editor), Some(generator));

    undo(&mut editor);
    assert_eq!(
        nodes(&editor),
        [generator].into(),
        "the undo took the last node placed"
    );
}

fn switcher_node(editor: &TestEditor, node: NodeId) -> SwitcherNode {
    editor
        .document()
        .graph()
        .node(node)
        .unwrap()
        .payload
        .switcher()
        .unwrap()
        .clone()
}

#[test]
fn a_switchers_cards_and_transition_are_edits_undo_takes_back() {
    let mut editor = TestEditor::new();
    let node = editor.node(graph::AddNode {
        definition: switcher_definition_id(),
        pos: Pos2::ZERO,
    });
    for _ in 0..2 {
        editor
            .run_command(switcher::AddCard {
                node,
                definition: def_id("generator.fs"),
            })
            .unwrap();
    }
    assert_eq!(switcher_node(&editor, node).cards.len(), 2);

    editor
        .run_command(switcher::SetActiveCard { node, index: 1 })
        .unwrap();
    editor
        .run_command(switcher::SetTransition {
            node,
            definition: Some(def_id("crossfade.fs")),
        })
        .unwrap();
    let edited = switcher_node(&editor, node);
    assert_eq!(edited.active_index, 1);
    assert_eq!(edited.transition, Some(def_id("crossfade.fs")));

    undo(&mut editor);
    assert_eq!(switcher_node(&editor, node).transition, None);
    undo(&mut editor);
    assert_eq!(switcher_node(&editor, node).active_index, 0);
    undo(&mut editor);
    assert_eq!(switcher_node(&editor, node).cards.len(), 1);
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

/// Nothing stops a running slice, so the refusal points at its task.
#[test]
fn a_slice_cannot_be_cancelled_on_its_own() {
    let mut editor = TestEditor::new();
    editor
        .run_command(tasks::StartDummy {
            seconds: 60.0,
            fail: false,
        })
        .unwrap();
    let slice = (0..5000)
        .find_map(|_| {
            editor.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
            editor
                .tasks()
                .snapshot()
                .into_iter()
                .find(|info| info.kind == ::tasks::Kind::Slice && !info.state.is_terminal())
        })
        .expect("the dummy task starts a slice");
    let outcome = editor
        .run_command(tasks::Cancel { id: slice.id.0 })
        .unwrap();
    assert!(matches!(outcome, CommandCompletion::Unavailable { .. }));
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
                "to": { "node": post, "input": input_id("inputImage") },
            }),
        )
        .unwrap();
    assert_eq!(wires(&editor), [wire(generator, post, "inputImage")].into());
}

/// An unavailable command is a routine answer with a reason, not an error,
/// and it does nothing.
#[test]
fn an_unavailable_command_is_refused_with_a_reason() {
    let mut editor = TestEditor::new();
    let outcome = editor
        .run_command(crate::command::commands::history::Undo)
        .unwrap();
    assert!(matches!(outcome, CommandCompletion::Unavailable { .. }));

    let a = place(&mut editor, "generator.fs", Pos2::ZERO);
    let outcome = editor.run_command(graph::Connect {
        from: image_output(a),
        to: crate::document::test_support::input(a, "inputImage"),
    });
    assert!(matches!(outcome, Ok(CommandCompletion::Unavailable { .. })));
    assert!(wires(&editor).is_empty());
}

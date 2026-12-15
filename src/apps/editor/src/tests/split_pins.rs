//! Split pins: a Bundle pin drawn with its members' pins under it, which
//! wires address one by one. Splitting and recomposing are commands, so they
//! undo, and an agent sends them as the user's right-click does.

use super::built_in;
use super::{click_at, click_label, on_screen, place, redo, undo, wires};
use crate::command::commands::graph::{AddNode, Connect, RecomposePin, SplitPin};
use crate::command::commands::table;
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::test_support::input;
use crate::document::{NodeId, SceneId, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::{PointerButton, Pos2};
use egui_noodle::OutPin;
use serde_json::json;
use slots::{Side, SlotPath};

/// A new table's UiNode, placed and previewed: it outputs `table`, a Bundle of
/// the columns `x` and `y`.
fn table_node(editor: &mut TestEditor) -> NodeId {
    let scene = editor.shown_scene();
    let CommandOutput::Json(answer) = editor
        .run_command(table::New {
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap()
    else {
        panic!("a new table answers its scene");
    };
    let table: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    let [node] = editor.document().nodes_placing(&[table])[..] else {
        panic!("a new table is placed once");
    };
    node
}

fn output_paths(editor: &TestEditor, node: NodeId) -> Vec<String> {
    editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .derived
        .output_pins()
        .into_iter()
        .map(|pin| pin.path.to_string())
        .collect()
}

fn path(text: &str) -> SlotPath {
    SlotPath::parse(text).unwrap()
}

#[test]
fn a_split_output_draws_its_members_under_it_and_undo_folds_it_back() {
    let mut editor = TestEditor::new();
    let node = table_node(&mut editor);
    assert_eq!(output_paths(&editor, node), ["table"]);

    editor
        .run_command_from_json(
            "graph.split_pin",
            json!({"node": node, "side": "output", "slot": "table"}),
        )
        .unwrap();
    assert_eq!(output_paths(&editor, node), ["table", "table.x", "table.y"]);

    undo(&mut editor);
    assert_eq!(output_paths(&editor, node), ["table"]);
    redo(&mut editor);
    assert_eq!(output_paths(&editor, node), ["table", "table.x", "table.y"]);
}

/// Recomposing takes the members' wires with it, in the same undo entry: of a
/// table wired whole into Keep the first rows, and its column `x` into that
/// member of the rows kept, only the whole wire is left.
#[test]
fn recomposing_removes_the_wires_of_its_members() {
    let mut editor = TestEditor::new();
    let node = table_node(&mut editor);
    let first_rows = editor.node(AddNode {
        placing: built_in("table.keep_first_rows").into(),
        place_at: PlaceAt::Free {
            scene: editor.shown_scene(),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    editor
        .run_command(Connect {
            from: OutPin {
                node,
                output: output_id("table"),
            },
            to: input(first_rows, "table"),
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    for (node, side) in [(node, Side::Output), (first_rows, Side::Input)] {
        editor
            .run_command(SplitPin {
                node,
                side,
                slot: path("table"),
            })
            .unwrap();
    }
    editor
        .run_command(Connect {
            from: OutPin {
                node,
                output: output_id("table.x"),
            },
            to: input(first_rows, "table.x"),
            quick_fix: None,
        })
        .unwrap();
    assert_eq!(wires(&editor).len(), 2);

    editor
        .run_command(RecomposePin {
            node,
            side: Side::Output,
            slot: path("table"),
        })
        .unwrap();
    assert_eq!(wires(&editor).len(), 1);
    assert_eq!(output_paths(&editor, node), ["table"]);

    undo(&mut editor);
    assert_eq!(wires(&editor).len(), 2);
    assert_eq!(output_paths(&editor, node), ["table", "table.x", "table.y"]);
}

/// Only a Bundle has members to split into, and a member pin exists only
/// once its Bundle is split.
#[test]
fn only_a_drawn_bundle_pin_splits() {
    let mut editor = TestEditor::new();
    let node = table_node(&mut editor);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    let split = |editor: &mut TestEditor, node, side, slot: &str| {
        editor
            .try_run_command(SplitPin {
                node,
                side,
                slot: path(slot),
            })
            .unwrap()
    };
    assert!(matches!(
        split(&mut editor, post, Side::Input, "input_image"),
        CommandCompletion::Unavailable { .. }
    ));
    assert!(matches!(
        split(&mut editor, node, Side::Output, "table.x"),
        CommandCompletion::Unavailable { .. }
    ));
}

/// Copied and pasted, a UiNode keeps its split pins.
#[test]
fn a_pasted_node_keeps_its_split_pins() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let node = table_node(&mut editor);
    editor
        .run_command(SplitPin {
            node,
            side: Side::Output,
            slot: path("table"),
        })
        .unwrap();
    editor.paste_copy_of([node].into(), Pos2::new(0.0, 300.0));

    let pasted = editor
        .shown_graph()
        .nodes()
        .map(|(id, _)| id)
        .find(|id| *id != node)
        .unwrap();
    assert_eq!(
        output_paths(&editor, pasted),
        ["table", "table.x", "table.y"]
    );
}

/// Right-clicking a Bundle pin offers to split it, and once split, to
/// recompose it from any of its members' pins.
#[test]
fn a_right_click_on_a_pin_splits_and_recomposes_it() {
    let mut editor = TestEditor::new();
    let node = table_node(&mut editor);
    let output_on_screen = |editor: &TestEditor, path: &str| {
        let pin = editor.node_graph().canvas.layout().nodes[&node]
            .outputs
            .iter()
            .find(|pin| pin.id == output_id(path))
            .unwrap()
            .rect
            .center();
        on_screen(editor, pin)
    };

    let table = output_on_screen(&editor, "table");
    click_at(&mut editor, table, PointerButton::Secondary);
    click_label(&mut editor, "Split into members");
    assert_eq!(output_paths(&editor, node), ["table", "table.x", "table.y"]);

    let column = output_on_screen(&editor, "table.y");
    click_at(&mut editor, column, PointerButton::Secondary);
    click_label(&mut editor, "Recompose table");
    assert_eq!(output_paths(&editor, node), ["table"]);
}

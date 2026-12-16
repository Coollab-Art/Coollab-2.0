//! Values set on a UiNode's inputs: they live in the document, undo like any
//! edit, and reach the graph through the simulation's value store.

use super::{connect, load_library_file_after_opening, place, redo, render_node, replaced, undo};
use crate::command::CommandCompletion;
use crate::command::commands::graph;
use crate::document::NodeId;
use crate::document::test_support::POST_PROCESS_WITH_FLOAT;
use crate::errors::StatusKey;
use crate::test_harness::TestEditor;
use egui::Pos2;
use slots::SlotId;
use slots::prelude::{IntegerValue, NumberValue, Value};
use std::collections::BTreeSet;

fn set_amount(editor: &mut TestEditor, node: NodeId, value: Option<Value>) {
    editor
        .run_command(graph::SetSlotValue {
            holder: node.into(),
            slot: SlotId::new("amount").unwrap(),
            value,
        })
        .unwrap();
}

fn amount_read(editor: &TestEditor, node: NodeId) -> f64 {
    match editor.slot_value_read(node, "amount") {
        Some(Value::Number(NumberValue(value))) => value,
        other => panic!("the amount input reads a float, not {other:?}"),
    }
}

#[test]
fn a_slot_value_reaches_the_graph_and_undo_puts_the_default_back() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let default = amount_read(&editor, node);

    set_amount(
        &mut editor,
        node,
        Some(Value::Number(NumberValue(default + 0.25))),
    );
    assert_eq!(amount_read(&editor, node), default + 0.25);

    undo(&mut editor);
    assert_eq!(amount_read(&editor, node), default);

    redo(&mut editor);
    assert_eq!(amount_read(&editor, node), default + 0.25);
}

/// A slider sends a value every frame of its drag: one undo takes the whole
/// drag back.
#[test]
fn consecutive_values_on_one_input_are_one_undo_entry() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let default = amount_read(&editor, node);

    set_amount(
        &mut editor,
        node,
        Some(Value::Number(NumberValue(default + 0.1))),
    );
    set_amount(
        &mut editor,
        node,
        Some(Value::Number(NumberValue(default + 0.2))),
    );
    undo(&mut editor);
    assert_eq!(amount_read(&editor, node), default);
}

#[test]
fn a_value_that_does_not_fit_the_input_is_refused() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let set = |slot: &str, value: Value| graph::SetSlotValue {
        holder: node.into(),
        slot: SlotId::new(slot).unwrap(),
        value: Some(value),
    };
    for command in [
        set("amount", Value::Integer(IntegerValue(1))),
        set("missing", Value::Number(NumberValue(1.0))),
        // An image comes from a wire, never from a value.
        set("input_image", Value::Number(NumberValue(1.0))),
    ] {
        assert!(matches!(
            editor.try_run_command(command),
            Ok(CommandCompletion::Unavailable { .. })
        ));
    }
}

/// The shader changed the input's type since the value was set: the input falls
/// back to its default and the UiNode says why, until the value is reset.
#[test]
fn a_value_that_no_longer_fits_its_input_is_reported_on_the_node() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    set_amount(&mut editor, node, Some(Value::Number(NumberValue(0.5))));

    let as_bool = replaced(
        POST_PROCESS_WITH_FLOAT,
        r#""TYPE": "float""#,
        r#""TYPE": "bool""#,
    );
    load_library_file_after_opening(&mut editor, "float_then_image.fs", &as_bool);
    editor
        .run_command(crate::command::commands::scene::UpdateAllFromOrigin)
        .unwrap();
    editor.settle();
    assert!(
        editor
            .errors
            .status(&StatusKey::SlotValue(node.into()))
            .is_some()
    );
    assert!(editor.take_error().is_some(), "the status was surfaced");

    set_amount(&mut editor, node, None);
    assert!(
        editor
            .errors
            .status(&StatusKey::SlotValue(node.into()))
            .is_none()
    );
}

/// Two placements of one scene keep the values of their unwired inputs apart,
/// whatever they are called: each is read under its own UiNode's id.
#[test]
fn two_placements_of_one_scene_keep_separate_values() {
    let mut editor = TestEditor::new();
    let first = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let second = place(&mut editor, "float_then_image.fs", Pos2::new(300.0, 0.0));
    connect(&mut editor, first, second, "input_image");
    set_amount(&mut editor, first, Some(Value::Number(NumberValue(0.25))));
    set_amount(&mut editor, second, Some(Value::Number(NumberValue(0.75))));
    assert_eq!(amount_read(&editor, first), 0.25);
    assert_eq!(amount_read(&editor, second), 0.75);
}

/// A copy is a new UiNode: its inputs are read under keys of its own, which
/// start at the values copied.
#[test]
fn a_duplicated_node_reads_its_inputs_under_keys_of_its_own() {
    let mut editor = TestEditor::new();
    let original = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    set_amount(
        &mut editor,
        original,
        Some(Value::Number(NumberValue(0.75))),
    );
    let before: BTreeSet<NodeId> = editor.document().nodes().map(|(id, _)| id).collect();
    editor
        .run_command(graph::Duplicate {
            nodes: Some([original].into()),
        })
        .unwrap();
    let copy = editor
        .document()
        .nodes()
        .map(|(id, _)| id)
        .find(|id| !before.contains(id))
        .unwrap();
    render_node(&mut editor, copy);
    assert_eq!(amount_read(&editor, copy), 0.75);
    assert!(
        editor.slot_value_read(original, "amount").is_none(),
        "the copy's graph reads none of the original's keys"
    );
}

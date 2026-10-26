//! Values set on a node's pins: they live in the document, undo like any
//! edit, and reach the graph through the blackboard.

use super::{place, redo, reload_node_file, switcher_with_cards, undo};
use crate::command::CommandCompletion;
use crate::command::commands::{graph, switcher};
use crate::document::NodeId;
use crate::document::test_support::POST_PROCESS_WITH_FLOAT;
use crate::errors::StatusKey;
use crate::test_harness::TestEditor;
use egui::Pos2;
use values::prelude::{FloatValue, IntValue, Value};

fn set_amount(editor: &mut TestEditor, node: NodeId, value: Option<Value>) {
    editor
        .run_command(graph::SetPinValue {
            node,
            pin: "amount".to_owned(),
            value,
        })
        .unwrap();
}

fn amount_variable(editor: &TestEditor, node: NodeId) -> f64 {
    match editor.pin_variable(node, "amount") {
        Some(Value::Float(FloatValue(value))) => value,
        other => panic!("the amount pin reads a float variable, not {other:?}"),
    }
}

#[test]
fn a_pin_value_reaches_the_graph_and_undo_puts_the_default_back() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let default = amount_variable(&editor, node);

    set_amount(
        &mut editor,
        node,
        Some(Value::Float(FloatValue(default + 0.25))),
    );
    assert_eq!(amount_variable(&editor, node), default + 0.25);

    undo(&mut editor);
    assert_eq!(amount_variable(&editor, node), default);

    redo(&mut editor);
    assert_eq!(amount_variable(&editor, node), default + 0.25);
}

/// A slider sends a value every frame of its drag: one undo takes the whole
/// drag back.
#[test]
fn consecutive_values_on_one_pin_are_one_undo_entry() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let default = amount_variable(&editor, node);

    set_amount(
        &mut editor,
        node,
        Some(Value::Float(FloatValue(default + 0.1))),
    );
    set_amount(
        &mut editor,
        node,
        Some(Value::Float(FloatValue(default + 0.2))),
    );
    undo(&mut editor);
    assert_eq!(amount_variable(&editor, node), default);
}

#[test]
fn a_value_that_does_not_fit_the_pin_is_refused() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let set = |pin: &str, value: Value| graph::SetPinValue {
        node,
        pin: pin.to_owned(),
        value: Some(value),
    };
    for command in [
        set("amount", Value::Int(IntValue(1))),
        set("missing", Value::Float(FloatValue(1.0))),
        // An image comes from a wire, never from a value.
        set("inputImage", Value::Float(FloatValue(1.0))),
    ] {
        assert!(matches!(
            editor.run_command(command),
            Ok(CommandCompletion::Unavailable { .. })
        ));
    }
}

#[test]
fn a_card_click_sets_the_variable_the_switcher_reads() {
    let mut editor = TestEditor::new();
    let node = switcher_with_cards(&mut editor, 2);
    editor
        .run_command(switcher::SetActiveCard { node, index: 1 })
        .unwrap();
    assert!(matches!(
        editor.pin_variable(node, "active_scene"),
        Some(Value::Int(IntValue(1)))
    ));
}

/// The shader changed the pin's type since the value was set: the pin falls
/// back to its default and the node says why, until the value is reset.
#[test]
fn a_value_that_no_longer_fits_its_pin_is_reported_on_the_node() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    set_amount(&mut editor, node, Some(Value::Float(FloatValue(0.5))));

    let as_bool = POST_PROCESS_WITH_FLOAT.replace(r#""TYPE": "float""#, r#""TYPE": "bool""#);
    reload_node_file(&mut editor, "float_then_image.fs", &as_bool);
    editor
        .run_command(crate::command::commands::scene::UpdateAllFromLibrary)
        .unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::PinValue(node)).is_some());
    assert!(editor.take_error().is_some(), "the status was surfaced");

    set_amount(&mut editor, node, None);
    assert!(editor.errors.status(&StatusKey::PinValue(node)).is_none());
}

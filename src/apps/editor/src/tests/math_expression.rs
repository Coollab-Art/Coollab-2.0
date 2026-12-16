//! The Math Expression UiNode: its inputs the names its code reads, kept with their values as the
//! code changes.

use super::add_intrinsic;
use crate::command::commands::graph::{SetExpression, SetSlotValue};
use crate::document::NodeId;
use crate::test_harness::TestEditor;
use egui::Pos2;
use slots::prelude::{NumberValue, Value};
use slots::{SlotId, ValueType};

/// Placed from the menu, it sums two inputs; its code edited, its inputs follow the names it reads,
/// the value set on one it still reads kept.
#[test]
fn its_inputs_follow_its_code_keeping_the_values_of_those_it_still_reads() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let expression = add_intrinsic(&mut editor, scene, "math.expression", Pos2::ZERO);
    assert_eq!(input_names(&editor, expression), ["a", "b"]);
    set_number(&mut editor, expression, "a", 0.25);

    editor
        .run_command(SetExpression {
            node: expression,
            code: "a * scale".to_owned(),
            returns: ValueType::Number,
        })
        .unwrap();
    editor.settle();
    assert_eq!(input_names(&editor, expression), ["a", "scale"]);
    let node = &editor.document().node(expression).unwrap().payload;
    let kept: Vec<(String, &Value)> = (node.node.slot_values().iter())
        .filter_map(|(input, value)| {
            Some((
                node.derived().scene_input(*input)?.contract.id.to_string(),
                value,
            ))
        })
        .collect();
    assert_eq!(kept, [("a".to_owned(), &Value::Number(NumberValue(0.25)))]);
}

fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    (editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .derived()
        .input_pins()
        .iter())
    .map(|pin| pin.path.to_string())
    .collect()
}

fn set_number(editor: &mut TestEditor, node: NodeId, input: &str, number: f64) {
    editor
        .run_command(SetSlotValue {
            holder: node.into(),
            slot: SlotId::new(input).unwrap(),
            value: Some(Value::Number(NumberValue(number))),
        })
        .unwrap();
}

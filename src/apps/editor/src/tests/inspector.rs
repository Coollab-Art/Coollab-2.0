//! The Inspector's widgets for a UiNode's values: each issues
//! `graph.set_pin_value`, whatever the type it edits, and showing one
//! issues nothing.

use super::place;
use crate::command::commands::graph::AddNode;
use crate::command::commands::{Placing, preview};
use crate::document::{NodeId, input_id};
use crate::test_harness::TestEditor;
use coollab_formats::VALUE_INPUT;
use egui::Pos2;
use egui::accesskit::{Action, ActionData, ActionRequest, Role};
use egui_kittest::kittest::{NodeT, Queryable};
use slots::prelude::{ColorValue, EnumValue, NumberValue, Value, Vector3Value};

/// A Value UiNode of the type `id` names in the nodes menu (`value.color`),
/// placed and selected.
fn place_value(editor: &mut TestEditor, id: &str) -> NodeId {
    let scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: Placing::Intrinsic(id.to_owned()),
        scene,
        pos: Pos2::ZERO,
    });
    editor
        .run_command(preview::ShowNode { node: Some(node) })
        .unwrap();
    editor.settle();
    node
}

/// What is set on `node`'s input `input`.
fn set_on(editor: &TestEditor, node: NodeId, input: &str) -> Option<Value> {
    editor
        .document()
        .node(node)?
        .payload
        .pin_value(input_id(input))
        .cloned()
}

fn spin_buttons(editor: &TestEditor) -> usize {
    editor.ui().query_all_by_role(Role::SpinButton).count()
}

/// Sets the drag `index` among the Inspector's to `value`, as a screen
/// reader does.
fn set_spin_button(editor: &mut TestEditor, index: usize, value: f64) {
    let (target_node, target_tree) = editor
        .ui()
        .query_all_by_role(Role::SpinButton)
        .nth(index)
        .unwrap()
        .accesskit_node()
        .locate();
    editor
        .ui()
        .event(egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue,
            target_node,
            target_tree,
            data: Some(ActionData::NumericValue(value)),
        }));
    editor.settle();
}

/// A vector is a slider per component, each setting the whole vector.
#[test]
fn a_vector_is_edited_component_by_component() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.vector_3");
    assert_eq!(spin_buttons(&editor), 3);

    set_spin_button(&mut editor, 1, 2.5);
    assert_eq!(
        set_on(&editor, value, VALUE_INPUT),
        Some(Value::Vector3(Vector3Value(
            slots::prelude::glam::DVec3::new(0.0, 2.5, 0.0)
        )))
    );
}

/// A number's slider spans its soft range - sliding past its end stops there -
/// while a value typed outside it is kept.
#[test]
fn a_slider_stays_in_its_soft_range_but_a_typed_value_does_not() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.number");
    let slider = editor.ui().get_by_role(Role::Slider).rect().center();
    super::drag(
        &mut editor,
        slider,
        slider + egui::Vec2::new(1000.0, 0.0),
        egui::Modifiers::NONE,
    );
    assert_eq!(
        set_on(&editor, value, VALUE_INPUT),
        Some(Value::Number(NumberValue(1.0)))
    );

    set_spin_button(&mut editor, 0, 5.0);
    assert_eq!(
        set_on(&editor, value, VALUE_INPUT),
        Some(Value::Number(NumberValue(5.0)))
    );
}

/// A colour is a picker: shown, it sets nothing - the round trip through
/// the picker's linear colour must not write back a value every frame - and
/// a channel edited in it sets the colour.
#[test]
fn a_colour_is_edited_in_a_picker() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.color");
    editor.settle();
    assert_eq!(set_on(&editor, value, VALUE_INPUT), None);
    assert_eq!(spin_buttons(&editor), 0);

    editor.ui().get_by_role(Role::ColorWell).click_accesskit();
    editor.settle();
    assert!(spin_buttons(&editor) >= 3, "the picker's channels");
    set_spin_button(&mut editor, 0, 200.0);
    let Some(Value::Color(color)) = set_on(&editor, value, VALUE_INPUT) else {
        panic!("a colour is set");
    };
    assert_ne!(color, ColorValue::BLACK);
}

/// An enum is a dropdown of its options.
#[test]
fn an_enum_is_picked_in_a_dropdown() {
    let mut editor = TestEditor::new();
    let modes = place(&mut editor, "modes.fs", Pos2::ZERO);
    editor.settle();
    editor.ui().get_by_role(Role::ComboBox).click_accesskit();
    editor.settle();
    editor.ui().get_by_label("Twenty").click_accesskit();
    editor.settle();
    let Some(Value::Enum(mode)) = set_on(&editor, modes, "mode") else {
        panic!("an option is set");
    };
    assert_eq!(mode.as_str(), Some("Twenty"));
    assert_eq!(mode.as_int(), EnumValue::from_int(20, &[]).as_int());
}

/// Each drag in the picker is one undo step: releasing it ends the entry its
/// edits merge into, though the popup stays open.
#[test]
fn a_drag_released_in_the_colour_picker_ends_its_undo_step() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.color");
    editor.ui().get_by_role(Role::ColorWell).click_accesskit();
    editor.settle();
    set_spin_button(&mut editor, 0, 200.0);
    let first = set_on(&editor, value, VALUE_INPUT);
    assert!(first.is_some());

    let channel = editor
        .ui()
        .query_all_by_role(Role::SpinButton)
        .next()
        .unwrap()
        .rect()
        .center();
    editor.press(channel);
    editor.release(channel);
    assert!(spin_buttons(&editor) >= 3, "the picker is still open");
    set_spin_button(&mut editor, 0, 100.0);
    assert_ne!(set_on(&editor, value, VALUE_INPUT), first);

    editor
        .run_command(crate::command::commands::history::Undo)
        .unwrap();
    assert_eq!(set_on(&editor, value, VALUE_INPUT), first);
}

/// With nothing selected, the Inspector edits the shown scene's
/// description, committed once its field loses the keyboard.
#[test]
fn the_inspector_edits_the_shown_scene_s_description() {
    let mut editor = TestEditor::new();
    editor.type_into("What it is for, in markdown", "Shines");
    editor.ui().key_press(egui::Key::Tab);
    editor.settle();
    let shown = editor.shown_scene();
    let scene = editor.document().scene(shown).unwrap();
    assert_eq!(scene.metadata().description.as_deref(), Some("Shines"));
}

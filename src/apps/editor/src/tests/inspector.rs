//! The Inspector's widgets for a UiNode's values: each issues
//! `graph.set_pin_value`, whatever the type it edits, and showing one
//! issues nothing.

use super::place;
use crate::command::commands::graph::{AddNode, SetEditingSpec, SetPinValue};
use crate::command::commands::{Placing, canvas, preview};
use crate::document::{NodeId, input_id};
use crate::number_widget::POINTS_PER_CM;
use crate::placeable::PlaceAt;
use crate::test_harness::{TestEditor, primary_button};
use coollab_formats::VALUE_INPUT;
use egui::accesskit::{Action, ActionData, ActionRequest, Role};
use egui::{Pos2, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use slots::prelude::{
    ColorValue, EnumValue, IntegerValue, NumberValue, PercentageValue, Value, Vector3Value,
};
use slots::{EditingSpec, SlotId};

/// A Value UiNode of the type `id` names in the nodes menu (`value.color`),
/// placed and selected.
fn place_value(editor: &mut TestEditor, id: &str) -> NodeId {
    let scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: Placing::Intrinsic(id.to_owned()),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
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

/// A vector is a number widget per component, each setting the whole vector.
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

/// A CSS cm, in points.
const CM: f32 = POINTS_PER_CM as f32;

/// Where the first number widget is, on screen: the value's own, the
/// Inspector also showing its editing spec's numbers below it.
fn first_number(editor: &TestEditor) -> Pos2 {
    let mut numbers = editor.ui().query_all_by_role(Role::SpinButton);
    numbers.next().unwrap().rect().center()
}

/// Presses at `press`, moves the mouse by each of `moves` a frame each, and
/// releases: the viewport commands each frame sent, in order. Each move
/// starts from the press, where the drag moves the cursor back after every
/// frame (`TestEditor::step` reports that move as the OS does); the first
/// must go past egui's drag threshold, which starts the drag.
fn drag_by(editor: &mut TestEditor, press: Pos2, moves: &[Vec2]) -> Vec<egui::ViewportCommand> {
    let mut events = vec![
        egui::Event::PointerMoved(press),
        primary_button(press, true),
    ];
    events.extend(
        moves
            .iter()
            .map(|moved| egui::Event::PointerMoved(press + *moved)),
    );
    events.push(primary_button(press, false));
    let commands = frames(editor, events);
    editor.settle();
    commands
}

/// A frame per event: the viewport commands each frame sent, in order. No
/// settling: a drag still held never settles.
fn frames(editor: &mut TestEditor, events: Vec<egui::Event>) -> Vec<egui::ViewportCommand> {
    let mut commands = Vec::new();
    for event in events {
        editor.ui().event(event);
        editor.step();
        if let Some(viewport) = editor
            .ui()
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
        {
            commands.extend(viewport.commands.iter().cloned());
        }
    }
    commands
}

fn number_on(editor: &TestEditor, node: NodeId) -> f64 {
    match set_on(editor, node, VALUE_INPUT) {
        Some(Value::Number(NumberValue(number))) => number,
        None => 0.0,
        other => panic!("a number, not {other:?}"),
    }
}

/// A drag moves the value from where it was by its speed per cm - a Number
/// declaring none, 0.025 - and a value typed past its soft range is kept.
#[test]
fn a_drag_moves_a_number_by_its_speed_and_a_typed_value_past_its_range_is_kept() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.number");
    let start = first_number(&editor);
    drag_by(&mut editor, start, &[vec2(CM, 0.0); 10]);
    let dragged = number_on(&editor, value);
    assert!(
        (dragged - 0.25).abs() < 1e-6,
        "10 cm at 0.025 per cm moved it to {dragged}"
    );

    editor
        .run_command(SetEditingSpec {
            node: value,
            editing_spec: EditingSpec::of_soft_range(0.0, 1.0),
        })
        .unwrap();
    editor.settle();
    set_spin_button(&mut editor, 0, 5.0);
    assert_eq!(number_on(&editor, value), 5.0);
}

/// Where the OS moves the cursor back without reporting it (Windows does not
/// always), each move still counts from the press: no jump back, no
/// back-and-forth.
#[test]
fn a_drag_counts_each_move_from_the_press_whether_or_not_the_move_back_is_reported() {
    let mut editor = TestEditor::new();
    editor.reports_cursor_moves = false;
    let value = place_value(&mut editor, "value.number");
    let start = first_number(&editor);
    drag_by(&mut editor, start, &[vec2(CM, 0.0); 10]);
    let dragged = number_on(&editor, value);
    assert!(
        (dragged - 0.25).abs() < 1e-6,
        "10 cm at 0.025 per cm moved it to {dragged}"
    );
}

/// A drag stops at the soft range's ends; one starting past them - a value
/// typed there - moves freely from where it is on that side, never snapped
/// back into the range, and still stops at the other end (report
/// `2026-12-09-24f2251d`).
#[test]
fn a_drag_stays_inside_the_soft_range_unless_it_starts_past_it() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.number");
    editor
        .run_command(SetEditingSpec {
            node: value,
            editing_spec: EditingSpec::of_soft_range(0.0, 1.0),
        })
        .unwrap();
    editor.settle();
    let start = first_number(&editor);
    // Crossing the range in 20 cm: 0.05 per cm.
    drag_by(&mut editor, start, &[vec2(3.0 * CM, 0.0); 10]);
    assert_eq!(number_on(&editor, value), 1.0, "stopped at the range's end");

    set_spin_button(&mut editor, 0, 5.0);
    assert_eq!(
        number_on(&editor, value),
        5.0,
        "a typed value goes past the range"
    );
    // 0.05 per cm, both ways.
    drag_by(&mut editor, start, &[vec2(CM, 0.0); 5]);
    let dragged = number_on(&editor, value);
    assert!((dragged - 5.25).abs() < 1e-6, "dragged on to {dragged}");
    drag_by(&mut editor, start, &[vec2(-CM, 0.0); 10]);
    let dragged = number_on(&editor, value);
    assert!((dragged - 4.75).abs() < 1e-6, "dragged back to {dragged}");
    drag_by(&mut editor, start, &[vec2(-10.0 * CM, 0.0); 12]);
    assert_eq!(
        number_on(&editor, value),
        0.0,
        "stopped at the range's other end"
    );
}

/// Opening the typing and leaving it untouched writes nothing, though the
/// text it starts from shows the value rounded to its precision.
#[test]
fn typing_left_untouched_keeps_the_value_unrounded() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.number");
    editor
        .run_command(SetEditingSpec {
            node: value,
            editing_spec: EditingSpec {
                precision: Some(0),
                ..EditingSpec::default()
            },
        })
        .unwrap();
    editor.settle();
    set_spin_button(&mut editor, 0, 0.4);
    let at = first_number(&editor);
    frames(
        &mut editor,
        vec![
            egui::Event::PointerMoved(at),
            primary_button(at, true),
            primary_button(at, false),
        ],
    );
    editor.settle();
    editor.ui().key_press(egui::Key::Enter);
    editor.settle();
    assert_eq!(number_on(&editor, value), 0.4);
}

/// Moving up while dragging speeds the drag up, down slows it down.
#[test]
fn moving_up_while_dragging_speeds_it_up() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.number");
    let mut moved_by = |up: f32| {
        let before = number_on(&editor, value);
        let start = first_number(&editor);
        let first = up.signum() * 10.0;
        let moves = [
            vec2(0.0, -first),
            vec2(0.0, -(up - first)),
            vec2(CM, 0.0),
            vec2(CM, 0.0),
        ];
        drag_by(&mut editor, start, &moves);
        number_on(&editor, value) - before
    };
    // The dead zone, then a decade of speed beyond it: x10 up, x0.1 down.
    let faster = moved_by(315.0);
    let slower = moved_by(-315.0);
    assert!(faster > 4.0 * slower, "up {faster}, down {slower}");
    assert!(slower > 0.0);
}

/// The cursor hides while dragging, is moved back to the press each frame,
/// and shows again there on release.
#[test]
fn a_drag_hides_the_cursor_and_puts_it_back_where_it_was_pressed() {
    let mut editor = TestEditor::new();
    place_value(&mut editor, "value.number");
    let start = first_number(&editor);
    let commands = drag_by(&mut editor, start, &[vec2(20.0, 0.0), vec2(40.0, 0.0)]);

    let hidden = commands
        .iter()
        .position(|command| *command == egui::ViewportCommand::CursorVisible(false))
        .expect("the cursor is hidden");
    let shown = commands
        .iter()
        .rposition(|command| *command == egui::ViewportCommand::CursorVisible(true))
        .expect("the cursor shows again");
    assert!(hidden < shown);
    assert!(
        commands[hidden..shown]
            .iter()
            .any(|command| *command == egui::ViewportCommand::CursorPosition(start))
    );
}

/// A drag whose number stops being drawn still gives the cursor back.
#[test]
fn the_cursor_comes_back_when_the_dragged_number_goes_away() {
    let mut editor = TestEditor::new();
    place_value(&mut editor, "value.number");
    let start = first_number(&editor);
    let pressed = frames(
        &mut editor,
        vec![
            egui::Event::PointerMoved(start),
            primary_button(start, true),
            egui::Event::PointerMoved(start + egui::vec2(30.0, 0.0)),
        ],
    );
    assert!(pressed.contains(&egui::ViewportCommand::CursorVisible(false)));
    editor
        .run_command(canvas::Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    editor.step();
    assert_eq!(
        spin_buttons(&editor),
        1,
        "the number is no longer drawn, only the scene's resolution scale"
    );
    let end = start + egui::vec2(40.0, 0.0);
    let released = frames(
        &mut editor,
        vec![egui::Event::PointerMoved(end), primary_button(end, false)],
    );
    assert!(released.contains(&egui::ViewportCommand::CursorVisible(true)));
}

/// A value outside the input's domain is brought into it, from the widget or from
/// `graph.set_pin_value`, whose answer says so: the Rings' count is never negative.
#[test]
fn a_value_past_the_domain_is_brought_into_it() {
    let mut editor = TestEditor::new();
    let rings = place(&mut editor, "Bricks/Rings.clbbrick", Pos2::ZERO);
    editor.settle();
    set_spin_button(&mut editor, 0, -3.0);
    assert_eq!(
        set_on(&editor, rings, "count"),
        Some(Value::Integer(IntegerValue(0)))
    );

    let answer = editor.run_command_json(SetPinValue {
        node: rings,
        pin: SlotId::new("count").unwrap(),
        value: Some(Value::Integer(IntegerValue(-2))),
    });
    assert_eq!(
        set_on(&editor, rings, "count"),
        Some(Value::Integer(IntegerValue(0)))
    );
    assert_eq!(
        answer["set"],
        serde_json::to_value(Value::Integer(IntegerValue(0))).unwrap()
    );
}

/// A percentage of a range is not bounded - 3 is 300% of its range - so a value past its range
/// is kept as it is, from the widget or from `graph.set_pin_value`.
#[test]
fn a_percentage_past_its_range_is_kept_as_it_is() {
    let mut editor = TestEditor::new();
    let value = place_value(&mut editor, "value.percentage");
    set_spin_button(&mut editor, 0, 3.0);
    assert_eq!(
        set_on(&editor, value, VALUE_INPUT),
        Some(Value::Percentage(PercentageValue(3.0)))
    );

    editor
        .run_command(SetPinValue {
            node: value,
            pin: SlotId::new(VALUE_INPUT).unwrap(),
            value: Some(Value::Percentage(PercentageValue(-2.0))),
        })
        .unwrap();
    assert_eq!(
        set_on(&editor, value, VALUE_INPUT),
        Some(Value::Percentage(PercentageValue(-2.0)))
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

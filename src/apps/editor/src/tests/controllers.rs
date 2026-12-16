//! External control: mapping a control onto a UiNode's input or the preview's playback through
//! the virtual controller, the mappings following their UiNode in the document, and a control
//! moved setting the value as its widget does.

use super::project::folder;
use super::{add_intrinsic, click_label, is_shown, place, undo};
use crate::command::commands::graph::{CollapseIntoInput, Connect, Delete};
use crate::command::commands::preview::{Pause, Seek, SeekBy};
use crate::command::commands::{canvas, controllers, project, virtual_controller};
use crate::document::test_support::input;
use crate::document::{MappingId, NodeId, PreviewEvent, PreviewValue, ValueAddress, output_id};
use crate::project::MANIFEST;
use crate::test_harness::TestEditor;
use control::{
    Action, Control, ControlChangeId, ControlEvent, ControlKind, DeviceName, MappedRange, Motion,
    Reading, ReadingMode, RelativeEncoding, SetBy, Takeover, U7, VirtualController,
};
use coollab_formats::value_input_id;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use runtime::PlaybackSpeed;
use slots::SlotId;
use slots::prelude::{BoolValue, NumberValue, Value};
use std::collections::BTreeSet;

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

/// Learning maps the next control moved, which then sets the value: its moves one undo entry.
#[test]
fn a_learned_slider_drives_its_value_one_undo_entry_per_gesture() {
    let mut editor = TestEditor::new();
    let value = number_value(&mut editor, 0.0);
    let before = number_of(&editor, value);
    learn(&mut editor, value);
    move_slider(&mut editor, 0, 0.3);
    assert_eq!(mappings_of(&editor, value).len(), 1);
    // What taught the mapping drives nothing.
    assert_eq!(number_of(&editor, value), before);

    let (min, max) = jump(&mut editor, value);
    move_slider(&mut editor, 0, 1.0);
    assert_eq!(number_of(&editor, value), max);
    move_slider(&mut editor, 0, 0.0);
    assert_eq!(number_of(&editor, value), min);
    assert!(editor.take_error().is_none());

    undo(&mut editor);
    editor.settle();
    assert_eq!(number_of(&editor, value), before);
}

/// In Learn mode, each value selected maps the next control moved, and the selection clears: a
/// control moved with nothing selected maps nothing.
#[test]
fn learn_mode_maps_values_in_a_row() {
    let mut editor = TestEditor::new();
    let values: Vec<NodeId> = (0..3)
        .map(|index| number_value(&mut editor, index as f32 * 200.0))
        .collect();
    editor
        .run_command(controllers::SetLearnMode { on: true })
        .unwrap();
    for (slider, value) in values.iter().enumerate() {
        learn(&mut editor, *value);
        move_slider(&mut editor, slider, 0.5);
    }
    move_slider(&mut editor, 3, 0.5);
    for value in &values {
        assert_eq!(mappings_of(&editor, *value).len(), 1);
    }
    assert_eq!(editor.document().controller_mappings().count(), 3);
    editor.run_command(controllers::StopLearning).unwrap();
}

/// Two controls drive one value, and one control two values.
#[test]
fn mappings_are_many_to_many() {
    let mut editor = TestEditor::new();
    let first = number_value(&mut editor, 0.0);
    let second = number_value(&mut editor, 200.0);
    map_slider(&mut editor, first, value_input_id().as_str(), 0);
    map_slider(&mut editor, first, value_input_id().as_str(), 1);
    map_slider(&mut editor, second, value_input_id().as_str(), 1);
    for mapping in editor
        .document()
        .controller_mappings()
        .map(|(id, _)| id)
        .collect::<Vec<_>>()
    {
        editor
            .run_command(controllers::SetTakeover {
                mapping,
                takeover: Takeover::Jump,
            })
            .unwrap();
    }
    move_slider(&mut editor, 1, 1.0);
    let after_slider_1 = (number_of(&editor, first), number_of(&editor, second));
    move_slider(&mut editor, 0, 0.0);
    assert_ne!(number_of(&editor, first), after_slider_1.0);
    assert_eq!(number_of(&editor, second), after_slider_1.1);
    move_slider(&mut editor, 1, 0.0);
    assert_eq!(number_of(&editor, second), number_of(&editor, first));
}

/// A button learned onto a Bool toggles it on each press, never on its release.
#[test]
fn a_button_toggles_a_bool() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let value = add_intrinsic(&mut editor, scene, "value.bool", Pos2::ZERO);
    editor.settle();
    learn(&mut editor, value);
    press_button(&mut editor, 0, true);
    press_button(&mut editor, 0, false);
    assert_eq!(value_of(&editor, value), Value::Bool(BoolValue(false)));
    press_button(&mut editor, 0, true);
    assert_eq!(value_of(&editor, value), Value::Bool(BoolValue(true)));
    press_button(&mut editor, 0, false);
    assert_eq!(value_of(&editor, value), Value::Bool(BoolValue(true)));
    press_button(&mut editor, 0, true);
    assert_eq!(value_of(&editor, value), Value::Bool(BoolValue(false)));
}

/// In Learn mode, the Inspector shows a value a controller can drive as a cell
/// selecting it: clicked, the next control moved maps onto it.
#[test]
fn the_inspector_s_learn_mode_selects_a_value_for_the_next_control() {
    let mut editor = TestEditor::new();
    let value = number_value(&mut editor, 0.0);
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([value]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor
        .run_command(controllers::SetLearnMode { on: true })
        .unwrap();
    editor.settle();
    click_label(&mut editor, "Click, then move a control");
    move_slider(&mut editor, 0, 0.5);
    assert_eq!(mappings_of(&editor, value).len(), 1);
    assert!(is_shown(&editor, "Mapped - click to map another control"));
}

/// In Learn mode, the playback bar's speed is a cell selecting it, as the Inspector's values are.
#[test]
fn the_playback_bar_s_learn_mode_selects_the_speed() {
    let mut editor = TestEditor::new();
    editor
        .run_command(controllers::SetLearnMode { on: true })
        .unwrap();
    editor.settle();
    click_label(&mut editor, "Speed");
    move_slider(&mut editor, 0, 0.5);
    let speed = ValueAddress::Preview(PreviewValue::Speed);
    assert_eq!(editor.document().controller_mappings_of(&speed).count(), 1);
}

/// The mappings are saved with the project.
#[test]
fn a_reopened_project_keeps_its_mappings() {
    let mut editor = TestEditor::new();
    let value = number_value(&mut editor, 0.0);
    let mapping = map_slider(&mut editor, value, value_input_id().as_str(), 0);
    editor.settle();
    let saved = folder(&editor);

    editor.run_command(project::New).unwrap();
    editor.settle();
    assert!(editor.document().controller_mapping(mapping).is_none());
    editor
        .run_command(project::Open {
            path: saved.join(MANIFEST),
        })
        .unwrap();
    editor.settle();
    assert_eq!(target(&editor, mapping), value);
}

/// A reading detection revised is the app learning: undo walks past it, back to the user's own
/// edit before. A reading the user chose is an edit of theirs, undone like any.
#[test]
fn a_detected_reading_is_no_undo_entry_a_chosen_one_is() {
    let mut editor = TestEditor::new();
    let value = number_value(&mut editor, 0.0);
    let control = Control {
        device: DeviceName("Test".into()),
        channel: 0,
        kind: ControlKind::ControlChange(14),
    };
    let answer = editor.run_command_json(controllers::Map {
        target: value_address(value),
        control: control.clone(),
        action: None,
    });
    let mapping: MappingId = serde_json::from_value(answer["mapping"].clone()).unwrap();
    let before = number_of(&editor, value);
    jump(&mut editor, value);
    // An encoder's repeated steps: mapped with no reading, it is detected all the same.
    send_control_changes(&mut editor, &control, &[1, 1]);
    let control_change = control.control_change().unwrap();
    let detected = Reading {
        mode: ReadingMode::Relative(RelativeEncoding::TwosComplement),
        set_by: SetBy::Detected { settled: false },
    };
    assert_eq!(reading_of(&editor, &control_change), detected);
    // The value the steps drove, then the takeover the user set.
    undo(&mut editor);
    editor.settle();
    assert_eq!(number_of(&editor, value), before);
    undo(&mut editor);
    editor.settle();
    assert_eq!(takeover_of(&editor, mapping), Takeover::Pickup);
    assert_eq!(reading_of(&editor, &control_change), detected);

    editor
        .run_command(controllers::SetReading {
            control: control_change.clone(),
            mode: ReadingMode::Absolute,
        })
        .unwrap();
    let chosen = Reading {
        mode: ReadingMode::Absolute,
        set_by: SetBy::Chosen,
    };
    assert_eq!(reading_of(&editor, &control_change), chosen);
    undo(&mut editor);
    editor.settle();
    assert_eq!(reading_of(&editor, &control_change), detected);
}

/// Plays `values` on the MIDI control change `control`, as a controller sends them.
fn send_control_changes(editor: &mut TestEditor, control: &Control, values: &[u8]) {
    for &value in values {
        editor.controller_devices().push_event(ControlEvent {
            control: control.clone(),
            motion: Motion::ControlChange(U7::new(value).unwrap()),
        });
    }
    editor.settle();
}

fn takeover_of(editor: &TestEditor, mapping: MappingId) -> Takeover {
    let Action::Continuous { takeover, .. } = editor
        .document()
        .controller_mapping(mapping)
        .unwrap()
        .mapping
        .action
    else {
        panic!("not continuous")
    };
    takeover
}

fn reading_of(editor: &TestEditor, control: &ControlChangeId) -> Reading {
    editor.document().control_reading(control)
}

/// A slider onto the preview's speed sets it, a gesture one undo entry, which undo takes back;
/// its fader's middle is real time.
#[test]
fn a_slider_drives_the_preview_speed_one_undo_entry_per_gesture() {
    let mut editor = TestEditor::new();
    let mapping = map_control(
        &mut editor,
        ValueAddress::Preview(PreviewValue::Speed),
        ControlKind::Slider(0),
    );
    editor
        .run_command(controllers::SetTakeover {
            mapping,
            takeover: Takeover::Jump,
        })
        .unwrap();
    move_slider(&mut editor, 0, 1.0);
    assert!((speed(&editor) - 10.0).abs() < 1e-9);
    move_slider(&mut editor, 0, 0.5);
    assert!((speed(&editor) - 1.0).abs() < 1e-9);
    move_slider(&mut editor, 0, 0.0);
    assert!((speed(&editor) - 0.1).abs() < 1e-9);
    assert!(editor.take_error().is_none());

    undo(&mut editor);
    editor.settle();
    assert_eq!(editor.document().playback_speed(), PlaybackSpeed::REAL_TIME);
    assert!(editor.document().controller_mapping(mapping).is_some());
}

/// A button onto whether the preview plays toggles it on each press: pause, then play.
#[test]
fn a_button_toggles_the_preview_playing() {
    let mut editor = TestEditor::new();
    map_control(
        &mut editor,
        ValueAddress::Preview(PreviewValue::Playing),
        ControlKind::Button(0),
    );
    assert!(editor.preview_clock().is_playing());
    press_button(&mut editor, 0, true);
    press_button(&mut editor, 0, false);
    assert!(!editor.preview_clock().is_playing());
    press_button(&mut editor, 0, true);
    press_button(&mut editor, 0, false);
    assert!(editor.preview_clock().is_playing());
    assert!(editor.take_error().is_none());
}

/// A button onto the preview's time reset sends it back to 0.
#[test]
fn a_button_resets_the_preview_time() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    map_control(
        &mut editor,
        ValueAddress::PreviewEvent(PreviewEvent::ResetTime),
        ControlKind::Button(1),
    );
    editor.run_command(Pause).unwrap();
    editor
        .run_command(Seek {
            time_in_nanoseconds: 5_000_000_000,
            by: SeekBy::Jump,
        })
        .unwrap();
    editor.settle();
    assert_ne!(editor.preview_clock().time_in_nanoseconds(), 0);
    press_button(&mut editor, 1, true);
    press_button(&mut editor, 1, false);
    assert_eq!(editor.preview_clock().time_in_nanoseconds(), 0);
    assert!(editor.take_error().is_none());
}

/// Mapping a control onto the preview's time reset needs nothing compiled: its button, greyed
/// until something compiles, still opens its menu on a right-click.
#[test]
fn reset_time_is_mapped_before_anything_compiles() {
    let mut editor = TestEditor::new();
    editor.settle();
    let reset = ValueAddress::PreviewEvent(PreviewEvent::ResetTime);
    editor
        .ui()
        .get_by_label("Reset time to 0")
        .click_secondary();
    editor.settle();
    click_label(&mut editor, "Map to a controller");
    press_button(&mut editor, 1, true);
    press_button(&mut editor, 1, false);
    assert_eq!(editor.document().controller_mappings_of(&reset).count(), 1);
}

/// The mappings onto the preview are the project's: saved with it.
#[test]
fn a_reopened_project_keeps_its_preview_mappings() {
    let mut editor = TestEditor::new();
    let speed = ValueAddress::Preview(PreviewValue::Speed);
    let playing = ValueAddress::Preview(PreviewValue::Playing);
    let onto_speed = map_control(&mut editor, speed.clone(), ControlKind::Slider(0));
    let onto_playing = map_control(&mut editor, playing.clone(), ControlKind::Button(0));
    editor.settle();
    let saved = folder(&editor);

    editor.run_command(project::New).unwrap();
    editor.settle();
    editor
        .run_command(project::Open {
            path: saved.join(MANIFEST),
        })
        .unwrap();
    editor.settle();
    let target_of = |id| {
        editor
            .document()
            .controller_mapping(id)
            .unwrap()
            .target
            .clone()
    };
    assert_eq!(target_of(onto_speed), speed);
    assert_eq!(target_of(onto_playing), playing);
}

/// Deleting a UiNode removes the mappings onto its inputs, never those onto the preview.
#[test]
fn deleting_a_node_leaves_the_preview_mappings_alone() {
    let mut editor = TestEditor::new();
    let value = number_value(&mut editor, 0.0);
    let onto_value = map_slider(&mut editor, value, value_input_id().as_str(), 0);
    let onto_playing = map_control(
        &mut editor,
        ValueAddress::Preview(PreviewValue::Playing),
        ControlKind::Button(0),
    );
    editor
        .run_command(Delete {
            nodes: vec![value],
            wires: Vec::new(),
            reconnections: Vec::new(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.document().controller_mapping(onto_value).is_none());
    assert!(editor.document().controller_mapping(onto_playing).is_some());
}

/// Maps the virtual controller's slider `index` onto the input `slot` of `node`.
fn map_slider(editor: &mut TestEditor, node: NodeId, slot: &str, index: u8) -> MappingId {
    let target = ValueAddress::Input {
        holder: node.into(),
        slot: SlotId::new(slot).unwrap(),
    };
    map_control(editor, target, ControlKind::Slider(index))
}

/// Maps the virtual controller's control `kind` onto the value at `target`.
fn map_control(editor: &mut TestEditor, target: ValueAddress, kind: ControlKind) -> MappingId {
    let answer = editor.run_command_json(controllers::Map {
        target,
        control: VirtualController::control(kind),
        action: None,
    });
    serde_json::from_value(answer["mapping"].clone()).unwrap()
}

fn speed(editor: &TestEditor) -> f64 {
    editor.document().playback_speed().get()
}

/// The UiNode the mapping `id` drives an input of.
fn target(editor: &TestEditor, id: MappingId) -> NodeId {
    (editor
        .document()
        .controller_mapping(id)
        .unwrap()
        .target
        .node())
    .unwrap()
}

/// The value of the Value UiNode `node`, as a mapping names it.
fn value_address(node: NodeId) -> ValueAddress {
    ValueAddress::Input {
        holder: node.into(),
        slot: value_input_id(),
    }
}

/// A Number Value UiNode, placed at `x`.
fn number_value(editor: &mut TestEditor, x: f32) -> NodeId {
    let scene = editor.shown_scene();
    let node = add_intrinsic(editor, scene, "value.number", Pos2::new(x, 0.0));
    editor.settle();
    node
}

/// What the compiled graph reads for the value of the Value UiNode `node`.
fn value_of(editor: &TestEditor, node: NodeId) -> Value {
    let (value, _) = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .input_values()
        .own_value()
        .unwrap();
    value.into_owned()
}

fn number_of(editor: &TestEditor, node: NodeId) -> f64 {
    let Value::Number(NumberValue(number)) = value_of(editor, node) else {
        panic!("not a Number")
    };
    number
}

/// Waits for a control moved onto the value of the Value UiNode `node`.
fn learn(editor: &mut TestEditor, node: NodeId) {
    editor
        .run_command(controllers::Learn {
            target: value_address(node),
            action: None,
        })
        .unwrap();
}

fn move_slider(editor: &mut TestEditor, slider: usize, position: f64) {
    editor
        .run_command(virtual_controller::MoveSlider { slider, position })
        .unwrap();
    editor.settle();
}

fn press_button(editor: &mut TestEditor, button: usize, pressed: bool) {
    editor
        .run_command(virtual_controller::PressButton { button, pressed })
        .unwrap();
    editor.settle();
}

/// The mappings onto the value of the Value UiNode `node`.
fn mappings_of(editor: &TestEditor, node: NodeId) -> Vec<MappingId> {
    let target = value_address(node);
    (editor.document().controller_mappings_of(&target))
        .map(|(id, _)| id)
        .collect()
}

/// The mapping onto `node` makes its control's position win at once, and its range.
fn jump(editor: &mut TestEditor, node: NodeId) -> (f64, f64) {
    let mapping = mappings_of(editor, node)[0];
    editor
        .run_command(controllers::SetTakeover {
            mapping,
            takeover: Takeover::Jump,
        })
        .unwrap();
    let Action::Continuous {
        range: MappedRange::Numbers { range, .. },
        ..
    } = &editor
        .document()
        .controller_mapping(mapping)
        .unwrap()
        .mapping
        .action
    else {
        panic!("not a range of numbers")
    };
    (range.min.0, range.max.0)
}

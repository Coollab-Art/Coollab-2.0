//! What the UI must never cost: frames while idle, recompiles during a
//! gesture, drawing what is off screen, frames of delay before the preview
//! shows a change (`guidelines/profiling.md`).

use super::{node_pos, place};
use crate::command::commands::canvas::Select;
use crate::command::commands::graph;
use crate::document::NodeId;
use crate::test_harness::TestEditor;
use egui::{Modifiers, PointerButton, Pos2, Vec2};
use egui_noodle::testing;
use slots::SlotId;
use slots::prelude::{LengthValue, NumberValue, Value};
use std::collections::BTreeSet;

#[test]
fn an_idle_editor_asks_for_no_frame() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    for _ in 0..30 {
        editor.step();
        assert!(!editor.wants_another_frame());
    }
}

#[test]
fn dragging_a_node_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_ended();
    let start = node_pos(&editor, node);
    let grab = editor.header_on_screen(node);
    drag_over_frames(&mut editor, grab, grab + Vec2::new(200.0, 100.0), 100);
    assert_ne!(node_pos(&editor, node), start, "the drag moved the node");
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A slider sends a value every frame of its drag.
#[test]
fn moving_a_slider_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_ended();
    for step in 0..100 {
        editor
            .run_command(graph::SetPinValue {
                node,
                pin: SlotId::new("amount").unwrap(),
                value: Some(Value::Number(NumberValue(f64::from(step) / 100.0))),
            })
            .unwrap();
    }
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A Brick's value input is a uniform of the shader it is spliced into: its slider recompiles
/// nothing either.
#[test]
fn moving_a_bricks_slider_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "Shapes/Disk.clbbrick", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_ended();
    for step in 0..10 {
        editor
            .run_command(graph::SetPinValue {
                node,
                pin: SlotId::new("radius").unwrap(),
                value: Some(Value::Length(LengthValue(f64::from(step) / 10.0))),
            })
            .unwrap();
    }
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A frame of delay is invisible in a frame's time: a slider would lag.
#[test]
fn a_pin_value_shows_in_the_preview_the_frame_after_it_is_set() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor.step();
    assert!(!preview_ran_ops(&editor), "a still preview runs nothing");
    let mut answer = editor.queue_command(graph::SetPinValue {
        node,
        pin: SlotId::new("amount").unwrap(),
        value: Some(Value::Number(NumberValue(0.75))),
    });
    // Its commands run after the preview rendered: the value is set, not
    // shown yet.
    editor.step();
    answer
        .try_recv()
        .expect("the command ran in that frame")
        .unwrap();
    assert!(!preview_ran_ops(&editor));
    editor.step();
    assert!(preview_ran_ops(&editor), "the next frame renders with it");
}

/// Whether the preview's last frame ran any op, rather than serving it all
/// from the cache: from its pulls, recorded as they ran, not from its
/// counted frames, which wait for their GPU times.
fn preview_ran_ops(editor: &TestEditor) -> bool {
    editor
        .preview_profile()
        .latest_frame_pulls()
        .iter()
        .any(|pull_profile| pull_profile.has_executed_any())
}

#[test]
fn nodes_off_screen_draw_nothing() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let on_screen = place(&mut editor, "generator.fs", Pos2::ZERO);
    // Nothing selected, as below: the Inspector then shows the scene's
    // properties both times.
    editor
        .run_command(Select {
            nodes: BTreeSet::new(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    let shapes_before = shape_count(&editor);
    // Doubled eight times: 256, each paste one command.
    let far = Pos2::new(100_000.0, 100_000.0);
    place(&mut editor, "generator.fs", far);
    for round in 1..=8 {
        let off_screen: BTreeSet<NodeId> = editor
            .shown_graph()
            .nodes()
            .map(|(id, _)| id)
            .filter(|id| *id != on_screen)
            .collect();
        editor.paste_copy_of(off_screen, far + Vec2::new(0.0, 5_000.0 * round as f32));
    }
    // Pasting selects what it pasted: the selection is not what is measured.
    editor
        .run_command(Select {
            nodes: BTreeSet::new(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    let off_screen_nodes = editor.shown_graph().nodes().count() - 1;
    assert_eq!(off_screen_nodes, 256);
    let shapes_after = shape_count(&editor);
    assert!(
        shapes_after <= shapes_before + off_screen_nodes / 100,
        "{shapes_before} shapes, then {shapes_after} with {off_screen_nodes} nodes off screen"
    );
}

fn shape_count(editor: &TestEditor) -> usize {
    editor.ui().output().shapes.len()
}

/// A primary-button drag from `from` to `to`, a move a frame for `frames`
/// frames, as a hand drags.
fn drag_over_frames(editor: &mut TestEditor, from: Pos2, to: Pos2, frames: usize) {
    for event in testing::drag_in_steps(from, to, PointerButton::Primary, Modifiers::NONE, frames) {
        editor.ui().event(event);
        editor.step();
    }
    editor.settle();
}

/// A line logged every frame buries a long show's log in noise.
#[test]
fn idle_frames_log_nothing() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let logged_before = editor.log().len();
    for _ in 0..300 {
        editor.step();
    }
    let log = editor.log();
    assert_eq!(&log[logged_before..], "");
}

//! What the UI must never cost: frames while idle, recompiles during a
//! gesture, drawing what is off screen, frames of delay before the preview
//! shows a change (`guidelines/profiling.md`).

use super::{header_on_screen, node_pos, place, shown_scene};
use crate::command::commands::canvas::Select;
use crate::command::commands::graph;
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::NodeId;
use crate::test_harness::TestEditor;
use egui::{Event, Modifiers, PointerButton, Pos2, Vec2};
use runtime::OpOutcome;
use std::collections::BTreeSet;
use values::prelude::{FloatValue, Value};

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
    let compiles = editor.compiles_started();
    let start = node_pos(&editor, node);
    let grab = header_on_screen(&editor, node);
    drag_over_frames(&mut editor, grab, grab + Vec2::new(200.0, 100.0), 100);
    assert_ne!(node_pos(&editor, node), start, "the drag moved the node");
    assert_eq!(editor.compiles_started(), compiles);
}

/// A slider sends a value every frame of its drag.
#[test]
fn moving_a_slider_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_started();
    for step in 0..100 {
        editor
            .run_command(graph::SetPinValue {
                node,
                pin: "amount".to_owned(),
                value: Some(Value::Float(FloatValue(f64::from(step) / 100.0))),
            })
            .unwrap();
    }
    editor.settle();
    assert_eq!(editor.compiles_started(), compiles);
}

/// A frame of delay is invisible in a frame's time: a slider would lag.
#[test]
fn a_pin_value_shows_in_the_preview_the_frame_after_it_is_set() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor.step();
    assert!(!preview_ran_ops(&editor), "a still preview runs nothing");
    editor.queue_command(graph::SetPinValue {
        node,
        pin: "amount".to_owned(),
        value: Some(Value::Float(FloatValue(0.75))),
    });
    // Its commands run after the preview rendered: the value is set, not
    // shown yet.
    editor.step();
    assert!(!preview_ran_ops(&editor));
    editor.step();
    assert!(preview_ran_ops(&editor), "the next frame renders with it");
}

/// Whether the preview's last frame ran any op, rather than serving it all
/// from the cache.
fn preview_ran_ops(editor: &TestEditor) -> bool {
    editor
        .preview_profile()
        .last_frame_ops(editor.document())
        .iter()
        .any(|row| row.sample.outcome == OpOutcome::Executed)
}

#[test]
fn nodes_off_screen_draw_nothing() {
    let mut editor = TestEditor::new();
    let on_screen = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let shapes_before = shape_count(&editor);
    // Doubled eight times: 256, each paste one command. Not more: a paste
    // projects the document again after each node it adds, which a paste of
    // hundreds of nodes takes seconds over in a debug build, and reports as
    // the UI frozen.
    let far = Pos2::new(100_000.0, 100_000.0);
    place(&mut editor, "generator.fs", far);
    let scene = shown_scene(&editor);
    for round in 1..=8 {
        let off_screen: BTreeSet<NodeId> = editor
            .document()
            .nodes()
            .map(|(id, _)| id)
            .filter(|id| *id != on_screen)
            .collect();
        let completion = editor
            .run_command(graph::PortableNodes { nodes: off_screen })
            .unwrap();
        let CommandCompletion::Done(CommandOutput::Json(serde_json::Value::String(text))) =
            completion
        else {
            panic!("expected the nodes as text, got {completion:?}");
        };
        editor
            .run_command(graph::Paste {
                scene,
                at: far + Vec2::new(0.0, 5_000.0 * round as f32),
                text,
            })
            .unwrap();
    }
    // Pasting selects what it pasted: the selection is not what is measured.
    editor
        .run_command(Select {
            nodes: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
    let off_screen_nodes = editor.document().nodes().count() - 1;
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
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    editor.ui().event(Event::PointerMoved(from));
    editor.step();
    editor.ui().event(button(from, true));
    editor.step();
    for frame in 1..=frames {
        let pos = from.lerp(to, frame as f32 / frames as f32);
        editor.ui().event(Event::PointerMoved(pos));
        editor.step();
    }
    editor.ui().event(button(to, false));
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

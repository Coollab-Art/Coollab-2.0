//! What the editor bench times: each scenario builds its inputs through
//! commands, untimed, then has the [`Sampler`] time one action again and
//! again.

use super::sampler::Sampler;
use crate::command::commands::graph::{AddNode, Connect, Paste, PortableNodes, SetPinValue};
use crate::command::commands::{debug_options, history, nodes_menu, palette};
use crate::command::{CommandCompletion, CommandOutput};
use crate::debug_options::all_options;
use crate::document::test_support::{entry_id, image_output, input};
use crate::document::{NodeId, SceneId};
use crate::test_harness::TestEditor;
use egui::{Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Vec2};
use std::collections::BTreeSet;
use utils::DebugOptionKind;
use values::prelude::{FloatValue, Value};

/// A scenario: its name, and what it times.
pub(super) type Scenario = (&'static str, fn(&mut Sampler));

pub(super) const SCENARIOS: &[Scenario] = &[
    ("startup", startup),
    ("idle_frame", idle_frame),
    ("pan_frame", pan_frame),
    ("zoom_frame", zoom_frame),
    ("node_drag_frame", node_drag_frame),
    ("slider_value", slider_value),
    ("palette_search_frame", palette_search_frame),
    ("nodes_menu_search_frame", nodes_menu_search_frame),
    ("every_window_frame", every_window_frame),
    ("undo_redo_of_a_large_paste", undo_redo_of_a_large_paste),
];

/// The nodes of a large graph: a generator feeding a post-process, doubled
/// until there are this many.
const LARGE_GRAPH_NODES: usize = 512;

/// A new editor, until it settled.
fn startup(sampler: &mut Sampler) {
    sampler.repeat(|| {
        let mut editor = TestEditor::new();
        editor.settle();
    });
}

/// A frame of an editor with nothing to do, showing a large graph.
fn idle_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    sampler.repeat(|| editor.step());
}

/// A frame of scrolling over a large graph.
fn pan_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    let mut down = true;
    sampler.repeat(|| {
        let delta = if down { -40.0 } else { 40.0 };
        down = !down;
        editor.ui().event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, delta),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        editor.step();
    });
}

/// A frame of zooming in and out of a large graph.
fn zoom_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    let mut zoom_in = true;
    sampler.repeat(|| {
        editor
            .ui()
            .event(Event::Zoom(if zoom_in { 1.1 } else { 1.0 / 1.1 }));
        zoom_in = !zoom_in;
        editor.step();
    });
}

/// A frame of dragging a node of a large graph.
fn node_drag_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    let node = editor
        .document()
        .nodes()
        .map(|(id, _)| id)
        .next()
        .expect("the large graph has nodes");
    let layout = editor.node_graph().canvas.layout();
    let grab = layout.to_global * layout.nodes[&node].grab_point();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    editor.ui().event(Event::PointerMoved(grab));
    editor.step();
    editor.ui().event(button(grab, true));
    editor.step();
    let mut frame = 0_u32;
    sampler.repeat(|| {
        frame += 1;
        // Back and forth, so the node stays on screen.
        let offset = (f64::from(frame) * 0.2).sin() as f32 * 100.0;
        editor
            .ui()
            .event(Event::PointerMoved(grab + Vec2::new(offset, 0.0)));
        editor.step();
    });
    editor.ui().event(button(grab, false));
    editor.settle();
}

/// A slider's value set, until the preview shows it.
fn slider_value(sampler: &mut Sampler) {
    let mut editor = TestEditor::new();
    let scene = shown_scene(&editor);
    let node = editor.node(AddNode {
        placing: entry_id("float_then_image.fs").into(),
        scene,
        pos: Pos2::ZERO,
    });
    editor.settle();
    let mut step = 0_u32;
    sampler.repeat(|| {
        step += 1;
        editor
            .run_command(SetPinValue {
                node,
                pin: "amount".to_owned(),
                value: Some(Value::Float(FloatValue(f64::from(step % 100) / 100.0))),
            })
            .expect("the amount pin takes a float");
    });
}

/// A frame of typing into the command palette's search.
fn palette_search_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    editor
        .run_command(palette::Open)
        .expect("the palette opens");
    type_and_erase(sampler, &mut editor);
}

/// A frame of typing into the nodes menu's search.
fn nodes_menu_search_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    editor
        .run_command(nodes_menu::Open::default())
        .expect("the nodes menu opens");
    type_and_erase(sampler, &mut editor);
}

/// A frame with every debug window open: a window no other scenario opens
/// cannot grow unseen.
fn every_window_frame(sampler: &mut Sampler) {
    let mut editor = large_graph();
    for option in all_options().filter(|option| option.kind == DebugOptionKind::Window) {
        editor
            .run_command(debug_options::Set {
                id: option.id.to_owned(),
                value: true,
            })
            .expect("a debug window opens");
    }
    editor.settle();
    sampler.repeat(|| editor.step());
}

/// Undoing a paste of a large graph, then redoing it.
fn undo_redo_of_a_large_paste(sampler: &mut Sampler) {
    let mut editor = large_graph();
    sampler.repeat(|| {
        editor.run_command(history::Undo).expect("the paste undoes");
        editor.run_command(history::Redo).expect("the paste redoes");
    });
}

/// Types a letter, then erases it, a frame each: the search stays short.
fn type_and_erase(sampler: &mut Sampler, editor: &mut TestEditor) {
    editor.settle();
    let mut typed = false;
    sampler.repeat(|| {
        let event = if typed {
            Event::Key {
                key: Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }
        } else {
            Event::Text("o".to_owned())
        };
        typed = !typed;
        editor.ui().event(event);
        editor.step();
    });
}

/// An editor showing [`LARGE_GRAPH_NODES`] nodes, half of them feeding the
/// other half, settled. Its last edit is a paste of half of them.
fn large_graph() -> TestEditor {
    let mut editor = TestEditor::new();
    let scene = shown_scene(&editor);
    let place = |editor: &mut TestEditor, name: &str, pos: Pos2| {
        editor.node(AddNode {
            placing: entry_id(name).into(),
            scene,
            pos,
        })
    };
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "post.fs", Pos2::ZERO);
    editor
        .run_command(Connect {
            from: image_output(generator),
            to: input(post, "inputImage"),
        })
        .expect("the generator feeds the post-process");
    let mut row = 1.0;
    while editor.document().nodes().count() < LARGE_GRAPH_NODES {
        let nodes: BTreeSet<NodeId> = editor.document().nodes().map(|(id, _)| id).collect();
        let text = match editor.run_command(PortableNodes { nodes }) {
            Ok(CommandCompletion::Done(CommandOutput::Json(serde_json::Value::String(text)))) => {
                text
            }
            other => panic!("expected the nodes as text, got {other:?}"),
        };
        editor
            .run_command(Paste {
                scene,
                at: Pos2::new(-300.0, 150.0 * row),
                text,
            })
            .expect("the nodes paste");
        row *= 2.0;
    }
    editor.settle();
    // A paste projects the document again after each node it adds: in a
    // debug build, pasting hundreds of nodes takes long enough to report the
    // UI frozen. Not what a scenario measures.
    while editor.take_error().is_some() {}
    editor
}

fn shown_scene(editor: &TestEditor) -> SceneId {
    editor
        .node_graph()
        .shown_scene(editor.document())
        .expect("a new project has a scene")
}

//! What the editor bench times: each scenario builds its inputs through
//! commands, untimed, then has the [`Sampler`] time one action again and
//! again.

use super::sampler::Sampler;
use crate::command::commands::graph::{AddNode, Connect, SetSlotValue};
use crate::command::commands::{debug_options, history, nodes_menu, palette};
use crate::debug_options::all_options;
use crate::document::NodeId;
use crate::document::test_support::{entry_id, image_output, input};
use crate::frame_times::UiFroze;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use benchmark::ScenarioMeasurements;
use egui::{Event, Key, Modifiers, MouseWheelUnit, Pos2, Vec2};
use slots::SlotId;
use slots::prelude::{NumberValue, Value};
use std::collections::BTreeSet;
use utils::{DebugOptionKind, DebugOptionValue, Result};

/// A scenario: its name, and how it measures.
pub(super) type Scenario = (&'static str, fn(&Sampler) -> Result<ScenarioMeasurements>);

pub(super) const SCENARIOS: &[Scenario] = &[
    ("startup", startup),
    ("idle_frame", idle_frame),
    ("pan_frame", pan_frame),
    ("zoom_frame", zoom_frame),
    ("node_drag_frame", node_drag_frame),
    ("set_pin_value_until_shown", set_slot_value_until_shown),
    ("palette_search_frame", palette_search_frame),
    ("nodes_menu_search_frame", nodes_menu_search_frame),
    ("every_window_frame", every_window_frame),
    ("undo_redo_of_a_large_paste", undo_redo_of_a_large_paste),
    (
        "paste_and_undo_of_a_large_graph",
        paste_and_undo_of_a_large_graph,
    ),
];

/// The UiNodes of a large graph: a generator feeding a post-process, doubled
/// until there are this many.
const LARGE_GRAPH_NODES: usize = 512;

/// A new editor, until it settled.
fn startup(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    sampler.measure(|| {
        let mut editor = TestEditor::new();
        editor.settle();
    })
}

/// A frame of an editor with nothing to do, showing a large graph.
fn idle_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    sampler.measure(|| editor.step())
}

/// A frame of scrolling over a large graph.
fn pan_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    let mut down = true;
    sampler.measure(|| {
        let delta = if down { -40.0 } else { 40.0 };
        down = !down;
        editor.ui().event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, delta),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        editor.step();
    })
}

/// A frame of zooming in and out of a large graph.
fn zoom_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    let mut zoom_in = true;
    sampler.measure(|| {
        editor
            .ui()
            .event(Event::Zoom(if zoom_in { 1.1 } else { 1.0 / 1.1 }));
        zoom_in = !zoom_in;
        editor.step();
    })
}

/// A frame of dragging a UiNode of a large graph.
fn node_drag_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    let node = editor
        .document()
        .nodes()
        .map(|(id, _)| id)
        .next()
        .expect("the large graph has nodes");
    let grab = editor.header_on_screen(node);
    editor.press(grab);
    let mut frame = 0_u32;
    let measured = sampler.measure(|| {
        frame += 1;
        // Back and forth, so the UiNode stays on screen.
        let offset = (f64::from(frame) * 0.2).sin() as f32 * 100.0;
        editor
            .ui()
            .event(Event::PointerMoved(grab + Vec2::new(offset, 0.0)));
        editor.step();
    });
    editor.release(grab);
    measured
}

/// An input's value set, as a slider sets it, until the preview shows it. Its scenario keeps the
/// name past releases' benchmarks know it by.
fn set_slot_value_until_shown(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: entry_id("float_then_image.fs").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    let amount = SlotId::new("amount")?;
    let mut sample = 0_u32;
    sampler.measure(|| {
        sample += 1;
        editor
            .run_command(SetSlotValue {
                node,
                slot: amount.clone(),
                value: Some(Value::Number(NumberValue(f64::from(sample % 100) / 100.0))),
            })
            .expect("the amount input takes a float");
    })
}

/// A frame of typing into the command palette's search.
fn palette_search_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    editor
        .run_command(palette::Open)
        .expect("the palette opens");
    type_and_erase(sampler, &mut editor, "Type a command...")
}

/// A frame of typing into the nodes menu's search.
fn nodes_menu_search_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    editor
        .run_command(nodes_menu::Open::default())
        .expect("the nodes menu opens");
    type_and_erase(sampler, &mut editor, "Search")
}

/// A frame with every debug window open: a window no other scenario opens
/// cannot grow unseen.
fn every_window_frame(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    for option in all_options().filter(|option| option.kind == DebugOptionKind::Window) {
        editor
            .run_command(debug_options::Set {
                id: option.id.to_owned(),
                value: DebugOptionValue::Switch(true),
            })
            .expect("a debug window opens");
    }
    editor.settle();
    sampler.measure(|| editor.step())
}

/// Undoing a paste of a large graph, then redoing it.
fn undo_redo_of_a_large_paste(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    sampler.measure(|| {
        editor.run_command(history::Undo).expect("the paste undoes");
        editor.run_command(history::Redo).expect("the paste redoes");
    })
}

/// Pasting a copy of a large graph beside it, then undoing that: the graph
/// stays the size it was.
fn paste_and_undo_of_a_large_graph(sampler: &Sampler) -> Result<ScenarioMeasurements> {
    let mut editor = large_graph();
    let nodes: BTreeSet<NodeId> = editor.document().nodes().map(|(id, _)| id).collect();
    sampler.measure(|| {
        editor.paste_copy_of(nodes.clone(), Pos2::new(5_000.0, 0.0));
        editor.run_command(history::Undo).expect("the paste undoes");
    })
}

/// Types a letter into the text field showing `placeholder`, then erases
/// it, a frame each: the search stays short. Typing is seen reaching the
/// field before and after, so every frame measured is one of searching.
fn type_and_erase(
    sampler: &Sampler,
    editor: &mut TestEditor,
    placeholder: &str,
) -> Result<ScenarioMeasurements> {
    editor.type_into(placeholder, "o");
    let mut holds_letter = true;
    // Raw input, which the field has the focus for: no AccessKit query in the
    // frames measured.
    let measurements = sampler.measure(|| {
        if holds_letter {
            editor.ui().key_press(Key::Backspace);
        } else {
            editor.ui().event(Event::Text("o".to_owned()));
        }
        holds_letter = !holds_letter;
        editor.step();
    })?;
    let left = editor.focused_text_field().value().unwrap_or_default();
    let expected = if holds_letter { "o" } else { "" };
    assert_eq!(left, expected, "a keystroke missed the field");
    Ok(measurements)
}

/// An editor showing [`LARGE_GRAPH_NODES`] UiNodes, half of them feeding the
/// other half, settled. Its last edit is a paste of half of them.
fn large_graph() -> TestEditor {
    let mut editor = TestEditor::new();
    // Pasting hundreds of UiNodes takes about a second, which the freeze
    // check reports: what a frame of it costs is the bench's to time, against
    // its budget.
    editor.expect_errors_carrying::<UiFroze>();
    let scene = editor.shown_scene();
    let place = |editor: &mut TestEditor, name: &str, pos: Pos2| {
        editor.node(AddNode {
            placing: entry_id(name).into(),
            place_at: PlaceAt::Free {
                scene,
                top_left: pos,
            },
            input: None,
        })
    };
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "post.fs", Pos2::ZERO);
    editor
        .run_command(Connect {
            from: image_output(generator),
            to: input(post, "input_image"),
            quick_fix: None,
        })
        .expect("the generator feeds the post-process");
    let mut row = 1.0;
    while editor.document().nodes().count() < LARGE_GRAPH_NODES {
        let nodes: BTreeSet<NodeId> = editor.document().nodes().map(|(id, _)| id).collect();
        editor.paste_copy_of(nodes, Pos2::new(-300.0, 150.0 * row));
        row *= 2.0;
    }
    editor.settle();
    let error = editor.take_error();
    assert!(
        error.is_none(),
        "building the large graph failed: {error:?}"
    );
    editor
}

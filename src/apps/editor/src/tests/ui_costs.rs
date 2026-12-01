//! What the UI must never cost: frames while idle, recompiles during a
//! gesture, drawing what is off screen, frames of delay before the preview
//! shows a change (`guidelines/profiling.md`).

use super::{node_pos, place, preview, reload_entries, reload_library_file};
use crate::command::commands::canvas::Select;
use crate::command::commands::{graph, scene};
use crate::document::test_support::entry_id;
use crate::document::{NodeId, output_id};
use crate::test_harness::TestEditor;
use compiler::SharedModuleResolver;
use coollab_scenes::LibraryEntry;
use egui::{Modifiers, PointerButton, Pos2, Vec2};
use egui_noodle::testing;
use runtime::{Counter, CounterSnapshot, OperationKind};
use slots::SlotId;
use slots::prelude::{LengthValue, NumberValue, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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

/// Editing a module recompiles only the shaders it is in: of three Bricks each baked into an image
/// input of one ISF, the two importing `fixtures::geometry` of the tests app's library - Diamond
/// through `fixtures::shapes`, Ring of Copies directly - compile again once they follow their
/// origin; the Disk's shader and the ISF's come from the cache, their text unchanged.
// TODO(Runtime) 6 compile today, not 2: the store keeps a shader module only through the op its
// cache frontier is (`publishing_ops`), so (1) the bakes' shared fullscreen vertex shader compiles
// again with each changed bake's pipeline, and (2) the ISF's pipeline, which depends on its call's
// arguments, is made in a step and asked for once per executable - its call keeps it - so it is
// never published, and both its shaders compile again at every recompile of the graph, edit or no.
#[test]
#[ignore = "a recompile also compiles shaders whose text did not change: see the TODO(Runtime)"]
fn editing_a_module_recompiles_only_the_shaders_importing_it() {
    let mut editor = TestEditor::new();
    reload_library_file(&mut editor, "three_images.fs", THREE_IMAGES);
    let fixtures = fixture_entries(&editor, &[GEOMETRY, SHAPES], &[DIAMOND, RING_OF_COPIES]);
    reload_entries(&mut editor, fixtures);
    let isf = place(&mut editor, "three_images.fs", Pos2::new(400.0, 0.0));
    let importing = [DIAMOND, RING_OF_COPIES].map(|brick| {
        let node = place(&mut editor, brick, Pos2::ZERO);
        let scene = editor.document().node(node).unwrap().payload.kind().scene();
        editor
            .run_command(scene::SetFollowsOrigin {
                scene: scene.unwrap(),
                follows: true,
            })
            .unwrap();
        node
    });
    let disk = place(&mut editor, "Shapes/Disk.clbbrick", Pos2::ZERO);
    for (brick, input) in importing.into_iter().chain([disk]).zip(["a", "b", "c"]) {
        editor
            .run_command(graph::Connect {
                from: egui_noodle::OutPin {
                    node: brick,
                    output: output_id("main"),
                },
                to: super::input(isf, input),
                quick_fix: None,
            })
            .unwrap();
    }
    preview(&mut editor, isf);
    editor.settle();
    let before_the_edit = editor.runtime().counter_snapshot();

    // The second version of `fixtures::geometry`, at its place in the library.
    let edited = fixture_library_root().join("../library-edited");
    let geometry = LibraryEntry::read(&edited, &entry_id(GEOMETRY), &SharedModuleResolver::none())
        .unwrap()
        .0;
    reload_entries(&mut editor, vec![geometry]);
    editor.settle();
    let after_the_edit = editor.runtime().counter_snapshot().since(&before_the_edit);
    assert_eq!(
        shader_compiles(&after_the_edit),
        2,
        "Diamond's and Ring of Copies' bakes, each one fragment shader"
    );
}

/// An ISF reading three images, which each Brick wired into it is baked into.
const THREE_IMAGES: &str = r#"/*
{
  "DESCRIPTION": "three images added",
  "INPUTS": [
    { "NAME": "a", "TYPE": "image" },
    { "NAME": "b", "TYPE": "image" },
    { "NAME": "c", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(a) + IMG_THIS_PIXEL(b) + IMG_THIS_PIXEL(c); }
"#;

const GEOMETRY: &str = "Modules/fixtures/geometry.wgsl";
const SHAPES: &str = "Modules/fixtures/shapes.wgsl";
const DIAMOND: &str = "Shapes/Diamond.clbbrick";
const RING_OF_COPIES: &str = "Shapes/Ring of Copies.clbbrick";

/// The tests app's library: Bricks importing its fixture modules (`src/tests/README.md`).
fn fixture_library_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/library")
}

/// The entries of the tests app's library `modules` and `bricks`, the Bricks' imports resolved
/// through the editor's library and those modules, as the library reads them.
fn fixture_entries(editor: &TestEditor, modules: &[&str], bricks: &[&str]) -> Vec<LibraryEntry> {
    let root = fixture_library_root();
    let read = |name: &str, resolver: &SharedModuleResolver| {
        LibraryEntry::read(&root, &entry_id(name), resolver)
            .unwrap()
            .0
    };
    let module_entries: Vec<LibraryEntry> = (modules.iter())
        .map(|name| read(name, &SharedModuleResolver::none()))
        .collect();
    let mut resolver = editor.scene_library().modules().as_ref().clone();
    for entry in &module_entries {
        let (library, path, text) = entry.module().unwrap();
        resolver.insert(library, path.clone(), text.into());
    }
    let resolver = SharedModuleResolver::new(resolver);
    let brick_entries = bricks.iter().map(|name| read(name, &resolver));
    module_entries.into_iter().chain(brick_entries).collect()
}

/// The shader modules the runtime compiled in `counted`: every one it found in its store is not
/// one of them.
fn shader_compiles(counted: &CounterSnapshot) -> u64 {
    (counted.by_op_kind(Counter::OpsExecuted).into_iter())
        .find(|(kind, _)| *kind == OperationKind::ShaderModule)
        .map_or(0, |(_, count)| count)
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

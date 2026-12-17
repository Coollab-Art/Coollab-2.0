//! What the UI must never cost: frames while idle, recompiles during a
//! gesture, drawing what is off screen, frames of delay before the preview
//! shows a change (`guidelines/profiling.md`).

use super::audio::last_left_sample;
use super::audio_file::hear_the_test_file;
use super::particles::{SPRAY, add_particle_scene, place_spray};
use super::preview::export;
use super::reload_rule_file;
use super::rule_reflection::reflection_of;
use super::tables::keys_of;
use super::{node_pos, place, reload_entries, reload_library_file_with_vertex_shader, render_node};
use crate::command::commands::canvas::Select;
use crate::command::commands::{controllers, graph, table, virtual_controller};
use crate::document::test_support::{SPRAY_SIZED, location};
use crate::document::{NodeId, ValueAddress, output_id};
use crate::test_harness::TestEditor;
use compiler::SharedModuleResolver;
use control::{ControlKind, Takeover, VirtualController};
use coollab_scenes::LibraryEntry;
use egui::{Modifiers, PointerButton, Pos2, Vec2};
use egui_noodle::testing;
use runtime::{Counter, CounterSnapshot, OperationKind};
use slots::SlotId;
use slots::prelude::{EnumOption, EnumValue, LengthValue, NumberValue, Value};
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
            .run_command(graph::SetSlotValue {
                holder: node.into(),
                slot: SlotId::new("amount").unwrap(),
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
    let node = place(&mut editor, "Bricks/Disk.clbbrick", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_ended();
    for step in 0..10 {
        editor
            .run_command(graph::SetSlotValue {
                holder: node.into(),
                slot: SlotId::new("radius").unwrap(),
                value: Some(Value::Length(LengthValue(f64::from(step) / 10.0))),
            })
            .unwrap();
    }
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
}

/// The Inspector's keyframe editor draws over a render of its own, compiled once shown: editing a
/// key - which moves the values its view spans, a role value of the render like a pan - recompiles
/// neither it nor the preview.
#[test]
fn editing_a_key_in_the_keyframe_editor_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "Bricks/Keyframed.clbbrick", Pos2::ZERO);
    editor
        .run_command(Select {
            nodes: BTreeSet::from([node]),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(editor.widget_renders_shown(), 1);
    let compiles = editor.compiles_ended();
    let keys = keys_of(node);
    for step in 1..=5 {
        for (column, text) in [("position", "0.1"), ("value", &format!("{}", step * 2))] {
            editor
                .run_command(table::SetCell {
                    table: keys.clone(),
                    row: table::RowAt::Index(0),
                    column: SlotId::new(column).unwrap(),
                    text: text.to_owned(),
                })
                .unwrap();
        }
        editor.settle();
    }
    assert_eq!(editor.compiles_ended(), compiles);
    assert_eq!(editor.widget_renders_shown(), 1);
    assert!(editor.take_error().is_none());
}

/// A key of a Keyframes is a row of the table its UiNode holds, read by its version: adding and
/// editing keys recompiles nothing.
#[test]
fn editing_a_keyframes_key_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "Bricks/Keyed.clbbrick", Pos2::ZERO);
    editor.settle();
    let compiles = editor.compiles_ended();
    let keys = keys_of(node);
    for step in 0..10 {
        editor
            .run_command(table::SetCell {
                table: keys.clone(),
                row: table::RowAt::Index(0),
                column: SlotId::new("position").unwrap(),
                text: format!("{}", f64::from(step) / 20.0),
            })
            .unwrap();
    }
    editor
        .run_command(table::AddRow {
            table: Some(keys),
            index: None,
            ..Default::default()
        })
        .unwrap();
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
    assert!(editor.take_error().is_none());
}

/// Editing a module recompiles only the shaders it is in: of three Bricks each baked into an image
/// input of one ISF, the two importing `coollab::geometry` of the tests app's library - Diamond
/// through `coollab::shapes`, Ring of Copies directly - compile again once hot reloaded; the Disk's
/// shader, the vertex shader the bakes share and the ISF's come from the cache, their text
/// unchanged - the store keeps a device object as soon as it is made.
#[test]
fn editing_a_module_recompiles_only_the_shaders_importing_it() {
    let mut editor = TestEditor::new();
    reload_library_file_with_vertex_shader(
        &mut editor,
        "three_images.fs",
        THREE_IMAGES,
        THREE_IMAGES_VERTEX,
    );
    let fixtures = fixture_entries(&editor, &[GEOMETRY, SHAPES], &[DIAMOND, RING_OF_COPIES]);
    reload_entries(&mut editor, fixtures);
    let isf = place(&mut editor, "three_images.fs", Pos2::new(400.0, 0.0));
    let importing = [DIAMOND, RING_OF_COPIES].map(|brick| place(&mut editor, brick, Pos2::ZERO));
    let disk = place(&mut editor, "Bricks/Disk.clbbrick", Pos2::ZERO);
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
    render_node(&mut editor, isf);
    editor.settle();
    let before_the_edit = editor.runtime().counter_snapshot();

    // The second version of `coollab::geometry`, at its place in the library.
    let edited = fixture_library_root().join("../library-edited");
    let geometry = LibraryEntry::read(&edited, &location(GEOMETRY), &SharedModuleResolver::none())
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

/// An ISF reading three images, which each Brick wired into it is baked into: its vertex shader
/// ([`THREE_IMAGES_VERTEX`]) reads them, which no function of a position can - without it, the
/// ISF would be a function composing the three Bricks into its one shader.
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
void main() {
    gl_FragColor = IMG_THIS_PIXEL(a) + IMG_THIS_PIXEL(b) + IMG_THIS_PIXEL(c);
}
"#;
const THREE_IMAGES_VERTEX: &str = r"void main() {
    isf_vertShaderInit();
    gl_Position.x += (IMG_SIZE(a).x + IMG_SIZE(b).x + IMG_SIZE(c).x) * 0.0;
}";

const GEOMETRY: &str = "Modules/geometry.wgsl";
const SHAPES: &str = "Modules/shapes.wgsl";
const DIAMOND: &str = "Bricks/Diamond.clbbrick";
const RING_OF_COPIES: &str = "Bricks/Ring of Copies.clbbrick";

/// The tests app's library: Bricks importing its fixture modules (`src/tests/README.md`).
fn fixture_library_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/library")
}

/// The entries of the tests app's library `modules` and `bricks`, the Bricks' imports resolved
/// through the editor's library and those modules, as the library reads them.
fn fixture_entries(editor: &TestEditor, modules: &[&str], bricks: &[&str]) -> Vec<LibraryEntry> {
    let root = fixture_library_root();
    let read = |name: &str, resolver: &SharedModuleResolver| {
        LibraryEntry::read(&root, &location(name), resolver)
            .unwrap()
            .0
    };
    let module_entries: Vec<LibraryEntry> = (modules.iter())
        .map(|name| read(name, &SharedModuleResolver::none()))
        .collect();
    let mut resolver = editor.scene_library().modules().as_ref().clone();
    for entry in &module_entries {
        resolver.insert(entry);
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

/// A rule's reflection validates its code with naga once per dimension: an edit of its file
/// leaves it to a task, never the UI thread applying the edit - where a debug build panics
/// (`utils::debug_assert_off_ui_thread`).
#[test]
#[cfg_attr(not(debug_assertions), ignore = "only a debug build asserts it")]
fn applying_a_rule_edit_reflects_nothing_on_the_ui_thread() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    editor.settle();
    assert!(!reflection_of(&editor, spray).is_pending());
}

/// A frame of delay is invisible in a frame's time: a slider would lag.
#[test]
fn a_slot_value_shows_in_the_preview_the_frame_after_it_is_set() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor.step();
    assert!(!preview_ran_ops(&editor), "a still preview runs nothing");
    let mut answer = editor.queue_command(graph::SetSlotValue {
        holder: node.into(),
        slot: SlotId::new("amount").unwrap(),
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

/// A colour space picked by an input is read by the shader at runtime: switching Mix Colors' or
/// Color Ramp's space recolours the preview, and recompiles nothing.
#[test]
fn switching_a_colour_space_recompiles_nothing() {
    for brick in ["Bricks/Mix Colors.clbbrick", "Bricks/Color Ramp.clbbrick"] {
        let mut editor = TestEditor::new();
        let node = place(&mut editor, brick, Pos2::ZERO);
        render_node(&mut editor, node);
        editor.settle();
        let in_oklab = export(&mut editor, 4, 4);
        let compiles = editor.compiles_ended();
        let linear = EnumValue::from_option(&EnumOption {
            as_int: 0,
            as_string: "linear_srgb".to_owned(),
            shown_as: None,
        });
        editor
            .run_command(graph::SetSlotValue {
                holder: node.into(),
                slot: SlotId::new("space").unwrap(),
                value: Some(Value::Enum(linear)),
            })
            .unwrap();
        editor.settle();
        assert_eq!(editor.compiles_ended(), compiles, "{brick}");
        let in_linear = export(&mut editor, 4, 4);
        // Mid-ramp for the Color Ramp, its unwired `t` a Linear Gradient: a grey the space changes.
        assert_ne!(in_oklab[(2, 2)], in_linear[(2, 2)], "{brick}");
        assert!(editor.take_error().is_none(), "{brick}");
    }
}

/// A virtual slider mapped onto `amount` of a `float_then_image.fs`, following it at once.
fn slider_driving_amount(editor: &mut TestEditor) -> NodeId {
    let node = place(editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let answer = editor.run_command_json(controllers::Map {
        target: ValueAddress::Input {
            holder: node.into(),
            slot: SlotId::new("amount").unwrap(),
        },
        control: VirtualController::control(ControlKind::Slider(0)),
        action: None,
    });
    let mapping = serde_json::from_value(answer["mapping"].clone()).unwrap();
    editor
        .run_command(controllers::SetTakeover {
            mapping,
            takeover: Takeover::Jump,
        })
        .unwrap();
    editor.settle();
    node
}

/// A controller moves a value every frame of its gesture, as a slider does.
#[test]
fn driving_a_value_with_a_controller_recompiles_nothing() {
    let mut editor = TestEditor::new();
    slider_driving_amount(&mut editor);
    let compiles = editor.compiles_ended();
    for step in 0..100 {
        editor
            .run_command(virtual_controller::MoveSlider {
                slider: 0,
                position: f64::from(step) / 100.0,
            })
            .unwrap();
        editor.step();
    }
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A control's move reaches the editor between two frames: the next frame takes it into the
/// document, the one after renders it, as a slot value set by a command is.
#[test]
fn a_control_moved_shows_in_the_preview_the_frame_after_it_is_read() {
    let mut editor = TestEditor::new();
    slider_driving_amount(&mut editor);
    editor.step();
    assert!(!preview_ran_ops(&editor), "a still preview runs nothing");
    let mut answer = editor.queue_command(virtual_controller::MoveSlider {
        slider: 0,
        position: 0.75,
    });
    // The slider moves after the frame's controls were read.
    editor.step();
    answer
        .try_recv()
        .expect("the command ran in that frame")
        .unwrap();
    editor.step();
    assert!(
        !preview_ran_ops(&editor),
        "the value is set after the preview rendered"
    );
    editor.step();
    assert!(preview_ran_ops(&editor), "the next frame renders with it");
}

/// Samples the audio input heard between two frames are what the next frame's step hears, and
/// the preview renders with them in that frame.
#[test]
fn audio_heard_shows_in_the_preview_the_frame_after_it_is_heard() {
    let mut editor = TestEditor::new();
    place(&mut editor, "audio.fs", Pos2::ZERO);
    editor.step_until("the test input heard", |editor| {
        editor.controller_devices().audio_input_name().is_some()
    });
    editor.settle();
    editor
        .controller_devices()
        .push_audio_input_samples(&[0.5, -0.5]);
    editor.step();
    assert_eq!(last_left_sample(&editor), Some(0.5));
    assert!(preview_ran_ops(&editor), "the frame renders with them");
}

/// While a file plays, the time the output played between two frames is the next frame's: its
/// step is at that time, and the preview renders it in that frame. Nothing played, the time holds.
#[test]
fn a_played_position_shows_in_the_preview_the_frame_after_it_is_played() {
    let mut editor = TestEditor::new();
    place(&mut editor, "audio.fs", Pos2::ZERO);
    hear_the_test_file(&mut editor);
    editor.settle();
    editor.step();
    let before = editor.preview_clock().current().current_time_in_nanoseconds;
    editor.step();
    let held = editor.preview_clock().current().current_time_in_nanoseconds;
    assert_eq!(held, before, "nothing played: the time holds");
    let a_tenth_of_a_second = control::STAND_IN_OUTPUT_RATE_IN_HERTZ as usize / 10;
    (editor.controller_devices().audio_playback()).advance_stand_in_output(a_tenth_of_a_second);
    editor.step();
    let after = editor.preview_clock().current().current_time_in_nanoseconds;
    assert!(
        (after - before - 100_000_000).abs() < 1_000,
        "{before} -> {after}"
    );
    assert!(preview_ran_ops(&editor), "the frame renders at that time");
}

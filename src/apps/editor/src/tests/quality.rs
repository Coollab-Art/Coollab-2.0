//! A UiNode's trade of its image for speed: its resolution scale and its bake switch, saved in the
//! document, undone, copied with it, and set from the Inspector; and a whole scene's resolution
//! scale.

use super::{nodes, place};
use crate::command::commands::{canvas, graph, history, scene};
use crate::document::{AuthoredId, QualityTrade};
use crate::test_harness::TestEditor;
use compiler::BakeSetting;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use slots::ResolutionScale;

fn quality_of(editor: &TestEditor, node: AuthoredId) -> QualityTrade {
    editor.document().node(node).unwrap().payload.quality()
}

fn scale(scale: f64) -> ResolutionScale {
    ResolutionScale::new(scale).unwrap()
}

#[test]
fn a_resolution_scale_is_set_undone_and_refused_at_zero() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    assert_eq!(quality_of(&editor, node), QualityTrade::default());
    editor
        .run_command(graph::SetResolutionScale {
            node,
            scale: scale(0.5),
        })
        .unwrap();
    assert_eq!(quality_of(&editor, node).resolution_scale, scale(0.5));
    editor.run_command(history::Undo).unwrap();
    assert!(quality_of(&editor, node).resolution_scale.is_one());
    let refused = editor.try_run_command_from_json(
        "graph.set_resolution_scale",
        serde_json::json!({ "node": node, "scale": 0 }),
    );
    assert!(refused.is_err());
}

/// What a UiNode trades is part of it: its copy trades the same.
#[test]
fn a_duplicate_keeps_its_original_s_trade() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor
        .run_command(graph::SetResolutionScale {
            node,
            scale: scale(0.25),
        })
        .unwrap();
    editor
        .run_command(graph::SetBake {
            node,
            bake: BakeSetting::Never,
        })
        .unwrap();
    let before = nodes(&editor);
    editor
        .run_command(graph::Duplicate {
            nodes: Some([node].into()),
        })
        .unwrap();
    let [copy] = nodes(&editor)
        .difference(&before)
        .copied()
        .collect::<Vec<_>>()[..]
    else {
        panic!("one copy");
    };
    assert_eq!(quality_of(&editor, copy), quality_of(&editor, node));
}

/// The switch under Advanced issues `graph.set_bake`.
#[test]
fn the_inspector_switches_a_node_s_bake() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor
        .run_command(canvas::Select {
            nodes: [node].into(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    editor.ui().get_by_label("Advanced").click();
    editor.settle();
    editor.ui().get_by_label("Always").click();
    editor.settle();
    assert_eq!(quality_of(&editor, node).bake_setting, BakeSetting::Always);
}

/// What the whole scene trades: saved in the document, compiled with it, undone, refused at 0.
#[test]
fn a_scene_s_resolution_scale_is_set_compiled_and_undone() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let scale_of = |editor: &TestEditor| {
        let graph = editor
            .document()
            .scene(scene)
            .unwrap()
            .graph_source()
            .unwrap();
        graph.resolution_scale()
    };
    editor
        .run_command(scene::SetResolutionScale {
            scene,
            scale: scale(0.5),
        })
        .unwrap();
    assert_eq!(scale_of(&editor), scale(0.5));
    assert_eq!(
        editor
            .document()
            .to_ui_graph(scene)
            .unwrap()
            .resolution_scale,
        scale(0.5)
    );
    editor.run_command(history::Undo).unwrap();
    assert!(scale_of(&editor).is_one());
    let refused = editor.try_run_command_from_json(
        "scene.set_resolution_scale",
        serde_json::json!({ "scene": scene, "scale": 0 }),
    );
    assert!(refused.is_err());
}

/// A UiNode's render in the Inspector - a Keyframes' plot - is what the scene computes of it: at
/// the scene's resolution scale, so setting it compiles the render again, beside the preview.
#[test]
fn an_inspector_render_takes_its_scene_s_resolution_scale() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let node = place(&mut editor, "Bricks/Keyframed.clbbrick", Pos2::ZERO);
    editor
        .run_command(canvas::Select {
            nodes: [node].into(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(editor.widget_renders_shown(), 1);
    let alone = |editor: &TestEditor| {
        let graph = editor.document().ui_graph_of_node_alone(scene, node);
        graph.unwrap().resolution_scale
    };
    assert!(alone(&editor).is_one());
    let compiles = editor.compiles_ended();
    editor
        .run_command(scene::SetResolutionScale {
            scene,
            scale: scale(0.5),
        })
        .unwrap();
    editor.settle();
    assert_eq!(alone(&editor), scale(0.5));
    assert_eq!(
        editor.compiles_ended(),
        compiles + 2,
        "the preview and the render"
    );
    assert!(editor.take_error().is_none());
}

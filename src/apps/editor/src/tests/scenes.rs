//! Several scenes in one project: each keeps its own UiNodes, and undo knows
//! which one it changed.

use super::{connect, place, undo, wires};
use crate::command::commands::scene;
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::{AuthoredSceneSpec, SceneId};
use crate::test_harness::TestEditor;
use egui::Pos2;

fn add_scene(editor: &mut TestEditor) -> SceneId {
    let completion = editor
        .run_command(scene::Add {
            spec: AuthoredSceneSpec::Graph,
        })
        .unwrap();
    let CommandCompletion::Done(CommandOutput::Json(json)) = completion else {
        panic!("expected the scene's id, got {completion:?}");
    };
    serde_json::from_value(json["scene"].clone()).unwrap()
}

fn node_count(editor: &TestEditor, scene: SceneId) -> usize {
    editor
        .document()
        .scene_graph(scene)
        .unwrap()
        .nodes()
        .count()
}

#[test]
fn a_new_project_has_one_scene() {
    let editor = TestEditor::new();
    assert_eq!(editor.document().authored_scene_count(), 1);
}

#[test]
fn each_scene_keeps_its_nodes_across_a_restart() {
    let mut editor = TestEditor::new();
    let first = editor.shown_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let second = add_scene(&mut editor);
    assert_eq!(editor.shown_scene(), second, "a new scene is shown");
    place(&mut editor, "generator.fs", Pos2::ZERO);
    place(&mut editor, "post.fs", Pos2::ZERO);
    editor
        .run_command(scene::Rename {
            scene: second,
            name: "Intro".to_owned(),
        })
        .unwrap();
    editor.settle();

    let editor = editor.restart();
    assert_eq!(node_count(&editor, first), 1);
    assert_eq!(node_count(&editor, second), 2);
    assert_eq!(editor.document().scene(second).unwrap().name(), "Intro");
}

/// Deleting a scene takes everything in it, and undo brings all of it back.
#[test]
fn undoing_the_deletion_of_a_scene_brings_back_its_nodes_and_wires() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor);
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    connect(&mut editor, generator, post, "input_image");
    let wired = wires(&editor);

    editor.run_command(scene::Delete { scene }).unwrap();
    assert!(editor.document().scene(scene).is_none());
    assert!(!editor.document().contains(generator));

    undo(&mut editor);
    assert_eq!(node_count(&editor, scene), 2);
    assert_eq!(wires(&editor), wired);
}

#[test]
fn the_last_scene_cannot_be_deleted() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let completion = editor.run_command(scene::Delete { scene }).unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
}

/// Undo shows the scene it changed, so the user sees what it did.
#[test]
fn undo_shows_the_scene_it_changed() {
    let mut editor = TestEditor::new();
    let first = editor.shown_scene();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let second = add_scene(&mut editor);
    // A client moving a UiNode of a scene the user is not looking at.
    editor
        .run_command(crate::command::commands::graph::MoveNodesBy {
            nodes: [node].into(),
            delta: egui::Vec2::new(10.0, 0.0),
        })
        .unwrap();
    assert_eq!(editor.shown_scene(), second);

    undo(&mut editor);
    assert_eq!(editor.shown_scene(), first);
}

/// Exported, then added to another project - twice, independently - the
/// scene comes back whole, running copies the new project shares.
#[test]
fn an_exported_scene_is_imported_into_another_project() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    connect(&mut editor, generator, post, "input_image");
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("my.coollab-scene");
    editor
        .run_command(scene::Export {
            scene,
            path: path.clone(),
        })
        .unwrap();

    editor
        .run_command(crate::command::commands::project::New)
        .unwrap();
    for _ in 0..2 {
        editor
            .run_command(scene::Import { path: path.clone() })
            .unwrap();
        editor.settle();
    }
    let imported: Vec<SceneId> = editor
        .document()
        .authored_scenes()
        .map(|(id, _, _)| id)
        .filter(|id| node_count(&editor, *id) == 2)
        .collect();
    assert_eq!(imported.len(), 2);
    assert_eq!(wires(&editor).len(), 2);
    assert_eq!(editor.document().isfs().count(), 2);
}

/// A scene file holds the files its scene uses: imported into a project on
/// another machine - the original project gone - its image still shows.
#[test]
fn an_exported_scene_carries_its_files() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let picked = tempfile::tempdir().unwrap();
    let image = picked.path().join("red.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&image)
        .unwrap();
    editor
        .run_command(crate::command::commands::project::Import {
            paths: vec![image],
            large_files: None,
            place_at: Some(crate::project::PlaceAt {
                scene,
                at: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("my.coollab-scene");
    editor
        .run_command(scene::Export {
            scene,
            path: path.clone(),
        })
        .unwrap();
    let old_project = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .folder()
        .to_owned();
    drop(picked);

    editor
        .run_command(crate::command::commands::project::New)
        .unwrap();
    std::fs::remove_dir_all(old_project).unwrap();
    editor.run_command(scene::Import { path }).unwrap();
    editor.settle();
    let node = editor.document().nodes().next().unwrap().0;
    assert_eq!(
        super::library_copies::render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

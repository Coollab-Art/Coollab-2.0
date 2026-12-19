//! Several scenes in one project: each keeps its own UiNodes, and undo knows
//! which one it changed.

use super::{connect, place, undo, wires};
use crate::command::CommandCompletion;
use crate::command::commands::{nodes_menu, project, scene};
use crate::document::SceneId;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use scene_format::EntryMetadata;
use std::collections::BTreeSet;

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
    assert_eq!(editor.document().graph_scenes().count(), 1);
}

#[test]
fn each_scene_keeps_its_nodes_across_a_restart() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let first = editor.shown_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let second = editor.add_blank_graph_scene();
    assert_eq!(editor.shown_scene(), second, "a new scene is shown");
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    // Wired, the post's image input places no default Checkerboard.
    connect(&mut editor, generator, post, "input_image");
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
    let scene = editor.add_blank_graph_scene();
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

/// Deleting a scene says so, with an Undo that brings it back - and only it:
/// once something else was done, that Undo undoes nothing (report
/// `2026-12-09-94486b81`).
#[test]
fn the_notice_of_a_deleted_scene_undoes_its_deletion_only() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.run_command(scene::Delete { scene }).unwrap();
    editor.settle();
    editor.ui().get_by_label("Undo").click();
    editor.settle();
    assert_eq!(node_count(&editor, scene), 1);

    editor.run_command(scene::Delete { scene }).unwrap();
    editor.settle();
    let other = editor.shown_scene();
    let placed_before = node_count(&editor, other);
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.ui().get_by_label("Undo").click();
    editor.settle();
    assert!(editor.document().scene(scene).is_none());
    assert_eq!(node_count(&editor, other), placed_before + 1);
}

/// Undone another way, then followed by another edit, the deletion is no
/// longer the last entry, though the history is as deep again: the
/// notice's Undo leaves the edit alone.
#[test]
fn the_notice_of_a_deletion_undone_since_undoes_nothing() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    editor.run_command(scene::Delete { scene }).unwrap();
    editor.settle();
    undo(&mut editor);
    let other = editor.shown_scene();
    let placed_before = node_count(&editor, other);
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.ui().get_by_label("Undo").click();
    editor.settle();
    assert!(editor.document().scene(scene).is_some());
    assert_eq!(node_count(&editor, other), placed_before + 1);
}

/// The last scene is deleted like any other: the project then holds none, where nothing can be
/// placed, and gets none back when opened again; undo brings it back.
#[test]
fn the_last_scene_is_deleted_and_reopening_adds_none() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    editor.run_command(scene::Delete { scene }).unwrap();
    editor.settle();
    assert_eq!(editor.document().authored_scenes().count(), 0);
    let open_menu = nodes_menu::Open::default();
    let completion = editor.try_run_command(open_menu).unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));

    undo(&mut editor);
    assert!(editor.document().scene(scene).is_some());
    editor.run_command(scene::Delete { scene }).unwrap();
    editor.settle();
    let editor = editor.restart();
    assert_eq!(editor.document().authored_scenes().count(), 0);
}

/// Undo shows the scene it changed, so the user sees what it did.
#[test]
fn undo_shows_the_scene_it_changed() {
    let mut editor = TestEditor::new();
    let first = editor.shown_scene();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let second = editor.add_blank_graph_scene();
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
    editor.add_blank_graph_scene();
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

    editor.run_command(project::New).unwrap();
    for _ in 0..2 {
        editor
            .run_command(scene::Import { path: path.clone() })
            .unwrap();
        editor.settle();
    }
    let imported: Vec<SceneId> = editor
        .document()
        .graph_scenes()
        .map(|(id, _, _)| id)
        .filter(|id| node_count(&editor, *id) == 2)
        .collect();
    assert_eq!(imported.len(), 2);
    assert_eq!(wires(&editor).len(), 2);
    assert_eq!(editor.document().isfs().count(), 2);
}

/// The copies an exported scene places keep their metadata in the project it
/// is imported into, whatever its library says.
#[test]
fn an_exported_scene_keeps_the_metadata_of_its_copies() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let sidecar = EntryMetadata {
        categories: BTreeSet::from(["Mine".to_owned()]),
        ..EntryMetadata::default()
    };
    super::set_sidecar(&mut editor, "generator.fs", sidecar);
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("my.coollab-scene");
    editor
        .run_command(scene::Export {
            scene,
            path: path.clone(),
        })
        .unwrap();

    editor = editor.restart();
    editor.run_command(project::New).unwrap();
    editor.run_command(scene::Import { path }).unwrap();
    editor.settle();
    let (_, copy) = editor.document().isfs().next().unwrap();
    assert!(copy.metadata().categories.iter().eq(["Mine"]));
}

/// A scene file holds the files its scene uses: imported into a project on
/// another machine - the original project gone - its image still shows.
#[test]
fn an_exported_scene_carries_its_files() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let picked = tempfile::tempdir().unwrap();
    let image = picked.path().join("red.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&image)
        .unwrap();
    editor
        .run_command(project::Import {
            paths: vec![image],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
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

    editor.run_command(project::New).unwrap();
    std::fs::remove_dir_all(old_project).unwrap();
    editor.add_blank_graph_scene();
    editor.run_command(scene::Import { path }).unwrap();
    editor.settle();
    let node = editor.shown_graph().nodes().next().unwrap().0;
    assert_eq!(
        super::library_copies::render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

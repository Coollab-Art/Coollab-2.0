//! The user's files brought into a project: an image becomes an image scene,
//! an ISF an ISF scene, a folder brings its files under tags named after its
//! folders, and a big file is moved, copied or linked as the user says.

use super::{shown_scene, undo};
use crate::command::commands::{project, user_settings};
use crate::document::{ASSETS_FOLDER, AssetFile, AuthoredNode};
use crate::project::LargeFiles;
use crate::test_harness::TestEditor;
use egui::Pos2;
use std::path::{Path, PathBuf};

fn red_png(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(path)
        .unwrap();
}

fn import(editor: &mut TestEditor, paths: Vec<PathBuf>, large_files: Option<LargeFiles>) {
    editor
        .run_command(project::Import {
            paths,
            large_files,
            place_at: None,
        })
        .unwrap();
    editor.settle();
}

fn project_folder(editor: &TestEditor) -> PathBuf {
    editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .folder()
        .to_owned()
}

/// A folder's images come in as scenes filed under its folders, copied into
/// the project; undo takes the scenes back and leaves the files.
#[test]
fn a_folder_comes_in_under_tags() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("Clips").join("Day 1").join("sunset.png"));
    std::fs::write(
        picked.path().join("Clips").join("notes.txt"),
        "not an image",
    )
    .unwrap();

    import(&mut editor, vec![picked.path().join("Clips")], None);
    let images: Vec<_> = editor.document().images().map(|(id, _)| id).collect();
    assert_eq!(images.len(), 1);
    let tags = editor.document().tags(images[0]).unwrap();
    assert!(tags.contains("Clips/Day 1"));
    let stored = std::fs::read_dir(project_folder(&editor).join(ASSETS_FOLDER))
        .unwrap()
        .count();
    assert_eq!(stored, 1);

    undo(&mut editor);
    assert_eq!(editor.document().images().count(), 0);
    let stored = std::fs::read_dir(project_folder(&editor).join(ASSETS_FOLDER))
        .unwrap()
        .count();
    assert_eq!(stored, 1);
}

/// Above the user's limit, the import asks first; the answer resumes it, and
/// "leave in place" links the file instead of copying it.
#[test]
fn a_big_file_waits_for_the_users_answer() {
    let mut editor = TestEditor::new();
    editor
        .run_command(user_settings::Set {
            id: "import_ask_above_in_megabytes".to_owned(),
            value: serde_json::json!(0),
        })
        .unwrap();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("big.png");
    red_png(&path);

    import(&mut editor, vec![path.clone()], None);
    assert!(editor.large_import().is_some());
    assert_eq!(editor.document().images().count(), 0);

    import(&mut editor, vec![path], Some(LargeFiles::Link));
    let (_, image) = editor.document().images().next().unwrap();
    let asset = editor.document().assets()[&image.asset].clone();
    assert!(matches!(asset.file, AssetFile::Linked { .. }));
}

/// An ISF comes in as a scene of the project, with the image it imports.
#[test]
fn an_isf_comes_in_with_its_image() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("noise.png"));
    std::fs::write(
        picked.path().join("textured.fs"),
        r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#,
    )
    .unwrap();

    import(&mut editor, vec![picked.path().join("textured.fs")], None);
    let (_, isf) = editor.document().isfs().next().unwrap();
    assert!(isf.origin.entry().is_none());
    assert_eq!(isf.imported.len(), 1);
}

/// Dropped on the canvas, each file's scene gets a node where it was dropped.
#[test]
fn a_dropped_file_is_placed_where_it_lands() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("sunset.png");
    red_png(&path);
    let scene = shown_scene(&editor);

    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: Some(crate::project::PlaceAt {
                scene,
                at: Pos2::new(100.0, 50.0),
            }),
        })
        .unwrap();
    editor.settle();
    let (image, _) = editor.document().images().next().unwrap();
    let placed = editor
        .document()
        .nodes()
        .find(|(_, node)| {
            matches!(node.payload.authored(), AuthoredNode::Scene(node) if node.scene == image)
        })
        .unwrap();
    assert_eq!(placed.1.pos, Pos2::new(100.0, 50.0));
}

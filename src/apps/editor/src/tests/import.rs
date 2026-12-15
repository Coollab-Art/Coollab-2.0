//! The user's files brought into a project: an image becomes an image scene, a video a
//! video scene, an ISF an ISF scene, a folder brings its files under folders of the
//! project named after its own, and a big file is moved, copied or linked as
//! the user says.

use super::library_copies::render;
use super::undo;
use crate::command::commands::{project, scene, user_settings};
use crate::document::test_support::input;
use crate::document::{ASSETS_FOLDER, AssetFile, AudioSource, AuthoredId, SceneId, UiNodeKind};
use crate::errors::StatusKey;
use crate::placeable::{DanglingWire, PlaceAt};
use crate::project::ImportMode;
use crate::test_harness::TestEditor;
use egui::Pos2;
use media::test_audio_file;
use std::path::{Path, PathBuf};

fn red_png(path: &Path) {
    solid_png(path, [255, 0, 0, 255]);
}

fn import(editor: &mut TestEditor, paths: Vec<PathBuf>, large_files: Option<ImportMode>) {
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
fn a_folder_comes_in_under_its_folder() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("Clips").join("Day 1").join("sunset.png"));
    std::fs::write(
        picked.path().join("Clips").join("notes.txt"),
        "not an image",
    )
    .unwrap();

    import(&mut editor, vec![picked.path().join("Clips")], None);
    assert!(editor.take_error().is_some(), "the text file was left out");
    let images: Vec<_> = editor.document().images().map(|(id, _)| id).collect();
    assert_eq!(images.len(), 1);
    let folder = editor.document().scene(images[0]).unwrap().folder();
    assert_eq!(folder, Some("Clips/Day 1"));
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

/// A folder's files that do not come in are each said, with why: a format we
/// don't read, a second song. What a cloud drive added is not one of them.
#[test]
fn a_folder_says_which_of_its_files_it_left_out() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("sunset.png"));
    for song in ["first.wav", "second.wav"] {
        std::fs::copy(test_audio_file(), picked.path().join(song)).unwrap();
    }
    for other in ["notes.txt", "desktop.ini"] {
        std::fs::write(picked.path().join(other), "").unwrap();
    }

    import(&mut editor, vec![picked.path().to_owned()], None);
    assert_eq!(editor.document().images().count(), 1);
    assert!(matches!(
        editor.document().audio_source(),
        AudioSource::File { .. }
    ));
    let warning = editor.take_error().unwrap();
    assert_eq!(warning.children().len(), 2, "{warning}");
    let said = warning.to_string();
    assert!(
        said.contains("notes.txt") && said.contains(".wav"),
        "{said}"
    );
    assert!(!said.contains("desktop.ini"), "{said}");
    assert!(editor.take_error().is_none());
}

/// What a file of a format we read reads beside it - an ISF's vertex shader,
/// a sidecar - comes in with it, and is not said to be left out.
#[test]
fn what_an_imported_file_reads_beside_it_is_not_left_out() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    std::fs::write(
        picked.path().join("plain.fs"),
        r#"/*{ "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#,
    )
    .unwrap();
    std::fs::write(
        picked.path().join("plain.vs"),
        "void main() { isf_vertShaderInit(); }",
    )
    .unwrap();
    std::fs::write(picked.path().join("plain.fs.clbmeta"), "{}").unwrap();

    import(&mut editor, vec![picked.path().to_owned()], None);
    assert_eq!(editor.document().isfs().count(), 1);
    assert!(editor.take_error().is_none());
}

/// A file that fails to come in while others do is a warning, not dropped.
#[test]
fn a_file_failing_beside_others_is_a_warning() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("sunset.png"));
    std::fs::write(
        picked.path().join("module.wgsl"),
        "fn one() -> f32 { return 1.0; }",
    )
    .unwrap();

    import(&mut editor, vec![picked.path().to_owned()], None);
    assert_eq!(editor.document().images().count(), 1);
    let warning = editor.take_error().unwrap();
    assert!(warning.to_string().contains("module.wgsl"), "{warning}");
}

/// A file we don't read, imported alone, fails the import.
#[test]
fn importing_only_files_left_out_fails() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let notes = picked.path().join("notes.txt");
    std::fs::write(&notes, "").unwrap();

    let result = editor.run_command(project::Import {
        paths: vec![notes],
        large_files: None,
        place_at: None,
    });
    assert!(result.is_err());
}

/// The same bytes imported twice are one file of the project, under two
/// scenes.
#[test]
fn identical_images_share_one_file() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("a.png"));
    red_png(&picked.path().join("b.png"));

    import(&mut editor, vec![picked.path().to_owned()], None);
    assert_eq!(editor.document().images().count(), 2);
    assert_eq!(editor.document().assets().len(), 1);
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

    import(&mut editor, vec![path], Some(ImportMode::Link));
    let (_, image) = editor.document().images().next().unwrap();
    let asset = editor.document().assets()[&image.assets()[0]].clone();
    assert!(matches!(asset.file, AssetFile::Linked { .. }));
}

/// A linked file changing on disk shows with no recompile: the runtime reads
/// it again, keyed by its version (`Runtime::files_changed`).
#[test]
fn a_changed_linked_file_shows_without_a_recompile() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    editor
        .run_command(user_settings::Set {
            id: "import_ask_above_in_megabytes".to_owned(),
            value: serde_json::json!(0),
        })
        .unwrap();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("painting.png");
    red_png(&path);
    let scene = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: Some(ImportMode::Link),
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = editor.shown_graph().nodes().next().unwrap().0;
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
    let compiles = editor.compiles_ended();

    solid_png(&path, [0, 0, 255, 255]);
    editor.step_until("the new pixels show", |editor| {
        render(editor, node)[(2, 2)] == image::Rgba([0, 0, 255, 255])
    });
    assert_eq!(editor.compiles_ended(), compiles);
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
    let (_, scene) = editor.document().isfs().next().unwrap();
    assert!(scene.is_listed_in_project());
    assert_eq!(scene.assets().len(), 1);
}

/// An imported ISF keeps what its header and its sidecar say of it.
#[test]
fn an_imported_isf_carries_what_its_header_and_its_sidecar_say() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    std::fs::write(
        picked.path().join("soft.fs"),
        r#"/*{ "CATEGORIES": ["Blur"], "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#,
    )
    .unwrap();
    std::fs::write(
        picked.path().join("soft.fs.clbmeta"),
        "{ keywords: ['smooth'] }",
    )
    .unwrap();

    import(&mut editor, vec![picked.path().join("soft.fs")], None);
    let (_, scene) = editor.document().isfs().next().unwrap();
    assert!(scene.metadata().categories.iter().eq(["Blur"]));
    assert!(scene.metadata().keywords.iter().eq(["smooth"]));
}

/// An imported ISF's image input read as a function places the Checkerboard unwired, copied into
/// the project with it: the import's task reads it, from the ISF's GLSL.
#[test]
fn an_imported_isf_copies_the_default_function_of_its_image_input() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    std::fs::write(
        picked.path().join("tint.fs"),
        r#"/*{ "INPUTS": [{ "NAME": "inputImage", "TYPE": "image" }] }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord) * 0.5; }"#,
    )
    .unwrap();

    import(&mut editor, vec![picked.path().join("tint.fs")], None);
    let (_, scene) = editor.document().isfs().next().unwrap();
    let defaults = scene.dependencies().owned_entry_copies.keys();
    let defaults: Vec<String> = defaults.map(ToString::to_string).collect();
    assert_eq!(defaults, ["coollab::Checkerboard"]);
}

/// Dropped on the canvas, each file's scene gets a UiNode where it was dropped.
#[test]
fn a_dropped_file_is_placed_where_it_lands() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("sunset.png");
    red_png(&path);
    let scene = editor.shown_scene();

    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::new(100.0, 50.0),
            }),
        })
        .unwrap();
    editor.settle();
    let (image, _) = editor.document().images().next().unwrap();
    let placed = editor
        .shown_graph()
        .nodes()
        .find(|(_, node)| {
            matches!(node.payload.kind(), UiNodeKind::Scene(node) if node.scene == image)
        })
        .unwrap();
    assert_eq!(placed.1.pos, Pos2::new(100.0, 50.0));
}

/// Imported from the nodes menu opened on a wire dragged out of a colour
/// input, an image lands on its loose end, feeding that input - an EXR's
/// radiance too, tonemapped on the wire.
#[test]
fn an_image_imported_for_a_dangling_wire_feeds_its_input() {
    let picked = tempfile::tempdir().unwrap();
    let png = picked.path().join("sunset.png");
    red_png(&png);
    let exr = picked.path().join("sky.exr");
    image::Rgba32FImage::from_pixel(2, 2, image::Rgba([4.0, 2.0, 1.0, 1.0]))
        .save(&exr)
        .unwrap();
    for path in [png, exr] {
        let mut editor = TestEditor::new();
        editor.add_blank_graph_scene();
        let post = super::place(&mut editor, "post.fs", Pos2::ZERO);
        let to = input(post, "input_image");
        editor
            .run_command(project::Import {
                paths: vec![path.clone()],
                large_files: None,
                place_at: Some(PlaceAt::CompletingWire {
                    dangling: DanglingWire::ToInput(to),
                    top_left: Pos2::new(-200.0, 0.0),
                }),
            })
            .unwrap();
        editor.settle();
        let fed_from = editor.shown_graph().sources_of(to).next();
        assert!(
            fed_from.is_some_and(|from| from.node != post),
            "{} feeds the input",
            path.display()
        );
    }
}

/// A video comes in as a scene of the project, which a UiNode places and the
/// preview renders: an export awaits its frame.
#[test]
fn an_imported_video_renders_its_frame() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("counter.webm");
    std::fs::copy(test_video("counter.webm"), &path).unwrap();
    let node = import_and_place(&mut editor, &path);
    let frame = render(&mut editor, node);
    assert!(frame.pixels().any(|pixel| pixel[3] > 0), "the frame shows");
}

/// Above the user's limit, any file of a format reading no other - a video, a
/// table, as an image - is linked rather than copied; an ISF, reading the
/// files beside it, is copied whatever its size.
#[test]
fn a_big_file_reading_no_other_is_linked() {
    let mut editor = TestEditor::new();
    editor
        .run_command(user_settings::Set {
            id: "import_ask_above_in_megabytes".to_owned(),
            value: serde_json::json!(0),
        })
        .unwrap();
    let picked = tempfile::tempdir().unwrap();
    let video = picked.path().join("counter.webm");
    std::fs::copy(test_video("counter.webm"), &video).unwrap();
    let table = picked.path().join("words.csv");
    std::fs::write(&table, "word\nhello\n").unwrap();
    let isf = picked.path().join("plain.fs");
    std::fs::write(
        &isf,
        r#"/*{ "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#,
    )
    .unwrap();
    let brick = picked.path().join("Disk.clbbrick");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Library/Shapes/Disk.clbbrick"),
        &brick,
    )
    .unwrap();

    import(
        &mut editor,
        vec![video, table, isf, brick],
        Some(ImportMode::Link),
    );
    let linked = (editor.document().assets().values())
        .filter(|asset| matches!(asset.file, AssetFile::Linked { .. }))
        .count();
    assert_eq!(linked, 2);
    assert_eq!(editor.document().isfs().count(), 1);
    // A Brick's text is copied in: it reads no file, but is no file kept as is.
    assert_eq!(editor.document().copies_and_tables().count(), 4);
}

/// The test clip `name`, of the `tests` app.
fn test_video(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/test-videos")
        .join(name)
}

#[test]
fn an_imported_file_is_named_without_its_extension() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("sunset.png");
    red_png(&path);
    import(&mut editor, vec![path], None);
    let (_, image) = editor.document().images().next().unwrap();
    assert_eq!(image.name(), "sunset");
}

fn solid_png(path: &Path, rgba: [u8; 4]) {
    utils::create_parent_folder(path).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba))
        .save(path)
        .unwrap();
}

/// Imports the image at `path` and places it, answering its UiNode.
fn import_and_place(editor: &mut TestEditor, path: &Path) -> AuthoredId {
    let scene = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.to_owned()],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    editor.shown_graph().nodes().next().unwrap().0
}

/// A scene imported from a file of the user's takes each new version of the file at once, off
/// the undo history: undo takes back what the user did before it.
#[test]
fn a_scene_from_a_file_takes_its_changes_by_itself() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("painting.png");
    red_png(&path);
    let node = import_and_place(&mut editor, &path);
    let (scene, image) = editor.document().images().next().unwrap();
    let asset = image.assets()[0];
    let renamed = "Painted".to_owned();
    editor
        .run_command(scene::Rename {
            scene,
            name: renamed.clone(),
        })
        .unwrap();

    solid_png(&path, [0, 255, 0, 255]);
    let before = editor.document().assets()[&asset].revision;
    editor.step_until("the new version is taken", |editor| {
        editor.document().assets()[&asset].revision > before
    });
    editor.settle();
    assert!(!editor.origins().updates.contains_key(&scene));
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([0, 255, 0, 255])
    );

    undo(&mut editor);
    assert_ne!(editor.document().scene(scene).unwrap().name(), renamed);
    assert!(editor.document().assets()[&asset].revision > before);
}

/// An ISF's image found again somewhere else is what the ISF reads from then
/// on, though the ISF itself did not change.
#[test]
fn a_relinked_image_of_an_isf_is_read_anew() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("noise.png"));
    let isf = picked.path().join("textured.fs");
    std::fs::write(
        &isf,
        r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#,
    )
    .unwrap();
    let node = import_and_place(&mut editor, &isf);
    editor.settle();
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );

    let (_, textured) = editor.document().isfs().next().unwrap();
    let asset = textured.assets()[0];
    let elsewhere = tempfile::tempdir().unwrap();
    let found = elsewhere.path().join("noise.png");
    solid_png(&found, [0, 0, 255, 255]);
    editor
        .run_command(crate::command::commands::asset::Relink { asset, path: found })
        .unwrap();
    editor.settle();
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([0, 0, 255, 255])
    );
}

/// A file gone from the project and from where it came from is a status on
/// the UiNodes using it.
#[test]
fn a_missing_file_is_reported_once_on_its_nodes() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("painting.png");
    red_png(&path);
    let node = import_and_place(&mut editor, &path);
    editor
        .run_command(crate::command::commands::graph::Duplicate {
            nodes: Some([node].into()),
        })
        .unwrap();
    std::fs::remove_dir_all(project_folder(&editor).join(ASSETS_FOLDER)).unwrap();
    std::fs::remove_file(&path).unwrap();

    editor.step_until("the file is missed", |editor| {
        !editor.origins().missing.is_empty()
    });
    editor.settle();
    let error = editor
        .take_error()
        .expect("the nodes say their file is missing");
    assert_eq!(error.kind(), utils::ErrorKind::User);
    // A render that ran since may report the image it could not load too:
    // what is asserted is one status for the file.
    while editor.take_error().is_some() {}
    let missing: Vec<_> = editor
        .errors
        .statuses()
        .filter(|(key, _)| matches!(key, StatusKey::MissingFile(_)))
        .map(|(_, report)| report.nodes().len())
        .collect();
    assert_eq!(missing, [2]);
}

const WHITE: &str = r#"/*{ "INPUTS": [] }*/ void main() { gl_FragColor = vec4(1.0); }"#;

/// A UiNode of `WHITE`, imported from a file in `folder` that then holds
/// `unreadable`, once that is its origin's status: the file, the UiNode and
/// its scene.
fn place_then_break_origin(
    editor: &mut TestEditor,
    folder: &Path,
    unreadable: &str,
) -> (PathBuf, AuthoredId, SceneId) {
    let path = folder.join("white.fs");
    std::fs::write(&path, WHITE).unwrap();
    let node = import_and_place(editor, &path);
    let (scene, _) = editor.document().isfs().next().unwrap();
    std::fs::write(&path, unreadable).unwrap();
    editor.step_until("the file is read", |editor| {
        editor
            .errors
            .status(&StatusKey::Origin(path.clone()))
            .is_some()
    });
    (path, node, scene)
}

/// The file a scene came from that cannot be read says so on its UiNodes,
/// rather than offer no update without a word, until it reads again.
#[test]
fn an_origin_that_cannot_be_read_is_a_status_until_it_reads_again() {
    const IMPORTS_NOTHING_THERE: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "gone": { "PATH": "gone.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(gone, vec2(0.5)); }"#;
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let (path, node, _) =
        place_then_break_origin(&mut editor, picked.path(), IMPORTS_NOTHING_THERE);
    let status = editor
        .errors
        .status(&StatusKey::Origin(path.clone()))
        .unwrap();
    assert_eq!(status.nodes(), [node]);
    assert!(editor.take_error().is_some(), "the status was surfaced");

    // On the UiNodes running the scene now.
    editor
        .run_command(crate::command::commands::graph::Duplicate {
            nodes: Some([node].into()),
        })
        .unwrap();
    editor.settle();
    let status = editor
        .errors
        .status(&StatusKey::Origin(path.clone()))
        .unwrap();
    assert_eq!(status.nodes().len(), 2);

    std::fs::write(&path, format!("{WHITE}\n")).unwrap();
    editor.step_until("the file reads again", |editor| {
        editor
            .errors
            .status(&StatusKey::Origin(path.clone()))
            .is_none()
    });
}

/// A scene removed takes the status of its unreadable origin with it.
#[test]
fn an_unreadable_origin_says_nothing_once_its_scene_is_removed() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let (path, node, scene) = place_then_break_origin(&mut editor, picked.path(), "not an ISF");
    assert!(editor.take_error().is_some(), "the status was surfaced");

    editor
        .run_command(crate::command::commands::graph::Delete {
            nodes: vec![node],
            wires: vec![],
            reconnections: vec![],
        })
        .unwrap();
    editor
        .run_command(crate::command::commands::project::CleanUp {
            scenes: vec![scene],
            assets: vec![],
        })
        .unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Origin(path)).is_none());
}

/// Locating one missing file brings back the others found next to it, as
/// when a folder of clips moved.
#[test]
fn relinking_one_file_finds_its_neighbours() {
    let mut editor = TestEditor::new();
    let before = tempfile::tempdir().unwrap();
    // Two images, not the same bytes twice, which would share one file.
    solid_png(&before.path().join("Clips").join("a.png"), [255, 0, 0, 255]);
    solid_png(&before.path().join("Clips").join("b.png"), [0, 0, 255, 255]);
    import(&mut editor, vec![before.path().join("Clips")], None);
    std::fs::remove_dir_all(project_folder(&editor).join(ASSETS_FOLDER)).unwrap();
    let after = tempfile::tempdir().unwrap();
    for name in ["a.png", "b.png"] {
        std::fs::rename(
            before.path().join("Clips").join(name),
            after.path().join(name),
        )
        .unwrap();
    }
    editor.step_until("both files are missed", |editor| {
        editor.origins().missing.len() == 2
    });
    while editor.take_error().is_some() {}

    let asset = *editor.origins().missing.iter().next().unwrap();
    let name = editor.document().assets()[&asset]
        .copy_from
        .clone()
        .unwrap();
    editor
        .run_command(crate::command::commands::asset::Relink {
            asset,
            path: after.path().join(name.file_name().unwrap()),
        })
        .unwrap();
    editor.settle();
    editor.step_until("no file is missed", |editor| {
        editor.origins().missing.is_empty()
    });
    for asset in editor.document().assets().values() {
        assert!(asset.copy_from.as_ref().unwrap().starts_with(after.path()));
    }
    while editor.take_error().is_some() {}
}

/// Cleanup offers what nothing uses: an image imported and never placed, a
/// library scene whose last UiNode was deleted, with the default function its
/// unwired input placed (the post's Checkerboard) - and nothing in use.
#[test]
fn cleanup_offers_what_nothing_uses() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    red_png(&picked.path().join("unused.png"));
    import(&mut editor, vec![picked.path().join("unused.png")], None);
    let used = super::place(&mut editor, "generator.fs", Pos2::ZERO);
    let deleted = super::place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    editor
        .run_command(crate::command::commands::graph::Delete {
            nodes: vec![deleted],
            wires: vec![],
            reconnections: vec![],
        })
        .unwrap();

    let unused = editor.document().unused();
    assert_eq!(unused.imported.len(), 1);
    assert_eq!(unused.library.len(), 2);
    assert_eq!(unused.assets.len(), 1);

    editor
        .run_command(project::CleanUp {
            scenes: unused.library.clone(),
            assets: vec![],
        })
        .unwrap();
    assert_eq!(editor.document().isfs().count(), 1);
    assert!(editor.document().node(used).is_some());
}

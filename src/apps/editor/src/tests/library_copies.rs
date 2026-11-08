//! A project runs its own copies of the library's nodes: it keeps working
//! whatever happens to the library, and takes a newer version only when the
//! user accepts it.

use super::{place, reload_node_file, switcher_with_cards, undo};
use crate::command::commands::{canvas, render, scene};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::NodeId;
use crate::document::test_support::{POST_PROCESS_REORDERED, def_id};
use crate::scene_library::NodeFileChange;
use crate::test_harness::TestEditor;
use coollab_scenes::SceneInLibrary;
use egui::Pos2;

fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .input_pins()
        .iter()
        .map(|pin| pin.name().to_owned())
        .collect()
}

/// Shows `node` in the preview, which compiles it.
fn preview(editor: &mut TestEditor, node: NodeId) {
    editor
        .run_command(canvas::Select {
            nodes: [node].into(),
        })
        .unwrap();
    editor.settle();
}

#[test]
fn placing_one_node_twice_makes_one_copy() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().isfs().count(), 1);
}

/// Its library file deleted, a node keeps compiling, and so after a restart.
#[test]
fn a_node_outlives_its_library_file() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor
        .scene_library_mut()
        .remove_entry(&def_id("float_then_image.fs"));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());

    let mut editor = editor.restart();
    editor
        .scene_library_mut()
        .remove_entry(&def_id("float_then_image.fs"));
    assert!(input_names(&editor, node).contains(&"amount".to_owned()));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());
}

/// Editing the library file changes nothing until the update is accepted,
/// which undo takes back.
#[test]
fn a_library_change_applies_only_once_accepted() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let before = input_names(&editor, node);

    reload_node_file(&mut editor, "float_then_image.fs", POST_PROCESS_REORDERED);
    assert_eq!(input_names(&editor, node), before);

    editor.run_command(scene::UpdateAllFromOrigin).unwrap();
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
    assert!(matches!(
        editor.run_command(scene::UpdateAllFromOrigin).unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    undo(&mut editor);
    assert_eq!(input_names(&editor, node), before);
}

#[test]
fn a_switchers_cards_outlive_their_library_files() {
    let mut editor = TestEditor::new();
    let switcher = switcher_with_cards(&mut editor, 2);
    editor.settle();

    let mut editor = editor.restart();
    editor
        .scene_library_mut()
        .remove_entry(&def_id("generator.fs"));
    preview(&mut editor, switcher);
    assert!(editor.take_error().is_none());
}

/// The 4x4 render of what `node` shows: what the preview would.
pub(super) fn render(editor: &mut TestEditor, node: NodeId) -> image::RgbaImage {
    preview(editor, node);
    let CommandCompletion::Done(CommandOutput::Image(png)) = editor
        .run_command(render::Image {
            size: render::RequestedSize {
                width: 4,
                height: 4,
            },
        })
        .unwrap()
    else {
        panic!("a render answers an image");
    };
    image::load_from_memory(&png).unwrap().to_rgba8()
}

/// Writes a red image at `name` in a library at `root`.
fn red_image(root: &std::path::Path, name: &str) {
    let id = def_id(name);
    let folder = root.join(&id.tab).join(&id.category);
    std::fs::create_dir_all(&folder).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(folder.join(name))
        .unwrap();
}

/// An image of the library is a node like an ISF: placing it twice copies
/// it into the project once, and it renders from the project's copy.
#[test]
fn an_image_of_the_library_is_placed_as_a_node() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    red_image(library.path(), "logo.png");
    let entry = SceneInLibrary::read(library.path(), &def_id("logo.png"))
        .unwrap()
        .0;
    editor.apply_node_file_changes(
        vec![NodeFileChange::Upsert {
            entry,
            warnings: Vec::new(),
        }],
        None,
    );

    let node = place(&mut editor, "logo.png", Pos2::ZERO);
    place(&mut editor, "logo.png", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().images().count(), 1);
    editor.settle();
    drop(library);
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

/// A changed image of the library offers its update, and the update brings
/// the new pixels.
#[test]
fn a_changed_image_of_the_library_is_updated_on_request() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    let load = |editor: &mut TestEditor| {
        let entry = SceneInLibrary::read(library.path(), &def_id("logo.png"))
            .unwrap()
            .0;
        editor.apply_node_file_changes(
            vec![NodeFileChange::Upsert {
                entry,
                warnings: Vec::new(),
            }],
            None,
        );
    };
    red_image(library.path(), "logo.png");
    load(&mut editor);
    let node = place(&mut editor, "logo.png", Pos2::ZERO);
    editor.settle();

    let folder = library.path().join("2D").join("Test");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255]))
        .save(folder.join("logo.png"))
        .unwrap();
    load(&mut editor);
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );

    let (scene, _) = editor.document().images().next().unwrap();
    editor
        .run_command(scene::UpdateFromOrigin { scene })
        .unwrap();
    editor.settle();
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([0, 0, 255, 255])
    );
}

/// Reads its texture from next to it, as an IMPORTED image is found.
const TEXTURED: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#;

/// An ISF's IMPORTED image is copied into the project with it, so its node
/// keeps rendering once the library's file is gone.
#[test]
fn an_imported_image_is_copied_into_the_project() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    let id = def_id("textured.fs");
    red_image(library.path(), "noise.png");
    let (entry, warnings) = SceneInLibrary::parse(library.path(), &id, TEXTURED).unwrap();
    editor.apply_node_file_changes(vec![NodeFileChange::Upsert { entry, warnings }], None);

    let node = place(&mut editor, "textured.fs", Pos2::ZERO);
    editor.settle();
    drop(library);
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

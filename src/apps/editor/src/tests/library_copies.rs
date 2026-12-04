//! A project runs its own copies of the library's scenes: it keeps working
//! whatever happens to the library, and takes a newer version when the user
//! accepts it - or at once, off the undo history, when the library changes
//! while it is open (hot reload).

use super::{
    forget_library_files, load_entries_after_opening, load_library_file_after_opening, place,
    reload_entries, reload_library_file, set_sidecar_declaring, undo,
};
use crate::command::commands::{graph, project, render, scene};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::test_support::{
    DISK_BRICK, OUTLINE_BRICK, POST_PROCESS_REORDERED, brick_entry, entry_id, location,
};
use crate::document::{NodeId, Origin, SceneId};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use compiler::SharedModuleResolver;
use coollab_scenes::LibraryEntry;
use coollab_scenes::LibraryFileChange;
use egui::Pos2;
use scene_format::{EntryDeclaration, EntryMetadata};
use std::collections::BTreeSet;

fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .scene_inputs()
        .map(|pin| pin.contract.id.to_string())
        .collect()
}

/// Shows the UiNode `node` in the preview, which compiles it.
fn preview(editor: &mut TestEditor, node: NodeId) {
    super::preview(editor, node);
    editor.settle();
}

#[test]
fn placing_one_node_twice_makes_one_copy() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().isfs().count(), 1);
}

/// Gives the library entry `name` a sidecar holding `keyword`, as the
/// watcher does after a sidecar edit.
fn set_sidecar_keyword(editor: &mut TestEditor, name: &str, keyword: &str) {
    let sidecar = EntryMetadata {
        keywords: BTreeSet::from([keyword.to_owned()]),
        ..EntryMetadata::default()
    };
    super::set_sidecar(editor, name, sidecar);
}

/// The keywords of the project's one ISF.
fn isf_keywords(editor: &TestEditor) -> Vec<String> {
    let (_, copy) = editor.document().isfs().next().unwrap();
    copy.metadata().keywords.iter().cloned().collect()
}

/// A copy describes the version it runs as the library does: given the
/// entry's metadata when placed, it is told again when placing reuses it
/// after a sidecar edit, which makes no new version and pushes nothing into
/// the project by itself.
#[test]
fn placing_gives_the_copy_the_entry_s_metadata_and_placing_again_refreshes_it() {
    let mut editor = TestEditor::new();
    set_sidecar_keyword(&mut editor, "generator.fs", "glow");
    place(&mut editor, "generator.fs", Pos2::ZERO);
    assert_eq!(isf_keywords(&editor), ["glow"]);

    set_sidecar_keyword(&mut editor, "generator.fs", "shine");
    assert_eq!(isf_keywords(&editor), ["glow"]);
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().isfs().count(), 1);
    assert_eq!(isf_keywords(&editor), ["shine"]);
}

/// The name of the scene the UiNode `node` places.
fn scene_name(editor: &TestEditor, node: NodeId) -> String {
    let document = editor.document();
    document
        .node(node)
        .unwrap()
        .payload
        .name(document.entries())
}

#[test]
fn a_placed_library_file_is_named_without_its_extension() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    assert_eq!(scene_name(&editor, node), "generator");
}

/// Two library entries of one name, each of an id of its own, are told apart in the project.
#[test]
fn library_entries_sharing_a_name_get_names_of_their_own() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    red_image(library.path(), "red.png");
    let entry = LibraryEntry::read(
        library.path(),
        &location("red.png"),
        &SharedModuleResolver::none(),
    )
    .unwrap()
    .0;
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings: Vec::new(),
        }],
        None,
    );
    let named_generator = EntryDeclaration {
        name: Some("generator".to_owned()),
        ..EntryDeclaration::default()
    };
    set_sidecar_declaring(&mut editor, "red.png", named_generator);

    let isf = place(&mut editor, "generator.fs", Pos2::ZERO);
    let image = place(&mut editor, "red.png", Pos2::new(300.0, 0.0));
    assert_eq!(scene_name(&editor, isf), "generator");
    assert_eq!(scene_name(&editor, image), "generator 2");
}

/// Its library file deleted, a UiNode keeps compiling, and so after a restart.
#[test]
fn a_node_outlives_its_library_file() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor
        .scene_library_mut()
        .remove_entry(&location("float_then_image.fs"));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());

    let mut editor = editor.restart();
    editor
        .scene_library_mut()
        .remove_entry(&location("float_then_image.fs"));
    assert!(input_names(&editor, node).contains(&"amount".to_owned()));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());
}

/// A library file found changed by the library's first scan, finished after the project
/// opened, changes nothing until the update is accepted, which undo takes back.
#[test]
fn a_library_change_found_on_opening_applies_only_once_accepted() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let before = input_names(&editor, node);

    load_library_file_after_opening(&mut editor, "float_then_image.fs", POST_PROCESS_REORDERED);
    editor.settle();
    assert_eq!(input_names(&editor, node), before);
    assert!(!editor.origins().updates.is_empty());

    editor.run_command(scene::UpdateAllFromOrigin).unwrap();
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
    assert!(matches!(
        editor.run_command(scene::UpdateAllFromOrigin).unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    undo(&mut editor);
    assert_eq!(input_names(&editor, node), before);
}

/// A library file edited while the project is open is hot reloaded: its UiNodes take the new
/// version at once, off the undo history - undo takes back what the user did before it.
#[test]
fn a_library_change_while_open_is_hot_reloaded_off_the_undo_history() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let generator = place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));

    reload_library_file(&mut editor, "float_then_image.fs", POST_PROCESS_REORDERED);
    editor.settle();
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
    assert!(editor.origins().updates.is_empty());

    undo(&mut editor);
    assert!(editor.document().node(generator).is_none());
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
}

/// The 4x4 render of what the UiNode `node` shows: what the preview would.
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
    utils::create_folder(root).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(root.join(name))
        .unwrap();
}

/// An image of the library is a scene like an ISF: placing it twice copies
/// it into the project once, and it renders from the project's copy.
#[test]
fn an_image_of_the_library_is_placed_as_a_node() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    red_image(library.path(), "logo.png");
    let entry = LibraryEntry::read(
        library.path(),
        &location("logo.png"),
        &SharedModuleResolver::none(),
    )
    .unwrap()
    .0;
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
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

/// An image of the library found changed when the project opens offers its update, and the update
/// brings the new pixels.
#[test]
fn a_changed_image_of_the_library_is_updated_on_request() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    let load = |editor: &mut TestEditor| {
        let entry = LibraryEntry::read(
            library.path(),
            &location("logo.png"),
            &SharedModuleResolver::none(),
        )
        .unwrap()
        .0;
        editor.apply_library_reload(
            vec![LibraryFileChange::Upsert {
                entry: Box::new(entry),
                warnings: Vec::new(),
            }],
            None,
        );
    };
    red_image(library.path(), "logo.png");
    load(&mut editor);
    let node = place(&mut editor, "logo.png", Pos2::ZERO);
    editor.settle();

    image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255]))
        .save(library.path().join("logo.png"))
        .unwrap();
    // Found when the project opens: the entry new to the library.
    forget_library_files(&mut editor, [location("logo.png")]);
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

/// An ISF's IMPORTED image is copied into the project with it, so its UiNode
/// keeps rendering once the library's file is gone.
#[test]
fn an_imported_image_is_copied_into_the_project() {
    let mut editor = TestEditor::new();
    let library = tempfile::tempdir().unwrap();
    let at = location("textured.fs");
    red_image(library.path(), "noise.png");
    let (entry, warnings) = LibraryEntry::read_isf_beside(library.path(), &at, TEXTURED).unwrap();
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );

    let node = place(&mut editor, "textured.fs", Pos2::ZERO);
    editor.settle();
    drop(library);
    assert_eq!(
        render(&mut editor, node)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

/// The copies the project holds of the library entry `name`.
fn copies_of(editor: &TestEditor, name: &str) -> usize {
    (editor.document().copies_and_tables())
        .filter(|(_, copy)| copy.origin().and_then(Origin::entry) == Some(&entry_id(name)))
        .count()
}

/// Placing a Brick whose unwired shape input places a Disk copies the Disk into the project,
/// hidden as every library copy is, once: placing it again copies nothing more. Its default
/// renders.
#[test]
fn placing_outline_copies_its_default_disk_once() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    assert_eq!(copies_of(&editor, "Bricks/Disk.clbbrick"), 1);
    let document = editor.document();
    let disk = default_disk_of(&editor, outline);
    assert!(!document.scene(disk).unwrap().is_listed_in_project());
    assert_eq!(
        document.entries_used_by(outline),
        BTreeSet::from([placed_entry(&editor, outline), disk])
    );

    place(
        &mut editor,
        "Bricks/Outline.clbbrick",
        Pos2::new(300.0, 0.0),
    );
    assert_eq!(copies_of(&editor, "Bricks/Disk.clbbrick"), 1);
    assert_eq!(copies_of(&editor, "Bricks/Outline.clbbrick"), 1);
    render(&mut editor, outline);
}

/// A default function a UiNode's unwired input places is in use, though no UiNode shows it: a
/// cleanup keeps it, or every Outline would fail.
#[test]
fn a_default_function_in_use_is_kept_by_a_cleanup() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let disk = default_disk_of(&editor, outline);
    assert!(!editor.document().unused().library.contains(&disk));
}

/// The entry the UiNode `node` places.
fn placed_entry(editor: &TestEditor, node: NodeId) -> SceneId {
    let payload = &editor.document().node(node).unwrap().payload;
    payload.kind().scene().unwrap()
}

/// The copy the Outline the UiNode `node` places resolves its default shape to.
fn default_disk_of(editor: &TestEditor, node: NodeId) -> SceneId {
    let document = editor.document();
    let dependencies = document.dependencies(placed_entry(editor, node)).unwrap();
    dependencies.default_functions[&entry_id("Bricks/Disk.clbbrick")]
}

/// A Brick hot reloaded to a new version that has a function input copies the default that input
/// places along with the new version: the UiNode placing it renders.
#[test]
fn a_hot_reloaded_brick_whose_new_version_places_a_default_copies_it() {
    let mut editor = TestEditor::new();
    let reload = |editor: &mut TestEditor, text: &str| {
        editor.apply_library_reload(
            vec![LibraryFileChange::Upsert {
                entry: Box::new(brick_entry("Bricks/Ring.clbbrick", text)),
                warnings: Vec::new(),
            }],
            None,
        );
    };
    reload(&mut editor, DISK_BRICK);
    let node = place(&mut editor, "Bricks/Ring.clbbrick", Pos2::ZERO);
    assert_eq!(copies_of(&editor, "Bricks/Disk.clbbrick"), 0);

    reload(&mut editor, OUTLINE_BRICK);
    editor.settle();
    assert_eq!(copies_of(&editor, "Bricks/Disk.clbbrick"), 1);
    render(&mut editor, node);
}

/// "Update only this one" on one of two Outlines whose default Disk has a newer version: that
/// one runs a copy of its own, resolving its default to the new Disk; the other is still offered
/// the update, though not "only" for itself, now that it runs the old Disk alone. Undo takes it
/// back.
#[test]
fn updating_only_one_node_leaves_the_others_offered_the_update() {
    let mut editor = TestEditor::new();
    let first = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let second = place(
        &mut editor,
        "Bricks/Outline.clbbrick",
        Pos2::new(300.0, 0.0),
    );
    let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
    load_entries_after_opening(
        &mut editor,
        vec![brick_entry("Bricks/Disk.clbbrick", &wider)],
    );
    editor.settle();
    let old_disk = default_disk_of(&editor, second);

    editor
        .run_command(graph::UpdateOnlyNode { node: first })
        .unwrap();
    editor.settle();
    assert_ne!(placed_entry(&editor, first), placed_entry(&editor, second));
    assert_ne!(default_disk_of(&editor, first), old_disk);
    assert_eq!(default_disk_of(&editor, second), old_disk);
    let available = |editor: &mut TestEditor, node: NodeId| {
        !matches!(
            (editor.run_command(graph::UpdateOnlyNode { node })).unwrap(),
            CommandCompletion::Unavailable { .. }
        )
    };
    assert!(!available(&mut editor, first));
    // The other is offered it still, but alone running the old Disk: nothing to split from.
    assert!(editor.origins().updates.contains_key(&old_disk));
    assert!(!available(&mut editor, second));
    render(&mut editor, first);

    undo(&mut editor);
    assert_eq!(placed_entry(&editor, first), placed_entry(&editor, second));
}

/// A Brick importing `radius` from the module `coollab::base`.
const RING_BRICK: &str = r#"
```json5
{
    inputs: [],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
import coollab::base::radius;
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

/// A module of the shipped library, `coollab::base`, and a Brick importing it.
fn module_and_ring(editor: &TestEditor, base: &str) -> Vec<LibraryEntry> {
    let module = LibraryEntry::of_module(&location("Modules/base.wgsl"), base).unwrap();
    let mut modules = editor.scene_library().modules().as_ref().clone();
    modules.insert(&module);
    let (ring, _) = LibraryEntry::of_brick(
        &location("Bricks/Ring.clbbrick"),
        RING_BRICK,
        &SharedModuleResolver::new(modules),
    )
    .unwrap();
    vec![module, ring]
}

/// A Brick whose imported module is edited into code that does not compile while the project is
/// open is hot reloaded to the broken version - the error on its UiNode - and the preview keeps
/// rendering the last good one.
#[test]
fn a_hot_reloaded_brick_whose_module_breaks_keeps_its_last_good_image() {
    let mut editor = TestEditor::new();
    let entries = module_and_ring(&editor, "fn radius() -> f32 { return 0.5; }");
    reload_entries(&mut editor, entries);
    let node = place(&mut editor, "Bricks/Ring.clbbrick", Pos2::ZERO);
    let scene = placed_entry(&editor, node);
    let before = render(&mut editor, node);
    let imported = |editor: &TestEditor| {
        let dependencies = editor.document().dependencies(scene).unwrap();
        dependencies.modules[&"coollab::base".parse().unwrap()][0]
    };
    let good = imported(&editor);

    let broken = LibraryEntry::of_module(
        &location("Modules/base.wgsl"),
        "fn radius() -> f32 { return nothing_here; }",
    )
    .unwrap();
    reload_entries(&mut editor, vec![broken]);
    editor.settle();
    assert_ne!(imported(&editor), good);
    let error = editor.take_error().unwrap();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    while editor.take_error().is_some() {}
    assert_eq!(render(&mut editor, node), before);
}

/// A Brick imported from a file of the user's outside the library, importing a module of the
/// library: an edit of the module, made while the project is open, is a new version of it, hot
/// reloaded as a library entry importing it is - its import resolving to a copy of the edited
/// module at once, no update offered.
#[test]
fn a_brick_imported_from_a_file_hot_reloads_its_module_s_new_version() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let module = |radius: &str| {
        let text = format!("fn radius() -> f32 {{ return {radius}; }}");
        LibraryEntry::of_module(&location("Modules/base.wgsl"), &text).unwrap()
    };
    reload_entries(&mut editor, vec![module("0.5")]);
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("Ring.clbbrick");
    std::fs::write(&path, RING_BRICK).unwrap();
    let shown = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene: shown,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = editor.shown_graph().nodes().next().unwrap().0;
    let scene = placed_entry(&editor, node);
    let origin = editor.document().scene(scene).unwrap().origin().cloned();
    assert!(origin.unwrap().file().is_some());
    let imported = |editor: &TestEditor| {
        editor.document().dependencies(scene).unwrap().modules[&"coollab::base".parse().unwrap()][0]
    };
    let before = imported(&editor);
    assert!(!editor.origins().updates.contains_key(&scene));
    // The file read, as a check of the project's files does once it is watched: what the copy
    // was current with until the module edit.
    let source = |editor: &TestEditor| {
        editor
            .document()
            .scene(scene)
            .unwrap()
            .copy_source()
            .cloned()
    };
    let old_source = source(&editor);
    std::fs::write(&path, RING_BRICK.replace("- radius()", "- 2.0 * radius()")).unwrap();
    editor.step_until("the file's new text is taken", |editor| {
        source(editor) != old_source
    });
    editor.settle();
    assert_eq!(imported(&editor), before);

    reload_entries(&mut editor, vec![module("0.25")]);
    assert_ne!(imported(&editor), before);
    editor.settle();
    assert!(!editor.origins().updates.contains_key(&scene));
    render(&mut editor, node);
}

/// A Brick imported from a file of the user's: its file's own text edited, it takes the new
/// version at once - and with it the edit of the module it imports, found on opening and offered
/// until then.
#[test]
fn a_brick_imported_from_a_file_takes_its_own_edits_at_once() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let module = |radius: &str| {
        let text = format!("fn radius() -> f32 {{ return {radius}; }}");
        LibraryEntry::of_module(&location("Modules/base.wgsl"), &text).unwrap()
    };
    reload_entries(&mut editor, vec![module("0.5")]);
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("Ring.clbbrick");
    std::fs::write(&path, RING_BRICK).unwrap();
    let shown = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene: shown,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = editor.shown_graph().nodes().next().unwrap().0;
    let scene = placed_entry(&editor, node);
    let imported = |editor: &TestEditor| {
        editor.document().dependencies(scene).unwrap().modules[&"coollab::base".parse().unwrap()][0]
    };
    let before = imported(&editor);
    load_entries_after_opening(&mut editor, vec![module("0.25")]);
    editor.step_until("the module's new version is offered", |editor| {
        editor.origins().updates.contains_key(&scene)
    });
    let source = |editor: &TestEditor| {
        editor
            .document()
            .scene(scene)
            .unwrap()
            .copy_source()
            .cloned()
    };
    let old_source = source(&editor);

    std::fs::write(&path, RING_BRICK.replace("- radius()", "- 2.0 * radius()")).unwrap();
    editor.step_until("the file's new text is taken", |editor| {
        source(editor) != old_source
    });
    editor.settle();
    assert_ne!(imported(&editor), before);
    assert!(!editor.origins().updates.contains_key(&scene));
    render(&mut editor, node);
}

/// A Brick imported from a file of the user's, placed twice, then split from the other by "Update
/// only this one" on a module edit found on opening: its copy, of the same file, current, hot
/// reloads the next module edit too, though no change of the file read it, while the other, kept
/// on the older version, is still offered it.
#[test]
fn a_split_copy_of_a_file_hot_reloads_its_module_s_new_version() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let module = |radius: &str| {
        let text = format!("fn radius() -> f32 {{ return {radius}; }}");
        LibraryEntry::of_module(&location("Modules/base.wgsl"), &text).unwrap()
    };
    reload_entries(&mut editor, vec![module("0.5")]);
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("Ring.clbbrick");
    std::fs::write(&path, RING_BRICK).unwrap();
    let shown = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene: shown,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = editor.shown_graph().nodes().next().unwrap().0;
    editor
        .run_command(graph::Duplicate {
            nodes: Some([node].into()),
        })
        .unwrap();
    editor.settle();

    load_entries_after_opening(&mut editor, vec![module("0.25")]);
    let scene = placed_entry(&editor, node);
    editor.step_until("the new version is offered", |editor| {
        editor.origins().updates.contains_key(&scene)
    });
    editor.run_command(graph::UpdateOnlyNode { node }).unwrap();
    editor.settle();
    let split = placed_entry(&editor, node);
    assert_ne!(split, scene);
    assert!(!editor.origins().updates.contains_key(&split));

    let imported = |editor: &TestEditor| {
        editor.document().dependencies(split).unwrap().modules[&"coollab::base".parse().unwrap()][0]
    };
    let before = imported(&editor);
    reload_entries(&mut editor, vec![module("0.125")]);
    assert_ne!(imported(&editor), before);
    editor.settle();
    assert!(!editor.origins().updates.contains_key(&split));
    assert!(editor.origins().updates.contains_key(&scene));
}

/// "Update all N nodes" on an Outline whose Outline and default Disk both have a newer version:
/// both updated in one step, one undo taking both back.
#[test]
fn updating_all_nodes_is_one_step() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let outline = placed_entry(&editor, node);
    let old_disk = default_disk_of(&editor, node);
    let disk_origin = |editor: &TestEditor| {
        let disk = default_disk_of(editor, node);
        editor.document().scene(disk).unwrap().origin().cloned()
    };
    let old_disk_origin = disk_origin(&editor);
    let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
    let thicker = OUTLINE_BRICK.replace("default: 0.05", "default: 0.1");
    load_entries_after_opening(
        &mut editor,
        vec![
            brick_entry("Bricks/Disk.clbbrick", &wider),
            brick_entry("Bricks/Outline.clbbrick", &thicker),
        ],
    );
    editor.settle();
    let outdated = |editor: &TestEditor| {
        (editor.document()).outdated_entries_used_by(node, &editor.origins().updates)
    };
    assert_eq!(outdated(&editor), [outline, old_disk]);

    editor.run_command(graph::UpdateAllNodes { node }).unwrap();
    editor.settle();
    assert!(outdated(&editor).is_empty());
    assert_ne!(disk_origin(&editor), old_disk_origin);

    undo(&mut editor);
    editor.settle();
    assert_eq!(outdated(&editor), [outline, old_disk]);
}

/// A live edit of both an Outline and its default Disk, in one batch, hot reloads the Disk's copy
/// before the Outline's, whose new version then shares it rather than copying the Disk again:
/// one Disk copy, whichever of the two copies' ids sorts first.
#[test]
fn a_hot_reload_of_a_brick_and_its_default_keeps_one_copy_of_the_default() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
    let thicker = OUTLINE_BRICK.replace("default: 0.05", "default: 0.1");
    reload_entries(
        &mut editor,
        vec![
            brick_entry("Bricks/Outline.clbbrick", &thicker),
            brick_entry("Bricks/Disk.clbbrick", &wider),
        ],
    );
    editor.settle();
    assert_eq!(copies_of(&editor, "Bricks/Disk.clbbrick"), 1);
    assert_eq!(copies_of(&editor, "Bricks/Outline.clbbrick"), 1);
    let updates = &editor.origins().updates;
    assert!((editor.document().outdated_entries_used_by(node, updates)).is_empty());
}

/// A library edit while the project is open hot reloads the UiNodes running its version just
/// before: of two Outlines, one updated alone to the newer Disk found on opening, the other kept
/// on the old one, a further edit of the Disk is taken at once by the first, and only offered to
/// the second.
#[test]
fn a_hot_reload_leaves_a_node_kept_on_an_older_version_offered_the_update() {
    let mut editor = TestEditor::new();
    let first = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let second = place(
        &mut editor,
        "Bricks/Outline.clbbrick",
        Pos2::new(300.0, 0.0),
    );
    let disk_of_radius = |radius: &str| {
        let disk = DISK_BRICK.replace("default: 0.5", &format!("default: {radius}"));
        brick_entry("Bricks/Disk.clbbrick", &disk)
    };
    load_entries_after_opening(&mut editor, vec![disk_of_radius("0.75")]);
    editor.settle();
    let old_disk = default_disk_of(&editor, second);
    editor
        .run_command(graph::UpdateOnlyNode { node: first })
        .unwrap();
    editor.settle();
    let first_disk = default_disk_of(&editor, first);
    assert_ne!(first_disk, old_disk);
    let disk_origin = |editor: &TestEditor, disk: SceneId| {
        editor.document().scene(disk).unwrap().origin().cloned()
    };
    let first_disk_origin = disk_origin(&editor, first_disk);
    let old_disk_origin = disk_origin(&editor, old_disk);

    reload_entries(&mut editor, vec![disk_of_radius("0.25")]);
    editor.settle();
    assert_ne!(
        disk_origin(&editor, default_disk_of(&editor, first)),
        first_disk_origin
    );
    assert_eq!(default_disk_of(&editor, second), old_disk);
    assert_eq!(disk_origin(&editor, old_disk), old_disk_origin);
    let updates = &editor.origins().updates;
    assert!(updates.contains_key(&old_disk));
    assert!(!updates.contains_key(&default_disk_of(&editor, first)));
    render(&mut editor, first);
}

/// A hot reload takes only the copies running nothing outdated: of two Outlines, one updated alone
/// to the newer Disk found on opening, the other kept on the old one, an edit of the Outline while
/// the project is open is taken at once by the first, while the second keeps its old Disk and is
/// offered the update, as the user chose to keep it.
#[test]
fn a_hot_reload_leaves_a_copy_kept_on_an_older_dependency_offered_the_update() {
    let mut editor = TestEditor::new();
    let first = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let second = place(
        &mut editor,
        "Bricks/Outline.clbbrick",
        Pos2::new(300.0, 0.0),
    );
    let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
    load_entries_after_opening(
        &mut editor,
        vec![brick_entry("Bricks/Disk.clbbrick", &wider)],
    );
    editor.settle();
    let old_disk = default_disk_of(&editor, second);
    editor
        .run_command(graph::UpdateOnlyNode { node: first })
        .unwrap();
    editor.settle();
    let origin = |editor: &TestEditor, scene: SceneId| {
        editor.document().scene(scene).unwrap().origin().cloned()
    };
    let kept = placed_entry(&editor, second);
    let kept_origin = origin(&editor, kept);
    let first_origin = origin(&editor, placed_entry(&editor, first));

    let thicker = OUTLINE_BRICK.replace("default: 0.05", "default: 0.1");
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Outline.clbbrick", &thicker)],
    );
    editor.settle();
    let reloaded = placed_entry(&editor, first);
    assert_ne!(origin(&editor, reloaded), first_origin);
    assert_eq!(placed_entry(&editor, second), kept);
    assert_eq!(origin(&editor, kept), kept_origin);
    assert_eq!(default_disk_of(&editor, second), old_disk);
    let updates = &editor.origins().updates;
    assert!(updates.contains_key(&kept));
    assert!(!updates.contains_key(&reloaded));
    render(&mut editor, first);
}

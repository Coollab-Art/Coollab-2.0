//! The nodes menu: its tabs, its search, and what fits what it was opened
//! for.

use super::{nodes, place};
use crate::command::commands::scene::NewScene;
use crate::command::commands::{nodes_menu, scene};
use crate::document::test_support::{entry_id, image_output};
use crate::node_graph::{DanglingWire, NodesMenuContext};
use crate::scene_library::LibraryFileChange;
use crate::test_harness::TestEditor;
use compiler::particles::Dimension;
use coollab_formats::ui_graph::ParticleHint;
use coollab_scenes::GroupBox;
use egui::{Key, Pos2};
use egui_kittest::kittest::Queryable;
use scene_format::EntryMetadata;

fn open(editor: &mut TestEditor, context: NodesMenuContext) {
    editor
        .run_command(nodes_menu::Open { context, at: None })
        .unwrap();
    editor.settle();
}

/// Types `query` into the search field, which has the focus once the menu
/// opens.
fn search(editor: &mut TestEditor, query: &str) {
    editor.ui().event(egui::Event::Text(query.to_owned()));
    editor.settle();
}

fn is_shown(editor: &TestEditor, label: &str) -> bool {
    editor.ui().query_by_label(label).is_some()
}

/// Gives the library entry `name` the sidecar `metadata`.
fn describe(editor: &mut TestEditor, name: &str, metadata: EntryMetadata) {
    editor.apply_library_reload(
        vec![LibraryFileChange::Sidecar {
            id: entry_id(name),
            sidecar: Ok(Some(metadata)),
        }],
        None,
    );
}

#[test]
fn a_particle_scene_opens_on_particles() {
    let mut editor = TestEditor::new();
    editor.expect_errors_carrying::<ParticleHint>();
    editor
        .run_command(scene::Add {
            scene: NewScene::Particles {
                dimension: Dimension::Two,
            },
        })
        .unwrap();
    open(&mut editor, NodesMenuContext::Place);
    assert!(is_shown(&editor, "spray"));
    assert!(
        !is_shown(&editor, "generator"),
        "the Images tab is not shown"
    );
}

/// A search finds an entry by a category of its, and by a keyword - "+"
/// for an entry declaring it.
#[test]
fn a_search_finds_an_entry_by_category_and_by_keyword() {
    let mut editor = TestEditor::new();
    describe(
        &mut editor,
        "generator.fs",
        EntryMetadata {
            categories: vec!["Glowing".to_owned()],
            ..EntryMetadata::default()
        },
    );
    describe(
        &mut editor,
        "post.fs",
        EntryMetadata {
            keywords: vec!["+".to_owned()],
            ..EntryMetadata::default()
        },
    );
    open(&mut editor, NodesMenuContext::Place);
    search(&mut editor, "glowing");
    assert!(is_shown(&editor, "generator"));
    editor.ui().key_press(Key::Escape);
    editor.settle();
    open(&mut editor, NodesMenuContext::Place);
    search(&mut editor, "+");
    assert!(is_shown(&editor, "post"));
}

/// Sprites is listed in three places, but once in a search.
#[test]
fn an_entry_in_several_places_is_listed_once_in_a_search() {
    let mut editor = TestEditor::new();
    open(&mut editor, NodesMenuContext::Place);
    search(&mut editor, "sprites");
    assert_eq!(editor.ui().query_all_by_label("Sprites").count(), 1);
}

/// A dropped image wire hides the generators from the tabs, and a search
/// still lists them, greyed out, which Enter skips.
#[test]
fn a_dropped_image_wire_hides_generators_and_greys_them_in_a_search() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let dragged = NodesMenuContext::CompleteWire(DanglingWire::FromOutput(image_output(generator)));
    // What the canvas labels so, besides the menu.
    let on_the_canvas = editor.ui().query_all_by_label("generator").count();
    let listed =
        |editor: &TestEditor| editor.ui().query_all_by_label("generator").count() - on_the_canvas;
    open(&mut editor, dragged);
    assert!(is_shown(&editor, "post"));
    assert_eq!(listed(&editor), 0);
    search(&mut editor, "generator");
    assert_eq!(listed(&editor), 1);
    editor.ui().key_press(Key::Enter);
    editor.settle();
    assert_eq!(nodes(&editor).len(), 1, "a greyed result is never placed");
}

#[test]
fn picking_from_a_search_places_the_entry() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    open(&mut editor, NodesMenuContext::Place);
    search(&mut editor, "post");
    editor.ui().key_press(Key::Enter);
    editor.settle();
    assert_eq!(nodes(&editor).len(), 1);
}

/// The categories set from the Inspector are what the menu files the scene
/// by.
#[test]
fn editing_a_scene_s_categories_moves_it_in_the_menu() {
    let mut editor = TestEditor::new();
    let shown = editor.shown_scene();
    editor
        .run_command(scene::SetMetadata {
            scene: shown,
            metadata: EntryMetadata {
                categories: vec!["Mine".to_owned()],
                ..EntryMetadata::default()
            },
        })
        .unwrap();
    let spots = editor
        .document()
        .entries()
        .spots
        .get(&shown)
        .unwrap()
        .clone();
    assert!(
        (spots.iter()).any(|spot| spot.group_box == Some(GroupBox::Category("Mine".to_owned())))
    );
}

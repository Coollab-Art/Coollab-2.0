//! The nodes menu: its tabs, its search, and what fits what it was opened
//! for.

use super::{
    add_intrinsic, is_shown, nodes, open_nodes_menu as open, place, set_sidecar as describe,
};
use crate::command::commands::scene;
use crate::document::output_id;
use crate::document::test_support::{image_output, input};
use crate::nodes_menu::import_files_entry_name;
use coollab_scenes::Format;
use crate::placeable::{DanglingWire, WireToFit};
use crate::test_harness::TestEditor;
use coollab_formats::{AuthoredSceneKind, GRAPH_UI_NODE_PIN, UiNodeKind};
use coollab_scenes::{Category, GroupBox, SpotPlace};
use egui::{Key, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_noodle::OutPin;
use scene_format::EntryMetadata;
use std::collections::BTreeSet;

fn search(editor: &mut TestEditor, query: &str) {
    editor.type_into("Search", query);
}

/// A search finds an entry by one of its categories, and by a keyword it
/// declares (`+`).
#[test]
fn a_search_finds_an_entry_by_category_and_by_keyword() {
    let mut editor = TestEditor::new();
    describe(
        &mut editor,
        "generator.fs",
        EntryMetadata {
            categories: BTreeSet::from(["Glowing".to_owned()]),
            ..EntryMetadata::default()
        },
    );
    describe(
        &mut editor,
        "post.fs",
        EntryMetadata {
            keywords: BTreeSet::from(["+".to_owned()]),
            ..EntryMetadata::default()
        },
    );
    open(&mut editor, None);
    search(&mut editor, "glowing");
    assert!(is_shown(&editor, "generator"));
    editor.ui().key_press(Key::Escape);
    editor.settle();
    open(&mut editor, None);
    search(&mut editor, "+");
    assert!(is_shown(&editor, "post"));
}

/// Importing an image file is found by the extensions of the files it
/// imports.
#[test]
fn a_search_by_an_image_extension_finds_the_import_of_image_files() {
    let mut editor = TestEditor::new();
    open(&mut editor, None);
    search(&mut editor, "exr");
    assert!(is_shown(&editor, &import_files_entry_name(Format::Image)));
}

/// Each format whose files all look alike from outside has its import: a
/// video's is found by its extensions too.
#[test]
fn a_search_by_a_video_extension_finds_the_import_of_video_files() {
    let mut editor = TestEditor::new();
    open(&mut editor, None);
    search(&mut editor, "webm");
    assert!(is_shown(&editor, &import_files_entry_name(Format::Video)));
}

/// An imported image can feed a wire dragged out of an image input, but
/// takes none: the import is offered for the first wire, not the second.
#[test]
fn the_import_of_image_files_is_offered_for_a_wire_an_image_can_feed() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    let into_post = Some(WireToFit::Dangling(DanglingWire::ToInput(input(
        post,
        "input_image",
    ))));
    open(&mut editor, into_post);
    assert!(is_shown(&editor, &import_files_entry_name(Format::Image)));
    editor.ui().key_press(Key::Escape);
    editor.settle();
    let out_of_generator = Some(WireToFit::Dangling(DanglingWire::FromOutput(image_output(
        generator,
    ))));
    open(&mut editor, out_of_generator);
    assert!(!is_shown(&editor, &import_files_entry_name(Format::Image)));
}

/// Sprites is listed in three places of a particle scene's menu, but once in a search.
#[test]
fn an_entry_in_several_places_is_listed_once_in_a_search() {
    let mut editor = TestEditor::new();
    super::particles::add_particle_scene(&mut editor);
    open(&mut editor, None);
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
    let dragged = Some(WireToFit::Dangling(DanglingWire::FromOutput(image_output(
        generator,
    ))));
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
    // Enter places the first result that fits, a rule fed the image (Gravity) - never the greyed
    // generator.
    let generators = (editor.shown_graph().nodes())
        .filter(|(_, node)| match node.payload.kind() {
            UiNodeKind::Scene(call) => (editor.document().scene(call.scene))
                .is_some_and(|scene| scene.name() == "generator"),
            _ => false,
        })
        .count();
    assert_eq!(generators, 1, "a greyed result is never placed");
}

#[test]
fn picking_from_a_search_places_the_entry() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    open(&mut editor, None);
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
                categories: BTreeSet::from(["Mine".to_owned()]),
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
        (spots.iter()).any(
            |spot| spot.place == SpotPlace::GroupBox(GroupBox::Category(Category::new("Mine")))
        )
    );
}

/// The Inputs & Outputs tab draws each UiNode intrinsic to the scene, a
/// Number Input among them, which a click places.
#[test]
fn the_inputs_and_outputs_tab_places_the_ui_node_it_draws() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    open(&mut editor, None);
    super::click_label(&mut editor, "Inputs & Outputs");
    assert!(is_shown(&editor, "Number Input"));
    super::click_label(&mut editor, "Number Input");
    assert_eq!(nodes(&editor).len(), 1);
}

/// The menu opens on the tab of the wire dragged, else on its first tab:
/// never on the one clicked when it was last open.
#[test]
fn the_menu_opens_on_the_wire_s_tab_never_on_the_one_last_clicked() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    open(&mut editor, None);
    super::click_label(&mut editor, "Inputs & Outputs");
    assert!(is_shown(&editor, "Number Input"));
    editor.ui().key_press(Key::Escape);
    editor.settle();
    let dragged = Some(WireToFit::Dangling(DanglingWire::FromOutput(image_output(
        generator,
    ))));
    open(&mut editor, dragged);
    assert!(is_shown(&editor, "post"), "an image wire opens on Images");
    editor.ui().key_press(Key::Escape);
    editor.settle();
    open(&mut editor, None);
    assert!(!is_shown(&editor, "Number Input"));
}

/// A particle renderer is offered in a particle scene only: a graph scene
/// makes no particles for it to draw.
#[test]
fn a_particle_renderer_is_offered_in_a_particle_scene_only() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    open(&mut editor, None);
    search(&mut editor, "sprites");
    assert!(!is_shown(&editor, "Sprites"));
    editor.ui().key_press(Key::Escape);
    editor.settle();
    super::particles::add_particle_scene(&mut editor);
    open(&mut editor, None);
    search(&mut editor, "sprites");
    assert!(is_shown(&editor, "Sprites"));
}

/// In a node graph the Particles tab stays, greyed: it says rules go in a
/// particle scene, and creates one.
#[test]
fn a_node_graph_s_particles_tab_creates_a_particle_scene() {
    let mut editor = TestEditor::new();
    open(&mut editor, None);
    super::click_label(&mut editor, "Particles");
    super::click_label(&mut editor, "Create a 2D particle scene");
    let shown = editor.shown_scene();
    assert_eq!(
        editor.document().scene(shown).unwrap().authored_kind(),
        Some(AuthoredSceneKind::Particles)
    );
}

/// A wire of a colour, or of a radiance, is offered Mix Colors: listed with the transitions, and in
/// a search for "mix" ahead of the generic Mix, whose `a` and `b` refuse it and only `t` takes it.
#[test]
fn a_colour_or_a_radiance_wire_is_offered_mix_colors() {
    for value in ["value.color", "value.radiance"] {
        let mut editor = TestEditor::new();
        editor.add_blank_graph_scene();
        let scene = editor.shown_scene();
        let source = add_intrinsic(&mut editor, scene, value, Pos2::ZERO);
        let dragged = Some(WireToFit::Dangling(DanglingWire::FromOutput(OutPin {
            node: source,
            output: output_id(GRAPH_UI_NODE_PIN),
        })));
        open(&mut editor, dragged);
        super::click_label(&mut editor, "Transitions");
        assert!(is_shown(&editor, "Other"), "{value}");
        assert!(is_shown(&editor, "Mix Colors"), "{value}");
        search(&mut editor, "mix");
        let first = editor.ui().query_all_by_label_contains("Mix").next();
        assert_eq!(
            first
                .and_then(|node| node.accesskit_node().label())
                .as_deref(),
            Some("Mix Colors"),
            "{value}"
        );
    }
}

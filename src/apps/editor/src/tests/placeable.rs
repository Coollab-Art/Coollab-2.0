//! One list of what a UiNode can be placed from (`crate::placeable`): a
//! library entry at its current version, never a project's copy of it.

use super::{place, reload_library_file};
use crate::command::commands::scene::{self, NewScene};
use crate::command::commands::{Placing, SceneToRun};
use crate::document::Edit;
use crate::document::test_support::{POST_PROCESS, entry_id};
use crate::placeable;
use crate::test_harness::TestEditor;
use compiler::particles::Dimension;
use coollab_formats::ui_graph::ParticleHint;
use coollab_scenes::{EntrySpot, GroupBox, MainTab, ParticleBox, SpotPlace};
use egui::Pos2;
use scene_format::EntryMetadata;
use std::collections::BTreeSet;

/// What each entry of the shown scene listed under `name` places.
fn listed(editor: &TestEditor, name: &str) -> Vec<Placing> {
    placeable::entries(
        editor.document(),
        editor.scene_library(),
        editor.shown_scene(),
    )
    .into_iter()
    .filter(|entry| entry.name == name)
    .map(|entry| entry.placing)
    .collect()
}

#[test]
fn a_library_entry_already_copied_is_listed_once_and_placing_reuses_its_copy() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    assert_eq!(
        listed(&editor, "generator"),
        [Placing::from(entry_id("generator.fs"))]
    );
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().isfs().count(), 1);
}

/// A copy of an older version only serves the UiNodes placing it: the list
/// offers the library's version, and placing it copies that one.
#[test]
fn once_the_library_entry_changes_only_its_new_version_is_listed() {
    let mut editor = TestEditor::new();
    let old = place(&mut editor, "generator.fs", Pos2::ZERO);
    reload_library_file(&mut editor, "generator.fs", POST_PROCESS);
    assert_eq!(
        listed(&editor, "generator"),
        [Placing::from(entry_id("generator.fs"))]
    );
    let new = place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().isfs().count(), 2);
    let placed = |node| {
        editor
            .document()
            .node(node)
            .unwrap()
            .payload
            .kind()
            .scenes()
    };
    assert_ne!(placed(old), placed(new));
    assert!(
        !(editor.document().isfs())
            .any(|(id, _)| listed(&editor, "generator")
                .contains(&Placing::Scene(SceneToRun::Scene(id)))),
        "no copy of a library entry is listed"
    );
}

#[test]
fn a_project_scene_s_categories_move_its_spots() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let in_category = |editor: &TestEditor, category: &str| {
        (editor
            .document()
            .entries()
            .spots
            .get(&scene)
            .unwrap()
            .iter())
        .any(|spot| spot.place == SpotPlace::GroupBox(GroupBox::Category(category.to_owned())))
    };
    assert!(!in_category(&editor, "Mine"));
    editor
        .apply_unrecorded(vec![Edit::SetMetadata {
            scene,
            metadata: EntryMetadata {
                categories: BTreeSet::from(["Mine".to_owned()]),
                ..EntryMetadata::default()
            },
        }])
        .unwrap();
    assert!(in_category(&editor, "Mine"));
}

/// A particle scene is a partial system, never a Table: it gives its
/// particles' Table, but a user looks for it with the particles.
#[test]
fn a_particle_scene_is_listed_with_the_partial_systems() {
    let mut editor = TestEditor::new();
    editor.expect_errors_carrying::<ParticleHint>();
    editor
        .run_command(scene::Add {
            scene: NewScene::Particles {
                dimension: Dimension::Two,
            },
        })
        .unwrap();
    let particles = editor.shown_scene();
    // A spawner, without which it makes nothing and has no interface.
    place(&mut editor, "spray.clbparticlerule", Pos2::ZERO);
    assert_eq!(
        editor.document().entries().spots.get(&particles).unwrap(),
        &[EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::PartialSystems)),
        }]
    );
}

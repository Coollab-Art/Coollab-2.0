//! A menu opened for a role offers only the nodes that can fill it.

use super::is_shown;
use crate::test_harness::TestEditor;
use compiler_frontend::scene_library::switcher_definition_id;
use egui::Pos2;
use egui_kittest::kittest::Queryable;

fn switcher(editor: &mut TestEditor) {
    let scene = super::shown_scene(editor);
    editor.node(crate::command::commands::graph::AddNode {
        definition: switcher_definition_id().into(),
        scene,
        pos: Pos2::ZERO,
    });
}

#[test]
fn a_switcher_offers_only_scenes_as_cards() {
    let mut editor = TestEditor::new();
    switcher(&mut editor);
    editor.ui().get_by_label("Add a scene").click_accesskit();
    editor.settle();

    assert!(is_shown(&editor, "generator.fs"));
    assert!(!is_shown(&editor, "post.fs"));
    assert!(!is_shown(&editor, "crossfade.fs"));
}

#[test]
fn a_switcher_offers_only_transitions_to_crossfade_with() {
    let mut editor = TestEditor::new();
    switcher(&mut editor);
    editor
        .ui()
        .get_by_label("Transition: cut")
        .click_accesskit();
    editor.settle();

    assert!(is_shown(&editor, "crossfade.fs"));
    assert!(!is_shown(&editor, "generator.fs"));
}

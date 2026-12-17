//! The cursor the editor shows: a pointing hand over what is clickable.

use super::switcher::{add_switcher, columns, fill};
use crate::document::GridCell;
use crate::node_graph::cell_label;
use crate::test_harness::TestEditor;
use egui::CursorIcon;
use egui_kittest::kittest::Queryable;

/// A Switcher's grid cell, a `ui.interact` area no `Button` draws, shows the hand.
#[test]
fn a_grid_cell_shows_the_pointing_hand() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let cell = GridCell {
        layer,
        column: columns(&editor, scene)[0],
    };
    fill(&mut editor, scene, cell, "generator.fs");
    let label = {
        let layer = editor.document().name_of(cell.layer).unwrap();
        let switcher = editor.document().switcher(scene).unwrap();
        cell_label(
            &layer,
            &switcher.settings().column_label(cell.column).unwrap(),
        )
    };
    editor.ui().get_by_label(&label).hover();
    editor.settle();
    let cursor = editor.ui().output().platform_output.cursor_icon;
    assert_eq!(cursor, CursorIcon::PointingHand);
}

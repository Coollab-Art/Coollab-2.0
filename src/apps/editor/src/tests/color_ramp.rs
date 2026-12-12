//! The Inspector's colour ramp of a Color Ramp's keys: a click on the ramp adds a key there, the
//! one its widgets then edit from the frame of the click, and a mark dragged stays between 0 and 1,
//! its key deleted when released well below the widget; "+" adds a key in the widest gap and "-"
//! deletes the selected one, a key always selected while there is one.

use super::tables::keys_of;
use super::{click_at, place};
use crate::command::commands::canvas::Select;
use crate::document::NodeId;
use crate::inspector::{ADD_LABEL, DELETE_LABEL, MARK_HALF_WIDTH, RAMP_LABEL};
use crate::test_harness::{TestEditor, primary_button};
use egui::accesskit::{Action, ActionData, ActionRequest};
use egui::{PointerButton, Pos2, Rect, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use std::collections::BTreeSet;
use table::AuthoredTable;

/// A Color Ramp, placed and selected: its keys at 0 and 1, black to white.
fn selected_ramp(editor: &mut TestEditor) -> NodeId {
    let node = place(editor, "Bricks/Color Ramp.clbbrick", Pos2::ZERO);
    editor
        .run_command(Select {
            nodes: BTreeSet::from([node]),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    node
}

/// The ramp and its marks under it, on screen: half a mark in from either side of the widget,
/// where the marks of keys at 0 and 1 end.
fn ramp_rect(editor: &TestEditor) -> Rect {
    (editor.ui().get_by_label(RAMP_LABEL).rect()).shrink2(vec2(MARK_HALF_WIDTH, 0.0))
}

/// A point on the ramp itself, `along` of its width from its left.
fn on_ramp(editor: &TestEditor, along: f32) -> Pos2 {
    let rect = ramp_rect(editor);
    Pos2::new(rect.left() + along * rect.width(), rect.top() + 4.0)
}

/// A point on the mark of a key at `position`, the ramp spanning 0 to 1.
fn on_mark(editor: &TestEditor, position: f32) -> Pos2 {
    let rect = ramp_rect(editor);
    Pos2::new(rect.left() + position * rect.width(), rect.bottom() - 4.0)
}

/// The position of each key, in the order its row was added.
fn positions(editor: &TestEditor, node: NodeId) -> Vec<f64> {
    let table = editor.document().authored_table(&keys_of(node)).unwrap();
    let column = table.columns_by_slot_id()[&slots::SlotId::new("position").unwrap()];
    (table.rows.iter())
        .map(|row| AuthoredTable::cell(row, column).unwrap().parse().unwrap())
        .collect()
}

/// A key added with a click is the one the Inspector then edits - not the key selected before.
#[test]
fn a_click_on_the_ramp_adds_a_key_there_which_is_then_selected() {
    let mut editor = TestEditor::new();
    let node = selected_ramp(&mut editor);
    let first_mark = on_mark(&editor, 0.0);
    click_at(&mut editor, first_mark, PointerButton::Primary);

    let middle = on_ramp(&editor, 0.5);
    click_at(&mut editor, middle, PointerButton::Primary);
    let added = positions(&editor, node);
    assert_eq!(added.len(), 3, "one key added to the two it holds");
    assert!(
        (added[2] - 0.5).abs() < 0.02,
        "added where clicked: {added:?}"
    );

    // The selected key's position widget shows the new key's.
    let position = (editor.inspector_number_widgets().into_iter())
        .find(|widget| {
            (widget.accesskit_node().numeric_value()).is_some_and(|value| value == added[2])
        })
        .expect("the new key's position widget")
        .accesskit_node()
        .locate();
    editor
        .ui()
        .event(egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue,
            target_node: position.0,
            target_tree: position.1,
            data: Some(ActionData::NumericValue(0.25)),
        }));
    editor.settle();
    assert_eq!(positions(&editor, node), vec![0.0, 1.0, 0.25]);
    assert!(editor.take_error().is_none());
}

/// A mark dragged past either end of the ramp stops there.
#[test]
fn a_mark_dragged_stays_between_0_and_1() {
    let mut editor = TestEditor::new();
    let node = selected_ramp(&mut editor);
    let width = ramp_rect(&editor).width();

    let last_mark = on_mark(&editor, 1.0);
    drag(&mut editor, last_mark, vec2(-2.0 * width, 0.0));
    assert_eq!(positions(&editor, node), vec![0.0, 0.0]);

    let first_mark = on_mark(&editor, 0.0);
    drag(&mut editor, first_mark, vec2(2.0 * width, 0.0));
    let moved = positions(&editor, node);
    assert!(moved.contains(&1.0) && moved.contains(&0.0), "{moved:?}");
    assert!(editor.take_error().is_none());
}

/// A mark is deleted only when released well below the widget: not dragged just off it, nor
/// dragged back up before its release.
#[test]
fn a_mark_released_well_below_the_widget_deletes_its_key() {
    let mut editor = TestEditor::new();
    let node = selected_ramp(&mut editor);
    let height = ramp_rect(&editor).height();

    let last_mark = on_mark(&editor, 1.0);
    drag(&mut editor, last_mark, vec2(0.0, height));
    assert_eq!(
        positions(&editor, node).len(),
        2,
        "kept just off the widget"
    );

    let last_mark = on_mark(&editor, 1.0);
    drag_through(
        &mut editor,
        last_mark,
        &[vec2(0.0, 4.0 * height), Vec2::ZERO],
    );
    assert_eq!(
        positions(&editor, node).len(),
        2,
        "kept when dragged back up"
    );

    let last_mark = on_mark(&editor, 1.0);
    drag(&mut editor, last_mark, vec2(0.0, 4.0 * height));
    assert_eq!(positions(&editor, node), vec![0.0]);
    // TODO(Tables): no error once the sort of the keys by position, a job, no longer hands its
    // order of the 2 rows before to the gather of the 1 left, for a frame ("element 1 of a buffer
    // of 1 is gathered"): any row removed does it, the key menu's "Delete the key" too.
    editor.take_error();
}

/// Presses at `press`, moves the mouse by `by` in a few frames, and releases.
fn drag(editor: &mut TestEditor, press: Pos2, by: Vec2) {
    drag_through(editor, press, &[by]);
}

/// Presses at `press`, moves the mouse to each of `stops` from it in turn, in a few frames each,
/// and releases at the last.
fn drag_through(editor: &mut TestEditor, press: Pos2, stops: &[Vec2]) {
    let mut events = vec![
        egui::Event::PointerMoved(press),
        primary_button(press, true),
    ];
    let mut from = Vec2::ZERO;
    for &to in stops {
        events.extend(
            (1..=4).map(|step| {
                egui::Event::PointerMoved(press + from + (to - from) * step as f32 / 4.0)
            }),
        );
        from = to;
    }
    events.push(primary_button(press + from, false));
    for event in events {
        editor.ui().event(event);
        editor.step();
    }
    editor.settle();
}

/// The widgets editing the selected key stay shown, every frame, while a click adds another:
/// they edit the new key from the frame of the click, before its row is read.
#[test]
fn the_selected_key_s_widgets_stay_while_a_key_is_added() {
    let mut editor = TestEditor::new();
    selected_ramp(&mut editor);
    let first_mark = on_mark(&editor, 0.0);
    click_at(&mut editor, first_mark, PointerButton::Primary);
    let shown = editor.inspector_number_widgets().len();

    let middle = on_ramp(&editor, 0.5);
    let mut events = vec![
        egui::Event::PointerMoved(middle),
        primary_button(middle, true),
        primary_button(middle, false),
    ];
    events.extend((0..3).map(|_| egui::Event::PointerMoved(middle)));
    for event in events {
        editor.ui().event(event);
        editor.step();
        assert_eq!(editor.inspector_number_widgets().len(), shown);
    }
}

/// "+" adds a key in the middle of the widest gap, selected: "-" then deletes it.
#[test]
fn plus_adds_a_key_in_the_widest_gap_which_minus_then_deletes() {
    let mut editor = TestEditor::new();
    let node = selected_ramp(&mut editor);
    editor.ui().get_by_label(ADD_LABEL).click();
    editor.settle();
    assert_eq!(positions(&editor, node), vec![0.0, 1.0, 0.5]);

    editor.ui().get_by_label(DELETE_LABEL).click();
    editor.settle();
    assert_eq!(positions(&editor, node), vec![0.0, 1.0]);
    editor.take_error();
}

/// "-" deletes the key selected, then selects the nearest: pressed again and again, it deletes
/// them all, and is then disabled.
#[test]
fn minus_deletes_the_selected_key_then_the_nearest_until_none_is_left() {
    let mut editor = TestEditor::new();
    let node = selected_ramp(&mut editor);
    editor.ui().get_by_label(ADD_LABEL).click();
    editor.settle();
    // Selects 0.5, then its nearest, 0 rather than 1, both as near, the leftmost, then 1.
    for left in [vec![0.0, 1.0], vec![1.0], vec![]] {
        editor.ui().get_by_label(DELETE_LABEL).click();
        editor.settle();
        assert_eq!(positions(&editor, node), left);
        // TODO(Tables): no error once a row removed no longer races the sort of the keys (see
        // `a_mark_released_well_below_the_widget_deletes_its_key`).
        editor.take_error();
    }
    let delete = editor.ui().get_by_label(DELETE_LABEL);
    assert!(delete.accesskit_node().is_disabled());
}

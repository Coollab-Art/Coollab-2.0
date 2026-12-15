//! Editing a Switcher scene through its commands: its clips, its layers and their values, each
//! undone, and what a project keeps of it.

use super::{redo, undo};
use crate::command::commands::graph::SetSlotValue;
use crate::command::commands::scene::{Add, NewScene};
use crate::command::commands::switcher::{
    AddLayer, FillCell, MoveClip, MoveLayer, RemoveClip, RemoveLayer, SetColumns,
};
use crate::command::{Command, CommandCompletion};
use crate::document::test_support::entry_id;
use crate::document::{GridCell, NodeId, PlacementAt, SceneId, layer_node_id};
use crate::test_harness::TestEditor;
use coollab_formats::{LayerId, SELECTION_INPUT, blend_input, selection_options, transition_input};
use slots::prelude::{EnumValue, Value};
use slots::{SlotId, SlotPath};

/// A new Switcher scene, and its one layer.
pub(super) fn add_switcher(editor: &mut TestEditor) -> (SceneId, LayerId) {
    let answer = editor.run_command_json(Add {
        scene: NewScene::Switcher,
    });
    let scene: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    editor.settle();
    let layers = editor.document().switcher(scene).unwrap().layers();
    let [layer] = layers.keys().copied().collect::<Vec<_>>()[..] else {
        panic!("a new Switcher has one layer");
    };
    (scene, layer)
}

/// Fills `cell` of the Switcher `scene` with a clip of the test library's `name`.
pub(super) fn fill(editor: &mut TestEditor, scene: SceneId, cell: GridCell, name: &str) -> NodeId {
    let answer = editor.run_command_json(FillCell {
        scene,
        cell,
        place: entry_id(name).into(),
    });
    editor.settle();
    serde_json::from_value(answer["clip"].clone()).unwrap()
}

fn is_unavailable(editor: &mut TestEditor, command: impl Command + 'static) -> bool {
    matches!(
        editor.try_run_boxed_command(Box::new(command)),
        Ok(CommandCompletion::Unavailable { .. })
    )
}

fn cell_of(editor: &TestEditor, clip: NodeId) -> Option<GridCell> {
    let scene = editor.document().scene_of(clip)?;
    let switcher = editor.document().switcher(scene)?;
    Some(switcher.clips().get(&clip)?.cell)
}

/// A new Switcher has columns and a layer whose transition and blend are nested in it.
#[test]
fn a_new_switcher_has_a_layer_with_a_transition_and_a_blend() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let switcher = editor.document().switcher(scene).unwrap();
    assert!(switcher.column_count() > 0);
    let nested = &switcher.layers()[&layer].nested;
    assert!(nested.contains_key(&transition_input()) && nested.contains_key(&blend_input()));
    for held in nested.values() {
        let at = editor
            .document()
            .placement(NodeId::placing(held.placement.id));
        assert!(at.unwrap().derived().interface().is_some());
    }
}

/// A clip filled, moved and removed, each undone and redone.
#[test]
fn a_clip_is_filled_moved_and_removed_each_undone() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let first = GridCell { layer, column: 0 };
    let clip = fill(&mut editor, scene, first, "generator.fs");
    let view = editor.document().placement(clip).unwrap();
    assert_eq!(
        view.at,
        PlacementAt::InCell {
            scene,
            layer,
            column: 0
        }
    );
    // A filled cell takes no other clip.
    let again = FillCell {
        scene,
        cell: first,
        place: entry_id("generator.fs").into(),
    };
    assert!(is_unavailable(&mut editor, again));

    let second = GridCell { layer, column: 2 };
    editor.run_command(MoveClip { clip, to: second }).unwrap();
    assert_eq!(cell_of(&editor, clip), Some(second));
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(first));
    redo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(second));

    editor.run_command(RemoveClip { clip }).unwrap();
    assert_eq!(cell_of(&editor, clip), None);
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(second));

    undo(&mut editor); // The move.
    undo(&mut editor); // The fill.
    assert_eq!(cell_of(&editor, clip), None);
}

/// A layer added, moved and removed, its clips with it, each undone.
#[test]
fn a_layer_is_added_moved_and_removed_each_undone() {
    let mut editor = TestEditor::new();
    let (scene, bottom) = add_switcher(&mut editor);
    let answer = editor.run_command_json(AddLayer { scene, name: None });
    let top: LayerId = serde_json::from_value(answer["layer"].clone()).unwrap();
    editor.settle();
    let stacked = |editor: &TestEditor| -> Vec<LayerId> {
        let switcher = editor.document().switcher(scene).unwrap();
        switcher
            .stacked_layers()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    };
    assert_eq!(stacked(&editor), vec![bottom, top]);

    editor.run_command(MoveLayer { layer: top, to: 0 }).unwrap();
    assert_eq!(stacked(&editor), vec![top, bottom]);
    undo(&mut editor);
    assert_eq!(stacked(&editor), vec![bottom, top]);

    let clip = fill(
        &mut editor,
        scene,
        GridCell {
            layer: top,
            column: 1,
        },
        "generator.fs",
    );
    editor.run_command(RemoveLayer { layer: top }).unwrap();
    assert_eq!(stacked(&editor), vec![bottom]);
    assert_eq!(cell_of(&editor, clip), None);
    undo(&mut editor);
    assert_eq!(stacked(&editor), vec![bottom, top]);
    assert_eq!(
        cell_of(&editor, clip),
        Some(GridCell {
            layer: top,
            column: 1
        })
    );

    undo(&mut editor); // The fill.
    undo(&mut editor); // The layer.
    assert_eq!(stacked(&editor), vec![bottom]);
}

/// The columns holding a clip stay.
#[test]
fn a_column_holding_a_clip_is_not_removed() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    fill(
        &mut editor,
        scene,
        GridCell { layer, column: 2 },
        "generator.fs",
    );
    assert!(is_unavailable(&mut editor, SetColumns { scene, count: 2 }));
    editor.run_command(SetColumns { scene, count: 3 }).unwrap();
    assert_eq!(editor.document().switcher(scene).unwrap().column_count(), 3);
}

/// A column set on a layer's selection as any value is set: what its simulation reads.
#[test]
fn a_column_is_selected_through_the_layer_selection() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = (editor.document().switcher(scene).unwrap().settings())
        .columns
        .clone();
    let second = Value::Enum(EnumValue::from_option(&selection_options(&columns)[2]));
    let node = layer_node_id(layer);
    editor
        .run_command(SetSlotValue {
            node,
            slot: SlotId::new(SELECTION_INPUT).unwrap(),
            value: Some(second.clone()),
        })
        .unwrap();
    let selection = SlotPath::of_slot(SlotId::new(SELECTION_INPUT).unwrap());
    let values = editor.document().input_values(node).unwrap();
    let (read, _) = values.unwired_value(&selection).unwrap();
    assert_eq!(read.into_owned(), second);
    assert!(
        editor
            .document()
            .unwired_input_key(node, &SlotId::new(SELECTION_INPUT).unwrap())
            .is_some()
    );
}

/// A Switcher's clips and layers are there after a restart.
#[test]
fn a_switcher_is_there_after_a_restart() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    fill(
        &mut editor,
        scene,
        GridCell { layer, column: 1 },
        "generator.fs",
    );
    let before = editor.document().to_switcher(scene).unwrap();

    let editor = editor.restart();
    assert_eq!(editor.document().to_switcher(scene).unwrap(), before);
}

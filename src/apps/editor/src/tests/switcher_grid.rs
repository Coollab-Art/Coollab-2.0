//! A Switcher scene through its grid, its thumbnails and the controllers: what a click on a cell
//! does, a pad selecting a cell, and a mapping onto a hidden clip's value.

use super::switcher::{add_switcher, columns, fill};
use super::{click_label, is_shown, undo};
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::{AddNode, ConnectToOutput, SetSlotValue};
use crate::command::commands::scene::{Add, NewScene, Show};
use crate::command::commands::switcher::FillCell;
use crate::command::commands::{Placing, SceneToRun, controllers, virtual_controller};
use crate::document::test_support::entry_id;
use crate::document::{GridCell, HolderId, NodeId, SceneId, ValueAddress};
use crate::node_graph::{GridSelection, ViewSelection, cell_label};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use control::{Action, ButtonAction, ControlKind, VirtualController};
use coollab_formats::{
    GraphTemplate, GridColumnId, LayerId, SELECTION_INPUT, selection_input_id, selection_value,
};
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use slots::prelude::Value;
use slots::{SlotId, SlotPath};
use std::time::Duration;

/// What the layer `layer` selects.
fn selection_of(editor: &TestEditor, layer: LayerId) -> Value {
    value_of(editor, layer, SELECTION_INPUT)
}

/// The value the input `slot` of `id` takes while nothing is wired into it.
fn value_of(editor: &TestEditor, id: impl Into<HolderId>, slot: &str) -> Value {
    let values = editor.document().input_values(id).unwrap();
    let path = SlotPath::of_slot(SlotId::new(slot).unwrap());
    let (value, _) = values.unwired_value(&path).unwrap();
    value.into_owned()
}

/// Has `layer` show `column`.
fn select(editor: &mut TestEditor, scene: SceneId, layer: LayerId, column: GridColumnId) {
    let value = Some(selection_value(
        &settings_columns(editor, scene),
        Some(column),
    ));
    editor
        .run_command(SetSlotValue {
            holder: layer.into(),
            slot: selection_input_id(),
            value,
        })
        .unwrap();
    editor.settle();
}

fn settings_columns(editor: &TestEditor, scene: SceneId) -> Vec<coollab_formats::GridColumn> {
    let switcher = editor.document().switcher(scene).unwrap();
    switcher.settings().columns.clone()
}

/// What the grid labels `cell`.
fn label_of(editor: &TestEditor, scene: SceneId, cell: GridCell) -> String {
    let layer = editor.document().name_of(cell.layer).unwrap();
    let switcher = editor.document().switcher(scene).unwrap();
    let column = switcher.settings().column_label(cell.column).unwrap();
    cell_label(&layer, &column)
}

fn press_button(editor: &mut TestEditor, button: usize) {
    for pressed in [true, false] {
        editor
            .run_command(virtual_controller::PressButton { button, pressed })
            .unwrap();
        editor.settle();
    }
}

/// A click on a clip has its layer show it, and the Inspector show the clip.
#[test]
fn a_click_on_a_clip_has_its_layer_show_it() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let cell = GridCell {
        layer,
        column: columns[1],
    };
    let clip = fill(&mut editor, scene, cell, "generator.fs");
    let label = label_of(&editor, scene, cell);
    click_label(&mut editor, &label);
    let expected = selection_value(&settings_columns(&editor, scene), Some(columns[1]));
    assert_eq!(selection_of(&editor, layer), expected);
    assert_eq!(grid_selection(&editor), Some(GridSelection::Clip(clip)));
}

/// Undoing an edit of a layer selects that layer on the grid, wherever the selection was.
#[test]
fn undoing_an_edit_of_a_layer_selects_it() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let clip = fill(
        &mut editor,
        scene,
        GridCell {
            layer,
            column: columns[0],
        },
        "generator.fs",
    );
    select(&mut editor, scene, layer, columns[1]);
    editor
        .run_command(Select {
            nodes: [clip].into_iter().collect(),
            wires: Default::default(),
        })
        .unwrap();
    assert_eq!(grid_selection(&editor), Some(GridSelection::Clip(clip)));
    undo(&mut editor);
    assert_eq!(grid_selection(&editor), Some(GridSelection::Layer(layer)));
}

/// What the grid of the Switcher shown selects.
pub(super) fn grid_selection(editor: &TestEditor) -> Option<GridSelection> {
    match editor.node_graph().selection(editor.document()) {
        ViewSelection::Grid(selected) => selected,
        ViewSelection::Canvas(_) => panic!("a Switcher is shown"),
    }
}

/// A click on an empty cell opens the nodes menu, listing only image scenes, its pick filling
/// the cell.
#[test]
fn a_click_on_an_empty_cell_fills_it_from_the_nodes_menu() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let cell = GridCell {
        layer,
        column: columns(&editor, scene)[0],
    };
    let label = label_of(&editor, scene, cell);
    click_label(&mut editor, &label);
    assert!(is_shown(&editor, "generator"));
    // A Brick of a number is no image to show.
    assert!(!is_shown(&editor, "Sine"));
    click_label(&mut editor, "generator");
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(switcher.clips_in(cell).count(), 1);
}

/// A clip dragged onto an empty cell moves there; dragged back onto its own cell, it stays; onto
/// another clip's cell, the two swap. Each drop is one undo entry.
#[test]
fn a_clip_dragged_moves_to_an_empty_cell_and_swaps_with_another_clip() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let cell = |column| GridCell { layer, column };
    let clip = fill(&mut editor, scene, cell(columns[0]), "generator.fs");
    let other = fill(&mut editor, scene, cell(columns[2]), "generator.fs");
    let cell_of =
        |editor: &TestEditor, clip| editor.document().switcher(scene).unwrap().clips()[&clip].cell;

    drag_cell(&mut editor, scene, &[cell(columns[0]), cell(columns[1])]);
    assert_eq!(cell_of(&editor, clip), cell(columns[1]));
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), cell(columns[0]));

    drag_cell(
        &mut editor,
        scene,
        &[cell(columns[0]), cell(columns[1]), cell(columns[0])],
    );
    assert_eq!(cell_of(&editor, clip), cell(columns[0]));
    assert!(editor.take_error().is_none());

    drag_cell(&mut editor, scene, &[cell(columns[0]), cell(columns[2])]);
    assert_eq!(cell_of(&editor, clip), cell(columns[2]));
    assert_eq!(cell_of(&editor, other), cell(columns[0]));
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), cell(columns[0]));
    assert_eq!(cell_of(&editor, other), cell(columns[2]));
}

/// Presses on the first of `cells` of the Switcher `scene`'s grid, drags through the others, and
/// releases on the last.
fn drag_cell(editor: &mut TestEditor, scene: SceneId, cells: &[GridCell]) {
    let centers: Vec<Pos2> = (cells.iter())
        .map(|&cell| {
            let label = label_of(editor, scene, cell);
            editor.ui().get_by_label(&label).rect().center()
        })
        .collect();
    editor.drag_through(centers[0], &centers[1..]);
}

/// A pad mapped from a cell's menu has its layer show the cell's column.
#[test]
fn a_pad_selects_a_cell() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    select(&mut editor, scene, layer, columns[0]);
    let value = selection_value(&settings_columns(&editor, scene), Some(columns[2]));
    editor
        .run_command(controllers::Map {
            target: ValueAddress::Input {
                holder: layer.into(),
                slot: selection_input_id(),
            },
            control: VirtualController::control(ControlKind::Button(0)),
            action: Some(Action::Button(ButtonAction::Set(value.clone()))),
        })
        .unwrap();
    press_button(&mut editor, 0);
    assert_eq!(selection_of(&editor, layer), value);
}

/// A control mapped onto a value of a layer drives nothing while the preview shows another scene,
/// placing no Switcher, until its Switcher is shown.
#[test]
fn a_mapping_onto_a_layer_drives_it_only_while_its_switcher_is_previewed() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    select(&mut editor, scene, layer, columns[0]);
    let before = selection_of(&editor, layer);
    let value = selection_value(&settings_columns(&editor, scene), Some(columns[2]));
    editor
        .run_command(controllers::Map {
            target: ValueAddress::Input {
                holder: layer.into(),
                slot: selection_input_id(),
            },
            control: VirtualController::control(ControlKind::Button(0)),
            action: Some(Action::Button(ButtonAction::Set(value.clone()))),
        })
        .unwrap();
    let other = editor.add_blank_graph_scene();
    editor.run_command(Show { scene: other }).unwrap();
    press_button(&mut editor, 0);
    assert_eq!(selection_of(&editor, layer), before);

    editor.run_command(Show { scene }).unwrap();
    press_button(&mut editor, 0);
    assert_eq!(selection_of(&editor, layer), value);
}

/// A control mapped onto a value of a clip its layer hides drives nothing, until its layer shows
/// it.
#[test]
fn a_mapping_onto_a_hidden_clip_drives_it_once_shown() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let cell = |column| GridCell { layer, column };
    fill(&mut editor, scene, cell(columns[0]), "generator.fs");
    let hidden = fill(&mut editor, scene, cell(columns[1]), "modes.fs");
    select(&mut editor, scene, layer, columns[0]);
    editor
        .run_command(controllers::Map {
            target: ValueAddress::Input {
                holder: hidden.into(),
                slot: SlotId::new("mode").unwrap(),
            },
            control: VirtualController::control(ControlKind::Button(0)),
            action: None,
        })
        .unwrap();
    let before = value_of(&editor, hidden, "mode");
    press_button(&mut editor, 0);
    assert_eq!(value_of(&editor, hidden, "mode"), before);

    select(&mut editor, scene, layer, columns[1]);
    press_button(&mut editor, 0);
    assert_ne!(value_of(&editor, hidden, "mode"), before);
}

/// A generator's thumbnail shows it at 1 s, and a new one follows its edits once they settled;
/// an effect gets none.
#[test]
fn a_generator_s_thumbnail_follows_its_edits() {
    let mut editor = TestEditor::new();
    let answer = editor.run_command_json(Add {
        scene: NewScene::Graph {
            template: GraphTemplate::ImageGenerator,
        },
    });
    let generator: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    // Its Output shows a generator: an Output nothing is wired into does not compile.
    let shown = add_node(&mut editor, generator);
    editor
        .run_command(ConnectToOutput { node: Some(shown) })
        .unwrap();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    editor
        .run_command(FillCell {
            scene,
            cell: GridCell {
                layer,
                column: columns[0],
            },
            place: Placing::Scene(SceneToRun::Scene(generator)),
        })
        .unwrap();
    let effect_clip = fill(
        &mut editor,
        scene,
        GridCell {
            layer,
            column: columns[1],
        },
        "post.fs",
    );
    editor.step_until("the thumbnail rendered", |editor| {
        editor.thumbnails().rendered_at(generator).is_some()
    });
    let rendered_at = editor.thumbnails().rendered_at(generator).unwrap();
    let off_by = rendered_at.current_time_in_nanoseconds - 1_000_000_000;
    assert!(off_by.abs() < 1_000_000, "rendered at {rendered_at:?}");
    let effect = (editor.document().placement(effect_clip))
        .and_then(|placed| placed.placement.placed.scene())
        .unwrap();
    assert!(editor.thumbnails().rendered_at(effect).is_none());

    let first = editor.thumbnails().shown_version(generator);
    add_node(&mut editor, generator);
    editor.settle();
    editor.advance(Duration::from_secs(1));
    editor.step_until("a new thumbnail rendered", |editor| {
        editor.thumbnails().shown_version(generator) != first
    });
}

/// A thumbnail reads its scene again only once the document moved, and stays for a while after
/// no cell shows it any more.
#[test]
fn a_thumbnail_is_kept_a_while_unshown_and_read_only_once_the_document_moved() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let clip = fill(
        &mut editor,
        scene,
        GridCell {
            layer,
            column: columns[0],
        },
        "generator.fs",
    );
    let generator = (editor.document().placement(clip))
        .and_then(|placed| placed.placement.placed.scene())
        .unwrap();
    editor.step_until("the thumbnail rendered", |editor| {
        editor.thumbnails().shown_version(generator).is_some()
    });
    editor.settle();
    let reads = editor.thumbnails().scene_reads();
    for _ in 0..5 {
        editor.step();
    }
    assert_eq!(editor.thumbnails().scene_reads(), reads);

    let other = editor.add_blank_graph_scene();
    editor.run_command(Show { scene: other }).unwrap();
    editor.settle();
    assert!(editor.thumbnails().is_kept(generator));
    editor.advance(Duration::from_secs(60));
    editor.step();
    assert!(!editor.thumbnails().is_kept(generator));
}

/// Places the test library's generator in `scene`.
fn add_node(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    editor.node(AddNode {
        placing: entry_id("generator.fs").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    })
}

//! Scenes picked for a function input: the dropdown lists the scenes that fit
//! it, a pick is an authored edit that recompiles and is saved with the
//! project, and a picked scene gone is an error on the UiNode. Placed on
//! the test built-ins - Call on each row, its function picked, and Double x
//! and Double z to pick - and on Filter, its predicate picked.

use super::particles::{add_particle_scene, place_spray};
use super::tables::{authored, cell, new_table, node_placing};
use super::{built_in, click_label, is_shown, place, reload_entries, replaced, selection, undo};
use crate::command::CommandCompletion;
use crate::command::commands::SceneToRun;
use crate::command::commands::graph::{
    self, AddNode, CollapseIntoInput, Connect, PickScene, SetSlotValue,
};
use crate::command::commands::{canvas, scene, table};
use crate::document::test_support::{DISK_BRICK, brick_entry, entry_id, input};
use crate::document::{NodeId, SceneId, input_id, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use runtime::{AuthoredId, Data};
use slots::prelude::{LengthValue, NumberValue, Value};
use slots::{SlotId, ValueType};
use std::collections::BTreeSet;
use utils::ErrorKind;

/// Places Call on each row, built in, and answers it; with `wired`, after a
/// new table wired into it, selected, and answers the table's scene too: its
/// `y` made a text, so that `x` is its one number, which a scene reading one
/// number reads.
fn on_each_row(editor: &mut TestEditor, wired: bool) -> (NodeId, Option<SceneId>) {
    let (on_each_row, table) = placed(editor, "test.on_each_row", wired);
    if let Some(scene) = table {
        editor
            .run_command(table::SetColumn {
                scene,
                column: SlotId::new("y").unwrap(),
                name: "y".to_owned(),
                value_type: ValueType::Text,
                alpha: None,
                role: None,
            })
            .unwrap();
        editor.settle();
    }
    (on_each_row, table)
}

/// Places the built-in scene `id`, as [`on_each_row`] does.
fn placed(editor: &mut TestEditor, id: &str, wired: bool) -> (NodeId, Option<SceneId>) {
    let table = wired.then(|| new_table(editor));
    let on_each_row = editor.node(AddNode {
        placing: built_in(id).into(),
        place_at: PlaceAt::Free {
            scene: editor.shown_scene(),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    editor.settle();
    // Previewed once placed: nothing is wired into it, nor picked for it.
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), ErrorKind::User);
    }
    if let Some(table) = table {
        let table_output = editor.document().interface(table).unwrap().outputs[0]
            .contract
            .id
            .clone();
        editor
            .run_command(Connect {
                from: egui_noodle::OutPin {
                    node: node_placing(editor, table),
                    output: output_id(table_output.as_str()),
                },
                to: input(on_each_row, "table"),
                quick_fix: None,
            })
            .unwrap();
        super::render_node(editor, on_each_row);
        editor.settle();
    }
    (on_each_row, table)
}

/// What the dropdown of the function input of `node` lists, by name.
fn listed(editor: &TestEditor, node: NodeId) -> Vec<String> {
    let inputs = editor.document().function_inputs(node);
    (inputs[0].fitting_scenes(editor.document(), editor.scene_library()))
        .into_iter()
        .map(|scene| scene.name)
        .collect()
}

/// Picks `scene` for the function input of `node`.
fn pick(editor: &mut TestEditor, node: NodeId, scene: SceneToRun) {
    let pick = pick_scene(editor, node, scene);
    editor.run_command(pick).unwrap();
    editor.settle();
}

/// The command picking `scene` for the function input of `node`.
fn pick_scene(editor: &TestEditor, node: NodeId, scene: SceneToRun) -> PickScene {
    let slot = {
        let derived = editor.document().derived(node).unwrap();
        let slot = derived.inputs_called_on_rows().next().unwrap();
        slot.contract.id.to_string()
    };
    PickScene { node, slot, scene }
}

/// The numbers the preview's output column holds.
fn preview_values(editor: &mut TestEditor) -> Vec<f64> {
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let [Data::Buffer(column)] = &outputs[..] else {
        panic!("the preview outputs one column, not {outputs:?}");
    };
    numbers(column)
}

fn numbers(column: &runtime::BufferData) -> Vec<f64> {
    (0..column.known_len().unwrap())
        .map(|row| match column.element_value(row).unwrap() {
            Value::Number(NumberValue(number)) => number,
            other => panic!("a column of numbers holds {other:?}"),
        })
        .collect()
}

/// The project's copy of the scene picked for `node`'s function: the scene of the placement
/// nested in it.
fn picked(editor: &TestEditor, node: NodeId) -> SceneId {
    let document = editor.document();
    let nested = document.nested_in_inputs_of(node).unwrap();
    let (_, nested) = nested.iter().next().unwrap();
    nested.placement.placed.scene().unwrap()
}

/// The dropdown lists the scenes reading what a row of the Table wired in
/// has and giving a number - x greater than y too, a Bool being a number
/// (`292-Bool Wires.md`): of a Table of the number `x` and the text `y`,
/// Double x, never Double z, reading an angle, nor x greater than y, reading
/// two numbers, nor a scene giving an image or a Table. Before a Table is
/// wired, any scene reading single values.
#[test]
fn the_dropdown_lists_only_the_scenes_fitting_the_slot() {
    let mut editor = TestEditor::new();
    let (unwired, _) = on_each_row(&mut editor, false);
    assert_eq!(
        listed(&editor, unwired),
        ["Double x", "Double z", "x greater than y"]
    );
    // Test editors run one at a time.
    drop(editor);

    let mut editor = TestEditor::new();
    let (on_each_row, _) = on_each_row(&mut editor, true);
    // Nothing picked yet: the compile says so.
    assert_eq!(editor.take_error().unwrap().kind(), ErrorKind::User);
    assert_eq!(listed(&editor, on_each_row), ["Double x"]);
    // A scene that does not fit is refused, whoever asks.
    let pick = pick_scene(&editor, on_each_row, built_in("test.double_z").into());
    let refused = editor.try_run_command(pick).unwrap();
    assert!(matches!(refused, CommandCompletion::Unavailable { .. }));
}

/// Picking a scene recompiles the UiNode, which calls it on each row; the
/// copy the pick made is what the dropdown lists from then on.
#[test]
fn a_picked_scene_is_called_on_each_row() {
    let mut editor = TestEditor::new();
    let (on_each_row, table) = on_each_row(&mut editor, true);
    let table = table.unwrap();
    // Nothing picked yet: the compile says so, on the UiNode.
    let error = editor.take_error().unwrap();
    assert_eq!(error.kind(), ErrorKind::User);
    assert_eq!(error.find::<AuthoredId>(), Some(&on_each_row.as_authored()));

    let compiles = editor.compiles_ended();
    pick(&mut editor, on_each_row, built_in("test.double_x").into());
    assert!(editor.compiles_ended() > compiles);
    let rows = authored(&editor, table).rows.len();
    let doubled: Vec<f64> = (0..rows)
        .map(|row| 2.0 * cell(&editor, table, row, "x").parse::<f64>().unwrap())
        .collect();
    assert_eq!(preview_values(&mut editor), doubled);

    // The library entry stands for the project's copy of it.
    let inputs = editor.document().function_inputs(on_each_row);
    let fitting = inputs[0].fitting_scenes(editor.document(), editor.scene_library());
    let double_x: SceneToRun = built_in("test.double_x").into();
    assert_eq!(
        fitting
            .iter()
            .filter(|scene| scene.scene == double_x)
            .count(),
        1
    );
}

/// A wire the graph hides into the function input - from an output its
/// source no longer has - leaves its dropdown offered, and a pick there
/// replaces it rather than failing as a wire into a wired input.
#[test]
fn a_pick_replaces_a_hidden_wire_into_its_input() {
    let mut editor = TestEditor::new();
    let (on_each_row, _) = on_each_row(&mut editor, false);
    let source = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let slot = pick_scene(&editor, on_each_row, built_in("test.double_x").into()).slot;
    editor
        .run_command(Connect {
            from: egui_noodle::OutPin {
                node: source,
                output: output_id("an output it does not have"),
            },
            to: egui_noodle::InPin {
                node: on_each_row,
                input: input_id(&slot),
            },
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    pick(&mut editor, on_each_row, built_in("test.double_x").into());
    picked(&editor, on_each_row);
}

/// A picked scene deleted leaves an error on the UiNode, which the user
/// fixes by picking another.
#[test]
fn a_picked_scene_gone_is_an_error_on_its_node() {
    let mut editor = TestEditor::new();
    let (on_each_row, _) = on_each_row(&mut editor, true);
    editor.take_error();
    pick(&mut editor, on_each_row, built_in("test.double_x").into());
    editor
        .run_command(scene::Delete {
            scene: picked(&editor, on_each_row),
        })
        .unwrap();
    editor.settle();
    let error = editor.take_error().unwrap();
    assert_eq!(error.kind(), ErrorKind::User);
    assert_eq!(error.find::<AuthoredId>(), Some(&on_each_row.as_authored()));
}

/// Filter, built in, on a table of `x` and `y`: its dropdown lists the
/// predicates reading what a row has and giving a Bool - x greater than y,
/// never a doubling, which gives a number - and, one picked, the preview
/// keeps the rows it is true of.
#[test]
fn a_filter_keeps_the_rows_its_picked_predicate_is_true_of() {
    let mut editor = TestEditor::new();
    let (filter, table) = placed(&mut editor, "table.filter", true);
    let table = table.unwrap();
    // Nothing picked yet: the compile says so.
    assert_eq!(editor.take_error().unwrap().kind(), ErrorKind::User);
    assert_eq!(listed(&editor, filter), ["x greater than y"]);

    pick(
        &mut editor,
        filter,
        built_in("test.x_greater_than_y").into(),
    );
    let rows = authored(&editor, table).rows.len();
    let cell = |row, column| cell(&editor, table, row, column).parse::<f64>().unwrap();
    let kept: Vec<f64> = (0..rows)
        .filter(|&row| cell(row, "x") > cell(row, "y"))
        .map(|row| cell(row, "x"))
        .collect();
    assert!(
        !kept.is_empty() && kept.len() < rows,
        "{kept:?} of {rows} rows"
    );
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let Data::Buffer(xs) = &outputs[0] else {
        panic!("a Table's column is a buffer, not {:?}", outputs[0]);
    };
    assert_eq!(numbers(xs), kept);
}

/// A node wired into the predicate of a Filter is called as it, as a picked scene is: the wire
/// passes its scene.
#[test]
fn a_node_wired_into_a_filter_s_predicate_is_called_on_each_row() {
    let mut editor = TestEditor::new();
    let (filter, table) = placed(&mut editor, "table.filter", true);
    let table = table.unwrap();
    editor.take_error();
    let predicate = editor.node(AddNode {
        placing: built_in("test.x_greater_than_y").into(),
        place_at: PlaceAt::Free {
            scene: editor.shown_scene(),
            top_left: Pos2::new(0.0, 300.0),
        },
        input: None,
    });
    editor
        .run_command(Connect {
            from: egui_noodle::OutPin {
                node: predicate,
                output: output_id("passes"),
            },
            to: input(filter, "predicate"),
            quick_fix: None,
        })
        .unwrap();
    super::render_node(&mut editor, filter);
    editor.settle();
    assert!(editor.take_error().is_none());
    let rows = authored(&editor, table).rows.len();
    let cell = |row, column| cell(&editor, table, row, column).parse::<f64>().unwrap();
    let kept: Vec<f64> = (0..rows)
        .filter(|&row| cell(row, "x") > cell(row, "y"))
        .map(|row| cell(row, "x"))
        .collect();
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let Data::Buffer(xs) = &outputs[0] else {
        panic!("a Table's column is a buffer, not {:?}", outputs[0]);
    };
    assert_eq!(numbers(xs), kept);
}

/// A pick is saved with the project: it is there again after a restart,
/// still called.
#[test]
fn a_pick_is_there_again_after_a_restart() {
    let mut editor = TestEditor::new();
    let (on_each_row, _) = on_each_row(&mut editor, true);
    editor.take_error();
    pick(&mut editor, on_each_row, built_in("test.double_x").into());
    let values = preview_values(&mut editor);
    let copy = picked(&editor, on_each_row);

    let mut editor = editor.restart();
    assert_eq!(picked(&editor, on_each_row), copy);
    super::render_node(&mut editor, on_each_row);
    editor.settle();
    assert_eq!(preview_values(&mut editor), values);
}

/// Picks the library's `entry` for the input `slot` of `node`.
fn pick_entry(editor: &mut TestEditor, node: NodeId, slot: &str, entry: &str) {
    editor
        .run_command(PickScene {
            node,
            slot: slot.to_owned(),
            scene: entry_id(entry).into(),
        })
        .unwrap();
    editor.settle();
}

/// The placement nested in the input `slot` of `holder`.
fn owned(editor: &TestEditor, holder: NodeId, slot: &str) -> NodeId {
    let slot = SlotId::new(slot).unwrap();
    editor.document().owned_at(holder, &slot).unwrap()
}

/// The value set on the input `slot` of `node`.
fn slot_value(editor: &TestEditor, node: NodeId, slot: &str) -> Option<Value> {
    let values = editor.document().input_values(node).unwrap();
    values.slot_value(input_id(slot)).cloned()
}

/// The project's scene the UiNode or the nested placement `node` places.
fn scene_placed(editor: &TestEditor, node: NodeId) -> Option<SceneId> {
    editor.document().stored_kind(node).unwrap().scene()
}

/// An Outline whose shape is a Square picked, its size edited.
fn outline_of_an_edited_square(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let outline = place(editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    pick_entry(editor, outline, "shape", "Bricks/Square.clbbrick");
    let square = owned(editor, outline, "shape");
    editor
        .run_command(SetSlotValue {
            holder: square.into(),
            slot: SlotId::new("size").unwrap(),
            value: Some(QUARTER),
        })
        .unwrap();
    editor.settle();
    (outline, square)
}

const QUARTER: Value = Value::Length(LengthValue(0.25));

/// What the UiNode `copy`, a copy of an Outline of `square`, owns for its shape: a copy of
/// `square`, placing its scene, its size as edited, hidden - never selected.
fn assert_copied_with_its_square(editor: &TestEditor, copy: NodeId, square: NodeId) {
    let copied = owned(editor, copy, "shape");
    assert_ne!(copied, square);
    assert_eq!(scene_placed(editor, copied), scene_placed(editor, square));
    assert_eq!(slot_value(editor, copied, "size"), Some(QUARTER));
    assert!(!selection(editor).contains(&copied));
}

/// What fails in a placement nested in an input - an Along Path picked, nothing wired into its path, a type no
/// function stands in for - is shown on its holder, the UiNode the canvas shows it inside.
#[test]
fn what_fails_in_a_pick_is_shown_on_its_holder() {
    let mut editor = TestEditor::new();
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Along Path.clbbrick", ALONG_PATH_BRICK)],
    );
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    super::render_node(&mut editor, outline);
    editor.settle();
    assert!(editor.take_error().is_none());

    pick_entry(&mut editor, outline, "shape", "Bricks/Along Path.clbbrick");
    let along_path = owned(&editor, outline, "shape");
    assert!(editor.take_error().is_some());
    while editor.take_error().is_some() {}
    let shown_on = editor.errors.node_errors(editor.document());
    assert!(shown_on.contains_key(&outline), "{shown_on:?}");
    assert!(!shown_on.contains_key(&along_path), "{shown_on:?}");
}

/// A shape along a path: reads a `Number -> Position2D`, which no function stands in for.
const ALONG_PATH_BRICK: &str = r#"
```json5
{
    inputs: [{id: "path", type: {parameters: ["Number"], returns: "Position2D"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return p.y - path(p.x).y;
}
```
"#;

/// The one UiNode selected.
fn selected(editor: &TestEditor) -> NodeId {
    let selected: Vec<NodeId> = selection(editor).into_iter().collect();
    let [node] = selected[..] else {
        panic!("one node selected, not {selected:?}");
    };
    node
}

/// Copied and pasted, or duplicated, a UiNode carries the scene picked for its input and the
/// values set on it, owned by its copy.
#[test]
fn a_copy_carries_its_pick_and_the_values_set_on_it() {
    let mut editor = TestEditor::new();
    let (outline, square) = outline_of_an_edited_square(&mut editor);

    let text = editor.portable_text([outline].into());
    let scene = editor.shown_scene();
    editor
        .run_command(graph::Paste {
            scene,
            at: Pos2::new(0.0, 500.0),
            text,
        })
        .unwrap();
    editor.settle();
    let pasted = selected(&editor);
    assert_ne!(pasted, outline);
    assert_copied_with_its_square(&editor, pasted, square);

    editor
        .run_command(graph::Duplicate {
            nodes: Some([outline].into()),
        })
        .unwrap();
    editor.settle();
    assert_copied_with_its_square(&editor, selected(&editor), square);
    assert!(editor.take_error().is_none());
}

/// A pick is shown inside its holder, never on its own: selecting it, as "Show me where" on its
/// error does, selects its holder.
#[test]
fn selecting_a_pick_selects_its_holder() {
    let mut editor = TestEditor::new();
    let (outline, square) = outline_of_an_edited_square(&mut editor);
    select(&mut editor, square);
    assert_eq!(selected(&editor), outline);
}

/// Selects `node` alone, the Inspector showing it.
fn select(editor: &mut TestEditor, node: NodeId) {
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([node]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
}

/// Whether the wire into the input `slot` of `node` comes from `from`.
fn is_wired_from(editor: &TestEditor, from: NodeId, node: NodeId, slot: &str) -> bool {
    let wire = editor.document().wire_into(input(node, slot));
    wire.is_some_and(|wire| wire.from.node == from)
}

/// The UiNode wired into the input `slot` of `node`, or the placement nested in it.
fn wired_into(editor: &TestEditor, node: NodeId, slot: &str) -> NodeId {
    let document = editor.document();
    let to = input(node, slot);
    (document.wire_into(to).map(|wire| wire.from.node))
        .or_else(|| document.nested_into(to))
        .unwrap()
}

/// A pick expanded into a UiNode of its own takes an id of its own: unwired, its input places its
/// default again, and picking the same scene again places another UiNode beside it.
#[test]
fn a_pick_expanded_then_unwired_leaves_its_input_free_for_the_same_scene() {
    let mut editor = TestEditor::new();
    let (outline, square) = outline_of_an_edited_square(&mut editor);
    editor
        .run_command(graph::ExpandIntoNode { node: square })
        .unwrap();
    editor.settle();
    let expanded = wired_into(&editor, outline, "shape");
    let shape = SlotId::new("shape").unwrap();
    editor
        .run_command(graph::Delete::unplugging(
            editor.document(),
            outline,
            &shape,
        ))
        .unwrap();
    editor.settle();
    assert!(editor.take_error().is_none());

    pick_entry(&mut editor, outline, "shape", "Bricks/Square.clbbrick");
    let picked = owned(&editor, outline, "shape");
    assert_ne!(picked, expanded);
    assert!(editor.document().node(expanded).is_some());
    assert!(editor.take_error().is_none());
}

/// Expanded, the Soft Shape a Sprites places for its sprite sets on its inputs the values the
/// Sprites' default set on it, which then show, and keeps the Particle Shape it owns.
#[test]
fn an_expanded_default_carries_the_values_its_holder_set_as_its_own() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let sprites = editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    editor.settle();
    let soft_shape = owned(&editor, sprites, "sprite");
    let set_by_owner = |editor: &TestEditor, node: NodeId| {
        let placed = editor.document().placement(node).unwrap();
        placed.placement.values_set_by_owner.clone()
    };
    assert!(set_by_owner(&editor, soft_shape).contains_key(&SlotId::new("align").unwrap()));

    editor
        .run_command(graph::ExpandIntoNode { node: soft_shape })
        .unwrap();
    editor.settle();
    let expanded = wired_into(&editor, sprites, "sprite");
    assert!(set_by_owner(&editor, expanded).is_empty());
    assert!(slot_value(&editor, expanded, "align").is_some());
    owned(&editor, expanded, "shape");
    assert!(editor.take_error().is_none());
}

/// Under the pick of an Outline's shape, the Inspector shows the inputs of the Square picked,
/// folded; expanding the Square makes it a node of its own, still wired into the shape, its size
/// kept. Undo hides it inside the Outline again.
#[test]
fn a_pick_is_edited_in_its_holder_s_inspector_and_expanded_into_a_node() {
    let mut editor = TestEditor::new();
    let (outline, square) = outline_of_an_edited_square(&mut editor);
    select(&mut editor, outline);
    assert!(!is_shown(&editor, "Size"));
    click_label(&mut editor, "Inputs of Square");
    assert!(is_shown(&editor, "Size"));

    click_label(&mut editor, "Expand into a node");
    let expanded = wired_into(&editor, outline, "shape");
    assert!(editor.document().placement(square).is_none());
    assert!(editor.document().node(expanded).is_some());
    assert_eq!(slot_value(&editor, expanded, "size"), Some(QUARTER));
    let shape = SlotId::new("shape").unwrap();
    assert!(editor.document().owned_at(outline, &shape).is_none());
    assert!(editor.take_error().is_none());

    undo(&mut editor);
    editor.settle();
    assert_eq!(owned(&editor, outline, "shape"), square);
}

/// A pick is nested in its holder: removing the Outline removes its Square, with no wire left
/// behind, and one undo brings both back, the Square's size as edited.
#[test]
fn a_pick_goes_with_its_holder_and_comes_back_with_it() {
    let mut editor = TestEditor::new();
    let (outline, square) = outline_of_an_edited_square(&mut editor);
    editor
        .run_command(graph::Delete {
            nodes: vec![outline],
            wires: Vec::new(),
            reconnections: Vec::new(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.document().placement(square).is_none());
    assert!(editor.document().wires_of(square).is_empty());
    assert!(editor.take_error().is_none());

    undo(&mut editor);
    editor.settle();
    assert_eq!(owned(&editor, outline, "shape"), square);
    assert_eq!(wired_into(&editor, outline, "shape"), square);
    assert_eq!(slot_value(&editor, square, "size"), Some(QUARTER));
}

/// A Square wired into an Outline's shape alone collapses into it, as if picked there; undo
/// shows it on the canvas again. One wired into two inputs can't be.
#[test]
fn a_node_wired_into_a_function_input_collapses_into_it() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let square = place(
        &mut editor,
        "Bricks/Square.clbbrick",
        Pos2::new(-300.0, 0.0),
    );
    let connect = |editor: &mut TestEditor, to: NodeId| {
        editor
            .run_command(Connect {
                from: egui_noodle::OutPin {
                    node: square,
                    output: output_id("main"),
                },
                to: input(to, "shape"),
                quick_fix: None,
            })
            .unwrap();
        editor.settle();
    };
    connect(&mut editor, outline);
    // The default the shape placed goes with the wire.
    let shape = SlotId::new("shape").unwrap();
    assert!(editor.document().owned_at(outline, &shape).is_none());

    editor
        .run_command(CollapseIntoInput { node: square })
        .unwrap();
    editor.settle();
    let collapsed = owned(&editor, outline, "shape");
    assert_eq!(wired_into(&editor, outline, "shape"), collapsed);
    assert!(editor.document().placement(square).is_none());
    assert!(editor.take_error().is_none());

    undo(&mut editor);
    editor.settle();
    assert!(is_wired_from(&editor, square, outline, "shape"));
    assert!(editor.document().node(square).is_some());
    let other = place(
        &mut editor,
        "Bricks/Outline.clbbrick",
        Pos2::new(300.0, 0.0),
    );
    connect(&mut editor, other);
    let refused = editor
        .try_run_command(CollapseIntoInput { node: square })
        .unwrap();
    assert!(matches!(refused, CommandCompletion::Unavailable { .. }));
}

/// A rule places its input's default and picks another scene in its place as a scene UiNode does:
/// a UiNode it owns, which the particle scene compiles with it.
#[test]
fn a_rule_places_its_default_and_picks_another_in_its_place() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let attract = editor.node(AddNode {
        placing: entry_id("attract.clbbrick").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::new(0.0, 300.0),
        },
        input: None,
    });
    editor.settle();
    assert!(editor.take_error().is_none());
    let scene_of = |editor: &TestEditor, node: NodeId| {
        let scene = scene_placed(editor, node).unwrap();
        editor.document().scene(scene).unwrap().name().to_owned()
    };
    let disk = owned(&editor, attract, "shape");
    assert_eq!(scene_of(&editor, disk), "Disk");

    let compiles = editor.compiles_ended();
    pick_entry(&mut editor, attract, "shape", "Bricks/Square.clbbrick");
    let square = owned(&editor, attract, "shape");
    assert_eq!(scene_of(&editor, square), "Square");
    assert!(editor.compiles_ended() > compiles);
    assert!(editor.take_error().is_none());
}

/// The keys of a scene of keys a function input places are edited under its pick, as those of
/// one placed on its own.
#[test]
fn the_keys_of_a_pick_are_edited_in_its_holder_s_inspector() {
    let mut editor = TestEditor::new();
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Painted.clbbrick", PAINTED_BRICK)],
    );
    let painted = place(&mut editor, "Bricks/Painted.clbbrick", Pos2::ZERO);
    select(&mut editor, painted);
    assert!(!is_shown(&editor, "Keys"));
    click_label(&mut editor, "Inputs of Keyed");
    assert!(is_shown(&editor, "Keys"));
    assert!(editor.take_error().is_none());
}

/// The ramp of a Color Ramp a function input places is drawn under its pick as that of one placed
/// on its own: its holder, left out of the render, does not have to place it.
#[test]
fn the_ramp_of_a_pick_is_drawn_in_its_holder_s_inspector() {
    let mut editor = TestEditor::new();
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Ramped.clbbrick", RAMPED_BRICK)],
    );
    let ramped = place(&mut editor, "Bricks/Ramped.clbbrick", Pos2::ZERO);
    select(&mut editor, ramped);
    click_label(&mut editor, "Inputs of Color Ramp");
    editor.settle();
    let failures = editor.widget_render_failures();
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(editor.widget_renders_shown(), 1);
    assert!(editor.take_error().is_none());
}

/// A Color Ramp passed as a function of a number - placed as a default, or wired by the user -
/// owns nothing for its `t`, which what reads it passes: a Linear Gradient there would show
/// controls doing nothing. Unwired, it places one again, to show its whole ramp.
#[test]
fn a_ramp_passed_as_a_function_owns_nothing_for_its_argument() {
    let mut editor = TestEditor::new();
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Ramped.clbbrick", RAMPED_BRICK)],
    );
    let t = SlotId::new("t").unwrap();
    let ramped = place(&mut editor, "Bricks/Ramped.clbbrick", Pos2::ZERO);
    let default_ramp = owned(&editor, ramped, "color");
    assert_eq!(editor.document().owned_at(default_ramp, &t), None);

    let ramp = place(&mut editor, "Bricks/Color Ramp.clbbrick", Pos2::ZERO);
    assert!(editor.document().owned_at(ramp, &t).is_some());
    editor
        .run_command(Connect {
            from: egui_noodle::OutPin {
                node: ramp,
                output: output_id("main"),
            },
            to: input(ramped, "color"),
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    assert_eq!(editor.document().owned_at(ramp, &t), None);
    undo(&mut editor);
    assert!(editor.document().owned_at(ramp, &t).is_some());
    assert!(editor.take_error().is_none());
}

/// A colour of a number, read through the function wired into its `color`, a Color Ramp by
/// default.
const RAMPED_BRICK: &str = r#"
```json5
{
    inputs: [{id: "color", type: {parameters: ["Number"], returns: {type: "Color", space: "srgb"}}, default: {function: "coollab::Color Ramp"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return color(p.x);
}
```
"#;

/// An image painted by the function of a position wired into its `paint`, a Keyed by default.
const PAINTED_BRICK: &str = r#"
```json5
{
    inputs: [{id: "paint", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, default: {function: "coollab::Keyed"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return paint(p);
}
```
"#;

/// Typing in a pick's dropdown keeps the scenes whose name holds what is typed, and picking one
/// of them picks it.
#[test]
fn typing_in_a_pick_s_dropdown_filters_its_list() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    select(&mut editor, outline);
    editor
        .ui()
        .get_by_role(egui::accesskit::Role::ComboBox)
        .click_accesskit();
    editor.settle();
    assert!(is_shown(&editor, "Rings") && is_shown(&editor, "Square"));

    editor.type_into("Search", "squ");
    assert!(!is_shown(&editor, "Rings"));
    editor.ui().get_by_label("Square").click_accesskit();
    editor.settle();
    let square = owned(&editor, outline, "shape");
    let scene = scene_placed(&editor, square).unwrap();
    assert_eq!(editor.document().scene(scene).unwrap().name(), "Square");
}

/// In a pick's dropdown, Enter picks the first scene its search keeps, and the arrows move what
/// Enter picks.
#[test]
fn enter_in_a_pick_s_dropdown_picks_the_highlighted_scene() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    select(&mut editor, outline);
    let open = |editor: &mut TestEditor| {
        editor
            .ui()
            .get_by_role(egui::accesskit::Role::ComboBox)
            .click_accesskit();
        editor.settle();
    };
    let picked_name = |editor: &TestEditor| {
        let shape = owned(editor, outline, "shape");
        let scene = scene_placed(editor, shape).unwrap();
        editor.document().scene(scene).unwrap().name().to_owned()
    };
    open(&mut editor);
    editor.type_into("Search", "squ");
    editor.ui().key_press(egui::Key::Enter);
    editor.settle();
    assert_eq!(picked_name(&editor), "Square");

    open(&mut editor);
    editor.type_into("Search", "r");
    editor.ui().key_press(egui::Key::Enter);
    editor.settle();
    let first = picked_name(&editor);
    open(&mut editor);
    editor.type_into("Search", "r");
    editor.ui().key_press(egui::Key::ArrowDown);
    editor.ui().key_press(egui::Key::Enter);
    editor.settle();
    assert_ne!(picked_name(&editor), first);
}

/// A new version of the Disk an Outline places for its shape by default renames its output: the
/// default feeds the Outline through the renamed one.
#[test]
fn a_default_whose_new_version_renames_its_output_still_feeds_its_holder() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let renamed = replaced(DISK_BRICK, r#"id: "main""#, r#"id: "distance""#);
    let renamed = replaced(&renamed, "fn main(", "fn distance(");
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Disk.clbbrick", &renamed)],
    );
    editor.settle();
    let disk = owned(&editor, outline, "shape");
    assert_eq!(
        editor.document().nested_output(disk).unwrap(),
        output_id("distance")
    );
    super::render_node(&mut editor, outline);
    assert!(editor.take_error().is_none());
}

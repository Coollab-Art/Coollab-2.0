//! A Blend of colours, a Transition between them: one UiNode whichever scene implements it,
//! picked in its Inspector, named after it, and listed once while browsing the menu.

use super::{add_intrinsic, click_label, is_shown, open_nodes_menu, place, undo};
use crate::command::CommandCompletion;
use crate::command::commands::graph::{AddNode, Connect, PickImplementation, SetSlotValue};
use crate::document::test_support::{entry_id, input, input_ui_node_pin};
use crate::document::{AuthoredId, input_id, output_id};
use crate::placeable::{DanglingWire, PlaceAt, WireToFit};
use crate::test_harness::TestEditor;
use coollab_scenes::Group;
use egui::Pos2;
use egui_noodle::{InputId, OutPin};
use slots::prelude::{PercentageValue, Value};
use slots::{LibraryEntryId, SlotId};

/// Normal, which declares the id projects named Over by.
fn normal() -> LibraryEntryId {
    Group::Blend.default_implementation()
}

/// A Normal blend of two colours, each a Color Value UiNode: its id, and the two colours'.
fn wired_normal(editor: &mut TestEditor) -> (AuthoredId, [AuthoredId; 2]) {
    let scene = editor.add_blank_graph_scene();
    let blend = editor.node(AddNode {
        placing: normal().into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let colours = [Pos2::new(-300.0, 0.0), Pos2::new(-300.0, 200.0)]
        .map(|pos| add_intrinsic(editor, scene, "value.color", pos));
    for (colour, slot) in colours.iter().zip(["over", "under"]) {
        editor
            .run_command(Connect {
                from: input_ui_node_pin(*colour),
                to: input(blend, slot),
                quick_fix: None,
            })
            .unwrap();
    }
    (blend, colours)
}

fn name(editor: &TestEditor, node: AuthoredId) -> String {
    let document = editor.document();
    document
        .node(node)
        .unwrap()
        .payload
        .name(document.entries())
}

fn pick(editor: &mut TestEditor, node: AuthoredId, path: &str) {
    editor
        .run_command(PickImplementation {
            node,
            scene: entry_id(path).into(),
        })
        .unwrap();
}

/// The wires into `node`, each as the UiNode it comes from and the input it goes into.
fn wired_into(editor: &TestEditor, node: AuthoredId) -> Vec<(AuthoredId, InputId)> {
    let wired = (editor.document().wires_of(node).into_iter())
        .filter(|wire| wire.to.node == node)
        .map(|wire| (wire.from.node, wire.to.input))
        .collect();
    sorted(wired)
}

#[test]
fn a_blend_of_colours_is_named_after_its_implementation() {
    let mut editor = TestEditor::new();
    let (blend, _) = wired_normal(&mut editor);
    assert_eq!(name(&editor, blend), "Blend (Normal)");
}

/// Picking another blend keeps the wires into the main pins, moved onto the pins playing their
/// parts - Layered's `top` and `bottom` - and the value of an input of the same id and type; one
/// of another type goes back to its default. Undone in one step.
#[test]
fn picking_another_blend_keeps_its_wires_and_its_values() {
    let mut editor = TestEditor::new();
    let (blend, [over, under]) = wired_normal(&mut editor);
    let opacity = Value::Percentage(PercentageValue(0.25));
    editor
        .run_command(SetSlotValue {
            node: blend,
            slot: SlotId::new("opacity").unwrap(),
            value: Some(opacity.clone()),
        })
        .unwrap();
    let opacity_of = |editor: &TestEditor| {
        let node = &editor.document().node(blend).unwrap().payload;
        node.slot_value(input_id("opacity")).cloned()
    };

    pick(&mut editor, blend, "Bricks/Screen.clbbrick");
    assert_eq!(name(&editor, blend), "Blend (Screen)");
    let as_normal = vec![(over, input_id("over")), (under, input_id("under"))];
    assert_eq!(wired_into(&editor, blend), sorted(as_normal.clone()));
    assert_eq!(opacity_of(&editor), Some(opacity));

    pick(&mut editor, blend, "Bricks/Layered.clbbrick");
    let as_layered = vec![(over, input_id("top")), (under, input_id("bottom"))];
    assert_eq!(wired_into(&editor, blend), sorted(as_layered));
    // Layered's opacity is a Number, no Percentage.
    assert_eq!(opacity_of(&editor), None);

    undo(&mut editor);
    assert_eq!(name(&editor, blend), "Blend (Screen)");
    assert_eq!(wired_into(&editor, blend), sorted(as_normal));
}

/// A wire out of the blend follows it onto the output playing the same part.
#[test]
fn picking_another_blend_keeps_the_wire_out_of_it() {
    let mut editor = TestEditor::new();
    let (blend, _) = wired_normal(&mut editor);
    let scene = editor.shown_scene();
    let above = editor.node(AddNode {
        placing: normal().into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    editor
        .run_command(Connect {
            from: OutPin {
                node: blend,
                output: output_id("main"),
            },
            to: input(above, "over"),
            quick_fix: None,
        })
        .unwrap();
    pick(&mut editor, blend, "Bricks/Layered.clbbrick");
    let out_of: Vec<_> = (editor.document().wires_of(blend).into_iter())
        .filter(|wire| wire.from.node == blend)
        .map(|wire| wire.from.output)
        .collect();
    assert_eq!(out_of, vec![output_id("layered")]);
}

/// A shape blend is a UiNode of its own, never an implementation of a blend of colours.
#[test]
fn a_shape_blend_is_no_implementation_of_a_blend_of_colours() {
    let mut editor = TestEditor::new();
    let (blend, _) = wired_normal(&mut editor);
    let refused = editor.try_run_command(PickImplementation {
        node: blend,
        scene: entry_id("Bricks/Union.clbbrick").into(),
    });
    assert!(matches!(refused, Ok(CommandCompletion::Unavailable { .. })));
    let union = place(&mut editor, "Bricks/Union.clbbrick", Pos2::new(0.0, 400.0));
    assert_eq!(name(&editor, union), "Union");
}

/// Browsing, the blends of colours are one tile, "Blend"; a search lists each, named after it.
#[test]
fn the_menu_lists_a_group_once_and_a_search_each_of_its_implementations() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let colour = add_intrinsic(&mut editor, scene, "value.color", Pos2::ZERO);
    let dragged = WireToFit::Dangling(DanglingWire::FromOutput(input_ui_node_pin(colour)));
    open_nodes_menu(&mut editor, Some(dragged));
    click_label(&mut editor, "Blends");
    assert!(is_shown(&editor, "Blend"));
    assert!(!is_shown(&editor, "Screen"));
    assert!(!is_shown(&editor, "Blend (Screen)"));
    editor.type_into("Search", "screen");
    assert!(is_shown(&editor, "Blend (Screen)"));
}

fn sorted(mut wired: Vec<(AuthoredId, InputId)>) -> Vec<(AuthoredId, InputId)> {
    wired.sort();
    wired
}

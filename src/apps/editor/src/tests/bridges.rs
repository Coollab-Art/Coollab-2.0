//! A curve, or a function of a number, wired straight into a shape or an image goes through the
//! scenes of its bridge (`slots::Bridge`): placements its graph holds in the wire, no UiNode of
//! the canvas, their inputs edited in the wire's Inspector, gone with the wire, and expanded into
//! nodes of their own on demand.

use super::{all_nodes, load_shipped_entries, nodes, place, render_output, undo, wires};
use crate::command::commands::graph::{Connect, Delete, Duplicate, ExpandBridge, SetSlotValue};
use crate::document::test_support::{input, location};
use crate::document::{HeldBy, NodeId, PlacementAt, WirePlug, input_id, output_id};
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use slots::prelude::{LengthValue, Value};
use slots::{Bridge, SlotId};

/// The Lissajous wired into a Soft Shape's shape: a curve into a shape, through Curve to Shape.
fn lissajous_into_a_soft_shape(editor: &mut TestEditor) -> Wire<NodeId> {
    const LISSAJOUS: &str = "Curves/Lissajous.clbbrick";
    const SOFT_SHAPE: &str = "Shapes/Soft Shape.clbbrick";
    const BRIDGE_STEPS: [&str; 2] = [
        "Curves/Function to Curve.clbbrick",
        "Curves/Curve to Shape.clbbrick",
    ];
    load_shipped_entries(editor, |entry| {
        let at = entry.location();
        [LISSAJOUS, SOFT_SHAPE]
            .into_iter()
            .chain(BRIDGE_STEPS)
            .any(|path| at == &location(path))
    });
    let lissajous = place(editor, LISSAJOUS, Pos2::new(-300.0, 0.0));
    // A curve is not shown on its own yet.
    assert!(editor.take_error().is_some());
    let soft_shape = place(editor, SOFT_SHAPE, Pos2::ZERO);
    let wire = Wire {
        from: OutPin {
            node: lissajous,
            output: output_id("main"),
        },
        to: input(soft_shape, "shape"),
    };
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    wire
}

fn bridge_steps(editor: &TestEditor, to: InPin<NodeId>) -> Vec<NodeId> {
    editor.document().bridge_steps(to)
}

/// The thickness set on the Curve to Shape `step`.
fn thickness(editor: &TestEditor, step: NodeId) -> Option<Value> {
    let values = editor.document().input_values(step)?;
    values.slot_value(input_id("thickness")).cloned()
}

/// Sets the thickness of the Curve to Shape `step`.
fn set_thickness(editor: &mut TestEditor, step: NodeId, thickness: Value) {
    editor
        .run_command(SetSlotValue {
            holder: step.into(),
            slot: SlotId::new("thickness").unwrap(),
            value: Some(thickness),
        })
        .unwrap();
    editor.settle();
}

#[test]
fn a_curve_wired_into_a_shape_goes_through_curve_to_shape() {
    let mut editor = TestEditor::new();
    let wire = lissajous_into_a_soft_shape(&mut editor);
    let plug = &editor.document().projected_plug(wire).unwrap().plug;
    assert!(
        matches!(
            plug,
            WirePlug::Bridged {
                bridge: Bridge::CurveToShape,
                ..
            }
        ),
        "{plug:?}"
    );
    let steps = bridge_steps(&editor, wire.to);
    assert_eq!(steps.len(), 1);
    let at = editor.document().placement(steps[0]).map(|view| view.at);
    assert!(
        matches!(
            at,
            Some(PlacementAt::Held {
                held_by: HeldBy::BridgeStep { wire: into, hop: 0 },
                ..
            }) if into == wire.to
        ),
        "{at:?}"
    );
    // No UiNode: the canvas shows the user's one wire.
    assert!(!nodes(&editor).contains(&steps[0]));
    assert!(wires(&editor).contains(&wire));
    render_output(&mut editor);

    // Placed with the wire, in its undo entry.
    undo(&mut editor);
    editor.settle();
    assert!(bridge_steps(&editor, wire.to).is_empty());
    assert!(editor.document().placement(steps[0]).is_none());
    assert!(!all_nodes(&editor).contains(&steps[0]));
}

/// The thickness of the Curve to Shape a wire goes through is an input of its own, set as any
/// UiNode's; removing the wire removes it, and undoing that brings both back.
#[test]
fn the_scenes_a_wire_goes_through_are_set_and_removed_with_it() {
    let mut editor = TestEditor::new();
    let wire = lissajous_into_a_soft_shape(&mut editor);
    let [step] = bridge_steps(&editor, wire.to)[..] else {
        panic!("not one scene");
    };
    let thick = Value::Length(LengthValue(0.05));
    set_thickness(&mut editor, step, thick.clone());
    editor
        .run_command(Delete {
            nodes: Vec::new(),
            wires: vec![wire],
            reconnections: Vec::new(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.document().placement(step).is_none());

    undo(&mut editor);
    editor.settle();
    assert_eq!(bridge_steps(&editor, wire.to), [step]);
    assert_eq!(thickness(&editor, step), Some(thick));
}

/// Expanded, the scene a wire goes through is a node of its own, the wire split through it, and
/// nothing is placed in its stead.
#[test]
fn a_bridge_expanded_splits_the_wire_through_nodes_of_their_own() {
    let mut editor = TestEditor::new();
    let wire = lissajous_into_a_soft_shape(&mut editor);
    let [step] = bridge_steps(&editor, wire.to)[..] else {
        panic!("not one scene");
    };
    let thick = Value::Length(LengthValue(0.05));
    set_thickness(&mut editor, step, thick.clone());
    editor.run_command(ExpandBridge { to: wire.to }).unwrap();
    editor.settle();
    assert!(bridge_steps(&editor, wire.to).is_empty());
    let shown = wires(&editor);
    assert!(!shown.contains(&wire));
    let into_target = (shown.iter()).find(|shown| shown.to == wire.to).unwrap();
    let expanded = into_target.from.node;
    assert!(nodes(&editor).contains(&expanded));
    assert_eq!(thickness(&editor, expanded), Some(thick.clone()));
    assert!(
        shown
            .iter()
            .any(|shown| shown.from == wire.from && shown.to.node == expanded)
    );
    render_output(&mut editor);

    // One undo entry: the wire goes through its step again, as it was set.
    undo(&mut editor);
    editor.settle();
    assert!(!nodes(&editor).contains(&expanded));
    assert!(wires(&editor).contains(&wire));
    assert_eq!(bridge_steps(&editor, wire.to), [step]);
    assert_eq!(thickness(&editor, step), Some(thick));
}

/// Duplicated with both its ends, a wire goes through scenes of its own.
#[test]
fn a_bridged_wire_duplicated_goes_through_scenes_of_its_own() {
    let mut editor = TestEditor::new();
    let wire = lissajous_into_a_soft_shape(&mut editor);
    let before = nodes(&editor);
    editor
        .run_command(Duplicate {
            nodes: Some([wire.from.node, wire.to.node].into()),
        })
        .unwrap();
    editor.settle();
    let copies: Vec<NodeId> = nodes(&editor).difference(&before).copied().collect();
    let copied_soft_shape = (copies.iter())
        .find(|copy| {
            (editor.document().node(**copy))
                .is_some_and(|node| node.payload.derived().input_pin(wire.to.input).is_some())
        })
        .copied()
        .unwrap();
    let copied_to = InPin {
        node: copied_soft_shape,
        input: wire.to.input,
    };
    let copied_steps = bridge_steps(&editor, copied_to);
    assert_eq!(copied_steps.len(), 1);
    assert_ne!(copied_steps, bridge_steps(&editor, wire.to));
}

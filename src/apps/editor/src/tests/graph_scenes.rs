//! Graph scenes as scenes: a graph with Input and Output UiNodes placed in
//! another, its inputs pins of the UiNode placing it, what is set on them
//! reaching the UiNodes inside.

use super::{add_intrinsic, built_in, place};
use crate::command::CommandCompletion;
use crate::command::commands::graph::{
    AddNode, Connect, ConvertToInput, ConvertToLocalValue, Paste, SetEditingSpec, SetPinValue,
};
use crate::command::commands::{Placing, SceneToRun, preview, scene};
use crate::document::test_support::image_output;
use crate::document::{
    NodeId, PinKind, PortableNode, PortableNodes, SceneId, UiNodeKind, input_id, output_id,
    own_value_input,
};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use crate::type_look::Family;
use coollab_formats::{GRAPH_UI_NODE_PIN, InputDeclaration, VALUE_INPUT};
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use egui_noodle::{InPin, OutPin};
use runtime::Data;
use slots::Dimension;
use slots::prelude::{NumberValue, PercentageValue, TimePointValue, Value};
use slots::{
    Conversion, EditingSpec, PercentageToNumber, SlotId, SlotType, ValueRange, ValueType,
    WireReading,
};

/// Pastes a UiNode of `kind` into `scene`.
fn paste(editor: &mut TestEditor, scene: SceneId, kind: UiNodeKind) {
    let nodes = PortableNodes {
        nodes: vec![PortableNode {
            id: "1:0".parse().unwrap(),
            kind,
            pos: Pos2::ZERO,
            pin_values: Default::default(),
            split_pins: Default::default(),
            tables: Default::default(),
            enabled: true,
            filter: Default::default(),
            owner: None,
            values_set_by_owner: Default::default(),
            quality: Default::default(),
        }],
        ..PortableNodes::default()
    };
    editor
        .run_command(Paste {
            scene,
            at: Pos2::ZERO,
            text: nodes.to_clipboard_text().unwrap(),
        })
        .unwrap();
}

/// A new graph scene doubling its Number Input, its id `number` and its
/// default 1, into its Number Output, through the built-in Double x.
fn doubling_scene(editor: &mut TestEditor) -> SceneId {
    let scene = editor.add_blank_graph_scene();
    let x = add_intrinsic(editor, scene, "input.number", Pos2::ZERO);
    set_number(editor, x, 1.0);
    let twice = add_intrinsic(editor, scene, "output.number", Pos2::new(400.0, 0.0));
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 0.0),
        },
        input: None,
    });
    for (from, to) in [
        (
            OutPin {
                node: x,
                output: output_id(GRAPH_UI_NODE_PIN),
            },
            InPin {
                node: double,
                input: input_id("x"),
            },
        ),
        (
            OutPin {
                node: double,
                output: output_id("twice"),
            },
            InPin {
                node: twice,
                input: input_id(GRAPH_UI_NODE_PIN),
            },
        ),
    ] {
        editor
            .run_command(Connect {
                from,
                to,
                quick_fix: None,
            })
            .unwrap();
    }
    scene
}

/// The Input UiNode of the graph scene `scene`, which holds one.
fn input_node(editor: &TestEditor, scene: SceneId) -> NodeId {
    (editor.document().scene_graph(scene).unwrap().nodes())
        .find(|(_, node)| matches!(node.payload.kind(), UiNodeKind::Input(_)))
        .map(|(id, _)| id)
        .unwrap()
}

/// What the preview outputs: one number.
fn previewed_number(editor: &mut TestEditor) -> f64 {
    editor.settle();
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let [Data::Value(Value::Number(NumberValue(number)))] = &outputs[..] else {
        panic!("the preview outputs one number, not {outputs:?}");
    };
    *number
}

/// Placed in another graph, a graph scene runs with its input at its
/// default, then at the value set on the pin of the UiNode placing it.
#[test]
fn a_graph_scene_runs_inside_another_with_the_value_set_on_its_input() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let doubling = doubling_scene(&mut editor);
    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(doubling)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 2.0);

    editor
        .run_command(SetPinValue {
            node: placed,
            pin: SlotId::new("number").unwrap(),
            value: Some(Value::Number(NumberValue(3.0))),
        })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 6.0);
}

/// Placing a scene in itself is unavailable.
#[test]
fn a_graph_scene_is_not_placed_in_itself() {
    let mut editor = TestEditor::new();
    let doubling = doubling_scene(&mut editor);
    let placed = editor
        .try_run_command(AddNode {
            placing: Placing::Scene(SceneToRun::Scene(doubling)),
            place_at: PlaceAt::Free {
                scene: doubling,
                top_left: Pos2::ZERO,
            },
            input: None,
        })
        .unwrap();
    assert!(matches!(placed, CommandCompletion::Unavailable { .. }));
}

/// Two Inputs pasted beside each other are two inputs of the scene: the
/// second's id is minted again.
#[test]
fn an_input_pasted_beside_itself_gets_an_id_of_its_own() {
    let mut editor = TestEditor::new();
    let doubling = doubling_scene(&mut editor);
    let x = InputDeclaration {
        id: SlotId::new("number").unwrap(),
        label: "Number".to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    };
    paste(&mut editor, doubling, UiNodeKind::Input(x));
    let inputs: Vec<String> = editor
        .document()
        .interface(doubling)
        .unwrap()
        .positional_inputs()
        .map(|input| input.contract.id.to_string())
        .collect();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0], "number");
    assert_ne!(inputs[1], "number");
}

/// `from`'s one pin, of a UiNode intrinsic to a scene, into `to`'s input `input`.
fn wire_from_own(editor: &mut TestEditor, from: NodeId, to: NodeId, input: &str) {
    editor
        .run_command(Connect {
            from: OutPin {
                node: from,
                output: output_id(GRAPH_UI_NODE_PIN),
            },
            to: InPin {
                node: to,
                input: input_id(input),
            },
            quick_fix: None,
        })
        .unwrap();
}

/// `from`'s output `output` into the one pin of the Output UiNode `to`.
fn wire_into_output(editor: &mut TestEditor, from: NodeId, output: &str, to: NodeId) {
    editor
        .run_command(Connect {
            from: OutPin {
                node: from,
                output: output_id(output),
            },
            to: InPin {
                node: to,
                input: input_id(GRAPH_UI_NODE_PIN),
            },
            quick_fix: None,
        })
        .unwrap();
}

/// Sets the value of the Value UiNode `node`, or the default of the Input
/// `node`: on its input no wire feeds, as the Inspector does.
fn set_number(editor: &mut TestEditor, node: NodeId, number: f64) {
    editor
        .run_command(SetPinValue {
            node,
            pin: SlotId::new(VALUE_INPUT).unwrap(),
            value: Some(Value::Number(NumberValue(number))),
        })
        .unwrap();
}

/// The value of the Value UiNode `node`, or the default of the Input `node`.
fn own_value(editor: &TestEditor, node: NodeId) -> Option<Value> {
    editor
        .document()
        .node(node)?
        .payload
        .own_value()
        .map(|(value, _)| value.into_owned())
}

/// The compile key of the scene `node` is in.
fn compile_key_of(editor: &TestEditor, node: NodeId) -> u64 {
    let document = editor.document();
    let scene = document.scene_of(node).unwrap();
    document.compiled_scene_key(scene).unwrap()
}

/// The scene shown: a Number Value, doubled, into a Number Output, which the
/// preview shows. The Value, and the Output.
fn doubled_value(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let scene = editor.shown_scene();
    let value = add_intrinsic(editor, scene, "value.number", Pos2::ZERO);
    set_number(editor, value, 1.5);
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 0.0),
        },
        input: None,
    });
    let output = add_intrinsic(editor, scene, "output.number", Pos2::new(400.0, 0.0));
    wire_from_own(editor, value, double, "x");
    wire_into_output(editor, double, "twice", output);
    (value, output)
}

/// A Value is live: editing it reaches the preview with no recompile, its
/// compile keys unchanged, through the entry of the simulation's value store
/// of its own input.
#[test]
fn a_value_s_edit_does_not_recompile() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (value, _) = doubled_value(&mut editor);
    assert_eq!(previewed_number(&mut editor), 3.0);
    let (before, compiles) = (compile_key_of(&editor, value), editor.compiles_ended());

    set_number(&mut editor, value, 4.0);
    assert_eq!(previewed_number(&mut editor), 8.0);
    assert_eq!(compile_key_of(&editor, value), before);
    assert_eq!(editor.compiles_ended(), compiles);
    assert_eq!(
        editor.pin_value_read(value, VALUE_INPUT),
        Some(Value::Number(NumberValue(4.0)))
    );
}

/// The scene shown reads its Input's default from the value store, like a
/// Value's: editing it recompiles nothing.
#[test]
fn editing_the_default_of_the_shown_scene_s_input_does_not_recompile() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let x = add_intrinsic(&mut editor, scene, "input.number", Pos2::ZERO);
    set_number(&mut editor, x, 1.0);
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 0.0),
        },
        input: None,
    });
    let output = add_intrinsic(&mut editor, scene, "output.number", Pos2::new(400.0, 0.0));
    wire_from_own(&mut editor, x, double, "x");
    wire_into_output(&mut editor, double, "twice", output);
    assert_eq!(previewed_number(&mut editor), 2.0);
    let (before, compiles) = (compile_key_of(&editor, x), editor.compiles_ended());

    set_number(&mut editor, x, 2.5);
    assert_eq!(previewed_number(&mut editor), 5.0);
    assert_eq!(compile_key_of(&editor, x), before);
    assert_eq!(editor.compiles_ended(), compiles);
}

/// How a value is edited is presentation only: a soft range set on a Value,
/// or on the Input of a scene placed in the one shown, recompiles nothing,
/// while the UiNode placing that scene edits its input in the new range.
#[test]
fn editing_a_soft_range_does_not_recompile() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let doubling = doubling_scene(&mut editor);
    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(doubling)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let value = add_intrinsic(&mut editor, parent, "value.number", Pos2::new(0.0, 200.0));
    wire_from_own(&mut editor, value, placed, "number");
    set_number(&mut editor, value, 1.5);
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 3.0);
    let input = input_node(&editor, doubling);
    let keys = |editor: &TestEditor| {
        (
            compile_key_of(editor, placed),
            compile_key_of(editor, input),
        )
    };
    let (before, compiles) = (keys(&editor), editor.compiles_ended());

    for node in [value, input] {
        editor
            .run_command(SetEditingSpec {
                node,
                editing_spec: EditingSpec::of_soft_range(0.0, 10.0),
            })
            .unwrap();
    }
    assert_eq!(previewed_number(&mut editor), 3.0);
    assert_eq!(keys(&editor), before);
    assert_eq!(editor.compiles_ended(), compiles);
    let placed_input = editor
        .document()
        .node(placed)
        .unwrap()
        .payload
        .interface()
        .unwrap()
        .positional_inputs()
        .next()
        .unwrap()
        .fields(Dimension::Two)
        .editing_spec
        .clone();
    assert_eq!(placed_input, EditingSpec::of_soft_range(0.0, 10.0));
}

/// A percentage wired into a number is remapped onto the range the input shows when connected,
/// copied onto the wire: another range set on the input later leaves the wire, and what the
/// preview shows, as they were.
#[test]
fn a_percentage_is_remapped_onto_the_range_the_input_showed_when_connected() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let doubling = doubling_scene(&mut editor);
    let input = input_node(&editor, doubling);
    let show_range = |editor: &mut TestEditor, min, max| {
        editor
            .run_command(SetEditingSpec {
                node: input,
                editing_spec: EditingSpec::of_soft_range(min, max),
            })
            .unwrap();
    };
    show_range(&mut editor, 2.0, 10.0);
    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(doubling)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let level = add_intrinsic(
        &mut editor,
        parent,
        "value.percentage",
        Pos2::new(0.0, 200.0),
    );
    editor
        .run_command(SetPinValue {
            node: level,
            pin: SlotId::new(VALUE_INPUT).unwrap(),
            value: Some(Value::Percentage(PercentageValue(0.5))),
        })
        .unwrap();
    wire_from_own(&mut editor, level, placed, "number");
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    let into_number = InPin {
        node: placed,
        input: input_id("number"),
    };
    let onto_two_to_ten = Some(Conversion {
        wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::Remap(
            ValueRange::new(2.0, 10.0),
        ))),
        ..Conversion::default()
    });
    assert_eq!(
        editor.document().wire_conversion(into_number).cloned(),
        onto_two_to_ten
    );
    assert_eq!(previewed_number(&mut editor), 12.0, "6, doubled");

    show_range(&mut editor, 0.0, 1.0);
    assert_eq!(
        editor.document().wire_conversion(into_number).cloned(),
        onto_two_to_ten
    );
    assert_eq!(previewed_number(&mut editor), 12.0);
}

/// Placing a graph scene copies the default of its Input onto the UiNode
/// placing it, which keeps it when the default changes later.
#[test]
fn a_placed_scene_keeps_the_default_it_was_placed_with() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let doubling = doubling_scene(&mut editor);
    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(doubling)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let set_on_placed = |editor: &TestEditor| {
        editor
            .document()
            .node(placed)
            .unwrap()
            .payload
            .pin_value(input_id("number"))
            .cloned()
    };
    assert_eq!(
        set_on_placed(&editor),
        Some(Value::Number(NumberValue(1.0)))
    );

    let input = input_node(&editor, doubling);
    set_number(&mut editor, input, 7.0);
    assert_eq!(
        set_on_placed(&editor),
        Some(Value::Number(NumberValue(1.0)))
    );
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 2.0);

    // Reset, it takes the default set on the Input now, not its type's.
    editor
        .run_command(SetPinValue {
            node: placed,
            pin: SlotId::new("number").unwrap(),
            value: None,
        })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 14.0);
}

/// No wire feeds a Value's value: `graph.connect` refuses one, as its
/// placement and `plug` do, and the canvas draws no pin for it.
#[test]
fn a_wire_into_a_value_s_own_input_is_refused() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let from = add_intrinsic(&mut editor, scene, "value.number", Pos2::ZERO);
    let into = add_intrinsic(&mut editor, scene, "value.number", Pos2::new(200.0, 0.0));
    let outcome = editor
        .try_run_command(Connect {
            from: OutPin {
                node: from,
                output: output_id(GRAPH_UI_NODE_PIN),
            },
            to: InPin {
                node: into,
                input: own_value_input(),
            },
            quick_fix: None,
        })
        .unwrap();
    assert!(matches!(outcome, CommandCompletion::Unavailable { .. }));
    let pins = editor.document().node(into).unwrap().payload.input_pins();
    assert!(pins.is_empty());
}

/// A Value converted to an Input gives its value as the input's default,
/// and back: the value and the wires hold.
#[test]
fn converting_a_value_to_an_input_and_back_keeps_its_value_and_wires() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (value, _) = doubled_value(&mut editor);
    let wires = super::wires(&editor);
    let kind = |editor: &TestEditor| {
        editor
            .document()
            .node(value)
            .unwrap()
            .payload
            .kind()
            .clone()
    };

    editor
        .run_command(ConvertToInput { node: Some(value) })
        .unwrap();
    assert!(matches!(kind(&editor), UiNodeKind::Input(_)));
    assert_eq!(
        own_value(&editor, value),
        Some(Value::Number(NumberValue(1.5)))
    );
    assert_eq!(super::wires(&editor), wires);
    assert_eq!(previewed_number(&mut editor), 3.0);

    editor
        .run_command(ConvertToLocalValue { node: Some(value) })
        .unwrap();
    assert!(matches!(kind(&editor), UiNodeKind::Value(_)));
    assert_eq!(
        own_value(&editor, value),
        Some(Value::Number(NumberValue(1.5)))
    );
    assert_eq!(super::wires(&editor), wires);
}

/// A scene reading the time through its Time Input, placed in another, is
/// given the time of the scene placing it, which moves.
#[test]
fn a_nested_scene_reading_time_input_animates_with_the_parent_s_time() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let clock = editor.add_blank_graph_scene();
    let time = add_intrinsic(&mut editor, clock, "input.current_time", Pos2::ZERO);
    let now = add_intrinsic(
        &mut editor,
        clock,
        "output.time_point",
        Pos2::new(200.0, 0.0),
    );
    wire_into_output(&mut editor, time, GRAPH_UI_NODE_PIN, now);

    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(clock)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let pins: Vec<bool> = editor
        .document()
        .node(placed)
        .unwrap()
        .payload
        .input_pins()
        .iter()
        .map(|pin| pin.kind == PinKind::Inherited)
        .collect();
    assert_eq!(
        pins,
        [true],
        "its time is a pin of the node placing it, on Auto"
    );
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    editor.settle();
    let mut previewed_time = || {
        let outputs = editor.render_preview_outputs().unwrap().unwrap();
        let [Data::Value(Value::TimePoint(TimePointValue(nanoseconds)))] = &outputs[..] else {
            panic!("the preview outputs one time, not {outputs:?}");
        };
        *nanoseconds
    };
    let first = previewed_time();
    let later = previewed_time();
    assert!(later > first, "{later} after {first}");
}

/// An Input nothing reads says so on its UiNode, until a wire reads it.
#[test]
fn an_unused_input_shows_its_hint() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let input = add_intrinsic(&mut editor, scene, "input.number", Pos2::ZERO);
    editor.settle();
    assert!(editor.document().is_unused_input(input));
    assert!(super::is_shown(&editor, "unused"));

    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 0.0),
        },
        input: None,
    });
    wire_from_own(&mut editor, input, double, "x");
    editor.settle();
    assert!(!editor.document().is_unused_input(input));
    assert!(!super::is_shown(&editor, "unused"));
}

/// The preview shows the scene's output; "Preview this node" shows another
/// UiNode until "Preview the output".
#[test]
fn preview_this_node_then_the_output() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (value, output) = doubled_value(&mut editor);
    assert_eq!(super::previewed_ui_node(&editor), Some(output));
    assert_eq!(previewed_number(&mut editor), 3.0);

    editor
        .run_command(preview::ShowNode { node: Some(value) })
        .unwrap();
    assert_eq!(super::previewed_ui_node(&editor), Some(value));
    assert_eq!(previewed_number(&mut editor), 1.5);

    editor.run_command(preview::ShowOutput::default()).unwrap();
    assert_eq!(super::previewed_ui_node(&editor), Some(output));
    assert_eq!(previewed_number(&mut editor), 3.0);
}

/// Of several outputs, the preview shows the first by label, or the one
/// picked.
#[test]
fn the_preview_shows_the_output_picked() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (value, twice) = doubled_value(&mut editor);
    let scene = editor.shown_scene();
    // Labelled "Number" too: after the first by its id, minted again.
    let same = add_intrinsic(&mut editor, scene, "output.number", Pos2::new(400.0, 200.0));
    wire_into_output(&mut editor, value, GRAPH_UI_NODE_PIN, same);
    assert_eq!(super::previewed_ui_node(&editor), Some(twice));

    let id = editor
        .document()
        .node(same)
        .unwrap()
        .payload
        .kind()
        .slot_id()
        .unwrap()
        .to_string();
    editor
        .run_command(preview::ShowOutput { output: Some(id) })
        .unwrap();
    assert_eq!(super::previewed_ui_node(&editor), Some(same));
    assert_eq!(previewed_number(&mut editor), 1.5);
}

/// A scene with no Output shows an empty preview with a hint, and no error:
/// nothing is wrong with a scene not finished yet.
#[test]
fn a_scene_with_no_output_shows_a_hint_and_no_error() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    add_intrinsic(&mut editor, scene, "value.number", Pos2::ZERO);
    editor.settle();
    assert_eq!(super::previewed_ui_node(&editor), None);
    assert!(editor.render_preview_outputs().is_none());
    let hint = editor.ui().query_by_label_contains("Output node");
    assert!(hint.is_some(), "a hint says what to add");
    assert!(editor.take_error().is_none());
}

/// A UiNode takes the colour of what it gives: an image generator the
/// Images', Double x and a Number Input the Math's; an Output, giving
/// nothing, that of what it takes; a generic one nothing binds yet, grey.
#[test]
fn a_ui_node_takes_the_family_of_what_it_gives() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let family = |editor: &TestEditor, node: NodeId| {
        Family::of_node(&editor.document().node(node).unwrap().payload)
    };
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 0.0),
        },
        input: None,
    });
    let number = add_intrinsic(&mut editor, scene, "input.number", Pos2::new(0.0, 200.0));
    let output = add_intrinsic(&mut editor, scene, "output.image", Pos2::new(400.0, 0.0));
    let sort = editor.node(AddNode {
        placing: built_in("table.sort").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(200.0, 200.0),
        },
        input: None,
    });
    assert_eq!(family(&editor, sort), Family::Unbound);
    assert_eq!(family(&editor, generator), Family::Images);
    assert_eq!(family(&editor, double), Family::Math);
    assert_eq!(family(&editor, number), Family::Math);
    assert_eq!(family(&editor, output), Family::Images);
}

/// A modifier of a position takes the colour of what it deforms: a shape's green, an image's
/// blue - its point's default function, the Checkerboard, while nothing is wired into it.
#[test]
fn a_position_modifier_takes_the_family_of_what_it_deforms() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let family = |editor: &TestEditor, node: NodeId| {
        Family::of_node(&editor.document().node(node).unwrap().payload)
    };
    let rotate_point = |node| InPin {
        node,
        input: input_id("point"),
    };
    let shape_rotate = place(&mut editor, "Bricks/Rotate.clbbrick", Pos2::ZERO);
    assert_eq!(family(&editor, shape_rotate), Family::Images);
    let disk = place(&mut editor, "Bricks/Disk.clbbrick", Pos2::new(0.0, 200.0));
    editor
        .run_command(Connect {
            from: OutPin {
                node: disk,
                output: output_id("main"),
            },
            to: rotate_point(shape_rotate),
            quick_fix: None,
        })
        .unwrap();
    assert_eq!(family(&editor, shape_rotate), Family::Shapes);
    let image_rotate = place(&mut editor, "Bricks/Rotate.clbbrick", Pos2::new(200.0, 0.0));
    let generator = place(&mut editor, "generator.fs", Pos2::new(200.0, 200.0));
    editor
        .run_command(Connect {
            from: image_output(generator),
            to: rotate_point(image_rotate),
            quick_fix: None,
        })
        .unwrap();
    assert_eq!(family(&editor, image_rotate), Family::Images);
}

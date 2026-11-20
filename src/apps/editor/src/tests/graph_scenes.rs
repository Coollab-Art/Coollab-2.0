//! Graph scenes as scenes: a graph with Input and Output UiNodes placed in
//! another, its inputs pins of the UiNode placing it, what is set on them
//! reaching the UiNodes inside.

use crate::command::commands::graph::{
    AddNode, Connect, ConvertToInput, ConvertToLocalValue, Paste, SetPinValue, SetValue,
};
use crate::command::commands::{Placing, preview, scene};
use crate::document::{
    NodeId, PortableNode, PortableNodes, SceneId, UiNodeKind, input_id, output_id,
};
use crate::test_harness::TestEditor;
use coollab_formats::{InputDeclaration, OutputDeclaration, PIN, built_in_scenes};
use coollab_scenes::SceneInLibraryId;
use egui::Pos2;
use egui_noodle::{InPin, OutPin};
use runtime::Data;
use slots::prelude::{NumberMetadata, NumberValue, TimePointValue, Value, ValueMetadata};
use slots::{SlotId, SlotType, TypeKind};

/// Where the library lists the built-in scene `id`.
fn built_in(id: &str) -> SceneInLibraryId {
    let scene = built_in_scenes()
        .iter()
        .find(|scene| scene.id == id)
        .unwrap();
    SceneInLibraryId::built_in(scene)
}

/// Pastes a UiNode of `kind` into `scene`, an Input or an Output declaring
/// `id`, and answers it: no menu offers them yet.
fn paste(editor: &mut TestEditor, scene: SceneId, kind: UiNodeKind, id: &str) -> NodeId {
    let nodes = PortableNodes {
        nodes: vec![PortableNode {
            id: "1:0".parse().unwrap(),
            kind,
            pos: Pos2::ZERO,
            pin_values: Default::default(),
            split_pins: Default::default(),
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
    // Pasted, it is selected, so previewed: an Output wired nothing yet is
    // the user's to wire.
    editor.settle();
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }
    editor
        .document()
        .scene_graph(scene)
        .unwrap()
        .nodes()
        .find(|(_, node)| node.payload.kind().slot_id().map(SlotId::as_str) == Some(id))
        .unwrap()
        .0
}

/// A new graph scene doubling its number input `x`, its default 1, into its
/// output `twice`, through the built-in Double x.
fn doubling_scene(editor: &mut TestEditor) -> SceneId {
    let answer = editor.run_command_json(scene::Add);
    let scene: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    let x = InputDeclaration {
        id: SlotId::new("x").unwrap(),
        label: "x".to_owned(),
        slot_type: SlotType::single(TypeKind::Number),
        editing_spec: Some(ValueMetadata::Number(NumberMetadata {
            default: 1.0,
            ..NumberMetadata::default()
        })),
    };
    let x = paste(editor, scene, UiNodeKind::Input(x), "x");
    let twice = OutputDeclaration {
        id: SlotId::new("twice").unwrap(),
        label: "twice".to_owned(),
        slot_type: SlotType::single(TypeKind::Number),
    };
    let twice = paste(editor, scene, UiNodeKind::Output(twice), "twice");
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        scene,
        pos: Pos2::new(200.0, 0.0),
    });
    for (from, to) in [
        (
            OutPin {
                node: x,
                output: output_id(PIN),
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
                input: input_id(PIN),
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
        placing: Placing::Scene(doubling),
        scene: parent,
        pos: Pos2::ZERO,
    });
    editor
        .run_command(preview::ShowNode { node: Some(placed) })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 2.0);

    editor
        .run_command(SetPinValue {
            node: placed,
            pin: "x".to_owned(),
            value: Some(Value::Number(NumberValue(3.0))),
        })
        .unwrap();
    assert_eq!(previewed_number(&mut editor), 6.0);
}

/// Placing a scene in itself is refused, naming it.
#[test]
fn a_graph_scene_is_not_placed_in_itself() {
    let mut editor = TestEditor::new();
    let doubling = doubling_scene(&mut editor);
    let error = editor
        .run_command(AddNode {
            placing: Placing::Scene(doubling),
            scene: doubling,
            pos: Pos2::ZERO,
        })
        .unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
}

/// Two Inputs pasted beside each other are two inputs of the scene: the
/// second's id is minted again.
#[test]
fn an_input_pasted_beside_itself_gets_an_id_of_its_own() {
    let mut editor = TestEditor::new();
    let doubling = doubling_scene(&mut editor);
    let x = InputDeclaration {
        id: SlotId::new("x").unwrap(),
        label: "x".to_owned(),
        slot_type: SlotType::single(TypeKind::Number),
        editing_spec: Some(ValueMetadata::Number(NumberMetadata::default())),
    };
    paste(&mut editor, doubling, UiNodeKind::Input(x), "x_2");
    let inputs: Vec<String> = editor
        .document()
        .interface(doubling)
        .unwrap()
        .positional_inputs()
        .map(|input| input.contract.id.to_string())
        .collect();
    assert_eq!(inputs, ["x", "x_2"]);
}

/// Adds the UiNode of a graph's own the nodes menu names `name` to `scene`.
fn add_own(editor: &mut TestEditor, scene: SceneId, name: &str, pos: Pos2) -> NodeId {
    editor.node(AddNode {
        placing: Placing::Graph(name.to_owned()),
        scene,
        pos,
    })
}

/// `from`'s one pin, of a UiNode of a graph's own, into `to`'s input `input`.
fn wire_from_own(editor: &mut TestEditor, from: NodeId, to: NodeId, input: &str) {
    editor
        .run_command(Connect {
            from: OutPin {
                node: from,
                output: output_id(PIN),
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
                input: input_id(PIN),
            },
            quick_fix: None,
        })
        .unwrap();
}

fn set_number(editor: &mut TestEditor, node: NodeId, number: f64) {
    editor
        .run_command(SetValue {
            node,
            value: Value::Number(NumberValue(number)),
        })
        .unwrap();
}

/// The scene shown: a Number Value, doubled, into a Number Output, which the
/// preview shows. The Value, and the Output.
fn doubled_value(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let scene = editor.shown_scene();
    let value = add_own(editor, scene, "Number", Pos2::ZERO);
    set_number(editor, value, 1.5);
    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        scene,
        pos: Pos2::new(200.0, 0.0),
    });
    let output = add_own(editor, scene, "Number Output", Pos2::new(400.0, 0.0));
    wire_from_own(editor, value, double, "x");
    wire_into_output(editor, double, "twice", output);
    (value, output)
}

/// A Value is live: editing it reaches the preview with no recompile, its
/// compile keys unchanged.
#[test]
fn a_value_s_edit_does_not_recompile() {
    let mut editor = TestEditor::new();
    let (value, _) = doubled_value(&mut editor);
    assert_eq!(previewed_number(&mut editor), 3.0);
    let keys = |editor: &TestEditor| {
        let document = editor.document();
        (
            document.compiled_graph_key(),
            document.compilation_payload_key(),
        )
    };
    let (before, compiles) = (keys(&editor), editor.compiles_ended());

    set_number(&mut editor, value, 4.0);
    assert_eq!(previewed_number(&mut editor), 8.0);
    assert_eq!(keys(&editor), before);
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A Value converted to an Input gives its value as the input's default,
/// and back: the value and the wires hold.
#[test]
fn converting_a_value_to_an_input_and_back_keeps_its_value_and_wires() {
    let mut editor = TestEditor::new();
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
    let UiNodeKind::Input(input) = kind(&editor) else {
        panic!("the Value is an Input now");
    };
    let default = input.editing_spec.map(|spec| spec.default_value());
    assert_eq!(default, Some(Value::Number(NumberValue(1.5))));
    assert_eq!(super::wires(&editor), wires);
    assert_eq!(previewed_number(&mut editor), 3.0);

    editor
        .run_command(ConvertToLocalValue { node: Some(value) })
        .unwrap();
    let UiNodeKind::Value(converted) = kind(&editor) else {
        panic!("the Input is a Value again");
    };
    let number = converted.editing_spec.default_value();
    assert_eq!(number, Value::Number(NumberValue(1.5)));
    assert_eq!(super::wires(&editor), wires);
}

/// A scene reading the time through its Time Input, placed in another, is
/// given the time of the scene placing it, which moves.
#[test]
fn a_nested_scene_reading_time_input_animates_with_the_parent_s_time() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let answer = editor.run_command_json(scene::Add);
    let clock: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    let time = add_own(&mut editor, clock, "Time Input", Pos2::ZERO);
    let now = add_own(
        &mut editor,
        clock,
        "Time Point Output",
        Pos2::new(200.0, 0.0),
    );
    wire_into_output(&mut editor, time, PIN, now);

    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(clock),
        scene: parent,
        pos: Pos2::ZERO,
    });
    let pins: Vec<bool> = editor
        .document()
        .node(placed)
        .unwrap()
        .payload
        .input_pins()
        .iter()
        .map(|pin| pin.is_inherited)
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
    let input = add_own(&mut editor, scene, "Number Input", Pos2::ZERO);
    editor.settle();
    assert!(editor.document().is_unused_input(input));
    assert!(super::is_shown(&editor, "unused"));

    let double = editor.node(AddNode {
        placing: built_in("test.double_x").into(),
        scene,
        pos: Pos2::new(200.0, 0.0),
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
    let (value, output) = doubled_value(&mut editor);
    assert_eq!(super::preview_root(&editor), Some(output));
    assert_eq!(previewed_number(&mut editor), 3.0);

    editor
        .run_command(preview::ShowNode { node: Some(value) })
        .unwrap();
    assert_eq!(super::preview_root(&editor), Some(value));
    assert_eq!(previewed_number(&mut editor), 1.5);

    editor.run_command(preview::ShowOutput::default()).unwrap();
    assert_eq!(super::preview_root(&editor), Some(output));
    assert_eq!(previewed_number(&mut editor), 3.0);
}

/// Of several outputs, the preview shows the first by label, or the one
/// picked.
#[test]
fn the_preview_shows_the_output_picked() {
    let mut editor = TestEditor::new();
    let (value, twice) = doubled_value(&mut editor);
    let scene = editor.shown_scene();
    // Labelled "Number" too: after the first by its id, minted again.
    let same = add_own(&mut editor, scene, "Number Output", Pos2::new(400.0, 200.0));
    wire_into_output(&mut editor, value, PIN, same);
    assert_eq!(super::preview_root(&editor), Some(twice));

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
    assert_eq!(super::preview_root(&editor), Some(same));
    assert_eq!(previewed_number(&mut editor), 1.5);
}

/// A scene with no Output shows an empty preview with a hint, and no error:
/// nothing is wrong with a scene not finished yet.
#[test]
fn a_scene_with_no_output_shows_a_hint_and_no_error() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    add_own(&mut editor, scene, "Number", Pos2::ZERO);
    editor.settle();
    assert_eq!(super::preview_root(&editor), None);
    assert!(editor.render_preview_outputs().is_none());
    assert!(super::is_shown(
        &editor,
        "Add an Output node to the scene, and wire what it makes into it, to see it here."
    ));
    assert!(editor.take_error().is_none());
}

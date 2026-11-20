//! Graph scenes as scenes: a graph with Input and Output UiNodes placed in
//! another, its inputs pins of the UiNode placing it, what is set on them
//! reaching the UiNodes inside.

use crate::command::commands::graph::{AddNode, Connect, Paste, SetPinValue};
use crate::command::commands::{Placing, canvas, scene};
use crate::document::{
    NodeId, PortableNode, PortableNodes, SceneId, UiNodeKind, input_id, output_id,
};
use crate::test_harness::TestEditor;
use coollab_formats::{InputDeclaration, OutputDeclaration, PIN, built_in_scenes};
use coollab_scenes::SceneInLibraryId;
use egui::Pos2;
use egui_noodle::{InPin, OutPin};
use runtime::Data;
use slots::prelude::{NumberMetadata, NumberValue, Value, ValueMetadata};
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
            authored: kind,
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
        .run_command(canvas::Select {
            nodes: [placed].into(),
            wires: Default::default(),
        })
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

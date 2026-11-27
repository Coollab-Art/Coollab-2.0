//! What an entry fits when the nodes menu completes a wire: what plugs into
//! its main pins (`placeable::fit`), and the pins a command then wires.

use super::{connect, nodes, place, reload_library_file, wires};
use crate::command::CommandCompletion;
use crate::command::commands::Placing;
use crate::command::commands::graph::{AddNode, MoveNodeIntoWire};
use crate::document::test_support::{entry_id, image_output};
use crate::document::{NodeId, input_id, output_id};
use crate::placeable::{self, Fits};
use crate::placeable::{DanglingWire, PlaceAt, WireToFit};
use crate::test_harness::TestEditor;
use coollab_formats::{GRAPH_UI_NODE_PIN, built_in_scenes};
use coollab_scenes::LibraryEntryId;
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use slots::SlotId;
use utils::Result;

/// A transition of two images, `startImage` to `endImage`.
const TRANSITION: &str = r#"/*{ "INPUTS": [
    { "NAME": "startImage", "TYPE": "image" },
    { "NAME": "endImage", "TYPE": "image" },
    { "NAME": "progress", "TYPE": "float" }
] }*/
void main() { gl_FragColor = mix(IMG_NORM_PIXEL(startImage, isf_FragNormCoord), IMG_NORM_PIXEL(endImage, isf_FragNormCoord), progress); }"#;

/// How the library entry `name` fits `wire`, in the shown scene.
fn fit_of(editor: &TestEditor, name: &str, wire: Option<WireToFit>) -> Result<Fits> {
    let entries = placeable::entries(
        editor.document(),
        editor.scene_library(),
        editor.shown_scene(),
    );
    let placing = Placing::from(entry_id(name));
    let entry = entries
        .iter()
        .find(|entry| entry.placing == placing)
        .unwrap();
    entry.fit(editor.document(), wire)
}

fn built_in(id: &str) -> LibraryEntryId {
    let scene = (built_in_scenes().iter())
        .find(|scene| scene.id == id)
        .unwrap();
    LibraryEntryId::built_in(scene)
}

#[test]
fn an_image_output_s_wire_fits_modifiers_and_transitions_not_generators() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    reload_library_file(&mut editor, "transition.fs", TRANSITION);
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let dragged = Some(WireToFit::Dangling(DanglingWire::FromOutput(image_output(
        generator,
    ))));
    assert!(fit_of(&editor, "post.fs", dragged).is_ok());
    let transition = fit_of(&editor, "transition.fs", dragged).unwrap();
    assert_eq!(transition.inputs.len(), 2, "From and To both accept it");
    assert!(fit_of(&editor, "generator.fs", dragged).is_err());
}

/// Completing a wire on a transition's To connects To.
#[test]
fn completing_on_a_transition_s_to_connects_to() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    reload_library_file(&mut editor, "transition.fs", TRANSITION);
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let transition = editor.node(AddNode {
        placing: entry_id("transition.fs").into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::FromOutput(image_output(generator)),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: Some(SlotId::new("end_image").unwrap()),
    });
    let into: Vec<InPin<NodeId>> = wires(&editor).into_iter().map(|wire| wire.to).collect();
    assert_eq!(
        into,
        [InPin {
            node: transition,
            input: input_id("end_image"),
        }]
    );
}

#[test]
fn an_input_s_wire_fits_generators_of_its_type() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    let dragged = Some(WireToFit::Dangling(DanglingWire::ToInput(InPin {
        node: post,
        input: input_id("input_image"),
    })));
    assert!(fit_of(&editor, "generator.fs", dragged).is_ok());
}

/// An entry with no archetype takes the wire into its first input that
/// accepts it.
#[test]
fn a_number_wire_into_an_entry_with_no_archetype_connects_its_first_number_input() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let value = editor.node(AddNode {
        placing: Placing::Intrinsic("value.number".to_owned()),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let compare = editor.node(AddNode {
        placing: built_in("test.x_greater_than_y").into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::FromOutput(OutPin {
                node: value,
                output: output_id(GRAPH_UI_NODE_PIN),
            }),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    let into: Vec<InPin<NodeId>> = wires(&editor).into_iter().map(|wire| wire.to).collect();
    assert_eq!(
        into,
        [InPin {
            node: compare,
            input: input_id("x"),
        }]
    );
}

/// A modifier inserted into a wire takes it into its main input and hands
/// its main output on.
#[test]
fn inserting_a_modifier_into_a_wire_uses_its_main_pins() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(600.0, 0.0));
    connect(&mut editor, generator, post, "input_image");
    let wire = *wires(&editor).iter().next().unwrap();
    let inserted = editor.node(AddNode {
        placing: entry_id("post.fs").into(),
        place_at: PlaceAt::IntoWire {
            wire,
            center: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    assert_eq!(nodes(&editor).len(), 3);
    let expected = [
        Wire {
            from: image_output(generator),
            to: InPin {
                node: inserted,
                input: input_id("input_image"),
            },
        },
        Wire {
            from: image_output(inserted),
            to: wire.to,
        },
    ];
    assert_eq!(wires(&editor), expected.into());
}

/// A wire dropped from an input is fed by the new node's main output, the
/// new node selected.
#[test]
fn completing_a_wire_dropped_from_an_input_wires_the_main_output() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    let input = InPin {
        node: post,
        input: input_id("input_image"),
    };
    let generator = editor.node(AddNode {
        placing: entry_id("generator.fs").into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::ToInput(input),
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let expected = Wire {
        from: image_output(generator),
        to: input,
    };
    assert_eq!(wires(&editor), [expected].into());
    assert_eq!(
        editor.node_graph().canvas.selection().nodes,
        [generator].into()
    );
}

/// Completing a wire with an entry that fits nothing, or into an input that
/// doesn't accept it, is refused: nothing is placed.
#[test]
fn completing_a_wire_an_entry_does_not_take_is_refused() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let completing = |placing: &str, input: Option<&str>| AddNode {
        placing: entry_id(placing).into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::FromOutput(image_output(generator)),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: input.map(|input| SlotId::new(input).unwrap()),
    };
    for refused in [
        completing("generator.fs", None),
        completing("post.fs", Some("nowhere")),
    ] {
        let completion = editor.run_command(refused).unwrap();
        assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
    }
    assert_eq!(nodes(&editor).len(), 1);
}

/// A placed UiNode moved into a wire it doesn't take is refused, as the
/// canvas shows the drop.
#[test]
fn moving_a_node_into_a_wire_it_does_not_take_is_refused() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(600.0, 0.0));
    connect(&mut editor, generator, post, "input_image");
    let wire = *wires(&editor).iter().next().unwrap();
    let compare = editor.node(AddNode {
        placing: built_in("test.x_greater_than_y").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(300.0, 300.0),
        },
        input: None,
    });
    let completion = editor
        .run_command(MoveNodeIntoWire {
            node: compare,
            wire,
            input: input_id("x"),
            output: output_id("passes"),
        })
        .unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
    assert_eq!(wires(&editor), [wire].into());
}

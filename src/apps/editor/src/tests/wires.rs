//! A wire is checked as it is drawn: the canvas and `graph.connect` ask
//! `Document::compute_plug`, which accepts a subtype, a conversion with choices, an
//! implicit map, and a refused wire only to offer what bridges it. The
//! conversion chosen on a wire is set through commands, recompiles, and is
//! what the Inspector shows of a selected wire; a selected UiNode shows the
//! values of its unwired inputs there.

use super::tables::{new_table, node_placing};
use super::{place, undo, wires};
use crate::command::CommandCompletion;
use crate::command::commands::Placing;
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::{AddNode, Connect, ResetWireConversion, SetWireConversion};
use crate::document::test_support::{image_output, input};
use crate::document::{NodeId, WirePlug, input_id, output_id};
use crate::test_harness::TestEditor;
use coollab_formats::{GRAPH_UI_NODE_PIN, built_in_scenes};
use coollab_scenes::LibraryEntryId;
use egui::Pos2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_noodle::{InPin, OutPin, Wire};
use slots::{Conversion, KindStep, QuickFix, Rounding, Threshold, WireReading};
use utils::ErrorKind;
use utils::FloatBits;

/// Takes every error the editor reported, each a user error - what the step
/// just done is expected to report, `expected` - never a bug of ours.
fn take_user_errors(editor: &mut TestEditor, expected: &str) {
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), ErrorKind::User, "{expected}: {error:?}");
    }
}

/// Places the built-in scene `id` at `pos`.
fn place_built_in(editor: &mut TestEditor, id: &str, pos: Pos2) -> NodeId {
    let scene = built_in_scenes()
        .iter()
        .find(|scene| scene.id == id)
        .unwrap();
    let in_scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: LibraryEntryId::built_in(scene).into(),
        scene: in_scene,
        pos,
    });
    take_user_errors(editor, "previewed once placed, with nothing wired into it");
    node
}

/// Double x's number wired into Keep the first rows' integer count: a
/// conversion with a choice, its rounding.
fn number_into_integer(editor: &mut TestEditor) -> Wire<NodeId> {
    let double = place_built_in(editor, "test.double_x", Pos2::new(-300.0, 0.0));
    let first_rows = place_built_in(editor, "table.keep_first_rows", Pos2::new(0.0, 0.0));
    let wire = Wire {
        from: OutPin {
            node: double,
            output: output_id("twice"),
        },
        to: input(first_rows, "count"),
    };
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    take_user_errors(editor, "a Table input still wired nothing");
    wire
}

/// The kind step the wire `wire` offers by default.
fn offered_kind(editor: &TestEditor, wire: Wire<NodeId>) -> Option<KindStep> {
    match editor
        .document()
        .projected_plug(wire)
        .map(|projected| &projected.plug)
    {
        Some(WirePlug::Allowed(offer)) => offer.kind_step(),
        plug => panic!("the wire plugs: {plug:?}"),
    }
}

fn connect(editor: &mut TestEditor, wire: Wire<NodeId>) {
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
}

/// A Bool wired into a number reads as 0 or 1, and a number into a Bool as
/// true above a threshold, which the selected wire's Inspector edits.
#[test]
fn a_bool_and_a_number_are_read_as_each_other_on_a_wire() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let intrinsic = |editor: &mut TestEditor, id: &str, pos| {
        editor.node(AddNode {
            placing: Placing::Intrinsic(id.to_owned()),
            scene,
            pos,
        })
    };
    let truth = intrinsic(&mut editor, "value.bool", Pos2::new(-300.0, 0.0));
    let double = place_built_in(&mut editor, "test.double_x", Pos2::ZERO);
    let shown = intrinsic(&mut editor, "output.bool", Pos2::new(300.0, 0.0));
    let into_number = Wire {
        from: OutPin {
            node: truth,
            output: output_id(GRAPH_UI_NODE_PIN),
        },
        to: input(double, "x"),
    };
    let into_bool = Wire {
        from: OutPin {
            node: double,
            output: output_id("twice"),
        },
        to: InPin {
            node: shown,
            input: input_id(GRAPH_UI_NODE_PIN),
        },
    };
    connect(&mut editor, into_number);
    connect(&mut editor, into_bool);
    assert_eq!(
        offered_kind(&editor, into_number),
        Some(KindStep::Reading(WireReading::BoolToNumber))
    );
    assert_eq!(
        offered_kind(&editor, into_bool),
        Some(KindStep::Reading(WireReading::NumberToBool(
            Threshold::DEFAULT
        )))
    );
    let above_one = Conversion {
        kind: Some(WireReading::NumberToBool(Threshold(FloatBits(1.0)))),
        ..Conversion::default()
    };
    editor
        .run_command(SetWireConversion {
            wire: Some(into_bool),
            conversion: above_one,
        })
        .unwrap();
    assert_eq!(
        editor.document().wire_conversion(into_bool.to),
        Some(&above_one)
    );
    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: [into_bool].into(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.ui().query_by_label("True above").is_some());
    assert!(editor.take_error().is_none(), "the graph compiles");
}

fn floor() -> Conversion {
    Conversion {
        kind: Some(WireReading::NumberToInteger(Rounding::Floor)),
        ..Conversion::default()
    }
}

/// A number into an integer plugs, rounded; choosing the floor recompiles,
/// and is what the selected wire's Inspector edits.
#[test]
fn a_conversion_chosen_on_a_wire_recompiles_and_shows_in_the_inspector() {
    let mut editor = TestEditor::new();
    let wire = number_into_integer(&mut editor);
    assert!(wires(&editor).contains(&wire));
    let Some(WirePlug::Allowed(offer)) = editor
        .document()
        .projected_plug(wire)
        .map(|projected| &projected.plug)
    else {
        panic!("a number plugs into an integer");
    };
    assert_eq!(
        offer.kind_step(),
        Some(KindStep::Reading(WireReading::NumberToInteger(
            Rounding::Round
        )))
    );

    let key = |editor: &TestEditor| {
        let document = editor.document();
        let scene = document.scene_of(wire.to.node).unwrap();
        document.compiled_scene_key(scene).unwrap()
    };
    let before = key(&editor);
    editor
        .run_command(SetWireConversion {
            wire: Some(wire),
            conversion: floor(),
        })
        .unwrap();
    take_user_errors(&mut editor, "a Table input still wired nothing");
    assert_eq!(editor.document().wire_conversion(wire.to), Some(&floor()));
    assert_ne!(key(&editor), before, "a new conversion recompiles");

    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: [wire].into(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.ui().query_by_label("Rounding").is_some());

    // Acting on the selected wire, as the Inspector's button does.
    editor.run_command(ResetWireConversion::default()).unwrap();
    take_user_errors(&mut editor, "a Table input still wired nothing");
    assert_eq!(editor.document().wire_conversion(wire.to), None);
}

/// A conversion that does not fit the wire's types is refused, not stored.
#[test]
fn a_conversion_of_other_types_is_refused() {
    let mut editor = TestEditor::new();
    let wire = number_into_integer(&mut editor);
    let tonemap = Conversion {
        kind: Some(WireReading::RadianceToColor(
            slots::RadianceToColor::Tonemap,
        )),
        ..Conversion::default()
    };
    let answer = editor
        .run_command(SetWireConversion {
            wire: Some(wire),
            conversion: tonemap,
        })
        .unwrap();
    assert!(matches!(answer, CommandCompletion::Unavailable { .. }));
}

/// An image into a number input does not plug: `graph.connect` is
/// unavailable and names the fixes, though the canvas lets the wire drop to
/// offer them.
#[test]
fn connecting_an_image_into_a_number_is_refused_with_its_fixes() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "float_then_image.fs", Pos2::new(0.0, 0.0));
    let (from, to) = (image_output(generator), input(post, "amount"));

    let plug = editor.document().compute_plug(from, to);
    let WirePlug::Refused { fixes, .. } = &plug else {
        panic!("an image does not plug into a number, but {plug:?}");
    };
    assert!(fixes.contains(&QuickFix::SampleImage));
    assert!(plug.may_connect(), "the canvas offers what bridges it");

    let answer = editor
        .run_command(Connect {
            from,
            to,
            quick_fix: None,
        })
        .unwrap();
    let CommandCompletion::Unavailable { reason } = answer else {
        panic!("connected a refused wire");
    };
    assert!(reason.contains("sample_image"));
    assert!(wires(&editor).is_empty());
}

/// With a quick fix, the UiNode bridging the wire is placed and wired on
/// both sides, and one undo takes all of it back.
#[test]
fn connecting_through_a_quick_fix_places_and_wires_it_in_one_undo_entry() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "float_then_image.fs", Pos2::new(0.0, 0.0));
    let before = super::nodes(&editor);

    editor
        .run_command(Connect {
            from: image_output(generator),
            to: input(post, "amount"),
            quick_fix: Some(QuickFix::SampleImage),
        })
        .unwrap();
    take_user_errors(
        &mut editor,
        "the stand-in for Sample Image in the tests does not compile",
    );
    let added: Vec<NodeId> = super::nodes(&editor).difference(&before).copied().collect();
    let [bridge] = added[..] else {
        panic!("placed {added:?}");
    };
    let wired = wires(&editor);
    assert!(
        wired
            .iter()
            .any(|wire| wire.from.node == generator && wire.to.node == bridge)
    );
    assert!(
        wired
            .iter()
            .any(|wire| wire.from.node == bridge && wire.to == input(post, "amount"))
    );

    undo(&mut editor);
    take_user_errors(&mut editor, "the stand-in, gone, still reported");
    assert_eq!(super::nodes(&editor), before);
    assert!(wires(&editor).is_empty());
}

/// A Table wired into an input taking one value of a row applies the UiNode
/// to every row - which `slots::plug` alone refuses.
#[test]
fn a_table_into_a_value_input_is_an_implicit_map() {
    let mut editor = TestEditor::new();
    let table = new_table(&mut editor);
    let compare = place_built_in(&mut editor, "test.x_greater_than_y", Pos2::new(300.0, 0.0));
    let table_output = editor.document().interface(table).unwrap().outputs[0]
        .contract
        .id
        .clone();
    let from = OutPin {
        node: node_placing(&editor, table),
        output: output_id(table_output.as_str()),
    };
    let plug = editor.document().compute_plug(from, input(compare, "x"));
    assert!(matches!(plug, WirePlug::RowsRead));
    assert!(plug.may_connect());
}

/// A selected UiNode shows a widget for each value input nothing is wired
/// into, and none once deselected: the body of a UiNode has none.
#[test]
fn the_inspector_shows_the_value_inputs_of_the_selected_node() {
    let mut editor = TestEditor::new();
    let post = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let value_widgets =
        |editor: &TestEditor| editor.ui().query_all_by_role(Role::SpinButton).count();
    assert_eq!(value_widgets(&editor), 1, "`amount`, selected once placed");

    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(value_widgets(&editor), 0);

    editor
        .run_command(Select {
            nodes: [post].into(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(value_widgets(&editor), 1);
}

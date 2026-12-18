//! A wire is checked as it is drawn: the canvas and `graph.connect` ask
//! `Document::compute_plug`, which accepts a subtype and a conversion with
//! choices, and a refused wire only to offer what could be inserted on it. The
//! conversion chosen on a wire is set through commands, recompiles, and is
//! what the Inspector shows of a selected wire; a selected UiNode shows the
//! values of its unwired inputs there.

use super::tables::{new_table, node_placing};
use super::{
    add_intrinsic, all_nodes, all_wires, built_in, place, reload_entries, render_node, replaced,
    undo, wires,
};
use crate::command::CommandCompletion;
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::{AddNode, Connect, ResetWireConversion, SetWireConversion};
use crate::document::output_ui_node_pin;
use crate::document::test_support::input_ui_node_pin;
use crate::document::test_support::{DISK_BRICK, brick_entry, image_output, input};
use crate::document::{NodeId, WirePlug, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use egui_noodle::{OutPin, Wire};
use slots::{
    Application, Conversion, QuickFix, RadianceToColor, ReadIn, Rounding, TruthThreshold,
    ValueTypeStep,
};
use utils::ErrorKind;
use utils::FloatBits;

/// Takes every error the editor reported, each a user error - what the step
/// just done is expected to report, `expected` - never a bug of ours.
fn take_user_errors(editor: &mut TestEditor, expected: &str) {
    take_errors_of_kind(editor, ErrorKind::User, expected);
}

/// Takes every error the editor reported, each of `kind`.
fn take_errors_of_kind(editor: &mut TestEditor, kind: ErrorKind, expected: &str) {
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), kind, "{expected}: {error:?}");
    }
}

/// Places the built-in scene `id` at `pos`.
fn place_built_in(editor: &mut TestEditor, id: &str, pos: Pos2) -> NodeId {
    let in_scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: built_in(id).into(),
        place_at: PlaceAt::Free {
            scene: in_scene,
            top_left: pos,
        },
        input: None,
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
    connect_wire(editor, wire);
    take_user_errors(editor, "a Table input still wired nothing");
    wire
}

/// The ValueType step the wire `wire` offers by default.
fn offered_kind(editor: &TestEditor, wire: Wire<NodeId>) -> Option<ValueTypeStep> {
    match editor
        .document()
        .projected_plug(wire)
        .map(|projected| &projected.plug)
    {
        Some(WirePlug::Allowed(offer)) => offer.value_type_step(),
        plug => panic!("the wire plugs: {plug:?}"),
    }
}

fn connect_wire(editor: &mut TestEditor, wire: Wire<NodeId>) {
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
}

/// A Bool wired into a number is a subtype, 0 or 1, and a number into a Bool
/// is true above a threshold, which the selected wire's Inspector edits.
#[test]
fn a_bool_and_a_number_are_read_as_each_other_on_a_wire() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let truth = add_intrinsic(&mut editor, scene, "value.bool", Pos2::new(-300.0, 0.0));
    let double = place_built_in(&mut editor, "test.double_x", Pos2::ZERO);
    let shown = add_intrinsic(&mut editor, scene, "output.bool", Pos2::new(300.0, 0.0));
    let into_number = Wire {
        from: input_ui_node_pin(truth),
        to: input(double, "x"),
    };
    let into_bool = Wire {
        from: OutPin {
            node: double,
            output: output_id("twice"),
        },
        to: output_ui_node_pin(shown),
    };
    connect_wire(&mut editor, into_number);
    connect_wire(&mut editor, into_bool);
    assert_eq!(
        offered_kind(&editor, into_number),
        Some(ValueTypeStep::Subtype),
        "a subtype, black or white once a colour"
    );
    assert_eq!(
        offered_kind(&editor, into_bool)
            .and_then(|step| step.route())
            .map(|route| route.read_in),
        Some(ReadIn::AboveThreshold(TruthThreshold::DEFAULT))
    );
    let above_one = Conversion {
        read_in: Some(ReadIn::AboveThreshold(TruthThreshold(FloatBits(1.0)))),
        ..Conversion::default()
    };
    editor
        .run_command(SetWireConversion {
            wire: Some(into_bool),
            conversion: above_one.clone(),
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
        read_in: Some(ReadIn::Rounded(Rounding::Floor)),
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
    assert_eq!(
        offered_kind(&editor, wire)
            .and_then(|step| step.route())
            .map(|route| route.read_in),
        Some(ReadIn::Rounded(Rounding::Round))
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
        read_in: Some(ReadIn::ShownAsColor(RadianceToColor::Tonemap)),
        ..Conversion::default()
    };
    let answer = editor
        .try_run_command(SetWireConversion {
            wire: Some(wire),
            conversion: tonemap,
        })
        .unwrap();
    assert!(matches!(answer, CommandCompletion::Unavailable { .. }));
}

/// An image into an ISF's number, which its code reads, is lifted: read at each point the ISF
/// computes.
#[test]
fn an_image_into_an_isf_s_number_is_lifted() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "float_then_image.fs", Pos2::new(0.0, 0.0));
    let plug = editor
        .document()
        .compute_plug(image_output(generator), input(post, "amount"));
    let WirePlug::Allowed(offer) = &plug else {
        panic!("an image plugs into an ISF's number, but {plug:?}");
    };
    assert_eq!(offer.application(), Application::Lifted);
}

/// An image into a number read on the CPU - an ISF's sizing a buffer - does not plug:
/// `graph.connect` is unavailable and names the fixes, though the canvas lets the wire drop to
/// offer them.
#[test]
fn connecting_an_image_into_a_number_is_refused_with_its_fixes() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "sized_by_a_float.fs", Pos2::new(0.0, 0.0));
    let (from, to) = (image_output(generator), input(post, "amount"));
    // The wire from the image `post` places while nothing is wired into it.
    let before = wires(&editor);

    let plug = editor.document().compute_plug(from, to);
    let WirePlug::Refused { fixes, .. } = &plug else {
        panic!("an image does not plug into a number, but {plug:?}");
    };
    assert!(fixes.contains(&QuickFix::SampleImage));
    assert!(
        plug.may_connect(),
        "the canvas offers what could be inserted on it"
    );

    let answer = editor
        .try_run_command(Connect {
            from,
            to,
            quick_fix: None,
        })
        .unwrap();
    let CommandCompletion::Unavailable { reason, .. } = answer else {
        panic!("connected a refused wire");
    };
    assert!(reason.contains("sample_image"));
    assert_eq!(wires(&editor), before);
}

/// With a quick fix, the UiNode inserted on the wire is placed and wired on
/// both sides, and one undo takes all of it back.
#[test]
fn connecting_through_a_quick_fix_places_and_wires_it_in_one_undo_entry() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "sized_by_a_float.fs", Pos2::new(0.0, 0.0));
    let before = (all_nodes(&editor), all_wires(&editor));

    editor
        .run_command(Connect {
            from: image_output(generator),
            to: input(post, "amount"),
            quick_fix: Some(QuickFix::SampleImage),
        })
        .unwrap();
    // A feature we lack, not the user's error: the stand-in has no build.
    take_errors_of_kind(
        &mut editor,
        ErrorKind::Unsupported,
        "the stand-in for Sample Image in the tests does not compile",
    );
    let added: Vec<NodeId> = (super::nodes(&editor).difference(&before.0))
        .copied()
        .collect();
    let [inserted] = added[..] else {
        panic!("placed {added:?}");
    };
    let wired = wires(&editor);
    assert!(
        wired
            .iter()
            .any(|wire| wire.from.node == generator && wire.to.node == inserted)
    );
    assert!(
        wired
            .iter()
            .any(|wire| wire.from.node == inserted && wire.to == input(post, "amount"))
    );

    undo(&mut editor);
    take_errors_of_kind(
        &mut editor,
        ErrorKind::Unsupported,
        "the stand-in, gone, still reported",
    );
    assert_eq!((all_nodes(&editor), all_wires(&editor)), before);
}

/// A Table wired into an input taking one value is refused: no UiNode is applied to every row.
#[test]
fn a_table_into_a_value_input_is_refused() {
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
    assert!(matches!(plug, WirePlug::Refused { .. }));
    assert!(!plug.may_connect());
}

/// A selected UiNode shows a widget for each value input nothing is wired
/// into, and none once deselected: the body of a UiNode has none.
#[test]
fn the_inspector_shows_the_value_inputs_of_the_selected_node() {
    let mut editor = TestEditor::new();
    let post = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let value_widgets = |editor: &TestEditor| editor.inspector_number_widgets().len();
    // `amount`, and the UiNode's resolution scale.
    assert_eq!(value_widgets(&editor), 2, "selected once placed");

    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(value_widgets(&editor), 1, "the scene's resolution scale");

    editor
        .run_command(Select {
            nodes: [post].into(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(value_widgets(&editor), 2);
}

/// A new version of a library entry renaming the output a wire leaves: the wire moves onto the
/// renamed output rather than hiding.
#[test]
fn a_wire_out_of_an_output_a_new_version_renames_moves_onto_it() {
    let mut editor = TestEditor::new();
    let disk = place(&mut editor, "Bricks/Disk.clbbrick", Pos2::new(-300.0, 0.0));
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let into_shape = input(outline, "shape");
    connect_wire(
        &mut editor,
        Wire {
            from: OutPin {
                node: disk,
                output: output_id("main"),
            },
            to: into_shape,
        },
    );
    editor.settle();
    let renamed = replaced(DISK_BRICK, r#"id: "main""#, r#"id: "distance""#);
    let renamed = replaced(&renamed, "fn main(", "fn distance(");
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Disk.clbbrick", &renamed)],
    );
    editor.settle();
    let moved = Wire {
        from: OutPin {
            node: disk,
            output: output_id("distance"),
        },
        to: into_shape,
    };
    assert!(wires(&editor).contains(&moved), "{:?}", wires(&editor));
    render_node(&mut editor, outline);
    assert!(editor.take_error().is_none());
}

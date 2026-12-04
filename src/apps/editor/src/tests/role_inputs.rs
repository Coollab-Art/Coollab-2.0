//! A Brick's role inputs in the editor: one placing a function while nothing is wired into it
//! picks it in a dropdown, its default until another is picked; one of a Brick a wire passes as
//! a function is that function's argument, the wire badged; a value wired into such an argument
//! refuses the wire, with unplugging it as a quick fix. Placed on the test library's Bricks:
//! Outline (its shape a Disk until another is picked), Disk, Square, Sine (a number of its `x`),
//! Plot (reading a curve) and Half (a constant number), and a Ring reading a shape, which the
//! test needing it adds to the library.

use super::library_copies::render;
use super::{undo, wires};
use crate::command::CommandCompletion;
use crate::command::commands::graph::{AddNode, Connect, Delete, PickScene, scenes_fitting_input};
use crate::command::commands::history::Batch;
use crate::command::commands::{SceneToRun, canvas};
use crate::document::test_support::{brick_entry, entry_id, input};
use crate::document::{NodeId, WirePlug, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_scenes::LibraryFileChange;
use egui::Pos2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_noodle::{OutPin, Wire};
use slots::{SlotId, ValueType};
use std::collections::BTreeSet;
use utils::ErrorKind;

/// Places the test library's Brick `name`, unpreviewed: a single number of code shown alone
/// does not compile.
fn add(editor: &mut TestEditor, name: &str, x: f32) -> NodeId {
    let scene = editor.shown_scene();
    editor.node(AddNode {
        placing: entry_id(&format!("Bricks/{name}.clbbrick")).into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(x, 0.0),
        },
        input: None,
    })
}

/// The output of a Brick, `main`.
fn main_of(node: NodeId) -> OutPin<NodeId> {
    OutPin {
        node,
        output: output_id("main"),
    }
}

fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

/// What the dropdown of the input `slot` of `node` lists, by name.
fn listed(editor: &TestEditor, node: NodeId, slot: &str) -> Vec<String> {
    let payload = &editor.document().node(node).unwrap().payload;
    let input = (payload.function_inputs())
        .find(|input| input.contract.id.as_str() == slot)
        .unwrap();
    scenes_fitting_input(editor.document(), editor.scene_library(), node, input)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// Picks the test library's Brick `name` for the input `slot` of `node`: what the command
/// answered.
fn pick(editor: &mut TestEditor, node: NodeId, slot: &str, name: &str) -> CommandCompletion {
    let scene = SceneToRun::Library(entry_id(&format!("Bricks/{name}.clbbrick")));
    let completion = editor
        .run_command(PickScene {
            node,
            slot: slot.to_owned(),
            scene,
        })
        .unwrap();
    editor.settle();
    completion
}

/// The name of what the input `slot` of `node` places: the scene picked, else its default.
fn placed_into(editor: &TestEditor, node: NodeId, slot: &str) -> Option<String> {
    let document = editor.document();
    let payload = &document.node(node)?.payload;
    let input = payload.scene_input(crate::document::input_id(slot))?;
    let scene = (payload.picks().get(&id(slot)).copied())
        .or_else(|| document.default_function_of(node, input))?;
    Some(document.scene(scene)?.name().to_owned())
}

/// An Outline's shape places a Disk until another shape is picked for it, which recompiles; a
/// number does not fit it. Undo takes the pick back.
#[test]
fn an_unwired_role_input_places_its_default_until_another_is_picked() {
    let mut editor = TestEditor::new();
    let outline = add(&mut editor, "Outline", 0.0);
    let payload = &editor.document().node(outline).unwrap().payload;
    let shape = payload
        .scene_input(crate::document::input_id("shape"))
        .unwrap();
    assert!(payload.function_inputs().any(|input| input == shape));
    assert_eq!(
        placed_into(&editor, outline, "shape").as_deref(),
        Some("Disk")
    );
    let listed = listed(&editor, outline, "shape");
    assert!(
        listed.contains(&"Disk".to_owned()) && listed.contains(&"Square".to_owned()),
        "{listed:?}"
    );
    assert!(!listed.contains(&"Sine".to_owned()), "{listed:?}");
    render(&mut editor, outline);

    let refused = pick(&mut editor, outline, "shape", "Sine");
    assert!(matches!(refused, CommandCompletion::Unavailable { .. }));
    let compiles = editor.compiles_ended();
    pick(&mut editor, outline, "shape", "Square");
    assert_eq!(
        placed_into(&editor, outline, "shape").as_deref(),
        Some("Square")
    );
    render(&mut editor, outline);
    assert!(editor.compiles_ended() > compiles);

    undo(&mut editor);
    assert_eq!(
        placed_into(&editor, outline, "shape").as_deref(),
        Some("Disk")
    );
}

/// The Inspector shows an unwired role input placing a function as a dropdown of what it may
/// place, never a value's widget: picking in it picks.
#[test]
fn the_inspector_shows_a_role_input_as_a_pick() {
    let mut editor = TestEditor::new();
    let outline = add(&mut editor, "Outline", 0.0);
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([outline]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
    editor.ui().get_by_role(Role::ComboBox).click_accesskit();
    editor.settle();
    editor.ui().get_by_label("Square").click_accesskit();
    editor.settle();
    assert_eq!(
        placed_into(&editor, outline, "shape").as_deref(),
        Some("Square")
    );
}

/// Sine wired into Plot's curve is passed as the function of its `x`: the wire badged, `x` its
/// argument, which compiles.
#[test]
fn a_brick_passed_as_a_function_has_its_role_inputs_as_arguments() {
    let mut editor = TestEditor::new();
    let sine = add(&mut editor, "Sine", 0.0);
    let plot = add(&mut editor, "Plot", 300.0);
    let wire = Wire {
        from: main_of(sine),
        to: input(plot, "curve"),
    };
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    let projected = editor.document().projected_plug(wire).unwrap();
    assert!(projected.plug.passes_a_function());
    assert!(
        (projected.badge.as_deref()).is_some_and(|badge| badge.contains("function")),
        "{:?}",
        projected.badge
    );
    let payload = &editor.document().node(sine).unwrap().payload;
    let argument = |slot: &str| {
        payload.is_argument(
            payload
                .scene_input(crate::document::input_id(slot))
                .unwrap(),
        )
    };
    assert!(argument("x"));
    assert!(!argument("amplitude"));
    render(&mut editor, plot);
}

/// A number wired into the `x` of a Sine passed as a function refuses the wire out of it, with
/// unplugging `x` as its fix: the Inspector's button on the refused wire removes the wire into
/// `x`, one undo entry, and the Sine plugs again.
#[test]
fn a_value_wired_into_an_argument_offers_to_unplug_it() {
    let mut editor = TestEditor::new();
    let half = add(&mut editor, "Half", -300.0);
    let sine = add(&mut editor, "Sine", 0.0);
    let plot = add(&mut editor, "Plot", 300.0);
    let passed = Wire {
        from: main_of(sine),
        to: input(plot, "curve"),
    };
    for (from, to) in [(passed.from, passed.to), (main_of(half), input(sine, "x"))] {
        editor
            .run_command(Connect {
                from,
                to,
                quick_fix: None,
            })
            .unwrap();
    }
    editor.settle();
    let plug = &editor.document().projected_plug(passed).unwrap().plug;
    assert!(matches!(plug, WirePlug::Refused { .. }));
    assert_eq!(plug.unplug_fix(), Some(&id("x")));

    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::new(),
            wires: BTreeSet::from([passed]),
        })
        .unwrap();
    editor.settle();
    editor.ui().get_by_label("Unplug `x`").click();
    editor.settle();
    assert!(!editor.document().holds_wire_into(input(sine, "x")));
    assert!(
        editor
            .document()
            .projected_plug(passed)
            .unwrap()
            .plug
            .plugs()
    );

    undo(&mut editor);
    assert!(editor.document().holds_wire_into(input(sine, "x")));
    drain_user_errors(&mut editor);
}

/// Dropping the wire of a Sine whose `x` is wired onto Plot's curve offers to unplug `x` and
/// connect, which one undo takes back whole.
#[test]
fn a_dropped_wire_refused_on_an_argument_unplugs_it_and_connects() {
    let mut editor = TestEditor::new();
    let half = add(&mut editor, "Half", -300.0);
    let sine = add(&mut editor, "Sine", 0.0);
    let plot = add(&mut editor, "Plot", 300.0);
    editor
        .run_command(Connect {
            from: main_of(half),
            to: input(sine, "x"),
            quick_fix: None,
        })
        .unwrap();
    let (from, to) = (main_of(sine), input(plot, "curve"));
    let plug = editor.document().compute_plug(from, to);
    assert!(
        plug.may_connect(),
        "the drop is let through, to offer the fix"
    );
    assert_eq!(plug.unplug_fix(), Some(&id("x")));

    let wires_before = wires(&editor);
    editor
        .run_command(Batch {
            label: "Unplug x and connect".to_owned(),
            commands: vec![
                Box::new(Delete::unplugging(editor.document(), sine, &id("x"))),
                Box::new(Connect {
                    from,
                    to,
                    quick_fix: None,
                }),
            ],
        })
        .unwrap();
    editor.settle();
    assert!(!editor.document().holds_wire_into(input(sine, "x")));
    assert!(editor.document().holds_wire_into(to));

    undo(&mut editor);
    assert_eq!(wires(&editor), wires_before);
    drain_user_errors(&mut editor);
}

/// A ring of copies of a shape: reads a function of a position.
const RING_BRICK: &str = r#"
```json5
{
    inputs: [{id: "shape", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return shape(p - vec2f(0.5, 0.0));
}
```
"#;

/// A lone Outline outlines the Disk its shape places, lifted: a shape, a function of a position,
/// as its pin shows and as compiling makes it - though it declares one distance. So it is
/// offered where a shape is read: in a Ring's dropdown.
#[test]
fn a_brick_is_typed_and_offered_as_its_role_defaults_place_it() {
    let mut editor = TestEditor::new();
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(brick_entry("Bricks/Ring.clbbrick", RING_BRICK)),
            warnings: Vec::new(),
        }],
        None,
    );
    let outline = add(&mut editor, "Outline", 0.0);
    let payload = &editor.document().node(outline).unwrap().payload;
    let output = payload.output_pin(output_id("main")).unwrap().slot_type;
    let output = output.as_leaf().unwrap();
    assert_eq!(*output.value_type(), ValueType::SignedDistance);
    assert!(output.form().is_image(), "{output:?}");

    let ring = add(&mut editor, "Ring", 300.0);
    let listed = listed(&editor, ring, "shape");
    assert!(listed.contains(&"Outline".to_owned()), "{listed:?}");
}

/// A Sine wired into Plot's curve and into a Disk's radius at once is passed as a function to
/// the Plot only: the Disk still reads its value, of its `x`, which is no argument then.
#[test]
fn a_brick_also_read_as_a_value_has_no_argument() {
    let mut editor = TestEditor::new();
    let sine = add(&mut editor, "Sine", 0.0);
    let plot = add(&mut editor, "Plot", 300.0);
    let disk = add(&mut editor, "Disk", 300.0);
    let passed = Wire {
        from: main_of(sine),
        to: input(plot, "curve"),
    };
    for to in [passed.to, input(disk, "radius")] {
        editor
            .run_command(Connect {
                from: main_of(sine),
                to,
                quick_fix: None,
            })
            .unwrap();
    }
    editor.settle();
    let projected = editor.document().projected_plug(passed).unwrap();
    assert!(projected.plug.passes_a_function());
    let payload = &editor.document().node(sine).unwrap().payload;
    let x = payload.scene_input(crate::document::input_id("x")).unwrap();
    assert!(!payload.is_argument(x));
    drain_user_errors(&mut editor);
}

/// Takes the user errors the graph's compiles surfaced: the previewed output reads nothing
/// these tests wire.
fn drain_user_errors(editor: &mut TestEditor) {
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), ErrorKind::User, "{error:?}");
    }
}

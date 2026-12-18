//! A Brick's role inputs in the editor: one placing a function while nothing is wired into it
//! picks it in a dropdown, its default until another is picked; one of a Brick a wire passes as
//! a function is that function's argument, the wire badged; a value wired into such an argument
//! refuses the wire, with unplugging it as a quick fix. Placed on the test library's Bricks:
//! Outline (its shape a Disk until another is picked), Disk, Square, Sine (a number of its `x`),
//! Plot (reading a curve) and Half (a constant number), and a Ring reading a shape, which the
//! test needing it adds to the library.

use super::library_copies::{render, render_at};
use super::{built_in, is_shown, reload_entry, undo, wires};
use crate::command::CommandCompletion;
use crate::command::commands::graph::{AddNode, Connect, Delete, PickScene};
use crate::command::commands::history::Batch;
use crate::command::commands::{SceneToRun, canvas};
use crate::document::test_support::{brick_entry, entry_id, input};
use crate::document::{NodeId, PinKind, TakesAFunction, WirePlug, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_noodle::{OutPin, Wire};
use slots::{SlotId, ValueType};
use std::collections::BTreeSet;

/// Places the test library's Brick `name`, unpreviewed.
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
    let input = (editor.document()).function_input(node, &id(slot)).unwrap();
    (input.fitting_scenes(editor.document(), editor.scene_library()))
        .into_iter()
        .map(|scene| scene.name)
        .collect()
}

/// Picks the test library's Brick `name` for the input `slot` of `node`.
fn pick(editor: &mut TestEditor, node: NodeId, slot: &str, name: &str) {
    editor.run_command(pick_brick(node, slot, name)).unwrap();
    editor.settle();
}

/// The command picking the test library's Brick `name` for the input `slot` of `node`.
fn pick_brick(node: NodeId, slot: &str, name: &str) -> PickScene {
    PickScene {
        node,
        slot: slot.to_owned(),
        scene: SceneToRun::Library(entry_id(&format!("Bricks/{name}.clbbrick"))),
    }
}

/// The name of what the input `slot` of `node` places: the scene picked, else its default - both
/// a placement nested in it.
fn placed_into(editor: &TestEditor, node: NodeId, slot: &str) -> Option<String> {
    let document = editor.document();
    let owned = document.owned_at(node, &id(slot))?;
    let scene = document.stored_kind(owned)?.scene()?;
    Some(document.scene(scene)?.name().to_owned())
}

/// An Outline's shape places a Disk until another shape is picked for it, which recompiles; a
/// number does not fit it. Undo takes the pick back.
#[test]
fn an_unwired_role_input_places_its_default_until_another_is_picked() {
    let mut editor = TestEditor::new();
    let outline = add(&mut editor, "Outline", 0.0);
    let shape = editor.document().function_input(outline, &id("shape"));
    assert!(
        shape.is_some_and(|shape| matches!(shape.takes, TakesAFunction::InPlaceOfDefault { .. }))
    );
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

    let refused = editor
        .try_run_command(pick_brick(outline, "shape", "Sine"))
        .unwrap();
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

/// A colour subject writing `widget: "value"` shows its colour's widget in the Inspector, never
/// a dropdown, and places nothing.
#[test]
fn the_inspector_shows_a_subject_declared_a_value_as_its_widget() {
    let mut editor = TestEditor::new();
    reload_entry(
        &mut editor,
        (
            brick_entry("Bricks/Tinted.clbbrick", TINTED_BRICK),
            Vec::new(),
        ),
    );
    let tinted = add(&mut editor, "Tinted", 0.0);
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([tinted]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
    assert!(is_shown(&editor, "Tint"));
    assert!(
        editor
            .ui()
            .query_all_by_role(Role::ComboBox)
            .next()
            .is_none()
    );
    assert_eq!(placed_into(&editor, tinted, "tint"), None);
    assert!(editor.take_error().is_none());
}

/// A colour darkened by half: its colour, what it works on, a value widget.
const TINTED_BRICK: &str = r#"
```json5
{
    inputs: [{id: "tint", label: "Tint", type: "Color", space: "srgb", alpha: "Straight", default: {r: 1, g: 0.5, b: 0, a: 1}, role: "modifier.input", widget: "value"}],
    outputs: [{id: "main", type: "Color", space: "srgb", alpha: "Straight", role: "modifier.output"}],
}
```

```wgsl
fn main() -> vec4f {
    let tint = tint();
    return vec4f(tint.rgb * 0.5, tint.a);
}
```
"#;

/// Sine wired into Plot's curve is passed as the function of its `x`, the input taking the
/// curve's parameter: the wire badged, `x` its argument, which compiles.
#[test]
fn a_brick_passed_as_a_function_takes_the_reader_s_parameter_as_its_argument() {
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
    assert!(projected.function_arguments.is_some());
    assert!(
        (projected.badge.as_deref()).is_some_and(|badge| badge.contains("function")),
        "{:?}",
        projected.badge
    );
    let payload = &editor.document().node(sine).unwrap().payload;
    let argument = |slot: &str| payload.derived().is_function_argument(&id(slot));
    assert!(argument("x"));
    assert!(!argument("amplitude"));
    render(&mut editor, plot);
}

/// A Sine previewed shows its value; wired into the built-in Plot, it is drawn as the curve of its
/// `x`, which the Plot shows.
#[test]
fn a_sine_is_seen_as_a_curve_through_a_plot() {
    let mut editor = TestEditor::new();
    let sine = add(&mut editor, "Sine", 0.0);
    render(&mut editor, sine);
    let scene = editor.shown_scene();
    let plot = editor.node(AddNode {
        placing: built_in("view.plot").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    let wire = Wire {
        from: main_of(sine),
        to: input(plot, "function"),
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
    assert_eq!(projected.function_arguments, Some(vec![id("x")]));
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
    assert_eq!(plug.input_to_unplug(), Some(&id("x")));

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
    assert_eq!(plug.input_to_unplug(), Some(&id("x")));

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
}

/// A ring of copies of a shape: reads a function of a position.
const RING_BRICK: &str = r#"
```json5
{
    inputs: [{id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, bounds: {dilate: "0.5"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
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
fn a_brick_is_typed_and_offered_as_its_picker_defaults_place_it() {
    let mut editor = TestEditor::new();
    reload_entry(
        &mut editor,
        (brick_entry("Bricks/Ring.clbbrick", RING_BRICK), Vec::new()),
    );
    let outline = add(&mut editor, "Outline", 0.0);
    let payload = &editor.document().node(outline).unwrap().payload;
    let output = payload
        .derived()
        .output_pin(output_id("main"))
        .unwrap()
        .slot_type
        .clone();
    let output = output.as_leaf().unwrap();
    assert_eq!(*output.value_type(), ValueType::SignedDistance);
    assert!(output.form().is_function_of_a_position_2d(), "{output:?}");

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
    assert!(projected.function_arguments.is_some());
    let payload = &editor.document().node(sine).unwrap().payload;
    assert!(!payload.derived().is_function_argument(&id("x")));
}

/// How far the aspect ratio it is given is from the one of the render size it is given.
const ASPECT_RATIO_BRICK: &str = r#"
```json5
{
    inputs: [
        {id: "size", type: "Size2D", role: "render_size"},
        {id: "aspect_ratio", type: "Number", role: "render_aspect_ratio"},
    ],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 {
    return abs(aspect_ratio() - size().x / size().y);
}
```
"#;

/// A Brick reading the render size and its aspect ratio shows each as an inherited pin, and is
/// given the render's, in step: the ratio is the size's, at a size whose ratio is not 1.
#[test]
fn a_brick_reading_the_render_size_and_its_aspect_ratio_is_given_them_in_step() {
    let mut editor = TestEditor::new();
    reload_entry(
        &mut editor,
        (
            brick_entry("Bricks/Aspect Ratio.clbbrick", ASPECT_RATIO_BRICK),
            Vec::new(),
        ),
    );
    let brick = add(&mut editor, "Aspect Ratio", 0.0);
    let pins: Vec<bool> = (editor.document().node(brick).unwrap().payload)
        .derived()
        .input_pins()
        .iter()
        .map(|pin| pin.kind == PinKind::Inherited)
        .collect();
    assert_eq!(pins, [true, true], "both are inherited pins");
    editor.step();
    let distance = render_at(&mut editor, brick, 8, 4).get_pixel(0, 0).0[0];
    assert_eq!(distance, 0);
}

/// A Brick reading its caller's clock shows it as an inherited pin, on Auto, as any scene placed
/// does, and is given the preview's time.
#[test]
fn a_brick_reading_the_time_shows_its_inherited_pin_and_is_given_the_preview_s() {
    let mut editor = TestEditor::new();
    let clock = add(&mut editor, "Clock", 0.0);
    let pins: Vec<bool> = (editor
        .document()
        .node(clock)
        .unwrap()
        .payload
        .derived()
        .input_pins()
        .iter())
    .map(|pin| pin.kind == PinKind::Inherited)
    .collect();
    assert_eq!(pins, [true], "its time is an inherited pin");
    let mut grey_at = |time_in_seconds: f64| {
        editor.set_preview_time((time_in_seconds * 1e9) as i64);
        editor.step();
        render(&mut editor, clock).get_pixel(0, 0).0[0]
    };
    let early = grey_at(0.25);
    let late = grey_at(0.75);
    assert!(late > early, "{late} at 0.75s, {early} at 0.25s");
}

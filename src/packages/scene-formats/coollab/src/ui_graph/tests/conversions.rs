//! Every wire `slots::plug` allows builds through the compiler: the one check keeping what slots
//! offers and what the compiler realizes from drifting apart.

use super::bricks::{COLOR_RAMP_ID, GLOWING_ID, brick_scene, glowing_scenes, shown_last};
use super::*;
use crate::{GRAPH_UI_NODE_PIN, GraphScene, OutputDeclaration, ValueDeclaration};
use runtime::operations::prelude::Operation;
use slots::{EditingSpec, LeafType, PlugEnd, PlugInto, ResolutionScale, ValueType};
use std::fmt::Write;

const WRAPPED_GENERATOR_ID: SceneId = SceneId::from_raw(90);

/// A graph scene showing the [`GENERATOR`] ISF on its image Output.
fn wrapped_generator() -> GraphScene {
    let output = OutputDeclaration {
        id: SlotId::new("image").unwrap(),
        label: "image".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        archetype_part: None,
    };
    let child = UiGraph::new(
        WRAPPED_GENERATOR_ID,
        vec![
            ui_node(GENERATOR_ID, "generator"),
            ui_node_of(UiNodeKind::Output(output), "image output"),
        ],
        vec![wire(0, 1, GRAPH_UI_NODE_PIN)],
    );
    GraphScene::new(child, scenes())
}

/// `scenes`, with [`wrapped_generator`].
fn with_wrapped_generator(mut scenes: Scenes) -> Scenes {
    scenes.insert_keeping_compiles(Scene::from_source(
        WRAPPED_GENERATOR_ID,
        "wrapped generator",
        SceneHashes::of_whole_source(0),
        wrapped_generator(),
    ));
    scenes
}

/// An ISF wrapped in a graph scene, wired into the Color Ramp's `t`, is read as a number at each
/// point as the ISF itself is.
#[test]
fn a_graph_scene_wrapping_an_isf_into_a_ramp_s_number_compiles() {
    let previewed = shown_last(
        vec![
            ui_node(WRAPPED_GENERATOR_ID, "wrapped"),
            ui_node(COLOR_RAMP_ID, "ramp"),
        ],
        vec![connection(0, "image", 1, "t")],
    );
    compile_against(&previewed, &with_wrapped_generator(glowing_scenes())).unwrap();
}

/// An ISF, an image with alpha, wired into a function of a number computing an sRGB colour
/// without alpha, is lifted, its alpha removed in the code reading it.
#[test]
fn an_isf_into_a_function_of_a_number_without_alpha_compiles() {
    let previewed = shown_last(
        vec![
            ui_node(GENERATOR_ID, "generator"),
            ui_node(GLOWING_ID, "glowing"),
        ],
        vec![wire(0, 1, "color")],
    );
    compile_against(&previewed, &glowing_scenes()).unwrap();
}

/// A ValueType in one encoding, as a Brick declares it.
struct Typed {
    label: &'static str,
    /// Its declaration's fields: `type: "Color", space: "srgb"`.
    declared: &'static str,
    wgsl: &'static str,
    /// A WGSL value of it.
    value: &'static str,
    /// A WGSL number read from `{}`, one of it.
    as_number: &'static str,
    /// What a Value UiNode holding one is: `None` where no Value UiNode holds one (a `Length`, a
    /// `SignedDistance`, an `Angle`), or none is in the table.
    value_slot: Option<SlotType>,
}

fn typed() -> Vec<Typed> {
    let single = |value_type| Some(SlotType::single(value_type));
    let float = |label, declared, value_slot| Typed {
        label,
        declared,
        wgsl: "f32",
        value: "0.5",
        as_number: "{}",
        value_slot,
    };
    let colour_typed = |label, declared, value_slot| Typed {
        label,
        declared,
        wgsl: "vec4f",
        value: "vec4f(0.5, 0.25, 0.75, 0.5)",
        as_number: "{}.x",
        value_slot,
    };
    vec![
        float("Number", r#"type: "Number""#, single(ValueType::Number)),
        Typed {
            label: "Integer",
            declared: r#"type: "Integer""#,
            wgsl: "i32",
            value: "1",
            as_number: "f32({})",
            value_slot: single(ValueType::Integer),
        },
        float(
            "Percentage",
            r#"type: "Percentage""#,
            single(ValueType::Percentage),
        ),
        float("Length", r#"type: "Length""#, None),
        float("SignedDistance", r#"type: "SignedDistance""#, None),
        float(
            "Angle in radians",
            r#"type: "Angle", unit: "Radians""#,
            None,
        ),
        float(
            "Angle in degrees",
            r#"type: "Angle", unit: "Degrees""#,
            None,
        ),
        Typed {
            label: "Vector2",
            declared: r#"type: "Vector2""#,
            wgsl: "vec2f",
            value: "vec2f(0.5, 0.25)",
            as_number: "{}.x",
            value_slot: single(ValueType::Vector2),
        },
        colour_typed(
            "sRGB colour without alpha",
            r#"type: "Color", space: "srgb""#,
            // TODO(Formats) a Value UiNode of a colour without alpha, which holds no value input.
            None,
        ),
        colour_typed(
            "sRGB colour, premultiplied",
            r#"type: "Color", space: "srgb", alpha: "Premultiplied""#,
            Some(SlotType::Leaf(
                LeafType::single(ValueType::Color).with_alpha(),
            )),
        ),
        colour_typed(
            "linear sRGB colour, straight",
            r#"type: "Color", space: "linear_srgb", alpha: "Straight""#,
            None,
        ),
        colour_typed(
            "Radiance",
            r#"type: "Radiance""#,
            Some(SlotType::Leaf(
                LeafType::single(ValueType::Radiance).with_alpha(),
            )),
        ),
        colour_typed(
            "Oklab colour without alpha",
            r#"type: "Color", space: "oklab""#,
            None,
        ),
    ]
}

/// What a wire of the matrix carries.
#[derive(Clone, Copy, Debug)]
enum Producer {
    /// A Brick computing one value.
    CodeValue,
    /// A Brick computing a function of a `Position2D`.
    CodeFunction,
    /// The same, stored as ImageData by its UiNode's resolution scale.
    DataFunction,
    /// A Value UiNode.
    DataValue,
}

/// What a wire of the matrix goes into: an input of a Brick of one value, or of a function of
/// one of these.
#[derive(Clone, Copy, Debug)]
enum Reader {
    Value,
    FunctionOfANumber,
    FunctionOfAPosition,
}

/// The scene of the Brick of each type and form, by index into [`typed`].
fn producer_id(index: usize, function: bool) -> SceneId {
    SceneId::from_raw(1000 + 2 * index as u64 + u64::from(function))
}

fn reader_id(index: usize, reader: Reader) -> SceneId {
    SceneId::from_raw(2000 + 3 * index as u64 + reader as u64)
}

fn producer_brick(typed: &Typed, function: bool) -> String {
    let Typed {
        declared,
        wgsl,
        value,
        ..
    } = typed;
    let (output, parameters) = if function {
        (
            format!(
                r#"type: {{parameters: [{{id: "p", type: "Position2D"}}], returns: {{{declared}}}}}"#
            ),
            "p: vec2f",
        )
    } else {
        (declared.to_string(), "")
    };
    format!(
        "
```json5
{{
    outputs: [{{id: \"main\", {output}}}],
}}
```

```wgsl
fn main({parameters}) -> {wgsl} {{
    return {value};
}}
```
"
    )
}

fn reader_brick(typed: &Typed, reader: Reader) -> String {
    let declared = typed.declared;
    let function = |parameter: &str| {
        format!(
            r#"type: {{parameters: [{{id: "a", type: "{parameter}"}}], returns: {{{declared}}}}}"#
        )
    };
    let (input, call) = match reader {
        Reader::Value => (declared.to_string(), "x()"),
        Reader::FunctionOfANumber => (function("Number"), "x(0.5)"),
        Reader::FunctionOfAPosition => (function("Position2D"), "x(p)"),
    };
    let number = typed.as_number.replace("{}", call);
    format!(
        "
```json5
{{
    inputs: [{{id: \"x\", {input}}}],
    outputs: [{{id: \"main\", type: {{parameters: [{{id: \"p\", type: \"Position2D\"}}], returns: {{type: \"Color\", space: \"srgb\"}}}}}}],
}}
```

```wgsl
fn main(p: vec2f) -> vec4f {{
    return vec4f(vec3f({number}), 1.0);
}}
```
"
    )
}

/// The ISFs, the wrapped generator, and the Bricks producing and reading each of [`typed`].
fn matrix_scenes(types: &[Typed]) -> Scenes {
    let mut scenes = with_wrapped_generator(scenes());
    for (index, typed) in types.iter().enumerate() {
        for function in [false, true] {
            let id = producer_id(index, function);
            let text = producer_brick(typed, function);
            scenes.insert_keeping_compiles(brick_scene(id, typed.label, &text));
        }
        for reader in [
            Reader::Value,
            Reader::FunctionOfANumber,
            Reader::FunctionOfAPosition,
        ] {
            let text = reader_brick(typed, reader);
            scenes.insert_keeping_compiles(brick_scene(
                reader_id(index, reader),
                typed.label,
                &text,
            ));
        }
    }
    scenes
}

/// One wire of the matrix: its producing UiNode and the output wired.
struct Wired {
    label: String,
    producer: UiNode,
    output: &'static str,
}

fn producers(types: &[Typed]) -> Vec<Wired> {
    let mut producers = vec![
        Wired {
            label: "an ISF".to_owned(),
            producer: ui_node(GENERATOR_ID, "producer"),
            output: "image",
        },
        Wired {
            label: "a graph scene wrapping an ISF".to_owned(),
            producer: ui_node(WRAPPED_GENERATOR_ID, "producer"),
            output: "image",
        },
    ];
    for (index, typed) in types.iter().enumerate() {
        for form in [
            Producer::CodeValue,
            Producer::CodeFunction,
            Producer::DataFunction,
            Producer::DataValue,
        ] {
            let label = format!("{form:?} of {}", typed.label);
            let (producer, output) = match form {
                Producer::CodeValue => (ui_node(producer_id(index, false), "producer"), "main"),
                Producer::CodeFunction => (ui_node(producer_id(index, true), "producer"), "main"),
                Producer::DataFunction => {
                    let mut producer = ui_node(producer_id(index, true), "producer");
                    producer.quality.resolution_scale = ResolutionScale::new(0.5).unwrap();
                    (producer, "main")
                }
                Producer::DataValue => {
                    let Some(slot_type) = typed.value_slot.clone() else {
                        continue;
                    };
                    let value = ValueDeclaration {
                        label: "value".to_owned(),
                        slot_type,
                        editing_spec: EditingSpec::default(),
                    };
                    (
                        ui_node_of(UiNodeKind::Value(value), "producer"),
                        GRAPH_UI_NODE_PIN,
                    )
                }
            };
            producers.push(Wired {
                label,
                producer,
                output,
            });
        }
    }
    producers
}

/// Whether `slots::plug` allows wiring `wired`'s output into `reader`'s input `x`, as the editor
/// asks it: `None` where `wired` has no interface, a producer of a type nothing gives yet.
fn is_allowed(scenes: &Scenes, wired: &Wired, reader: SceneId) -> Option<bool> {
    let from_interface = interface_of(&wired.producer.kind, scenes).ok()?;
    let placement = from_interface.placement(None, |_| None).unwrap();
    let output_index = (from_interface.outputs.iter())
        .position(|output| output.contract.id.as_str() == wired.output)
        .unwrap();
    let from_type = &placement.output_types[output_index];
    let from_contract = &from_interface.outputs[output_index].contract;
    let to_interface = interface_of(&UiNodeKind::Scene(PlacedScene::new(reader)), scenes).unwrap();
    let plugged = to_interface.plug_into(
        &path("x"),
        "x",
        PlugEnd::of_output(from_type, Some(from_contract)),
        None,
        |_| None,
    );
    Some(matches!(plugged, PlugInto::Allowed(_)))
}

/// Whether `executable` converts an ImageData from one ValueType into another by an op, per
/// texel: what the runtime checks only as it runs (`TexelSteps::between`), where the code reading
/// the image converts each value it reads instead.
fn converts_image_data_between_value_types(executable: &Executable) -> bool {
    (executable.functions())
        .flat_map(|(_, function)| function.code.operations.iter())
        .any(|operation| {
            matches!(operation, Operation::ConvertImage(convert)
                if convert.value_conversion.value_type_step.is_some())
        })
}

/// Whether the matrix's wires from the producer labelled `wired` do not build yet: ImageData of
/// a ValueType no code reads as a function sampling it, an integer, or none stores yet, a
/// `Vector2`.
// TODO(Compiler) none once 11b11's item 2 reads every ImageData as a function.
fn is_not_built_yet(wired: &str) -> bool {
    matches!(wired, "DataFunction of Integer" | "DataFunction of Vector2")
}

/// Every wire `slots::plug` allows, between the ValueTypes and encodings of [`typed`] - a value
/// or a function of a position, code or data - and an input of one value or a function of one,
/// builds through the compiler: what `plug` offers is what the compiler realizes.
#[test]
fn every_wire_plug_allows_compiles() {
    let types = typed();
    let scenes = matrix_scenes(&types);
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap();
    let mut failures: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut allowed = 0;
    let mut unexpectedly_built = Vec::new();
    let mut without_interface = BTreeSet::new();
    for wired in producers(&types) {
        for (index, typed) in types.iter().enumerate() {
            for reader in [
                Reader::Value,
                Reader::FunctionOfANumber,
                Reader::FunctionOfAPosition,
            ] {
                let reader_scene = reader_id(index, reader);
                match is_allowed(&scenes, &wired, reader_scene) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => {
                        without_interface.insert(wired.label.clone());
                        continue;
                    }
                }
                allowed += 1;
                let case = format!("{} into {reader:?} of {}", wired.label, typed.label);
                let previewed = shown_last(
                    vec![wired.producer.clone(), ui_node(reader_scene, "reader")],
                    vec![connection(0, wired.output, 1, "x")],
                );
                let built = build_preview(&previewed, &scenes).and_then(|(graph, _)| {
                    tasks
                        .run_and_wait("compile", |task| async move {
                            compile_root(Box::new(graph), CompileDebugOptions::current(), &task)
                                .await
                        })
                        .and_then(|compiled| {
                            if converts_image_data_between_value_types(&compiled.executable) {
                                Err(internal_error!(
                                    "an ImageData converted between ValueTypes per texel, which the runtime refuses"
                                ))
                            } else {
                                Ok(())
                            }
                        })
                });
                let expected_to_fail = is_not_built_yet(&wired.label);
                match built {
                    Ok(()) if expected_to_fail => unexpectedly_built.push(case),
                    Ok(()) => {}
                    Err(_) if expected_to_fail => {}
                    Err(error) => {
                        let cause = error.to_string().lines().next().unwrap_or("").to_owned();
                        failures.entry(cause).or_default().push(case);
                    }
                }
            }
        }
    }
    tasks.shutdown();
    let mut report = String::new();
    let failed: usize = failures.values().map(Vec::len).sum();
    writeln!(report, "{failed} of {allowed} allowed wires do not build").unwrap();
    writeln!(
        report,
        "producers without an interface: {without_interface:?}"
    )
    .unwrap();
    for (cause, cases) in &failures {
        writeln!(report, "\n{} x {cause}", cases.len()).unwrap();
        for case in cases {
            writeln!(report, "    {case}").unwrap();
        }
    }
    assert!(
        failures.is_empty() && without_interface.is_empty(),
        "{report}"
    );
    assert!(
        unexpectedly_built.is_empty(),
        "these build now, remove them from `is_not_built_yet`: {unexpectedly_built:#?}"
    );
}

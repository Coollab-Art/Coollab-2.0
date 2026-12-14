//! Every wire `slots::plug` allows builds through the compiler: the one check keeping what slots
//! offers and what the compiler realizes from drifting apart (`351-One Conversion Plan.md`).

use super::bricks::{COLOR_RAMP_ID, GLOWING_ID, brick_scene, glowing_scenes, shown_last};
use super::*;
use crate::{GRAPH_UI_NODE_PIN, GraphScene, OutputDeclaration, ValueDeclaration};
use compiler::pin::PinType;
use slots::{
    AlphaEncoding, AngleUnit, ColorSpaceId, ColorToNumber, Conversion, EditingSpec, Fit,
    FrequencyUnit, LeafType, Offer, PercentageToNumber, PlugEnd, PlugInto, RadianceToColor,
    ReadIn, ReadOut, ResolutionScale, Rounding, TimeUnit, TruthThreshold, ValueRange, ValueType,
};
use strum::IntoEnumIterator;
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

/// An image with alpha lifted into the subject of a modifier computing a colour, a single value
/// without alpha, is read straight, and the modifier's colour carries its alpha on: a colour
/// without alpha of its own becomes one with, premultiplied - an sRGB one lifted, a number read
/// from the colour alike.
#[test]
fn a_subject_lifting_a_colour_with_alpha_gives_its_alpha() {
    let types = typed();
    let scenes = matrix_scenes(&types);
    for label in ["sRGB colour without alpha", "Number"] {
        let index = (types.iter().position(|typed| typed.label == label)).unwrap();
        let previewed = shown_last(
            vec![
                ui_node(GENERATOR_ID, "generator"),
                ui_node(reader_id(index, Reader::Subject), "reader"),
            ],
            vec![connection(0, "image", 1, "x")],
        );
        let (graph, _) = build_preview(&previewed, &scenes).unwrap();
        let PinType::ValueFunction(shown) = &graph.output_pin_specs()[0].pin_type else {
            panic!("the modifier of a {label} shows no function");
        };
        assert_eq!(
            shown.encoding.alpha(),
            Some(AlphaEncoding::Premultiplied),
            "the modifier of a {label} shows {shown:?}"
        );
        compile_against(&previewed, &scenes).unwrap();
    }
}

const COLOUR_AND_FORCE_ID: SceneId = SceneId::from_raw(91);

/// A modifier of a colour computing a colour and, beside it, a force: a vector field, no colour.
const COLOUR_AND_FORCE: &str = r#"
```json5
{
    inputs: [{id: "x", type: "Color", space: "linear_srgb", role: "modifier.input"}],
    outputs: [
        {id: "main", type: "Color", space: "linear_srgb", role: "modifier.output"},
        {id: "pull", role: "force", type: {parameters: [{role: "position"}]}},
    ],
}
```

```wgsl
fn main() -> vec4f { return vec4f(1.0 - x().rgb, 1.0); }
fn pull(position: Vector) -> Vector { return -x().r * position; }
```
"#;

/// An image with alpha lifted into the subject of a modifier computing a colour and a force
/// compiles, the alpha forwarded into the colour alone: the force has none to carry.
#[test]
fn a_subject_forwards_its_alpha_into_the_colour_outputs_alone() {
    let mut scenes = matrix_scenes(&typed());
    scenes.insert_keeping_compiles(brick_scene(
        COLOUR_AND_FORCE_ID,
        "colour and force",
        COLOUR_AND_FORCE,
    ));
    let previewed = shown_last(
        vec![
            ui_node(GENERATOR_ID, "generator"),
            ui_node(COLOUR_AND_FORCE_ID, "modifier"),
        ],
        vec![connection(0, "image", 1, "x")],
    );
    let (graph, _) = build_preview(&previewed, &scenes).unwrap();
    let PinType::ValueFunction(shown) = &graph.output_pin_specs()[0].pin_type else {
        panic!("the modifier shows no function");
    };
    assert_eq!(shown.encoding.alpha(), Some(AlphaEncoding::Premultiplied));
    compile_against(&previewed, &scenes).unwrap();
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
    value_type: ValueType,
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
    let float = |label, value_type, declared, value_slot| Typed {
        label,
        value_type,
        declared,
        wgsl: "f32",
        value: "0.5",
        as_number: "{}",
        value_slot,
    };
    let colour_typed = |label, value_type, declared, value_slot| Typed {
        label,
        value_type,
        declared,
        wgsl: "vec4f",
        value: "vec4f(0.5, 0.25, 0.75, 0.5)",
        as_number: "{}.x",
        value_slot,
    };
    vec![
        float(
            "Number",
            ValueType::Number,
            r#"type: "Number""#,
            single(ValueType::Number),
        ),
        Typed {
            label: "Integer",
            value_type: ValueType::Integer,
            declared: r#"type: "Integer""#,
            wgsl: "i32",
            value: "1",
            as_number: "f32({})",
            value_slot: single(ValueType::Integer),
        },
        float(
            "Percentage",
            ValueType::Percentage,
            r#"type: "Percentage""#,
            single(ValueType::Percentage),
        ),
        float("Length", ValueType::Length, r#"type: "Length""#, None),
        float(
            "SignedDistance",
            ValueType::SignedDistance,
            r#"type: "SignedDistance""#,
            None,
        ),
        float(
            "Angle in radians",
            ValueType::Angle,
            r#"type: "Angle", unit: "Radians""#,
            None,
        ),
        float(
            "Angle in degrees",
            ValueType::Angle,
            r#"type: "Angle", unit: "Degrees""#,
            None,
        ),
        Typed {
            label: "Vector2",
            value_type: ValueType::Vector2,
            declared: r#"type: "Vector2""#,
            wgsl: "vec2f",
            value: "vec2f(0.5, 0.25)",
            as_number: "{}.x",
            value_slot: single(ValueType::Vector2),
        },
        Typed {
            label: "Position2D",
            value_type: ValueType::Position2D,
            declared: r#"type: "Position2D""#,
            wgsl: "vec2f",
            value: "vec2f(0.5, 0.25)",
            as_number: "{}.x",
            value_slot: None,
        },
        Typed {
            label: "Direction2D",
            value_type: ValueType::Direction2D,
            declared: r#"type: "Direction2D""#,
            wgsl: "vec2f",
            value: "vec2f(0.6, 0.8)",
            as_number: "{}.x",
            value_slot: None,
        },
        Typed {
            label: "Vector3",
            value_type: ValueType::Vector3,
            declared: r#"type: "Vector3""#,
            wgsl: "vec3f",
            value: "vec3f(0.5, 0.25, 0.75)",
            as_number: "{}.x",
            value_slot: single(ValueType::Vector3),
        },
        Typed {
            label: "Vector4",
            value_type: ValueType::Vector4,
            declared: r#"type: "Vector4""#,
            wgsl: "vec4f",
            value: "vec4f(0.5, 0.25, 0.75, 1.0)",
            as_number: "{}.x",
            value_slot: single(ValueType::Vector4),
        },
        float(
            "TimePoint",
            ValueType::TimePoint,
            r#"type: "TimePoint""#,
            None,
        ),
        float(
            "Duration",
            ValueType::Duration,
            r#"type: "Duration""#,
            None,
        ),
        colour_typed(
            "sRGB colour without alpha",
            ValueType::Color,
            r#"type: "Color", space: "srgb""#,
            // TODO(Formats) a Value UiNode of a colour without alpha, which holds no value input.
            None,
        ),
        colour_typed(
            "sRGB colour, premultiplied",
            ValueType::Color,
            r#"type: "Color", space: "srgb", alpha: "Premultiplied""#,
            Some(SlotType::Leaf(
                LeafType::single(ValueType::Color).with_alpha(),
            )),
        ),
        colour_typed(
            "linear sRGB colour, straight",
            ValueType::Color,
            r#"type: "Color", space: "linear_srgb", alpha: "Straight""#,
            None,
        ),
        colour_typed(
            "Radiance",
            ValueType::Radiance,
            r#"type: "Radiance""#,
            Some(SlotType::Leaf(
                LeafType::single(ValueType::Radiance).with_alpha(),
            )),
        ),
        colour_typed(
            "Oklab colour without alpha",
            ValueType::Color,
            r#"type: "Color", space: "oklab""#,
            None,
        ),
    ]
}

/// What a wire of the matrix carries.
#[derive(Clone, Copy, PartialEq, Debug)]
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
/// one of these, or the subject of a modifier computing a colour, one value - what is lifted into
/// it with alpha carrying its alpha on (`slots::AppliedInput::forwarded_alpha`).
#[derive(Clone, Copy, Debug)]
enum Reader {
    Value,
    FunctionOfANumber,
    FunctionOfAPosition,
    Subject,
}

const READERS: [Reader; 4] = [
    Reader::Value,
    Reader::FunctionOfANumber,
    Reader::FunctionOfAPosition,
    Reader::Subject,
];

/// The scene of the Brick of each type and form, by index into [`typed`].
fn producer_id(index: usize, function: bool) -> SceneId {
    SceneId::from_raw(1000 + 2 * index as u64 + u64::from(function))
}

fn reader_id(index: usize, reader: Reader) -> SceneId {
    SceneId::from_raw(2000 + READERS.len() as u64 * index as u64 + reader as u64)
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
            format!(r#"type: {{parameters: ["Position2D"], returns: {{{declared}}}}}"#),
            "p: vec2f",
        )
    } else {
        (declared.to_string(), "")
    };
    format!(
        "
```json5
{{
    outputs: [{{id: \"main\", {output}, role: \"generator.output\"}}],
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
        Reader::Subject => (declared.to_string(), "x()"),
    };
    let number = typed.as_number.replace("{}", call);
    if let Reader::Subject = reader {
        return format!(
            "
```json5
{{
    inputs: [{{id: \"x\", {input}, role: \"modifier.input\"}}],
    outputs: [{{id: \"main\", type: \"Color\", space: \"srgb\", role: \"modifier.output\"}}],
}}
```

```wgsl
fn main() -> vec4f {{
    return vec4f(vec3f({number}), 1.0);
}}
```
"
        );
    }
    format!(
        "
```json5
{{
    inputs: [{{id: \"x\", {input}}}],
    outputs: [{{id: \"main\", type: {{parameters: [\"Position2D\"], returns: {{type: \"Color\", space: \"srgb\"}}}}, role: \"generator.output\"}}],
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
        for reader in READERS {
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
    /// How a Brick, or a Value UiNode, gives it, and its ValueType: `None` for a scene of the
    /// matrix's own.
    made: Option<(Producer, ValueType)>,
    producer: UiNode,
    output: &'static str,
}

fn producers(types: &[Typed]) -> Vec<Wired> {
    let mut producers = vec![
        Wired {
            label: "an ISF".to_owned(),
            made: None,
            producer: ui_node(GENERATOR_ID, "producer"),
            output: "image",
        },
        Wired {
            label: "a graph scene wrapping an ISF".to_owned(),
            made: None,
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
                made: Some((form, typed.value_type)),
                producer,
                output,
            });
        }
    }
    producers
}

/// One input a wire of the matrix goes into: of a Brick reading one of [`typed`], or of what stores
/// the image it reads as data - an ISF whose vertex stage reads its size, and an image Output.
struct Read {
    label: String,
    reader: UiNode,
    input: &'static str,
}

fn reads(types: &[Typed]) -> Vec<Read> {
    let mut reads = vec![
        Read {
            label: "an ISF storing its image".to_owned(),
            reader: ui_node(POST_BY_TEXTURE_ID, "reader"),
            input: "input_image",
        },
        Read {
            label: "an image Output".to_owned(),
            reader: ui_node_of(
                UiNodeKind::Output(OutputDeclaration {
                    id: SlotId::new("image").unwrap(),
                    label: "image".to_owned(),
                    slot_type: SlotType::RADIANCE_IMAGE,
                    archetype_part: None,
                }),
                "reader",
            ),
            input: GRAPH_UI_NODE_PIN,
        },
    ];
    for (index, typed) in types.iter().enumerate() {
        for reader in READERS {
            reads.push(Read {
                label: format!("{reader:?} of {}", typed.label),
                reader: ui_node(reader_id(index, reader), "reader"),
                input: "x",
            });
        }
    }
    reads
}

/// Each choice of the kind of `out`.
fn read_outs_like(out: ReadOut) -> Vec<ReadOut> {
    match out {
        ReadOut::AsIs => vec![ReadOut::AsIs],
        ReadOut::InTimeUnit(_) => time_units().map(ReadOut::InTimeUnit).collect(),
        ReadOut::InFrequencyUnit(_) => FrequencyUnit::iter().map(ReadOut::InFrequencyUnit).collect(),
        ReadOut::InAngleUnit(_) => AngleUnit::iter().map(ReadOut::InAngleUnit).collect(),
        ReadOut::OfRange(_) => [
            PercentageToNumber::AsIs,
            PercentageToNumber::Remap(ValueRange::new(-1., 3.)),
        ]
        .map(ReadOut::OfRange)
        .to_vec(),
        ReadOut::ColorAsNumber(_) => ColorToNumber::iter().map(ReadOut::ColorAsNumber).collect(),
        ReadOut::Channels(_) => ColorSpaceId::iter().map(ReadOut::Channels).collect(),
    }
}

/// Each choice of the kind of `into`.
fn read_ins_like(into: ReadIn) -> Vec<ReadIn> {
    match into {
        ReadIn::AsIs => vec![ReadIn::AsIs],
        ReadIn::Normalized => vec![ReadIn::Normalized],
        ReadIn::InTimeUnit(_) => time_units().map(ReadIn::InTimeUnit).collect(),
        ReadIn::InFrequencyUnit(_) => FrequencyUnit::iter().map(ReadIn::InFrequencyUnit).collect(),
        ReadIn::InAngleUnit(_) => AngleUnit::iter().map(ReadIn::InAngleUnit).collect(),
        ReadIn::Rounded(_) => Rounding::iter().map(ReadIn::Rounded).collect(),
        ReadIn::AboveThreshold(_) => [TruthThreshold::DEFAULT, TruthThreshold::SIGNED]
            .map(ReadIn::AboveThreshold)
            .to_vec(),
        ReadIn::Channels(_) => ColorSpaceId::iter().map(ReadIn::Channels).collect(),
        ReadIn::ShownAsColor(_) => RadianceToColor::iter().map(ReadIn::ShownAsColor).collect(),
    }
}

fn time_units() -> impl Iterator<Item = TimeUnit> {
    [
        TimeUnit::Seconds,
        TimeUnit::Milliseconds,
        TimeUnit::Minutes,
        TimeUnit::Beats(slots::Tempo::DEFAULT),
    ]
    .into_iter()
}

/// Each conversion a wire offering `offer` is tested with: its default, then each part's every
/// other choice, the others at their default - a reading's, the fit.
fn choices(offer: &Offer) -> Vec<Option<Conversion>> {
    let mut choices = vec![None];
    if !offer.has_choice() {
        return choices;
    }
    let default = offer.default_choice();
    if let Some(route) = offer.route() {
        for out in read_outs_like(route.out) {
            if out != route.out {
                choices.push(Some(Conversion {
                    read_out: Some(out),
                    ..default.clone()
                }));
            }
        }
        for into in read_ins_like(route.into) {
            if into != route.into {
                choices.push(Some(Conversion {
                    read_in: Some(into),
                    ..default.clone()
                }));
            }
        }
    }
    if let Some(target) = offer.fit_into() {
        for fit in Fit::choices_into(target, ValueRange::new(0., 1.)) {
            if default.fit != Some(fit) {
                choices.push(Some(Conversion {
                    fit: Some(fit),
                    ..default.clone()
                }));
            }
        }
    }
    choices
}

/// What `slots::plug` offers wiring `wired`'s output into `read`, as the editor asks it: `Some(None)`
/// where it refuses the plug, `None` where `wired` has no interface, a producer of a type nothing
/// gives yet.
fn offer_of(scenes: &Scenes, wired: &Wired, read: &Read) -> Option<Option<Offer>> {
    let from_interface = interface_of(&wired.producer.kind, scenes).ok()?;
    let placement = from_interface.placement(None, |_| None).unwrap();
    let output_index = (from_interface.outputs.iter())
        .position(|output| output.contract.id.as_str() == wired.output)
        .unwrap();
    let from_type = &placement.output_types[output_index];
    let from_contract = &from_interface.outputs[output_index].contract;
    let to_interface = interface_of(&read.reader.kind, scenes).unwrap();
    let plugged = to_interface.plug_into(
        &path(read.input),
        read.input,
        PlugEnd::of_output(from_type, Some(from_contract)),
        None,
        |_| None,
    );
    Some(match plugged {
        PlugInto::Allowed(offer) => Some(offer),
        PlugInto::Refused { .. } => None,
    })
}

/// Whether the matrix's wire from `wired` through `offer` does not build yet: ImageData of a
/// ValueType no code reads as a function sampling it, an integer, or none stores yet, two 32-bit
/// floats; and converted, ImageData of a ValueType no shader holds as a function (an `Angle`, a
/// time), which only goes as it is into what reads its type.
// TODO(Compiler) an Integer ImageData read with `textureLoad` (no sampler filters integers), and
// a format storing an image of two 32-bit floats.
// TODO(Convert) ImageData of an Angle, a TimePoint or a Duration read as a function
// (`convert::image_read_as_function`), in the unit it is stored in.
fn is_not_built_yet(wired: &Wired, offer: &Offer) -> bool {
    match wired.made {
        Some((
            Producer::DataFunction,
            ValueType::Integer | ValueType::Vector2 | ValueType::Position2D | ValueType::Direction2D,
        )) => true,
        Some((
            Producer::DataFunction,
            ValueType::Angle | ValueType::TimePoint | ValueType::Duration,
        )) => offer.value_type_step().is_some(),
        _ => false,
    }
}

/// Every wire `slots::plug` allows, between the ValueTypes and encodings of [`typed`] - a value
/// or a function of a position, code or data - and an input of one value or a function of one, one
/// storing the image it reads, or a Modifier's subject forwarding the alpha of what it lifts,
/// builds through the compiler with each conversion it offers to
/// choose: what `plug` offers is what the compiler realizes.
#[test]
fn every_wire_plug_allows_compiles() {
    let types = typed();
    let scenes = matrix_scenes(&types);
    let reads = reads(&types);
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
        for read in &reads {
            let offer = match offer_of(&scenes, &wired, read) {
                Some(Some(offer)) => offer,
                Some(None) => continue,
                None => {
                    without_interface.insert(wired.label.clone());
                    continue;
                }
            };
            for conversion in choices(&offer) {
                allowed += 1;
                let case = format!("{} into {} as {conversion:?}", wired.label, read.label);
                let previewed = shown_last(
                    vec![wired.producer.clone(), read.reader.clone()],
                    vec![UiConnection {
                        conversion,
                        ..connection(0, wired.output, 1, read.input)
                    }],
                );
                let built = build_preview(&previewed, &scenes).and_then(|(graph, _)| {
                    tasks
                        .run_and_wait("compile", |task| async move {
                            compile_root(Box::new(graph), CompileDebugOptions::current(), &task)
                                .await
                        })
                        .map(|_| ())
                });
                let expected_to_fail = is_not_built_yet(&wired, &offer);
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

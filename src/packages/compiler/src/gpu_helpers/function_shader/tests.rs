use super::*;
use crate::ir::{HirConstant, HirParameterDyn, RowLayout};
use crate::pin::{InputPinGroup, IntoOutputPin};
use crate::test_utils::image_function_type;
use slots::prelude::NumberValue;
use slots::{AlphaEncoding, Form, InputKind, NamedTable, SlotId, ValueType};

const NUMBER: Encoding = Encoding::Number;

fn single() -> ValueFunctionType {
    ValueFunctionType {
        encoding: NUMBER,
        form: Form::Value,
    }
}

fn of_a_position() -> ValueFunctionType {
    image_function_type(NUMBER)
}

/// `a() + b()`, each wired to `wired`.
fn sum_of_twice(
    graph: &mut IrGraph,
    wired: impl IntoOutputPin,
    input_type: ValueFunctionType,
) -> OutputPin<TypedAtConstruction> {
    let wired = wired.into_output_pin();
    let mut sum = HirValueFunction::new(
        "fn main(position: vec2f) -> f32 { return a() + b(); }",
        "main",
        of_a_position(),
        vec![
            (
                SlotId::new("a").unwrap(),
                input_type.clone(),
                InputKind::Ordinary,
            ),
            (SlotId::new("b").unwrap(), input_type, InputKind::Ordinary),
        ],
        CodeEnvironment::none(),
    )
    .unwrap();
    sum.input_pin("a").unwrap().connect(wired.clone()).unwrap();
    sum.input_pin("b").unwrap().connect(wired).unwrap();
    graph.add_node(sum).unwrap()
}

fn shader_of(graph: &mut IrGraph, root: OutputPin<TypedAtConstruction>) -> FunctionShader {
    read_as(graph, root, &of_a_position())
}

fn read_as(
    graph: &mut IrGraph,
    root: OutputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
) -> FunctionShader {
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(root).unwrap();
    FunctionShader::of(graph, &pin, read, ImageFilter::ByHand).unwrap()
}

#[test]
fn a_value_wired_into_two_inputs_is_one_field() {
    let mut graph = IrGraph::new();
    let value = graph.add_node(HirConstant::new(NumberValue(0.5)));
    let sum = sum_of_twice(&mut graph, value, single());
    assert_eq!(shader_of(&mut graph, sum).leaves().len(), 1);
}

#[test]
fn a_function_read_twice_is_resolved_once() {
    let mut graph = IrGraph::new();
    let half = graph
        .add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 0.5; }",
                "main",
                single(),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        )
        .unwrap();
    let sum = sum_of_twice(&mut graph, half, single());
    let shader = shader_of(&mut graph, sum);
    assert_eq!(shader.calls.len(), 2);
    let composed = shader.compose(&[], |_, root| {
        Ok(format!(
            "@fragment fn main() -> @location(0) vec4f {{ return vec4f({root}(vec2f())); }}"
        ))
    });
    assert!(composed.is_ok(), "{:?}", composed.err());
}

fn function_of_a_position(
    graph: &mut IrGraph,
    wgsl: &str,
    encoding: Encoding,
) -> OutputPin<TypedAtConstruction> {
    graph
        .add_node(
            HirValueFunction::new(
                wgsl,
                "main",
                image_function_type(encoding),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        )
        .unwrap()
}

const COLOR: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

/// Its fill reads the footprint, never a derivative, so it composes in a compute kernel.
#[test]
fn a_shape_drawn_needs_no_fragment_stage() {
    let mut graph = IrGraph::new();
    let disk = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
        Encoding::SignedDistance,
    );
    let drawn = read_as(&mut graph, disk, &image_function_type(COLOR));
    assert!(drawn.fragment_stage_uses().unwrap().is_empty());
}

#[test]
fn a_function_calling_a_derivative_needs_the_fragment_stage() {
    let mut graph = IrGraph::new();
    let edges = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> f32 { return dpdx(position.x); }",
        NUMBER,
    );
    let uses = shader_of(&mut graph, edges).fragment_stage_uses().unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].what, "dpdx");
}

/// Read where its caller binds it: inside an `if` reading the data, in a compute kernel whose
/// uniform block and textures are its own.
#[test]
fn a_function_composes_into_a_compute_kernel_of_its_caller() {
    let mut graph = IrGraph::new();
    let disk = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
        Encoding::SignedDistance,
    );
    let shader = read_as(&mut graph, disk, &image_function_type(COLOR));
    let prelude = format!(
        "struct Parameters {{ x: f32 }}\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;\n{}{}",
        footprint_wgsl(),
        conversions_wgsl()
    );
    let mut composer = WgslComposer::new(&prelude).unwrap();
    let names = LeafNames {
        uniform_variable: "parameters",
        prefix: "disk_".to_owned(),
    };
    let root = shader.add_to(&mut composer, &names).unwrap();
    let composed = composer.finish(|written| {
            Ok(format!(
                "@compute @workgroup_size(1) fn main() {{ {} = vec2f(0.01); if parameters.x > 0.0 {{ out[0] = {}(vec2f(parameters.x)); }} }}",
                written.prelude_item(FOOTPRINT_VARIABLE)?,
                written.function(root)?
            ))
        });
    assert!(composed.is_ok(), "{:?}", composed.err());
}

/// Every image a ValueFunction pin connects to (`PinType::connection_into`) is read by the
/// function its consumer composes, with either filter, at its base level or the one its footprint
/// gives: none is refused only once it expands.
#[test]
fn every_image_a_function_pin_takes_is_read() {
    use crate::ir::HirParameterDyn;
    use runtime::operations::prelude::DataType;
    use slots::{LeafType, SlotType, ValueType};
    use strum::IntoEnumIterator;
    let of_working_encoding = |value_type: ValueType, form: Form| {
        ValueFunctionType::in_working_encoding(&LeafType::of(value_type, form)).ok()
    };
    let mut failures = Vec::new();
    for produced in ValueType::iter() {
        let Some(image) = of_working_encoding(produced, Form::IMAGE) else {
            continue;
        };
        let produced_type: PinType = DataType::Slot(SlotType::Leaf(image.leaf_type())).into();
        for read_value_type in ValueType::iter() {
            let Some(read) = of_working_encoding(read_value_type, Form::IMAGE) else {
                continue;
            };
            if produced_type.connection_into(&read.pin_type()).is_none() {
                continue;
            }
            let mut graph = IrGraph::new();
            let wired = graph.add_node(HirParameterDyn::new(0, produced_type.clone()));
            let mut pin = InputPin::new_typed("function", read.pin_type());
            pin.connect(wired).unwrap();
            for (filter, by_footprint) in [ImageFilter::ByHand, ImageFilter::Hardware]
                .into_iter()
                .flat_map(|filter| [(filter, false), (filter, true)])
            {
                let levels = if by_footprint {
                    ImageLevels::ByFootprint
                } else {
                    ImageLevels::Base
                };
                let reading = ImageReading {
                    levels,
                    ..ImageReading::OF_THE_SCENE
                };
                let composed = FunctionShader::read_as(&graph, &pin, &read, filter, reading)
                        .and_then(|shader| {
                            shader.compose(&[], |written, root| {
                                Ok(format!(
                                    "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ {} = vec2f(1.0); let read = {root}(pixel.xy); return vec4f(0.0); }}",
                                    written.prelude_item(FOOTPRINT_VARIABLE)?
                                ))
                            })
                        });
                if let Err(error) = composed {
                    failures.push(format!(
                        "{produced:?} read as {read_value_type:?}, {filter:?}, levels by footprint {by_footprint}: {error}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// An image is a function of a position, read through a texture its caller binds.
#[test]
fn an_image_wired_is_read_through_a_texture() {
    use crate::gpu_helpers::HirBake;
    use slots::prelude::{ColorValue, ImageSizeValue};
    use utils::ImageSize;
    let mut graph = IrGraph::new();
    let image = {
        let mut bake = HirBake::new(image_function_type(COLOR)).unwrap();
        let size = ImageSizeValue(ImageSize::new(4, 4).unwrap());
        bake.resolution
            .connect(graph.add_node(HirConstant::new(size)));
        (bake.function)
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)))
            .unwrap();
        graph.add_node(bake).unwrap()
    };
    let read = image_function_type(Encoding::linear_color(AlphaEncoding::Straight));
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(image.into_output_pin()).unwrap();
    for filter in [ImageFilter::ByHand, ImageFilter::Hardware] {
        let shader = FunctionShader::of(&graph, &pin, &read, filter).unwrap();
        assert!(matches!(
            shader.leaves(),
            [FunctionLeaf {
                kind: LeafKind::Image(_),
                ..
            }]
        ));
        let composed = shader.compose(&[], |written, root| {
                Ok(format!(
                    "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ {} = vec2f(1.0); return {root}(pixel.xy); }}",
                    written.prelude_item(FOOTPRINT_VARIABLE)?
                ))
            });
        assert!(composed.is_ok(), "{filter:?}: {:?}", composed.err());
    }
}

/// `keys_count()` plus the first key's value, of a Table input `keys` wired to `table`.
fn reading_keys(
    graph: &mut IrGraph,
    table: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let layout = RowLayout::of_named(&NamedTable::KeyframeTable(ValueType::Number)).unwrap();
    let mut function = HirValueFunction::new(
        "fn main(position: vec2f) -> f32 { return f32(keys_count()) + keys_value(0u); }",
        "main",
        of_a_position(),
        vec![],
        CodeEnvironment::none(),
    )
    .unwrap();
    function
        .add_table(SlotId::new("keys").unwrap(), layout)
        .unwrap();
    function.input_pin("keys").unwrap().connect(table).unwrap();
    graph.add_node(function).unwrap()
}

fn keyframe_table(graph: &mut IrGraph, index: usize) -> OutputPin<TypedAtConstruction> {
    let slot_type = NamedTable::KeyframeTable(ValueType::Number)
        .slot_type()
        .unwrap();
    graph.add_node(HirParameterDyn::new(index, DataType::Slot(slot_type)))
}

fn rows_bindings(shader: &FunctionShader) -> usize {
    (shader.bindings(&LeafNames::own()).iter())
        .filter(|binding| matches!(binding.kind, LeafBindingKind::Rows(_)))
        .count()
}

fn verify_composes(shader: &FunctionShader) {
    let composed = shader.compose(&[], |_, root| {
        Ok(format!(
            "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ return vec4f({root}(pixel.xy)); }}"
        ))
    });
    assert!(composed.is_ok(), "{:?}", composed.err());
}

#[test]
fn a_function_reading_a_table_composes_with_one_storage_binding_for_it() {
    let mut graph = IrGraph::new();
    let table = keyframe_table(&mut graph, 0);
    let function = reading_keys(&mut graph, table);
    let shader = shader_of(&mut graph, function);
    assert_eq!(rows_bindings(&shader), 1);
    verify_composes(&shader);
}

#[test]
fn two_functions_reading_two_tables_bind_both() {
    let mut graph = IrGraph::new();
    let first = keyframe_table(&mut graph, 0);
    let first = reading_keys(&mut graph, first);
    let second = keyframe_table(&mut graph, 1);
    let second = reading_keys(&mut graph, second);
    let mut sum = HirValueFunction::new(
        "fn main(position: vec2f) -> f32 { return a(position) + b(position); }",
        "main",
        of_a_position(),
        vec![
            (
                SlotId::new("a").unwrap(),
                of_a_position(),
                InputKind::Ordinary,
            ),
            (
                SlotId::new("b").unwrap(),
                of_a_position(),
                InputKind::Ordinary,
            ),
        ],
        CodeEnvironment::none(),
    )
    .unwrap();
    sum.input_pin("a").unwrap().connect(first).unwrap();
    sum.input_pin("b").unwrap().connect(second).unwrap();
    let sum = graph.add_node(sum).unwrap();
    let shader = shader_of(&mut graph, sum);
    assert_eq!(rows_bindings(&shader), 2);
    verify_composes(&shader);
}

/// What composing the sum of a value and an image gives, read straight or after crossing a call
/// as code and captures: the same shader, its leaves fed by the captures.
#[test]
fn a_function_crossing_a_call_composes_as_it_did_where_it_was_composed() {
    let mut graph = IrGraph::new();
    let value = graph.add_node(HirConstant::new(NumberValue(0.5)));
    let image = graph.add_node(HirParameterDyn::new(0, DataType::NUMBER_IMAGE));
    let sum = {
        let mut sum = HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return a() + b(position); }",
            "main",
            of_a_position(),
            vec![
                (SlotId::new("a").unwrap(), single(), InputKind::Ordinary),
                (
                    SlotId::new("b").unwrap(),
                    of_a_position(),
                    InputKind::Ordinary,
                ),
            ],
            CodeEnvironment::none(),
        )
        .unwrap();
        sum.input_pin("a").unwrap().connect(value).unwrap();
        sum.input_pin("b").unwrap().connect(image).unwrap();
        graph.add_node(sum).unwrap()
    };
    let direct = shader_of(&mut graph, sum.clone());
    let entry = |root: &str| {
        format!("@fragment fn main() -> @location(0) vec4f {{ return vec4f({root}(vec2f())); }}")
    };
    let direct_wgsl = direct.compose(&[], |_, root| Ok(entry(root))).unwrap().wgsl;
    let (code, producers) = direct.into_code().unwrap();
    assert_eq!(producers.len(), 2);
    let crossed = {
        let mut crossed = HirCapturedFunction::new(code);
        crossed.connect_captures(producers).unwrap();
        graph.add_node(crossed)
    };
    let spliced = shader_of(&mut graph, crossed);
    assert_eq!(spliced.leaves().len(), 2);
    let spliced_wgsl = spliced
        .compose(&[], |_, root| Ok(entry(root)))
        .unwrap()
        .wgsl;
    assert_eq!(spliced_wgsl, direct_wgsl);
}

/// Two crossings of one function share its identity; another function has its own.
#[test]
fn a_function_s_code_is_identified_by_what_it_composes_into() {
    let mut graph = IrGraph::new();
    let mut key_of = |wgsl: &str| {
        let function = function_of_a_position(&mut graph, wgsl, NUMBER);
        let (code, _) = shader_of(&mut graph, function).into_code().unwrap();
        code.key()
    };
    let half = key_of("fn main(position: vec2f) -> f32 { return 0.5; }");
    assert_eq!(
        half,
        key_of("fn main(position: vec2f) -> f32 { return 0.5; }")
    );
    assert_ne!(
        half,
        key_of("fn main(position: vec2f) -> f32 { return 0.25; }")
    );
}

/// Code reading the footprint filters itself, and so does what calls it; code never
/// reading it shows every detail at any footprint; an image, or a value, is no code to ask.
#[test]
fn a_function_filters_itself_where_its_code_reads_the_footprint() {
    let mut graph = IrGraph::new();
    let mut filters_itself = |wgsl: &str| {
        let function = function_of_a_position(&mut graph, wgsl, NUMBER);
        shader_of(&mut graph, function).filters_itself().unwrap()
    };
    assert!(filters_itself(
        "fn main(position: vec2f) -> f32 { return smoothstep(0., footprint(), length(position)); }"
    ));
    assert!(!filters_itself(
        "fn main(position: vec2f) -> f32 { return step(length(position), 0.5); }"
    ));
    let image = graph.add_node(HirParameterDyn::new(0, DataType::NUMBER_IMAGE));
    let reading_footprint = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> f32 { return footprint(); }",
        NUMBER,
    );
    let sum = sum_of_twice(&mut graph, reading_footprint, of_a_position());
    assert!(shader_of(&mut graph, sum).filters_itself().unwrap());
    assert!(shader_of(&mut graph, image).filters_itself().unwrap());
}

use super::*;
use crate::hir_graph::HirGraph;
use crate::ir::{HirConstant, HirParameterDyn, RowLayout};
use crate::pin::{InputPinGroup, IntoOutputPin};
use crate::test_utils::{
    compile_blocking_under, function_of_one, image_function, image_function_type,
};
use crate::{BakeDecision, CompileDebugOptions};
use runtime::operations::prelude::Operation;
use slots::prelude::NumberValue;
use slots::{AlphaEncoding, Bounds, Form, InputKind, NamedTable, SlotId, ValueType};

const NUMBER: Encoding = Encoding::Number;

fn single() -> ValueFunctionType {
    ValueFunctionType {
        encoding: NUMBER.into(),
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
    FunctionShader::of(
        graph,
        &pin,
        read,
        ImageFilter::ByHand,
        &BakeReader::without_grid(),
    )
    .unwrap()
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

/// Read as a number, a shape is its coverage, 1 inside and 0 outside, never its distance.
#[test]
fn a_shape_read_as_a_number_is_its_coverage() {
    let mut graph = IrGraph::new();
    let disk = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
        Encoding::SignedDistance,
    );
    let shader = read_as(&mut graph, disk, &image_function_type(NUMBER));
    let prelude = format!("{}{}", FOOTPRINT_IMPORTS, conversions_wgsl());
    let mut composer = WgslComposer::new(&prelude).unwrap();
    let names = LeafNames {
        uniform_variable: "parameters",
        prefix: "disk_".to_owned(),
    };
    let root = shader.add_to(&mut composer, &names).unwrap();
    let declarations = composer
        .finish(|written| {
            Ok(format!(
                // An entry point keeps `coverage` from being compacted away.
                "fn coverage(position: vec2f) -> f32 {{ {} = vec2f(0.01); return {}(position); }}\n@compute @workgroup_size(1) fn keep() {{ _ = coverage(vec2f()); }}",
                footprint_variable(written)?,
                written.function(root)?
            ))
        })
        .unwrap();
    let body = "results[0] = bitcast<u32>(coverage(vec2f(0.0)));\nresults[1] = bitcast<u32>(coverage(vec2f(0.9, 0.0)));";
    let words = crate::test_utils::run_on_the_gpu(&declarations.wgsl, &[], body, 2);
    let [inside, outside] = [f32::from_bits(words[0]), f32::from_bits(words[1])];
    assert_eq!((inside, outside), (1.0, 0.0));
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
        "{}struct Parameters {{ x: f32 }}\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;\n{}",
        FOOTPRINT_IMPORTS,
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
                footprint_variable(written)?,
                written.function(root)?
            ))
        });
    assert!(composed.is_ok(), "{:?}", composed.err());
}

/// `antialiased_step`, imported from `builtin::antialias`, takes no derivative: a function
/// calling it composes into a compute kernel.
#[test]
fn antialiased_step_composes_into_a_compute_kernel() {
    let mut graph = IrGraph::new();
    let ring = function_of_a_position(
        &mut graph,
        "import builtin::antialias::antialiased_step;\nfn main(position: vec2f) -> f32 { return antialiased_step(0.5, length(position)); }",
        NUMBER,
    );
    let shader = read_as(&mut graph, ring, &image_function_type(NUMBER));
    let prelude = format!(
        "{}struct Parameters {{ x: f32 }}\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n@group(0) @binding(1) var<storage, read_write> out: array<f32>;\n{}",
        FOOTPRINT_IMPORTS,
        conversions_wgsl()
    );
    let mut composer = WgslComposer::new(&prelude).unwrap();
    let names = LeafNames {
        uniform_variable: "parameters",
        prefix: "ring_".to_owned(),
    };
    let root = shader.add_to(&mut composer, &names).unwrap();
    let composed = composer.finish(|written| {
        Ok(format!(
            "@compute @workgroup_size(1) fn main() {{ {} = vec2f(0.01); out[0] = {}(vec2f(parameters.x)); }}",
            footprint_variable(written)?,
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
    // Each ValueType in the encoding a value set on a slot is stored in, as code reads it.
    let image_of = |value_type: ValueType| {
        let encoding = slots::default_code_encoding(value_type).ok()?;
        ValueFunctionType::of_code(
            &LeafType::of(value_type, Form::FUNCTION_OF_A_POSITION_2D),
            encoding,
        )
        .ok()
    };
    let mut failures = Vec::new();
    for produced in ValueType::iter() {
        let Some(image) = image_of(produced) else {
            continue;
        };
        let produced_type: PinType = DataType::Slot(SlotType::Leaf(image.leaf_type())).into();
        for read_value_type in ValueType::iter() {
            let Some(read) = image_of(read_value_type) else {
                continue;
            };
            if produced_type.connection_into(&read.pin_type()).is_none() {
                continue;
            }
            let mut graph = IrGraph::new();
            let wired = graph.add_node(HirParameterDyn::new(0, produced_type.clone()));
            let mut pin = InputPin::new_typed("function", read.pin_type());
            pin.connect(wired).unwrap();
            for filter in [ImageFilter::ByHand, ImageFilter::Hardware] {
                let composed = FunctionShader::of(&mut graph, &pin, &read, filter, &BakeReader::without_grid())
                        .and_then(|shader| {
                            shader.compose(&[], |written, root| {
                                Ok(format!(
                                    "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ {} = vec2f(1.0); let read = {root}(pixel.xy); return vec4f(0.0); }}",
                                    footprint_variable(written)?
                                ))
                            })
                        });
                if let Err(error) = composed {
                    failures.push(format!(
                        "{produced:?} read as {read_value_type:?}, {filter:?}: {error}"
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
        let shader =
            FunctionShader::of(&mut graph, &pin, &read, filter, &BakeReader::without_grid())
                .unwrap();
        assert!(matches!(
            shader.leaves(),
            [FunctionLeaf {
                kind: LeafKind::ImageData(_),
                ..
            }]
        ));
        let composed = shader.compose(&[], |written, root| {
                Ok(format!(
                    "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ {} = vec2f(1.0); return {root}(pixel.xy); }}",
                    footprint_variable(written)?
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
    let layout = RowLayout::of_named(
        &NamedTable::KeyframeTable(ValueType::Number),
        &slots::DeclaredEncoding::default(),
    )
    .unwrap();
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
        .filter(|binding| matches!(binding.kind, LeafBindingKind::Rows { .. }))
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

/// A function of a position costing many instructions per evaluation.
const HEAVY: &str = "fn main(position: vec2f) -> vec4f { var sum = 0.0; for (var i = 0; i < 200; i++) { sum += sin(position.x * f32(i)); } return vec4f(sum); }";
const CHEAP: &str = "fn main(position: vec2f) -> vec4f { return vec4f(position.x); }";
/// Reading its input `image` nine times at its point, as a filter's taps would.
const READ_NINE_TIMES: &str = "fn main(position: vec2f) -> vec4f { var sum = vec4f(0.0); for (var i = 0; i < 9; i++) { sum += image(position); } return sum / 9.0; }";
const READ_ONCE: &str = "fn main(position: vec2f) -> vec4f { return image(position); }";

/// A function of `wgsl` reading what `wired` is through its input `image`.
fn reader_of(
    graph: &mut HirGraph,
    wgsl: &str,
    wired: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let mut reader = HirValueFunction::new(
        wgsl,
        "main",
        image_function_type(COLOR),
        vec![(
            SlotId::new("image").unwrap(),
            image_function_type(COLOR),
            InputKind::Ordinary,
        )],
        CodeEnvironment::none(),
    )
    .unwrap();
    reader.input_pin("image").unwrap().connect(wired).unwrap();
    graph.add_node(reader).into_output_pin()
}

fn function(graph: &mut HirGraph, wgsl: &str) -> OutputPin<TypedAtConstruction> {
    graph
        .add_node(image_function(wgsl, COLOR))
        .into_output_pin()
}

/// How many render passes the function `build` adds to a graph takes once baked at the render
/// size: one, composed whole, plus one per function it reads baked.
fn render_passes(build: impl FnOnce(&mut HirGraph) -> OutputPin<TypedAtConstruction>) -> usize {
    render_passes_under(CompileDebugOptions::default(), build)
}

/// Every bake switch set to `setting`, as `bakes.force` sets them.
fn forced(setting: BakeSetting) -> CompileDebugOptions {
    CompileDebugOptions {
        forced_bakes: Some(setting),
    }
}

/// [`render_passes`], compiled under `options`.
fn render_passes_under(
    options: CompileDebugOptions,
    build: impl FnOnce(&mut HirGraph) -> OutputPin<TypedAtConstruction>,
) -> usize {
    let mut graph = HirGraph::new();
    let function = build(&mut graph);
    let mut image = HirStored::at_render_size(DataType::COLOR_IMAGE).unwrap();
    image.image.connect(function).unwrap();
    let image = graph.add_node(image);
    graph.set_output(image);
    let executable = compile_blocking_under(Box::new(graph), options).unwrap();
    (executable.entry_function().code.operations.iter())
        .filter(|operation| matches!(operation, Operation::RenderPass(_)))
        .count()
}

#[test]
fn a_cheap_function_read_at_nine_taps_is_composed() {
    let passes = render_passes(|graph| {
        let cheap = function(graph, CHEAP);
        reader_of(graph, READ_NINE_TIMES, cheap)
    });
    assert_eq!(passes, 1);
}

#[test]
fn a_heavy_function_read_at_nine_taps_is_baked() {
    let passes = render_passes(|graph| {
        let heavy = function(graph, HEAVY);
        reader_of(graph, READ_NINE_TIMES, heavy)
    });
    assert_eq!(passes, 2);
}

#[test]
fn a_heavy_function_read_once_is_composed() {
    let passes = render_passes(|graph| {
        let heavy = function(graph, HEAVY);
        reader_of(graph, READ_ONCE, heavy)
    });
    assert_eq!(passes, 1);
}

/// Set to `Never`, a heavy function read at nine taps is composed.
#[test]
fn a_function_set_to_never_is_composed() {
    let passes = render_passes_under(forced(BakeSetting::Never), |graph| {
        let heavy = graph
            .add_node(image_function(HEAVY, COLOR))
            .into_output_pin();
        reader_of(graph, READ_NINE_TIMES, heavy)
    });
    assert_eq!(passes, 1);
}

/// Read once by a reader read nine times, a heavy function is read nine times per point, so
/// baked; its reader, reading that bake, then costs too little for a bake of its own - which it
/// would get, had its cost ignored the decision inside it: decided from the inside out.
#[test]
fn a_nested_reader_s_cost_counts_the_decision_inside_it() {
    let mut graph = IrGraph::new();
    let heavy = function_of_a_position(&mut graph, HEAVY, COLOR);
    let inner = expanded_reader_of(&mut graph, READ_ONCE, heavy);
    let outer = expanded_reader_of(&mut graph, READ_NINE_TIMES, inner);
    assert_eq!(code_and_samples(&mut graph, outer), (2, 1));
}

/// Reading its input `image` five times at its point.
const READ_FIVE_TIMES: &str = "fn main(position: vec2f) -> vec4f { var sum = vec4f(0.0); for (var i = 0; i < 5; i++) { sum += image(position); } return sum / 5.0; }";

/// A function read along two paths (a diamond), five times along each, is read ten times per
/// point: decided once, over both.
#[test]
fn a_function_read_along_two_paths_is_decided_over_their_reads() {
    let mut graph = IrGraph::new();
    let ui_node = NodeId::new(0, 1);
    let heavy = graph.placing_for(Some(ui_node), |graph| {
        function_of_a_position(graph, HEAVY, COLOR)
    });
    let a = expanded_reader_of(&mut graph, READ_FIVE_TIMES, heavy.clone());
    let b = expanded_reader_of(&mut graph, READ_FIVE_TIMES, heavy);
    let mut sum = HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { return a(position) + b(position); }",
        "main",
        image_function_type(COLOR),
        ["a", "b"]
            .map(|id| {
                let input_type = image_function_type(COLOR);
                (SlotId::new(id).unwrap(), input_type, InputKind::Ordinary)
            })
            .into(),
        CodeEnvironment::none(),
    )
    .unwrap();
    sum.input_pin("a").unwrap().connect(a).unwrap();
    sum.input_pin("b").unwrap().connect(b).unwrap();
    let sum = graph.add_node(sum).unwrap();
    code_and_samples(&mut graph, sum);
    let [recorded] = (graph.bake_decisions.of_ui_node(ui_node)).collect::<Vec<_>>()[..] else {
        panic!("one decision of the UiNode: {:?}", graph.bake_decisions);
    };
    assert_eq!(recorded.evaluations_per_point, 10.);
    assert!(recorded.decision.baked());
}

/// A heavy function read by a heavy root its reader reads at nine taps: the root is baked, so
/// what it reads is composed by its bake, never here - and no decision of it recorded here.
#[test]
fn a_decision_is_recorded_only_where_it_is_applied() {
    let mut graph = IrGraph::new();
    let inner = NodeId::new(0, 1);
    let heavy = graph.placing_for(Some(inner), |graph| {
        function_of_a_position(graph, HEAVY, COLOR)
    });
    let heavy_reader = "fn main(position: vec2f) -> vec4f { var sum = image(position); for (var i = 0; i < 200; i++) { sum += vec4f(sin(position.x * f32(i))); } return sum; }";
    let root = expanded_reader_of(&mut graph, heavy_reader, heavy);
    let read = image_function_type(COLOR);
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(root).unwrap();
    let reader = BakeReader {
        evaluations_per_point: 9.,
        ..BakeReader::pixels_of(graph.render_size())
    };
    let shader = FunctionShader::of(&mut graph, &pin, &read, ImageFilter::ByHand, &reader).unwrap();
    assert!(matches!(shader.calls[..], [Called::Sample { .. }]));
    assert_eq!(graph.bake_decisions.of_ui_node(inner).count(), 0);
    assert_eq!(graph.bake_decisions.all().len(), 1);
}

/// A kernel has no fragment stage: a function calling a derivative is read baked, at one texel
/// per footprint of the kernels, by the one rule.
#[test]
fn a_kernel_reads_a_function_needing_the_fragment_stage_baked() {
    let mut graph = IrGraph::new();
    let derivative = function_of_a_position(
        &mut graph,
        "fn main(position: vec2f) -> vec4f { return vec4f(dpdx(position.x)); }",
        COLOR,
    );
    let read = image_function_type(COLOR);
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(derivative).unwrap();
    let dilation = FunctionDilation {
        bounds: None,
        value_of: &|name| panic!("no dilation reads `{name}`"),
    };
    let reader = BakeReader::particle_kernel(&dilation);
    let shader =
        FunctionShader::of(&mut graph, &pin, &read, ImageFilter::Hardware, &reader).unwrap();
    assert!(shader.fragment_stage_uses().unwrap().is_empty());
    assert!(matches!(shader.calls[..], [Called::Sample { .. }]));
    let [recorded] = graph.bake_decisions.all() else {
        panic!("one decision: {:?}", graph.bake_decisions);
    };
    assert_eq!(recorded.decision, BakeDecision::NeedsFragmentStage);
}

/// `bakes.force` is read as the graph's compile took it, whatever it is set to since: a heavy
/// function read at nine taps composed under `never`.
#[test]
fn a_composition_reads_the_debug_options_its_compile_took() {
    let mut graph = IrGraph::new();
    graph.debug_options = CompileDebugOptions {
        forced_bakes: Some(BakeSetting::Never),
    };
    let heavy = function_of_a_position(&mut graph, HEAVY, COLOR);
    let reader = expanded_reader_of(&mut graph, READ_NINE_TIMES, heavy);
    assert_eq!(code_and_samples(&mut graph, reader), (2, 0));
}

/// A function of `wgsl` reading what `wired` is through its input `image`, expanded into `graph`.
fn expanded_reader_of(
    graph: &mut IrGraph,
    wgsl: &str,
    wired: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let mut reader = HirValueFunction::new(
        wgsl,
        "main",
        image_function_type(COLOR),
        vec![(
            SlotId::new("image").unwrap(),
            image_function_type(COLOR),
            InputKind::Ordinary,
        )],
        CodeEnvironment::none(),
    )
    .unwrap();
    reader.input_pin("image").unwrap().connect(wired).unwrap();
    graph.add_node(reader).unwrap()
}

/// How many calls of code and samples the function `root` composes into, read once per pixel of
/// the render size.
fn code_and_samples(graph: &mut IrGraph, root: OutputPin<TypedAtConstruction>) -> (usize, usize) {
    let read = image_function_type(COLOR);
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(root).unwrap();
    let reader = BakeReader::pixels_of(graph.render_size());
    let shader = FunctionShader::of(graph, &pin, &read, ImageFilter::ByHand, &reader).unwrap();
    let code = (shader.calls.iter())
        .filter(|called| matches!(called, Called::Code { .. }))
        .count();
    let samples = (shader.calls.iter())
        .filter(|called| matches!(called, Called::Sample { .. }))
        .count();
    (code, samples)
}

/// A colour of a number costing many instructions per evaluation: a heavy curve.
const HEAVY_CURVE: &str = "fn main(t: f32) -> vec4f { var sum = 0.0; for (var i = 0; i < 200; i++) { sum += sin(t * f32(i)); } return vec4f(sum); }";

/// A function of a 2D position reading its input `curve`, a function of a number, as `wgsl` says.
fn curve_reader(
    graph: &mut HirGraph,
    wgsl: &str,
    wired: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let mut reader = HirValueFunction::new(
        wgsl,
        "main",
        image_function_type(COLOR),
        vec![(
            SlotId::new("curve").unwrap(),
            function_of_one(ValueType::Number, COLOR),
            InputKind::Ordinary,
        )],
        CodeEnvironment::none(),
    )
    .unwrap();
    reader.input_pin("curve").unwrap().connect(wired).unwrap();
    graph.add_node(reader).into_output_pin()
}

fn curve(graph: &mut HirGraph, wgsl: &str) -> OutputPin<TypedAtConstruction> {
    let curve = HirValueFunction::new(
        wgsl,
        "main",
        function_of_one(ValueType::Number, COLOR),
        vec![],
        CodeEnvironment::none(),
    )
    .unwrap();
    graph.add_node(curve).into_output_pin()
}

/// Each decision is recorded under the UiNode the function serves, with what it weighed: a heavy
/// function read at nine taps, baked as cheaper.
#[test]
fn a_decision_is_recorded_under_its_ui_node() {
    let mut graph = IrGraph::new();
    let ui_node = NodeId::new(0, 1);
    let heavy = graph.placing_for(Some(ui_node), |graph| {
        function_of_a_position(graph, HEAVY, COLOR)
    });
    let mut reader = HirValueFunction::new(
        READ_NINE_TIMES,
        "main",
        image_function_type(COLOR),
        vec![(
            SlotId::new("image").unwrap(),
            image_function_type(COLOR),
            InputKind::Ordinary,
        )],
        CodeEnvironment::none(),
    )
    .unwrap();
    reader.input_pin("image").unwrap().connect(heavy).unwrap();
    let reader = graph.add_node(reader).unwrap();
    let read = image_function_type(COLOR);
    let mut pin = InputPin::new_typed("function", read.pin_type());
    pin.connect(reader).unwrap();
    let bake_reader = BakeReader::pixels_of(graph.render_size());
    FunctionShader::of(&mut graph, &pin, &read, ImageFilter::ByHand, &bake_reader).unwrap();
    let [recorded] = (graph.bake_decisions.of_ui_node(ui_node)).collect::<Vec<_>>()[..] else {
        panic!("one decision of the UiNode: {:?}", graph.bake_decisions);
    };
    assert!(recorded.decision.baked());
    assert!(matches!(recorded.decision, BakeDecision::Cheaper { .. }));
    assert_eq!(recorded.evaluations_per_point, 9.);
    assert!(recorded.cost > 0.);
}

/// A function of a number stored keeps its form, a row of texels, which a function of a number
/// reads back along it: the 1D read-back.
#[test]
fn a_function_of_a_number_stored_in_a_row_is_read_back() {
    let passes = render_passes(|graph| {
        let wired = curve(
            graph,
            "fn main(t: f32) -> vec4f { return vec4f(t, 0.0, 0.0, 1.0); }",
        );
        let stored = {
            let storage = StorageRequirement::new(
                ImageFilter::ByHand.storage_formats(),
                ResolutionSource::RenderSize,
            );
            let row = function_of_one(ValueType::Number, COLOR).leaf_type();
            let row = DataType::Slot(SlotType::Leaf(row));
            let mut stored = HirStored::new(row, AcceptedEncodings::Any, storage).unwrap();
            stored.image.connect(wired).unwrap();
            graph.add_node(stored)
        };
        curve_reader(
            graph,
            "fn main(position: vec2f) -> vec4f { return curve(position.x); }",
            stored,
        )
    });
    assert_eq!(passes, 2);
}

/// A heavy curve read at many points per pixel is never baked by `Auto`: its row covers the
/// arguments from 0 to 1, and nothing says it is read there (a curve of a time in seconds would
/// be clamped). Set to `Always`, it is baked into a row; read once, composed.
#[test]
fn a_heavy_curve_read_many_times_is_baked_only_when_set_to() {
    const READ_NINE_TIMES: &str = "fn main(position: vec2f) -> vec4f { var sum = vec4f(0.0); for (var i = 0; i < 9; i++) { sum += curve(position.x + f32(i) * 0.01); } return sum / 9.0; }";
    const READ_ONCE: &str = "fn main(position: vec2f) -> vec4f { return curve(position.x); }";
    let passes_reading = |wgsl: &str, bake: BakeSetting| {
        render_passes_under(forced(bake), |graph| {
            let heavy = HirValueFunction::new(
                HEAVY_CURVE,
                "main",
                function_of_one(ValueType::Number, COLOR),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap();
            let heavy = graph.add_node(heavy).into_output_pin();
            curve_reader(graph, wgsl, heavy)
        })
    };
    assert_eq!(passes_reading(READ_NINE_TIMES, BakeSetting::Auto), 1);
    assert_eq!(passes_reading(READ_NINE_TIMES, BakeSetting::Always), 2);
    assert_eq!(passes_reading(READ_ONCE, BakeSetting::Auto), 1);
}

/// A heavy function read at nine taps up to `radius` away, as its reader's `bounds` say, is baked
/// over the frame grown by them; read anywhere, it would cover only the frame: composed.
#[test]
fn a_heavy_function_read_within_bounds_is_baked() {
    const READ_AROUND: &str = "fn main(position: vec2f) -> vec4f { var sum = vec4f(0.0); for (var i = 0; i < 9; i++) { sum += image(position + vec2f(f32(i) * radius() / 9.0, 0.0)); } return sum / 9.0; }";
    let passes_within = |bounds: Bounds| {
        render_passes(|graph| {
            let heavy = function(graph, HEAVY);
            let radius = graph.add_node(HirConstant::new(NumberValue(0.2)));
            let mut reader = HirValueFunction::new(
                READ_AROUND,
                "main",
                image_function_type(COLOR),
                vec![
                    (
                        SlotId::new("image").unwrap(),
                        image_function_type(COLOR),
                        InputKind::Ordinary,
                    ),
                    (
                        SlotId::new("radius").unwrap(),
                        single(),
                        InputKind::Ordinary,
                    ),
                ],
                CodeEnvironment::none(),
            )
            .unwrap();
            reader.declare_bounds("image", bounds).unwrap();
            reader.input_pin("image").unwrap().connect(heavy).unwrap();
            reader.input_pin("radius").unwrap().connect(radius).unwrap();
            graph.add_node(reader).into_output_pin()
        })
    };
    assert_eq!(
        passes_within(Bounds::Dilate("{radius} + {footprint}".to_owned())),
        2
    );
    assert_eq!(passes_within(Bounds::Unbounded), 1);
}

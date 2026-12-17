use super::*;
use crate::hir_graph::HirGraph;
use crate::ir::{HirConstant, HirStored, HirValueFunction};
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::test_utils::{
    compile_root_blocking, compile_root_blocking_under, image_function, image_function_type,
};
use crate::{BakeSetting, CompileDebugOptions};
use runtime::operations::Executable;
use runtime::operations::prelude::Operation;
use slots::prelude::{ImageSizeValue, NumberValue};
use slots::{
    AlphaEncoding, Encoding, InputSlotContract, LeafType, OutputSlotContract, ProducedEncoding,
    ResolutionSource, SampleType, SlotId, StorageFormats, StorageRequirement,
};
use utils::ImageSize;

fn shape_encoding() -> Encoding {
    Encoding::linear_color(AlphaEncoding::Premultiplied)
}

/// A scene drawing the function of a 2D position wired into its `shape`, code it calls, at the
/// render size.
fn drawing_scene() -> (Callee, Interface) {
    let mut graph = HirGraph::new();
    let shape = graph.add_parameter_dyn("shape", image_function_type(shape_encoding()).pin_type());
    // Its interface takes the render size, which it bakes at.
    graph.render_size();
    let storage = StorageRequirement::new(
        StorageFormats::Sampled(SampleType::Float { filterable: true }),
        ResolutionSource::RenderSize,
    );
    let mut image = HirStored::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
    image.image.connect(shape).unwrap();
    let image = graph.add_node(image);
    graph.add_output("image", image);
    let shape = InputSlotContract::read_by_code(
        SlotId::new("shape").unwrap(),
        LeafType::IMAGE,
        shape_encoding(),
    );
    let interface = Interface {
        inputs: vec![
            InputSlot::new(shape),
            InputSlot::of_inherited_role(InheritedRole::render_size()),
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("image").unwrap(),
            LeafType::IMAGE,
            ProducedEncoding::AtRuntime,
        ))],
    };
    (Callee::compiling("drawing", graph), interface)
}

/// `scene` placed in `graph`, `function` wired into its `shape`: its image.
fn drawn(
    graph: &mut HirGraph,
    (scene, interface): &(Callee, Interface),
    function: OutputPin<TypedAtConstruction>,
    update_rate: UpdateRate,
) -> OutputPin<TypedAtConstruction> {
    let mut call = HirCall::new(
        "drawn",
        interface,
        &BoundTypes::default(),
        scene.clone(),
        update_rate,
    )
    .unwrap();
    call.input_pin("shape").unwrap().connect(function).unwrap();
    graph.add_node(call).output_pin_named("image").unwrap()
}

/// The two images side by side, a root compiled: one output each.
fn compiled_both(graph: HirGraph) -> Executable {
    compile_root_blocking(Box::new(graph)).unwrap()
}

const RED: &str = "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }";
const BLUE: &str = "fn main(position: vec2f) -> vec4f { return vec4f(0.0, 0.0, 1.0, 1.0); }";

/// A scene compiles once per code wired into it: two functions of different code twice, the
/// same code twice once - whatever feeds its captures.
#[test]
fn a_callee_compiles_once_per_code_wired_into_it() {
    let scene = drawing_scene();
    let functions_of = |first: &str, second: &str| {
        let mut graph = HirGraph::new();
        let first = graph.add_node(image_function(first, shape_encoding()));
        let second = graph.add_node(image_function(second, shape_encoding()));
        let first = drawn(&mut graph, &scene, first, UpdateRate::EveryFrame);
        let second = drawn(&mut graph, &scene, second, UpdateRate::EveryFrame);
        graph.add_output("first", first);
        graph.add_output("second", second);
        compiled_both(graph).functions().count()
    };
    assert_eq!(functions_of(RED, BLUE), functions_of(RED, RED) + 1);
}

/// What a function wired into a scene reads crosses the call as data: a value its code reads,
/// and an image it samples.
#[test]
fn the_captures_of_a_function_wired_into_a_callee_reach_it() {
    let scene = drawing_scene();
    let mut graph = HirGraph::new();
    let tinted = {
        let mut function = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return vec4f(amount(), 0.0, 0.0, 1.0); }",
            "main",
            image_function_type(shape_encoding()),
            vec![(
                SlotId::new("amount").unwrap(),
                ValueFunctionType {
                    encoding: Encoding::Number.into(),
                    form: slots::Form::Value,
                },
                slots::InputKind::Ordinary,
            )],
            crate::CodeEnvironment::none(),
        )
        .unwrap();
        function
            .input_pin("amount")
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
            .unwrap();
        graph.add_node(function)
    };
    let tinted = drawn(&mut graph, &scene, tinted, UpdateRate::EveryFrame);
    // The image it drew, sampled by a function drawn again.
    let resampled = drawn(&mut graph, &scene, tinted.clone(), UpdateRate::EveryFrame);
    graph.add_output("tinted", tinted);
    graph.add_output("resampled", resampled);
    compiled_both(graph);
}

/// A scene stepping at a rate of its own takes a function wired into it as any other.
#[test]
fn a_callee_at_its_own_rate_takes_a_function() {
    let scene = drawing_scene();
    let mut graph = HirGraph::new();
    let red = graph.add_node(image_function(RED, shape_encoding()));
    let rate = graph.add_node(HirConstant::new(slots::prelude::FrequencyValue(30.)));
    let drawn = drawn(
        &mut graph,
        &scene,
        red,
        UpdateRate::fixed_with_default_cap(rate),
    );
    graph.set_output(drawn);
    compiled_both(graph);
}

/// A function of `amount`, computing a colour.
fn reading_an_amount(
    graph: &mut HirGraph,
    amount: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let mut function = HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { return vec4f(amount(), 0.0, 0.0, 1.0); }",
        "main",
        image_function_type(shape_encoding()),
        vec![(
            SlotId::new("amount").unwrap(),
            ValueFunctionType {
                encoding: Encoding::Number.into(),
                form: slots::Form::Value,
            },
            slots::InputKind::Ordinary,
        )],
        crate::CodeEnvironment::none(),
    )
    .unwrap();
    function
        .input_pin("amount")
        .unwrap()
        .connect(amount)
        .unwrap();
    graph.add_node(function)
}

/// A scene returning a function of a value it was passed, and one of a value it computes: its
/// caller composes both, reading what each reads, and draws them through another scene.
#[test]
fn a_function_a_callee_returns_is_composed_by_its_caller() {
    let returning = {
        let mut graph = HirGraph::new();
        let amount = graph.add_parameter_dyn("amount", DataType::NUMBER);
        let passed = reading_an_amount(&mut graph, amount);
        let computed = graph.add_node(HirConstant::new(NumberValue(0.25)));
        let computed = reading_an_amount(&mut graph, computed.into_output_pin());
        graph.add_output("passed", passed);
        graph.add_output("computed", computed);
        let returned = |id: &str| {
            OutputSlot::new(OutputSlotContract::computed_by_code(
                SlotId::new(id).unwrap(),
                LeafType::IMAGE,
                shape_encoding(),
            ))
        };
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("amount").unwrap(),
                LeafType::single(slots::ValueType::Number),
                AcceptedEncodings::only(Encoding::Number),
            ))],
            outputs: vec![returned("passed"), returned("computed")],
        };
        (Callee::compiling("returning", graph), interface)
    };
    let drawing = drawing_scene();
    let mut graph = HirGraph::new();
    let mut call = HirCall::new(
        "returning",
        &returning.1,
        &BoundTypes::default(),
        returning.0.clone(),
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.input_pin("amount")
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
        .unwrap();
    let returned = graph.add_node(call);
    for output in ["passed", "computed"] {
        let function = returned.output_pin_named(output).unwrap();
        let image = drawn(&mut graph, &drawing, function, UpdateRate::EveryFrame);
        graph.add_output(output, image);
    }
    compiled_both(graph);
}

/// Its UiNode's switch reaches a function a call returns, wherever it is read: a heavy function
/// read at nine taps, baked by Auto, composed by Never; read once, baked by Always.
#[test]
fn a_call_s_bake_switch_reaches_the_function_it_returns() {
    const HEAVY: &str = "fn main(position: vec2f) -> vec4f { var sum = 0.0; for (var i = 0; i < 200; i++) { sum += sin(position.x * f32(i)); } return vec4f(sum); }";
    const READ_NINE_TIMES: &str = "fn main(position: vec2f) -> vec4f { var sum = vec4f(0.0); for (var i = 0; i < 9; i++) { sum += image(position); } return sum / 9.0; }";
    const READ_ONCE: &str = "fn main(position: vec2f) -> vec4f { return image(position); }";
    let returning = {
        let mut graph = HirGraph::new();
        let heavy = graph.add_node(image_function(HEAVY, shape_encoding()));
        graph.add_output("heavy", heavy);
        let interface = Interface {
            inputs: vec![],
            outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
                SlotId::new("heavy").unwrap(),
                LeafType::IMAGE,
                shape_encoding(),
            ))],
        };
        (Callee::compiling("returning", graph), interface)
    };
    let render_passes = |bake: BakeSetting, reader: &str| {
        let mut graph = HirGraph::new();
        let mut call = HirCall::new(
            "returning",
            &returning.1,
            &BoundTypes::default(),
            returning.0.clone(),
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.bake_setting = bake;
        let heavy = graph.add_node(call).output_pin_named("heavy").unwrap();
        let mut reading = HirValueFunction::new(
            reader,
            "main",
            image_function_type(shape_encoding()),
            vec![(
                SlotId::new("image").unwrap(),
                image_function_type(shape_encoding()),
                slots::InputKind::Ordinary,
            )],
            crate::CodeEnvironment::none(),
        )
        .unwrap();
        reading.input_pin("image").unwrap().connect(heavy).unwrap();
        let reading = graph.add_node(reading).into_output_pin();
        let mut image = HirStored::at_render_size(DataType::COLOR_IMAGE).unwrap();
        image.image.connect(reading).unwrap();
        let image = graph.add_node(image);
        graph.set_output(image);
        let executable = compile_root_blocking(Box::new(graph)).unwrap();
        (executable.entry_function().code.operations.iter())
            .filter(|operation| matches!(operation, Operation::RenderPass(_)))
            .count()
    };
    let composed = render_passes(BakeSetting::Never, READ_NINE_TIMES);
    assert_eq!(
        render_passes(BakeSetting::Auto, READ_NINE_TIMES),
        composed + 1
    );
    assert_eq!(render_passes(BakeSetting::Always, READ_ONCE), composed + 1);
}

/// A function every switch says to bake (`bakes.force`), wired into a scene reading it: the scene's
/// specialization bakes it at the render size, which its interface does not list, so its call
/// passes it all the same.
#[test]
fn a_callee_baking_a_function_wired_into_it_is_passed_the_render_size() {
    const READ_ONCE: &str = "fn main(position: vec2f) -> vec4f { return image(position); }";
    let reading = {
        let mut graph = HirGraph::new();
        let image =
            graph.add_parameter_dyn("image", image_function_type(shape_encoding()).pin_type());
        let mut read = HirValueFunction::new(
            READ_ONCE,
            "main",
            image_function_type(shape_encoding()),
            vec![(
                SlotId::new("image").unwrap(),
                image_function_type(shape_encoding()),
                slots::InputKind::Ordinary,
            )],
            crate::CodeEnvironment::none(),
        )
        .unwrap();
        read.input_pin("image").unwrap().connect(image).unwrap();
        let read = graph.add_node(read);
        graph.add_output("read", read);
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::read_by_code(
                SlotId::new("image").unwrap(),
                LeafType::IMAGE,
                shape_encoding(),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
                SlotId::new("read").unwrap(),
                LeafType::IMAGE,
                shape_encoding(),
            ))],
        };
        (Callee::compiling("reading", graph), interface)
    };
    let mut graph = HirGraph::new();
    let red = image_function(RED, shape_encoding());
    let red = graph.add_node(red);
    let mut call = HirCall::new(
        "reading",
        &reading.1,
        &BoundTypes::default(),
        reading.0.clone(),
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.input_pin("image").unwrap().connect(red).unwrap();
    let read = graph.add_node(call).output_pin_named("read").unwrap();
    let mut image = HirStored::at_render_size(DataType::COLOR_IMAGE).unwrap();
    image.image.connect(read).unwrap();
    let image = graph.add_node(image);
    graph.set_output(image);
    let always = CompileDebugOptions {
        forced_bakes: Some(BakeSetting::Always),
    };
    compile_root_blocking_under(Box::new(graph), always).unwrap();
}

/// A scene giving the aspect ratio of the render size it reads.
fn measuring_scene() -> (Callee, Interface) {
    let mut graph = HirGraph::new();
    graph.render_size();
    let aspect_ratio = graph.role_parameter(&InheritedRole::RenderAspectRatio);
    graph.add_output("aspect_ratio", aspect_ratio);
    let interface = Interface {
        inputs: vec![
            InputSlot::of_inherited_role(InheritedRole::render_size()),
            InputSlot::of_inherited_role(InheritedRole::RenderAspectRatio),
        ],
        outputs: vec![OutputSlot::new(
            InheritedRole::RenderAspectRatio.output_contract(SlotId::new("aspect_ratio").unwrap()),
        )],
    };
    (Callee::compiling("measuring", graph), interface)
}

/// A call given another render size than its caller's gives its callee the aspect ratio of that
/// size, its caller reading none of its own; given none, it passes its caller's.
#[test]
fn a_call_given_another_render_size_gives_its_aspect_ratio() {
    let (scene, interface) = measuring_scene();
    let caller_reads_an_aspect_ratio = |given: Option<ImageSize>| {
        let mut graph = HirGraph::new();
        let mut call = HirCall::new(
            "measured",
            &interface,
            &BoundTypes::default(),
            scene.clone(),
            UpdateRate::EveryFrame,
        )
        .unwrap();
        if let Some(size) = given {
            let size = graph.add_node(HirConstant::new(ImageSizeValue(size)));
            call.input_pin("render_size")
                .unwrap()
                .connect(size)
                .unwrap();
        }
        let aspect_ratio = graph
            .add_node(call)
            .output_pin_named("aspect_ratio")
            .unwrap();
        graph.add_output("aspect_ratio", aspect_ratio);
        let reads = (graph.role_parameters()).contains(&&InheritedRole::RenderAspectRatio);
        compile_root_blocking(Box::new(graph)).unwrap();
        reads
    };
    assert!(caller_reads_an_aspect_ratio(None));
    assert!(!caller_reads_an_aspect_ratio(Some(
        ImageSize::new(200, 100).unwrap()
    )));
}

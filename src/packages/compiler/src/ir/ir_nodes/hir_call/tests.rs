use super::*;
use crate::hir_graph::HirGraph;
use crate::ir::{HirAsImage, HirConstant, HirValueFunction};
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::test_utils::{compile_root_blocking, image_function, image_function_type};
use runtime::operations::Executable;
use slots::prelude::NumberValue;
use slots::{
    AlphaEncoding, InputSlotContract, OutputSlotContract, ResolutionSource, SampleType, SlotId,
    StorageFormats, StorageRequirement,
};

fn shape_encoding() -> Encoding {
    Encoding::linear_color(AlphaEncoding::Premultiplied)
}

/// A scene drawing the function of a 2D position wired into its `shape`, code it calls, at the
/// render size.
fn drawing_scene() -> (Callee, Interface) {
    let mut graph = HirGraph::new();
    let shape = graph.add_parameter_dyn("shape", image_function_type(shape_encoding()).pin_type());
    let storage = StorageRequirement::new(
        StorageFormats::Sampled(SampleType::Float { filterable: true }),
        ResolutionSource::RenderSize,
    );
    let mut image =
        HirAsImage::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
    image.image.connect(shape).unwrap();
    let image = graph.add_node(image);
    graph.add_output("image", image);
    let mut shape = InputSlotContract::new(
        SlotId::new("shape").unwrap(),
        LeafType::COLOR_IMAGE,
        AcceptedEncodings::only(shape_encoding()),
    );
    for leaf in shape.leaves_mut() {
        leaf.carrier = Carrier::Code;
    }
    let interface = Interface {
        inputs: vec![
            InputSlot::new(shape),
            InputSlot::of_inherited_role(InheritedRole::render_size()),
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("image").unwrap(),
            LeafType::COLOR_IMAGE,
            ProducedEncoding::AtRuntime,
        ))],
        functions: Vec::new(),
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
                    encoding: Encoding::Number,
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
                encoding: Encoding::Number,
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
            let mut contract = OutputSlotContract::new(
                SlotId::new(id).unwrap(),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::Fixed(Held::Value(shape_encoding())),
            );
            for leaf in contract.leaves_mut() {
                leaf.carrier = Carrier::Code;
            }
            OutputSlot::new(contract)
        };
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("amount").unwrap(),
                LeafType::single(slots::ValueType::Number),
                AcceptedEncodings::only(Encoding::Number),
            ))],
            outputs: vec![returned("passed"), returned("computed")],
            functions: Vec::new(),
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

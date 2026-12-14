//! A function wired where a ValueFunction reads one value: lifted, called by the domain rule, or
//! the ValueFunction passed as a function of some of its inputs.

use super::*;
use crate::convert_function_with;
use crate::hir_graph::HirGraph;
use crate::ir::HirConstant;
use crate::ir::callee_output_spec;
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, PinType, TypedAtConstruction};
use crate::test_utils::compile_root_blocking;
use crate::wgsl_composer::CodeEnvironment;
use slots::prelude::{EnumValue, NumberValue};
use slots::{
    Affine, AlphaEncoding, AlphaRemoval, AppliedInput, ArchetypePart, Bounds, CodeEncoding,
    ColorToNumber, Domain, Encoding, Fit, Form, InputKind, InputSlot, InputSlotContract, Interface,
    LeafType, OutputSlot, OutputSlotContract, Parameters, PercentageToNumber, ReadIn, ReadOut,
    ResolvedConversion, ResolvedFit, ResolvedValueConversion, Role, Rounding, Route, SlotId,
    SlotType, ValueRange, ValueType, ValueTypeStep, application_of_types,
};

fn typed(value_type: ValueType, form: Form) -> ValueFunctionType {
    ValueFunctionType {
        encoding: Encoding::of_shader_value(value_type).unwrap().into(),
        form,
    }
}

fn function(
    wgsl: &str,
    computes: ValueFunctionType,
    inputs: &[(&str, ValueFunctionType)],
) -> HirValueFunction {
    function_of_roles(wgsl, computes, inputs, &[])
}

/// [`function`], its inputs `roles` role inputs.
fn function_of_roles(
    wgsl: &str,
    computes: ValueFunctionType,
    inputs: &[(&str, ValueFunctionType)],
    roles: &[&str],
) -> HirValueFunction {
    let inputs = (inputs.iter())
        .map(|(id, reads)| {
            let kind = if roles.contains(id) {
                InputKind::Role
            } else {
                InputKind::Ordinary
            };
            (SlotId::new(*id).unwrap(), reads.clone(), kind)
        })
        .collect();
    HirValueFunction::new(wgsl, "main", computes, inputs, CodeEnvironment::none()).unwrap()
}

/// `function`, its input `input` wired to `wired` and applied as its type asks.
fn wired(
    graph: &mut HirGraph,
    mut function: HirValueFunction,
    input: &str,
    wired: OutputPin<TypedAtConstruction>,
) -> OutputPin<TypedAtConstruction> {
    let PinType::ValueFunction(wired_type) = wired.pin_type() else {
        panic!("data wired");
    };
    let applied = applied_to(
        &function,
        input,
        &wired_type.leaf_type(),
        Some(wired_type.encoding),
    );
    function.apply_wired(input, &applied).unwrap();
    function.input_pin(input).unwrap().connect(wired).unwrap();
    graph.add_node(function)
}

/// What `function` applies of `wired`, in `wired_encoding`, wired into its input `input`, as its
/// own types say: what `HirValueFunction::apply_wired` takes, forwarding no alpha.
fn applied_to(
    function: &HirValueFunction,
    input: &str,
    wired: &LeafType,
    wired_encoding: Option<CodeEncoding>,
) -> AppliedInput {
    let slot = (function.inputs.iter())
        .find(|slot| slot.id.as_str() == input)
        .unwrap();
    AppliedInput {
        id: slot.id.clone(),
        application: application_of_types(&slot.reads.leaf_type(), slot.kind, wired),
        wired: wired.clone(),
        wired_encoding,
        straight_read_conversion: None,
    }
}

fn constant(graph: &mut HirGraph, value: f64) -> OutputPin<TypedAtConstruction> {
    graph
        .add_node(HirConstant::new(NumberValue(value)))
        .into_output_pin()
}

/// A noise: a length varying with the position.
fn noise() -> HirValueFunction {
    function(
        "fn main(position: vec2f) -> f32 { return 0.3 + 0.1 * sin(position.x * 10.0); }",
        typed(ValueType::Length, Form::FUNCTION_OF_A_POSITION_2D),
        &[],
    )
}

/// A disk of `radius`, its helper reading it.
fn disk() -> HirValueFunction {
    function(
        "fn edge() -> f32 { return radius(); }
        fn main(position: vec2f) -> f32 { return length(position) - edge(); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[("radius", typed(ValueType::Length, Form::Value))],
    )
}

/// A point turned by `angle` about the origin.
fn rotate() -> HirValueFunction {
    function_of_roles(
        "fn main() -> vec2f {
            let c = cos(angle());
            let s = sin(angle());
            let p = point();
            return vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
        }",
        typed(ValueType::Position2D, Form::Value),
        &[
            ("point", typed(ValueType::Position2D, Form::Value)),
            ("angle", typed(ValueType::Number, Form::Value)),
        ],
        &["point"],
    )
}

fn compiles(mut graph: HirGraph, output: OutputPin<TypedAtConstruction>) {
    graph.set_output(output);
    let compiled = compile_root_blocking(Box::new(graph));
    assert!(compiled.is_ok(), "{:?}", compiled.err());
}

#[test]
fn a_noise_into_a_disks_radius_is_lifted() {
    let mut graph = HirGraph::new();
    let noise = graph.add_node(noise());
    let disk = wired(&mut graph, disk(), "radius", noise);
    assert_eq!(
        disk.pin_type(),
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D).pin_type(),
        "merged with the disk's own position"
    );
    compiles(graph, disk);
}

/// Each Rotate becomes what is wired into its point, read at the point it turns.
#[test]
fn a_disk_rotated_twice_is_a_shape() {
    let mut graph = HirGraph::new();
    let mut rotated = {
        let noise = graph.add_node(noise());
        wired(&mut graph, disk(), "radius", noise)
    };
    for angle in [0.3, 0.5] {
        let mut rotate = rotate();
        let angle = constant(&mut graph, angle);
        rotate.input_pin("angle").unwrap().connect(angle).unwrap();
        rotated = wired(&mut graph, rotate, "point", rotated);
    }
    assert_eq!(
        rotated.pin_type(),
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D).pin_type()
    );
    compiles(graph, rotated);
}

/// Colours computed in the space the Enum input `space` names, known only at runtime, as a Mix
/// Colors computes them.
fn colors_in_a_runtime_space() -> HirValueFunction {
    let mut colors = function(
        "fn main(position: vec2f) -> vec4f { return vec4f(0.5, position, 1.0); }",
        ValueFunctionType {
            encoding: CodeEncoding::ColorSpaceAtRuntime {
                alpha: AlphaEncoding::Premultiplied,
            },
            form: Form::FUNCTION_OF_A_POSITION_2D,
        },
        &[("space", typed(ValueType::Enum, Form::Value))],
    );
    colors
        .compute_in_space_of(&SlotId::new("space").unwrap())
        .unwrap();
    colors
}

/// A Rotate called on colours in a space known only at runtime computes them in that space, the
/// one their producer names: nothing invents an encoding to convert them into on the way.
#[test]
fn colours_in_a_runtime_space_rotated_twice_keep_their_space() {
    let mut graph = HirGraph::new();
    let mut rotated = {
        let oklab = graph.add_node(HirConstant::new(EnumValue::from_int(2, &[])));
        let mut colors = colors_in_a_runtime_space();
        colors.input_pin("space").unwrap().connect(oklab).unwrap();
        graph.add_node(colors)
    };
    for angle in [0.3, 0.5] {
        let mut rotate = rotate();
        let angle = constant(&mut graph, angle);
        rotate.input_pin("angle").unwrap().connect(angle).unwrap();
        rotated = wired(&mut graph, rotate, "point", rotated);
    }
    assert_eq!(
        rotated.pin_type(),
        colors_in_a_runtime_space().computed_type().pin_type()
    );
    compiles(graph, rotated);
}

/// Copies of a shape around the origin: a loop calling what is wired at several points, each the
/// point the disk's own noise is read at.
#[test]
fn a_lifted_input_read_inside_a_loop_of_its_caller_compiles() {
    let mut graph = HirGraph::new();
    let noise = graph.add_node(noise());
    let disk = wired(&mut graph, disk(), "radius", noise);
    let mut ring = function(
        "fn main(position: vec2f) -> f32 {
            var distance = 1e9;
            for (var i = 0; i < 4; i++) {
                let angle = f32(i) * 1.57;
                let offset = vec2f(cos(angle), sin(angle)) * 0.5;
                distance = min(distance, shape(position - offset));
            }
            return distance;
        }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[(
            "shape",
            typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        )],
    );
    ring.input_pin("shape").unwrap().connect(disk).unwrap();
    let ring = graph.add_node(ring);
    compiles(graph, ring);
}

/// A wave of `x`, passed where a function of a number is read: `x` its argument, its frequency
/// still wired.
#[test]
fn a_function_passed_reads_its_argument_and_keeps_its_other_inputs() {
    let mut graph = HirGraph::new();
    let frequency = graph.add_node(HirConstant::new(NumberValue(10.0)));
    let mut sine = function(
        "fn main() -> f32 { return 0.2 * sin(x() * frequency()); }",
        typed(ValueType::Number, Form::Value),
        &[
            ("x", typed(ValueType::Number, Form::Value)),
            ("frequency", typed(ValueType::Number, Form::Value)),
        ],
    )
    .as_function_of(&[SlotId::new("x").unwrap()])
    .unwrap();
    sine.input_pin("frequency")
        .unwrap()
        .connect(frequency)
        .unwrap();
    assert!(sine.input_pin("x").is_err(), "an argument has no pin");
    let curve_form = Form::Function {
        parameters: Parameters::new(vec![ValueType::Number]).unwrap(),
    };
    let sine = graph.add_node(sine);
    let mut plot = function(
        "fn main(position: vec2f) -> f32 { return position.y - curve(position.x); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[("curve", typed(ValueType::Number, curve_form))],
    );
    plot.input_pin("curve").unwrap().connect(sine).unwrap();
    let plot = graph.add_node(plot);
    compiles(graph, plot);
}

/// The identity of `x`, lifted into a wave's `x`, makes the wave a function of `x`: what a graph
/// passed as a function of its Input gives that Input's readers.
#[test]
fn the_identity_of_a_parameter_lifted_makes_its_reader_a_function_of_it() {
    let mut graph = HirGraph::new();
    let number = typed(ValueType::Number, Form::Value);
    let x = SlotId::new("x").unwrap();
    let x = HirValueFunction::identity(&[(x.clone(), number.encoding)], &x).unwrap();
    let x = graph.add_node(x);
    let sine = function(
        "fn main() -> f32 { return 0.2 * sin(x() * 10.0); }",
        number.clone(),
        &[("x", number)],
    );
    let sine = wired(&mut graph, sine, "x", x);
    let of_x = Form::FUNCTION_OF_A_NUMBER;
    assert_eq!(
        sine.pin_type(),
        typed(ValueType::Number, of_x.clone()).pin_type()
    );
    let mut plot = function(
        "fn main(position: vec2f) -> f32 { return position.y - curve(position.x); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[("curve", typed(ValueType::Number, of_x))],
    );
    plot.input_pin("curve").unwrap().connect(sine).unwrap();
    let plot = graph.add_node(plot);
    compiles(graph, plot);
}

/// The identities of two Number parameters are each a function of both, the point their readers
/// are evaluated at: a sum of them lifts both into a function of two Numbers, never merging them
/// into one.
#[test]
fn the_identities_of_two_parameters_lifted_make_a_function_of_both() {
    let mut graph = HirGraph::new();
    let number = typed(ValueType::Number, Form::Value);
    let (x, y) = (SlotId::new("x").unwrap(), SlotId::new("y").unwrap());
    let parameters = [(x.clone(), number.encoding), (y.clone(), number.encoding)];
    let identity = |of: &SlotId| HirValueFunction::identity(&parameters, of).unwrap();
    let mut difference = function(
        "fn main() -> f32 { return x() - y(); }",
        number.clone(),
        &[("x", number.clone()), ("y", number)],
    );
    for of in [&x, &y] {
        let identity = graph.add_node(identity(of)).into_output_pin();
        let PinType::ValueFunction(wired_type) = identity.pin_type() else {
            panic!("an identity is code");
        };
        let applied = applied_to(
            &difference,
            of.as_str(),
            &wired_type.leaf_type(),
            Some(wired_type.encoding),
        );
        difference.apply_wired(of.as_str(), &applied).unwrap();
        difference
            .input_pin(of.as_str())
            .unwrap()
            .connect(identity)
            .unwrap();
    }
    let difference = graph.add_node(difference);
    let of_both = Form::Function {
        parameters: Parameters::new(vec![ValueType::Number, ValueType::Number]).unwrap(),
    };
    assert_eq!(
        difference.pin_type(),
        typed(ValueType::Number, of_both.clone()).pin_type()
    );
    let mut field = function(
        "fn main(position: vec2f) -> f32 { return field(position.x, position.y); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[("field", typed(ValueType::Number, of_both))],
    );
    field
        .input_pin("field")
        .unwrap()
        .connect(difference)
        .unwrap();
    let field = graph.add_node(field);
    compiles(graph, field);
}

#[test]
fn a_function_is_not_passed_as_one_of_an_input_it_lacks() {
    let radius_only = disk();
    assert!(
        radius_only
            .as_function_of(&[SlotId::new("x").unwrap()])
            .is_err()
    );
}

/// A function type's parameters have no name: its code names its arguments as it likes.
#[test]
fn main_naming_its_argument_as_it_likes_is_accepted() {
    let named = function(
        "fn main(p: vec2f) -> f32 { return length(p); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[],
    );
    named.verify().unwrap();
}

#[test]
fn main_taking_an_argument_of_another_type_is_refused() {
    let mistyped = function(
        "fn main(p: vec3f) -> f32 { return length(p); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[],
    );
    assert!(mistyped.verify().is_err());
}

#[test]
fn two_inputs_called_by_the_domain_rule_are_refused() {
    let shape = LeafType::of(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D);
    let mut two_points = function_of_roles(
        "fn main() -> vec2f { return a() + b(); }",
        typed(ValueType::Position2D, Form::Value),
        &[
            ("a", typed(ValueType::Position2D, Form::Value)),
            ("b", typed(ValueType::Position2D, Form::Value)),
        ],
        &["a", "b"],
    );
    let distance = Some(Encoding::SignedDistance.into());
    let into_a = applied_to(&two_points, "a", &shape, distance);
    two_points.apply_wired("a", &into_a).unwrap();
    let into_b = applied_to(&two_points, "b", &shape, distance);
    assert!(two_points.apply_wired("b", &into_b).is_err());
}

/// Every conversion a wire from a ValueFunction applies to a number writes WGSL the shader
/// reading it compiles: a ValueType step into each WGSL type a number is read as - a percentage's
/// remap among them - then each fit.
#[test]
fn a_function_converted_on_its_wire_compiles_into_its_reader() {
    let clamp = ResolvedFit::new(Fit::Clamp, &Domain::NON_NEGATIVE, ValueType::Length).unwrap();
    let wrap = ResolvedFit::new(Fit::Wrap, &Domain::UNIT, ValueType::Percentage).unwrap();
    let remap = ResolvedFit::Remap(Affine::new(-0.5, 1.));
    let route = |from: ValueType, to: ValueType, out: Option<ReadOut>, into: Option<ReadIn>| {
        let route = (ValueTypeStep::route_between(&from, &to))
            .and_then(|step| step.route())
            .unwrap();
        ValueTypeStep::Route(Route {
            out: out.unwrap_or(route.out),
            into: into.unwrap_or(route.into),
            ..route
        })
    };
    let conversions = [
        (
            ValueType::Number,
            ValueType::Length,
            route(ValueType::Number, ValueType::Length, None, None),
            Some(clamp),
        ),
        (
            ValueType::Number,
            ValueType::Percentage,
            route(ValueType::Number, ValueType::Percentage, None, None),
            Some(wrap),
        ),
        (
            ValueType::Number,
            ValueType::Percentage,
            route(ValueType::Number, ValueType::Percentage, None, None),
            Some(remap),
        ),
        (
            ValueType::Number,
            ValueType::Integer,
            route(
                ValueType::Number,
                ValueType::Integer,
                None,
                Some(ReadIn::Rounded(Rounding::Floor)),
            ),
            Some(clamp),
        ),
        (
            ValueType::Number,
            ValueType::Bool,
            route(ValueType::Number, ValueType::Bool, None, None),
            None,
        ),
        (
            ValueType::Percentage,
            ValueType::Number,
            route(
                ValueType::Percentage,
                ValueType::Number,
                Some(ReadOut::OfRange(PercentageToNumber::Remap(ValueRange::new(
                    -2., 2.,
                )))),
                None,
            ),
            None,
        ),
    ];
    for (from, to, step, fit) in conversions {
        let mut graph = HirGraph::new();
        let computed = graph.add_node(function(
            "fn main(position: vec2f) -> f32 { return position.x * 3.0 - 1.0; }",
            typed(from, Form::FUNCTION_OF_A_POSITION_2D),
            &[],
        ));
        let conversion = ResolvedConversion {
            alpha: None,
            value: ResolvedValueConversion {
                value_type_step: Some(step),
                fit,
            },
        };
        let converted = convert_function_with(
            &mut graph,
            computed,
            typed(to, Form::FUNCTION_OF_A_POSITION_2D),
            &conversion,
        )
        .unwrap();
        let mut reader = function(
            "fn main(position: vec2f) -> f32 { return f32(value(position)); }",
            typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
            &[("value", typed(to, Form::FUNCTION_OF_A_POSITION_2D))],
        );
        reader
            .input_pin("value")
            .unwrap()
            .connect(converted)
            .unwrap();
        let reader = graph.add_node(reader);
        compiles(graph, reader);
    }
}

/// A curve of a number read as a function of the age computing an opacity: each number relabelled
/// an opacity, the age passed as the number its curve reads as is.
#[test]
fn a_function_of_a_number_is_converted_into_a_function_of_a_percentage() {
    let of = |parameter| Form::Function {
        parameters: Parameters::new(vec![parameter]).unwrap(),
    };
    let mut graph = HirGraph::new();
    let curve = graph.add_node(function(
        "fn main(x: f32) -> f32 { return 1.0 - x; }",
        typed(ValueType::Number, of(ValueType::Number)),
        &[],
    ));
    let fade = typed(ValueType::Opacity, of(ValueType::Percentage));
    let conversion = ResolvedConversion::of_value_type_step(
        ValueTypeStep::between(&ValueType::Number, &ValueType::Opacity).unwrap(),
    );
    let converted = convert_function_with(&mut graph, curve, fade.clone(), &conversion).unwrap();
    let mut reader = function(
        "fn main(position: vec2f) -> f32 { return length(position) - fade(0.5); }",
        typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
        &[("fade", fade)],
    );
    reader
        .input_pin("fade")
        .unwrap()
        .connect(converted)
        .unwrap();
    let reader = graph.add_node(reader);
    compiles(graph, reader);
}

/// Opacities converted into colours, white at their alpha, into either alpha encoding a reader
/// takes.
#[test]
fn a_function_computing_an_opacity_is_converted_into_colours() {
    for alpha in [AlphaEncoding::Premultiplied, AlphaEncoding::Straight] {
        let mut graph = HirGraph::new();
        let computed = graph.add_node(function(
            "fn main(position: vec2f) -> f32 { return position.x; }",
            typed(ValueType::Opacity, Form::FUNCTION_OF_A_POSITION_2D),
            &[],
        ));
        let colours = ValueFunctionType {
            encoding: Encoding::linear_color(alpha).into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        };
        let conversion = ResolvedConversion::of_value_type_step(ValueTypeStep::Subtype);
        let converted =
            convert_function_with(&mut graph, computed, colours.clone(), &conversion).unwrap();
        let mut reader = function(
            "fn main(position: vec2f) -> f32 { return value(position).a - 0.5; }",
            typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
            &[("value", colours)],
        );
        reader
            .input_pin("value")
            .unwrap()
            .connect(converted)
            .unwrap();
        let reader = graph.add_node(reader);
        compiles(graph, reader);
    }
}

/// A colour read as a number on its wire, by its lightness or its average, its alpha kept or
/// removed as the wire chose, as an image's pixels are.
#[test]
fn a_function_computing_a_colour_is_read_as_a_number() {
    let alphas = [
        None,
        Some(AlphaRemoval::default()),
        Some(AlphaRemoval::Drop),
    ];
    for (reading, alpha) in [ColorToNumber::Lightness, ColorToNumber::Average]
        .into_iter()
        .flat_map(|reading| alphas.map(|alpha| (reading, alpha)))
    {
        let mut graph = HirGraph::new();
        let computed = graph.add_node(function(
            "fn main(position: vec2f) -> vec4f { return vec4f(position, 0.5, 1.0); }",
            ValueFunctionType {
                encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
                form: Form::FUNCTION_OF_A_POSITION_2D,
            },
            &[],
        ));
        let conversion = ResolvedConversion {
            alpha,
            ..ResolvedConversion::of_route(Route {
                out: ReadOut::ColorAsNumber(reading),
                ..(ValueTypeStep::between(&ValueType::Color, &ValueType::Number))
                    .and_then(|step| step.route())
                    .unwrap()
            })
        };
        let converted = convert_function_with(
            &mut graph,
            computed,
            typed(ValueType::Number, Form::FUNCTION_OF_A_POSITION_2D),
            &conversion,
        )
        .unwrap();
        let mut reader = function(
            "fn main(position: vec2f) -> f32 { return value(position) - 0.5; }",
            typed(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D),
            &[(
                "value",
                typed(ValueType::Number, Form::FUNCTION_OF_A_POSITION_2D),
            )],
        );
        reader
            .input_pin("value")
            .unwrap()
            .connect(converted)
            .unwrap();
        let reader = graph.add_node(reader);
        compiles(graph, reader);
    }
}

/// A parameter is passed as its shader value; a truth value or an event, which a shader holds as
/// a uniform's `u32`, and a ValueType with an encoding choice are no parameter.
#[test]
fn a_parameter_is_passed_as_its_shader_value() {
    assert_eq!(
        parameter_wgsl_type(ValueType::Displacement3D).unwrap(),
        "vec3<f32>"
    );
    assert_eq!(parameter_wgsl_type(ValueType::Integer).unwrap(), "i32");
    for refused in [
        ValueType::Bool,
        ValueType::Event,
        ValueType::Angle,
        ValueType::Color,
    ] {
        assert!(parameter_wgsl_type(refused).is_err(), "{refused:?}");
    }
}

/// A function of a position reading its image input as `body` does, declaring its `bounds` where
/// `with_bounds`.
fn reading_an_image(body: &str, with_bounds: bool) -> HirValueFunction {
    let image = crate::test_utils::image_function_type(Encoding::linear_color(
        AlphaEncoding::Premultiplied,
    ));
    let mut function = function(
        &format!(
            "fn helper(q: vec2f) -> vec4f {{ return image(q); }}\nfn main(position: vec2f) -> vec4f {{ {body} }}"
        ),
        image.clone(),
        &[("image", image)],
    );
    if with_bounds {
        function.declare_bounds("image", Bounds::Unbounded).unwrap();
    }
    function
}

/// Read at the point it is evaluated at, itself or through a helper, an input needs no bounds.
#[test]
fn an_input_read_at_its_point_needs_no_bounds() {
    reading_an_image("return image(position);", false)
        .verify()
        .unwrap();
    reading_an_image("return helper(position);", false)
        .verify()
        .unwrap();
}

/// Read elsewhere, through a helper too, an input declaring nothing is refused: a bake of what is
/// wired there would not know what it covers. Declared - even `same`, the author's word - it is
/// accepted, whatever it declares.
#[test]
fn an_input_read_elsewhere_declares_its_bounds() {
    for body in [
        "return image(position + vec2f(0.1, 0.0));",
        "return helper(position * 2.0);",
    ] {
        assert!(reading_an_image(body, false).verify().is_err(), "{body}");
        reading_an_image(body, true).verify().unwrap();
    }
}

/// A call's output and the ValueFunction it places compute one function: where the function wired
/// into a role input is called by the domain rule, at what the code computes, both compute that
/// function's value in the encoding it is wired in, not the encoding the code declares.
#[test]
fn a_call_and_the_function_it_places_agree_on_a_domain_rule_output() {
    let point = typed(ValueType::Position2D, Form::Value);
    let mut rotate = rotate();
    let heading = LeafType::of(ValueType::Angle, Form::FUNCTION_OF_A_POSITION_2D);
    let degrees = Encoding::Angle {
        unit: slots::AngleUnit::Degrees,
    };
    let applied = applied_to(&rotate, "point", &heading, Some(degrees.into()));
    rotate.apply_wired("point", &applied).unwrap();

    let code_input = |id: &str, reads: &ValueFunctionType| {
        InputSlotContract::read_by_code(
            SlotId::new(id).unwrap(),
            reads.leaf_type(),
            reads.encoding.fixed().unwrap(),
        )
    };
    let interface = Interface {
        inputs: vec![
            InputSlot::new(
                code_input("point", &point)
                    .with_role(Role::Archetype(ArchetypePart::ModifierInput)),
            ),
            InputSlot::new(code_input("angle", &typed(ValueType::Number, Form::Value))),
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
            SlotId::new("main").unwrap(),
            point.leaf_type(),
            point.encoding,
        ))],
    };
    let is_point = |id: &SlotId| id.as_str() == "point";
    let placement = interface
        .placement(None, |id| {
            is_point(id).then(|| slots::Arriving {
                slot_type: SlotType::Leaf(heading.clone()),
                encoding: Some(degrees.into()),
                conversion: None,
            })
        })
        .unwrap();
    let output =
        callee_output_spec(&interface, &interface.outputs[0], &placement.bound_types).unwrap();
    assert_eq!(rotate.computed_type().encoding, degrees.into());
    assert_eq!(output.pin_type, rotate.computed_type().pin_type());
}

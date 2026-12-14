use super::*;
use crate::test_support::{code_input, id};
use crate::{
    AlphaEncoding, ArchetypePart, Arriving, ByDimension, ColorAccepts, ColorToNumber, Conversion,
    Encoding, InputSlot, LeafInput, OutputSlot, OutputSlotContract, PlugInto, QuickFix, ReadOut,
    SlotPath, UnplugSourceInput, ValueType, ValueTypeStep, refusal_error,
};

fn function_of(parameters: &[ValueType], value_type: ValueType) -> LeafType {
    LeafType::of(
        value_type,
        Form::Function {
            parameters: Parameters::new(parameters.to_vec()).unwrap(),
        },
    )
}

fn shape() -> LeafType {
    function_of(&[ValueType::Position2D], ValueType::SignedDistance)
}

/// An input of a Brick, its code calling what is wired into it, playing `part` if any.
fn brick_input(name: &str, slot_type: LeafType, part: Option<ArchetypePart>) -> InputSlot {
    let mut contract = code_input(name, slot_type);
    if let Some(part) = part {
        contract = contract.with_role(Role::Archetype(part));
    }
    InputSlot::new(contract)
}

/// A Brick of `inputs` computing `output`.
fn brick(inputs: Vec<InputSlot>, output: LeafType) -> Interface {
    Interface {
        inputs,
        outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
            id("main"),
            output,
            Encoding::Number,
        ))],
    }
}

/// A Disk: its radius an ordinary input, its output a shape.
fn disk() -> Interface {
    brick(
        vec![brick_input(
            "radius",
            LeafType::single(ValueType::Length),
            None,
        )],
        shape(),
    )
}

/// A Rotate: its point a role input, a point out.
fn rotate() -> Interface {
    brick(
        vec![
            brick_input(
                "point",
                LeafType::single(ValueType::Position2D),
                Some(ArchetypePart::ModifierInput),
            ),
            brick_input("angle", LeafType::single(ValueType::Number), None),
        ],
        LeafType::single(ValueType::Position2D),
    )
}

/// A Sine: its x a role input, a number out.
fn sine() -> Interface {
    brick(
        vec![brick_input(
            "x",
            LeafType::single(ValueType::Number),
            Some(ArchetypePart::ModifierInput),
        )],
        LeafType::single(ValueType::Number),
    )
}

fn application(interface: &Interface, input: &str, wired: LeafType) -> Application {
    (interface.input(input).unwrap().contract)
        .application_of(&SlotType::Leaf(wired), Dimension::Two)
}

fn placed_output_of(interface: &Interface, wired: &[(&str, LeafType)]) -> Result<SlotType> {
    let placement = interface.placement(None, |input| {
        (wired.iter())
            .find(|(name, _)| *name == input.as_str())
            .map(|(_, leaf)| Arriving::encoding_unknown(SlotType::Leaf(leaf.clone())))
    })?;
    Ok(placement.output_types[0].clone())
}

#[test]
fn a_function_whose_values_fit_a_single_value_is_lifted() {
    let noise = function_of(&[ValueType::Position2D], ValueType::Length);
    assert_eq!(application(&disk(), "radius", noise), Application::Lifted);
    let bare = function_of(&[ValueType::Position2D], ValueType::Number);
    assert_eq!(
        application(&disk(), "radius", bare),
        Application::Lifted,
        "a number is read as a length"
    );
    let image = function_of(&[ValueType::Position2D], ValueType::Color);
    assert_eq!(
        application(&disk(), "radius", image),
        Application::Lifted,
        "a colour is read as its lightness"
    );
    let text = function_of(&[ValueType::Position2D], ValueType::Text);
    assert_eq!(
        application(&disk(), "radius", text),
        Application::Direct,
        "a text is no length: refused"
    );
}

/// A function of a point into a role input taking a point is called at it; an ordinary input
/// taking one, the Disk's center, keeps refusing it.
#[test]
fn the_domain_rule_applies_to_role_inputs_only() {
    assert_eq!(
        application(&rotate(), "point", shape()),
        Application::ByDomainRule
    );
    let center = brick(
        vec![brick_input(
            "center",
            LeafType::single(ValueType::Position2D),
            None,
        )],
        shape(),
    );
    assert_eq!(application(&center, "center", shape()), Application::Direct);
}

/// A Rotate called on a function computes that function's values in the encoding it arrives in,
/// solved at its placement: the one a value set is stored in while that is known only as it runs.
#[test]
fn a_function_applied_by_the_domain_rule_keeps_the_encoding_it_arrives_in() {
    let interface = rotate();
    let heading = function_of(&[ValueType::Position2D], ValueType::Angle);
    let heading = &heading;
    let arriving_in = |encoding: Option<CodeEncoding>| {
        move |input: &SlotId| {
            (input.as_str() == "point").then(|| Arriving {
                slot_type: SlotType::Leaf(heading.clone()),
                encoding,
                conversion: None,
            })
        }
    };
    let placement = interface.placement(None, arriving_in(None)).unwrap();
    let point = id("point");
    let radians = Encoding::Angle {
        unit: crate::AngleUnit::Radians,
    };
    assert_eq!(
        placement.bound_types.applied_encoding(&point),
        Some(radians.into())
    );
    let degrees = Encoding::Angle {
        unit: crate::AngleUnit::Degrees,
    };
    let placement = (interface.placement(None, arriving_in(Some(degrees.into())))).unwrap();
    let applied = interface.applied_inputs(&placement.bound_types);
    assert_eq!(applied[0].wired_encoding, Some(degrees.into()));
}

/// A Rotate called on a function computing a colour in a space known only at runtime (a Mix
/// Colors) computes it in that space, converting nothing; a wire claiming another ValueType than
/// its type is refused, never read in an encoding of its own.
#[test]
fn a_colour_applied_by_the_domain_rule_keeps_its_runtime_space() {
    let interface = rotate();
    let colors = function_of(&[ValueType::Position2D], ValueType::Color).with_alpha();
    let colors = &colors;
    let arriving_in = |encoding: CodeEncoding| {
        move |input: &SlotId| {
            (input.as_str() == "point").then(|| Arriving {
                slot_type: SlotType::Leaf(colors.clone()),
                encoding: Some(encoding),
                conversion: None,
            })
        }
    };
    let at_runtime = CodeEncoding::ColorSpaceAtRuntime {
        alpha: crate::AlphaEncoding::Premultiplied,
    };
    let placement = (interface.placement(None, arriving_in(at_runtime))).unwrap();
    assert_eq!(
        placement.bound_types.applied_encoding(&id("point")),
        Some(at_runtime)
    );
    assert!(
        (interface.placement(None, arriving_in(Encoding::Number.into()))).is_err(),
        "a number arriving where a colour is wired"
    );
}

/// A warp, a function of a point giving a point, fits both: it is lifted.
#[test]
fn lifting_comes_before_the_domain_rule() {
    let warp = function_of(&[ValueType::Position2D], ValueType::Position2D);
    assert_eq!(application(&rotate(), "point", warp), Application::Lifted);
}

#[test]
fn a_lifted_input_gives_the_node_its_parameters() {
    let outline = brick(
        vec![brick_input(
            "shape",
            LeafType::single(ValueType::SignedDistance),
            Some(ArchetypePart::ModifierInput),
        )],
        LeafType::single(ValueType::SignedDistance),
    );
    assert_eq!(
        placed_output_of(&outline, &[("shape", shape())]).unwrap(),
        SlotType::Leaf(shape())
    );
    let noise = function_of(&[ValueType::Position2D], ValueType::Length);
    let placed = placed_output_of(&disk(), &[("radius", noise)]).unwrap();
    assert_eq!(placed, SlotType::Leaf(shape()), "merged with its own point");
    assert_eq!(
        placed_output_of(&outline, &[]).unwrap(),
        SlotType::single(ValueType::SignedDistance),
        "nothing wired: as declared"
    );
}

/// A Disk rotated stays a shape: the Rotate becomes the Disk read at the rotated point.
#[test]
fn the_domain_rule_gives_the_type_of_what_is_wired() {
    assert_eq!(
        placed_output_of(&rotate(), &[("point", shape())]).unwrap(),
        SlotType::Leaf(shape())
    );
}

/// Lifting reads a function at the point its reader is evaluated at, merging no parameters: a
/// curve of a Number into a Disk's radius is refused, where a noise lifts.
#[test]
fn only_a_function_of_the_reader_s_point_is_lifted() {
    let curve = function_of(&[ValueType::Number], ValueType::Length);
    let error = placed_output_of(&disk(), &[("radius", curve)])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Position 2D") && error.contains("Number"),
        "{error}"
    );
    let noise = function_of(&[ValueType::Position2D], ValueType::Length);
    placed_output_of(&disk(), &[("radius", noise)]).unwrap();
    // Two functions of a point and a number are of one point, which neither merges into another.
    let of_two = function_of(
        &[ValueType::Position2D, ValueType::Number],
        ValueType::Number,
    );
    let mix = brick(
        vec![
            brick_input("a", LeafType::single(ValueType::Number), None),
            brick_input("b", LeafType::single(ValueType::Number), None),
        ],
        LeafType::single(ValueType::Number),
    );
    let placed = placed_output_of(&mix, &[("a", of_two.clone()), ("b", of_two.clone())]);
    assert_eq!(placed.unwrap(), SlotType::Leaf(of_two));
}

/// A 3D shape lifted into a glow reading one distance would give a colour at each 3D point, which
/// nothing reads: refused. Into a shape, it stays a 3D shape; a 2D one gives an image.
#[test]
fn a_color_of_3d_points_is_refused() {
    let glow = brick(
        vec![brick_input(
            "shape",
            LeafType::single(ValueType::SignedDistance),
            Some(ArchetypePart::ModifierInput),
        )],
        LeafType::single(ValueType::Color),
    );
    let shape_3d = function_of(&[ValueType::Position3D], ValueType::SignedDistance);
    assert!(placed_output_of(&glow, &[("shape", shape_3d.clone())]).is_err());
    assert_eq!(
        placed_output_of(&glow, &[("shape", shape())]).unwrap(),
        SlotType::Leaf(function_of(&[ValueType::Position2D], ValueType::Color))
    );
    let outline = brick(
        vec![brick_input(
            "shape",
            LeafType::single(ValueType::SignedDistance),
            Some(ArchetypePart::ModifierInput),
        )],
        LeafType::single(ValueType::SignedDistance),
    );
    placed_output_of(&outline, &[("shape", shape_3d)]).unwrap();
}

/// A Sine wired into a Disk's radius gives its value, at the `x` its widget or its wire sets: a
/// reader of one value reads no function.
#[test]
fn a_scene_wired_into_a_value_input_is_read_as_its_value() {
    let radius = disk().inputs.remove(0);
    assert_eq!(read_by(&sine(), &radius, &[]), ReadAs::Value);
}

/// What a wire from `interface` into `reader` reads in place of its value, the user having wired a
/// number into each of its inputs `wired`.
fn read_by(interface: &Interface, reader: &InputSlot, wired: &[&str]) -> ReadAs {
    let users_wires = UsersWires::new(
        (wired.iter()).map(|input| (id(input), SlotType::single(ValueType::Number))),
    );
    (interface.read_as_function_by(&reader.contract, Dimension::Two, &users_wires)).unwrap()
}

/// A reader of a `Number -> Number`.
fn curve_reader() -> InputSlot {
    InputSlot::new(code_input(
        "curve",
        function_of(&[ValueType::Number], ValueType::Number),
    ))
}

#[test]
fn a_scene_is_passed_as_the_function_of_the_input_taking_the_parameter() {
    let ReadAs::Function(read) = read_by(&sine(), &curve_reader(), &[]) else {
        panic!("a Sine is passed as a curve");
    };
    assert_eq!(read.arguments, vec![id("x")]);
    let curve = SlotType::Leaf(function_of(&[ValueType::Number], ValueType::Number));
    assert!(read.function_type.connects_as_is(&curve), "{read:?}");
}

/// A reader of a function no input takes the parameter of reads the scene's value, a constant
/// function of it: a Sine into a reader of a shape.
#[test]
fn a_reader_of_a_function_no_input_takes_reads_the_value() {
    let reader = InputSlot::new(code_input("shape", shape()));
    assert_eq!(read_by(&sine(), &reader, &[]), ReadAs::Value);
}

/// A function wired into an input taking one value makes what the scene computes a function
/// already, which a wire reads as it is.
#[test]
fn a_scene_lifting_a_function_is_read_as_its_value() {
    let curve = SlotType::Leaf(function_of(&[ValueType::Number], ValueType::Number));
    let users_wires = UsersWires::new([(id("x"), curve)]);
    let lifted = sine().read_as_function_by(&curve_reader().contract, Dimension::Two, &users_wires);
    assert_eq!(lifted.unwrap(), ReadAs::Value);
}

#[test]
fn a_value_wired_into_the_input_taking_the_argument_is_refused() {
    let number = SlotType::single(ValueType::Number);
    let sine = sine();
    let passable = PassableScene {
        interface: &sine,
        label: "Sine",
        users_wires: &UsersWires::new([(id("x"), number.clone())]),
    };
    let Err(refusal) = passable.read_by(&curve_reader().contract).unwrap() else {
        panic!("a wire into `x` blocks passing the Sine");
    };
    let error = refusal_error(&number, &number, "curve", &refusal);
    let fixes = error.fixes().join(" ");
    assert!(fixes.contains("unplug 'x'"), "{fixes}");
    let unplugged = error
        .find::<UnplugSourceInput>()
        .map(|unplug| unplug.0.as_str());
    assert_eq!(unplugged, Some("x"), "what an app offers to unplug");
}

/// A wire into an input the reader's parameter does not go into is kept with the function.
#[test]
fn a_value_wired_into_another_input_keeps_the_scene_passable() {
    let mut wave = sine();
    wave.inputs.push(InputSlot::new(code_input(
        "frequency",
        LeafType::single(ValueType::Number),
    )));
    let ReadAs::Function(read) = read_by(&wave, &curve_reader(), &["frequency"]) else {
        panic!("a wire into another input leaves the scene passable");
    };
    assert_eq!(read.arguments, vec![id("x")]);
}

/// The editor's check and the compile agree: wiring a noise into a Disk's radius plugs, lifted.
#[test]
fn plugging_into_an_input_lifts_as_the_placement_does() {
    let noise = SlotType::Leaf(function_of(&[ValueType::Position2D], ValueType::Length));
    let radius = SlotPath::of_slot(id("radius"));
    let plugged = disk().plug_into(&radius, "radius", PlugEnd::new(&noise), None, |_| None);
    let PlugInto::Allowed(offer) = plugged else {
        panic!("refused");
    };
    assert_eq!(offer.application(), Application::Lifted);
}

/// An input its code reads at no point - a vertex shader's - lifts no function: a noise into it is
/// refused, offering to sample it, and a Sine still plugs.
#[test]
fn an_input_read_at_no_point_lifts_no_function() {
    let scale = InputSlot::new(InputSlotContract::read_by_code_at_no_point(
        id("scale"),
        LeafType::single(ValueType::Number),
        Encoding::Number,
    ));
    let vertex_shader = brick(vec![scale], LeafType::single(ValueType::Number));
    let path = SlotPath::of_slot(id("scale"));
    let noise = SlotType::Leaf(function_of(&[ValueType::Position2D], ValueType::Number));
    let plugged = vertex_shader.plug_into(&path, "scale", PlugEnd::new(&noise), None, |_| None);
    let PlugInto::Refused { fixes, .. } = plugged else {
        panic!("a noise plugs into an input read at no point");
    };
    assert_eq!(fixes, vec![QuickFix::SampleImage]);
    let sine = SlotType::Leaf(LeafType::single(ValueType::Number));
    let from_code = PlugEnd {
        carrier: Carrier::Code,
        ..PlugEnd::new(&sine)
    };
    let plugged = vertex_shader.plug_into(&path, "scale", from_code, None, |_| None);
    assert!(matches!(plugged, PlugInto::Allowed(_)));
}

/// A Glowing Brick: its `color` a function of a number, called at numbers its code computes.
fn glowing() -> Interface {
    brick(
        vec![brick_input(
            "color",
            function_of(&[ValueType::Number], ValueType::Color),
            None,
        )],
        LeafType::single(ValueType::Color),
    )
}

fn image() -> LeafType {
    function_of(&[ValueType::Position2D], ValueType::Color)
}

/// An image wired into a function of a number is read at the point the Brick is evaluated at,
/// whatever numbers its code calls it at: lifted, the Brick an image. A function of a number
/// keeps being called as it is.
#[test]
fn an_image_into_a_function_input_is_read_at_the_reader_s_point() {
    assert_eq!(
        application(&glowing(), "color", image()),
        Application::Lifted
    );
    assert_eq!(
        placed_output_of(&glowing(), &[("color", image())]).unwrap(),
        SlotType::Leaf(image())
    );
    let ramp = function_of(&[ValueType::Number], ValueType::Color);
    assert_eq!(application(&glowing(), "color", ramp), Application::Direct);
    let path = SlotPath::of_slot(id("color"));
    let image = SlotType::Leaf(image());
    let plugged = glowing().plug_into(&path, "color", PlugEnd::new(&image), None, |_| None);
    let PlugInto::Allowed(offer) = plugged else {
        panic!("an image does not plug into a function of a number");
    };
    assert_eq!(offer.application(), Application::Lifted);
}

/// A function of anything besides the point is refused: a function input binds no parameter to its
/// own arguments yet.
#[test]
fn a_function_of_the_point_and_a_number_into_a_function_input_is_refused() {
    let of_two = SlotType::Leaf(function_of(
        &[ValueType::Position2D, ValueType::Number],
        ValueType::Color,
    ));
    let path = SlotPath::of_slot(id("color"));
    let plugged = glowing().plug_into(&path, "color", PlugEnd::new(&of_two), None, |_| None);
    assert!(
        matches!(plugged, PlugInto::Refused { .. }),
        "a function of a point and a number plugs into a function of a number"
    );
}

/// An image into a function input read at no point - a vertex shader's - is refused, offering to
/// sample it.
#[test]
fn an_image_into_a_function_input_read_at_no_point_is_refused() {
    let color = InputSlot::new(InputSlotContract::read_by_code_at_no_point(
        id("color"),
        function_of(&[ValueType::Number], ValueType::Color),
        Encoding::Number,
    ));
    let vertex_shader = brick(vec![color], LeafType::single(ValueType::Number));
    let path = SlotPath::of_slot(id("color"));
    let image = SlotType::Leaf(image());
    let plugged = vertex_shader.plug_into(&path, "color", PlugEnd::new(&image), None, |_| None);
    let PlugInto::Refused { fixes, .. } = plugged else {
        panic!("an image plugs into a function input read at no point");
    };
    assert!(fixes.contains(&QuickFix::SampleImage), "{fixes:?}");
}

/// An image lifted into a function input makes what the scene computes an image already, which a
/// wire reads as it is: never passed as a function of its other inputs.
#[test]
fn a_scene_lifting_an_image_into_a_function_input_is_read_as_its_value() {
    let mut glowing = glowing();
    glowing.inputs.push(InputSlot::new(code_input(
        "x",
        LeafType::single(ValueType::Number),
    )));
    let users_wires = UsersWires::new([(id("color"), SlotType::Leaf(image()))]);
    let read = glowing.read_as_function_by(&curve_reader().contract, Dimension::Two, &users_wires);
    assert_eq!(read.unwrap(), ReadAs::Value);
}

/// The editor's check refuses what the placement refuses: a curve of a Number into a Disk's
/// radius, whose point is a position, and a curve into one of two inputs, the other lifting a
/// noise. A curve into a Brick with no point of its own makes the curve's parameter its point.
#[test]
fn plugging_a_function_of_anything_besides_the_reader_s_point_is_refused() {
    // Each curve's values fit what it is wired into: only its parameter refuses it.
    let refused_for_its_point = |plugged: PlugInto| matches!(plugged, PlugInto::Refused { .. });
    let length_curve = SlotType::Leaf(function_of(&[ValueType::Number], ValueType::Length));
    let radius = SlotPath::of_slot(id("radius"));
    let plugged = disk().plug_into(&radius, "radius", PlugEnd::new(&length_curve), None, |_| {
        None
    });
    assert!(refused_for_its_point(plugged));
    let curve = SlotType::Leaf(function_of(&[ValueType::Number], ValueType::Number));
    let mix = brick(
        vec![
            brick_input("a", LeafType::single(ValueType::Number), None),
            brick_input("b", LeafType::single(ValueType::Number), None),
        ],
        LeafType::single(ValueType::Number),
    );
    let noise = SlotType::Leaf(function_of(&[ValueType::Position2D], ValueType::Number));
    let into_a = SlotPath::of_slot(id("a"));
    let plugged = mix.plug_into(&into_a, "a", PlugEnd::new(&curve), None, |slot| {
        (slot.as_str() == "b").then(|| Arriving::encoding_unknown(noise.clone()))
    });
    assert!(refused_for_its_point(plugged));
    let plugged = mix.plug_into(&into_a, "a", PlugEnd::new(&curve), None, |_| None);
    assert!(matches!(plugged, PlugInto::Allowed(_)), "{plugged:?}");
}

/// What plugging `from` into `to` takes, both carried by code, read at the reader's point.
fn plugged_into_code(from: &LeafType, to: &LeafType, read_point: ReadPoint) -> Plug {
    let (from, to) = (SlotType::Leaf(from.clone()), SlotType::Leaf(to.clone()));
    let read_by_code = |slot_type| PlugEnd {
        carrier: Carrier::Code,
        ..PlugEnd::new(slot_type)
    };
    plug(
        read_by_code(&from),
        PlugTo {
            end: read_by_code(&to),
            read_point,
            ..PlugTo::new(&to)
        },
    )
}

/// An input taking a function of a point its code chooses - a raymarcher's 3D shape - reads no
/// function at its reader's point: a 2D shape into it is refused, as is a 2D shape into a
/// function of a point and a number.
#[test]
fn a_function_of_a_point_into_a_function_of_a_point_it_does_not_fit_is_refused() {
    let shape_3d = function_of(&[ValueType::Position3D], ValueType::SignedDistance);
    assert_eq!(
        plugged_into_code(&shape(), &shape_3d, ReadPoint::ItsPoint),
        Plug::Refused(Refusal::Types(vec![]))
    );
    let shape_over_time = function_of(
        &[ValueType::Position2D, ValueType::Number],
        ValueType::SignedDistance,
    );
    assert_eq!(
        plugged_into_code(&shape(), &shape_over_time, ReadPoint::ItsPoint),
        Plug::Refused(Refusal::Types(vec![]))
    );
}

/// A function of no point that does not fit a function input is refused for its types, never
/// for a point it does not take.
#[test]
fn a_function_of_no_point_into_a_function_it_does_not_fit_is_refused_for_its_types() {
    let palette = function_of(&[ValueType::Number], ValueType::Color);
    for wired in [
        function_of(&[ValueType::Integer], ValueType::Color),
        function_of(&[ValueType::Number, ValueType::Number], ValueType::Color),
    ] {
        assert_eq!(
            plugged_into_code(&wired, &palette, ReadPoint::ItsPoint),
            Plug::Refused(Refusal::Types(vec![]))
        );
    }
}

/// A function of a point and a number into a function input read at no point is refused as read
/// at no point, never for its number.
#[test]
fn a_function_of_a_point_and_a_number_into_an_input_read_at_no_point_is_refused_as_such() {
    let palette = function_of(&[ValueType::Number], ValueType::Color);
    let of_two = function_of(
        &[ValueType::Position2D, ValueType::Number],
        ValueType::Color,
    );
    assert!(matches!(
        plugged_into_code(&of_two, &palette, ReadPoint::NoPoint),
        Plug::Refused(Refusal::ReadAtNoPoint(_))
    ));
}

/// A colour modifier: its subject a single value of `subject` of no alpha, its palette `tint` a
/// colour playing no role, a colour out.
fn colour_modifier(subject: ValueType) -> Interface {
    Interface {
        inputs: vec![
            brick_input(
                "subject",
                LeafType::single(subject),
                Some(ArchetypePart::ModifierInput),
            ),
            brick_input("tint", LeafType::single(ValueType::Color), None),
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
            id("main"),
            LeafType::single(ValueType::Color),
            Encoding::linear_color(AlphaEncoding::Opaque),
        ))],
    }
}

fn colour_image(with_alpha: bool) -> LeafType {
    function_of(&[ValueType::Position2D], ValueType::Color).with_alpha_if(with_alpha)
}

/// A Number -> Color (a Color Ramp's `t`) and a Color -> Color (an Invert) given an image with
/// alpha in their subject give a colour with alpha, premultiplied, the subject reading it straight
/// as a wire into it would by default; given an opaque image, an opaque colour.
#[test]
fn a_colour_modifier_forwards_the_alpha_of_its_subject() {
    for (subject, step) in [
        (
            ValueType::Number,
            ValueTypeStep::between(&ValueType::Color, &Form::Value, &ValueType::Number),
        ),
        (ValueType::Color, None),
    ] {
        let modifier = colour_modifier(subject);
        let placed = |with_alpha| {
            modifier
                .placement(None, |input| {
                    (input.as_str() == "subject").then(|| {
                        Arriving::encoding_unknown(SlotType::Leaf(colour_image(with_alpha)))
                    })
                })
                .unwrap()
        };
        let forwarding = placed(true);
        assert_eq!(
            forwarding.output_types,
            vec![SlotType::Leaf(colour_image(true))],
            "{subject:?}"
        );
        let forwarded = forwarding.bound_types.alpha_forwarding().unwrap();
        assert_eq!(forwarded.subject, id("subject"));
        assert_eq!(
            forwarded.straight_read_conversion.value_type_step, step,
            "{subject:?}"
        );
        let output = &modifier.outputs[0].contract;
        assert_eq!(
            (modifier.arriving_encoding(output, &forwarding.bound_types))
                .unwrap()
                .and_then(|encoding| encoding.alpha()),
            Some(AlphaEncoding::Premultiplied),
            "{subject:?}"
        );
        let opaque = placed(false);
        assert_eq!(
            opaque.output_types,
            vec![SlotType::Leaf(colour_image(false))],
            "{subject:?}"
        );
        assert!(opaque.bound_types.alpha_forwarding().is_none());
    }
}

/// A colour input playing no role - a palette - never forwards: its alpha never rides onto what
/// the scene computes.
#[test]
fn a_colour_input_without_the_subject_s_role_forwards_nothing() {
    let placed = placed_output_of(
        &colour_modifier(ValueType::Color),
        &[("tint", colour_image(true))],
    );
    assert_eq!(placed.unwrap(), SlotType::Leaf(colour_image(false)));
}

/// A Brick sampling a function wired into its subject handles alpha itself: it forwards nothing.
#[test]
fn a_subject_taking_a_function_forwards_nothing() {
    let fractalize = Interface {
        inputs: vec![brick_input(
            "image",
            colour_image(false),
            Some(ArchetypePart::ModifierInput),
        )],
        outputs: colour_modifier(ValueType::Color).outputs,
    };
    let placement = fractalize
        .placement(None, |input| {
            (input.as_str() == "image")
                .then(|| Arriving::encoding_unknown(SlotType::Leaf(colour_image(true))))
        })
        .unwrap();
    assert!(placement.bound_types.alpha_forwarding().is_none());
    assert!(!fractalize.forwards_alpha_through(&id("image"), Dimension::Two));
}

/// The subject reads what the wire into it chose: a number read from the colour as its average,
/// not its lightness, the default.
#[test]
fn a_forwarding_subject_reads_what_its_wire_chose() {
    let average = ReadOut::ColorAsNumber(ColorToNumber::Average);
    let placement = colour_modifier(ValueType::Number)
        .placement(None, |input| {
            (input.as_str() == "subject").then(|| Arriving {
                conversion: Some(Conversion {
                    read_out: Some(average),
                    ..Conversion::default()
                }),
                ..Arriving::encoding_unknown(SlotType::Leaf(colour_image(true)))
            })
        })
        .unwrap();
    let forwarding = placement.bound_types.alpha_forwarding().unwrap();
    assert_eq!(
        (forwarding.straight_read_conversion.value_type_step)
            .and_then(|step| step.route())
            .map(|route| route.read_out),
        Some(average)
    );
}

/// Of a modifier computing a colour and a number, only the colour carries its subject's alpha:
/// the number has none to carry.
#[test]
fn only_a_colour_output_carries_the_forwarded_alpha() {
    let mut modifier = colour_modifier(ValueType::Color);
    modifier
        .outputs
        .push(OutputSlot::new(OutputSlotContract::computed_by_code(
            id("opacity"),
            LeafType::single(ValueType::Number),
            Encoding::Number,
        )));
    let placement = modifier
        .placement(None, |input| {
            (input.as_str() == "subject")
                .then(|| Arriving::encoding_unknown(SlotType::Leaf(colour_image(true))))
        })
        .unwrap();
    let number_image = function_of(&[ValueType::Position2D], ValueType::Number);
    assert_eq!(
        placement.output_types,
        vec![
            SlotType::Leaf(colour_image(true)),
            SlotType::Leaf(number_image)
        ]
    );
    let opacity = &modifier.outputs[1].contract;
    assert_eq!(
        (modifier.arriving_encoding(opacity, &placement.bound_types)).unwrap(),
        Some(CodeEncoding::Fixed(Encoding::Number))
    );
}

/// A subject read in a space chosen at runtime forwards nothing yet: its alpha is removed as its
/// reader declares.
#[test]
fn a_subject_read_in_a_space_chosen_at_runtime_forwards_nothing() {
    let opaque = AlphaEncoding::Opaque;
    let subject = InputSlotContract::of_leaves(
        id("subject"),
        ByDimension::Same(LeafInput {
            code_encoding: Some(CodeEncoding::ColorSpaceAtRuntime { alpha: opaque }),
            ..LeafInput::new(
                LeafType::single(ValueType::Color),
                AcceptedEncodings::Color(ColorAccepts::in_space_of(id("space"), opaque)),
            )
        }),
    )
    .with_role(Role::Archetype(ArchetypePart::ModifierInput));
    let modifier = Interface {
        inputs: vec![InputSlot::new(subject)],
        outputs: colour_modifier(ValueType::Color).outputs,
    };
    assert!(!modifier.forwards_alpha_through(&id("subject"), Dimension::Two));
}

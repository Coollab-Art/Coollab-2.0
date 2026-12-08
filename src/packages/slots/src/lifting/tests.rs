use super::*;
use crate::{
    AcceptedEncodings, ArchetypePart, Arriving, Encoding, InputSlot, OutputSlot,
    OutputSlotContract, PlugInto, SlotPath, UnplugSourceInput, ValueType, refusal_error,
};

fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

fn function_of(parameters: &[ValueType], value_type: ValueType) -> LeafType {
    let parameters = (parameters.iter().enumerate())
        .map(|(index, value_type)| Parameter {
            id: format!("x{index}").into(),
            value_type: *value_type,
        })
        .collect();
    LeafType::of(
        value_type,
        Form::Function {
            parameters: Parameters::new(parameters).unwrap(),
        },
    )
}

fn shape() -> LeafType {
    function_of(&[ValueType::Position2D], ValueType::SignedDistance)
}

/// An input of a Brick, its code calling what is wired into it, playing `part` if any.
fn code_input(name: &str, slot_type: LeafType, part: Option<ArchetypePart>) -> InputSlot {
    let mut contract = InputSlotContract::new(
        id(name),
        slot_type,
        AcceptedEncodings::only(Encoding::Number),
    )
    .carried_as_code()
    .unwrap();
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
        vec![code_input(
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
            code_input(
                "point",
                LeafType::single(ValueType::Position2D),
                Some(ArchetypePart::ModifierInput),
            ),
            code_input("angle", LeafType::single(ValueType::Number), None),
        ],
        LeafType::single(ValueType::Position2D),
    )
}

/// A Sine: its x a role input, a number out.
fn sine() -> Interface {
    brick(
        vec![code_input(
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
    Ok(placement.output_types[0].clone().unwrap())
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
        Application::Direct,
        "a colour is no length: refused, its Sample fix offered"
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
        vec![code_input(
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
        vec![code_input(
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

#[test]
fn lifted_parameters_of_different_value_types_are_refused() {
    let curve = function_of(&[ValueType::Number], ValueType::Length);
    let error = placed_output_of(&disk(), &[("radius", curve)])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Position 2D") && error.contains("Number"),
        "{error}"
    );
}

fn passed(interface: &Interface, wired: &[&str]) -> Option<PassedAsFunction> {
    interface.passed_as_function("Sine", Dimension::Two, |input| {
        wired
            .contains(&input.as_str())
            .then(|| SlotType::single(ValueType::Number))
    })
}

/// What a wire from Sine reads in a reader of a `Number -> Number`, in place of its value.
fn read_by_a_curve(passed: &PassedAsFunction) -> std::result::Result<Option<&SlotType>, Refusal> {
    let reader = code_input(
        "curve",
        function_of(&[ValueType::Number], ValueType::Number),
        None,
    );
    passed.function_read_by(&reader.contract)
}

#[test]
fn a_brick_whose_role_inputs_are_unplugged_is_passed_as_a_function() {
    let passed = passed(&sine(), &[]).unwrap();
    let read = read_by_a_curve(&passed).unwrap();
    let curve = SlotType::Leaf(function_of(&[ValueType::Number], ValueType::Number));
    assert!(
        read.is_some_and(|read| read.connects_as_is(&curve)),
        "{read:?}"
    );
}

/// A reader of a function it does not fit reads its value: an Outline outlining its default
/// Disk into a reader of a shape.
#[test]
fn a_reader_of_another_function_reads_the_value_of_a_brick() {
    let passed = passed(&sine(), &[]).unwrap();
    let reader = code_input("shape", shape(), None);
    assert_eq!(passed.function_read_by(&reader.contract), Ok(None));
}

#[test]
fn a_value_wired_into_a_role_input_of_a_brick_passed_as_a_function_is_refused() {
    let passed = passed(&sine(), &["x"]).unwrap();
    let refusal = read_by_a_curve(&passed).unwrap_err();
    let number = SlotType::single(ValueType::Number);
    let error = refusal_error(&number, &number, "curve", &refusal);
    let fixes = error.fixes().join(" ");
    assert!(fixes.contains("unplug `x` to pass Sine itself"), "{fixes}");
    let unplugged = error
        .find::<UnplugSourceInput>()
        .map(|unplug| unplug.0.as_str());
    assert_eq!(unplugged, Some("x"), "what an app offers to unplug");
}

/// Its function would take a function, which WGSL cannot pass.
#[test]
fn a_brick_with_a_function_role_input_is_refused_where_a_function_is_read() {
    let sampled = brick(
        vec![code_input(
            "shape",
            shape(),
            Some(ArchetypePart::ModifierInput),
        )],
        LeafType::single(ValueType::SignedDistance),
    );
    let passed = passed(&sampled, &[]).unwrap();
    assert!(matches!(
        read_by_a_curve(&passed),
        Err(Refusal::NotPassable {
            reason: NotPassable::FunctionInput(_),
            ..
        })
    ));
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

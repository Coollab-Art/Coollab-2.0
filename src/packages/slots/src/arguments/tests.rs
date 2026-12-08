use super::*;
use crate::{
    AcceptedEncodings, ArchetypePart, Encoding, InputSlot, InputSlotContract, LeafType, OutputSlot,
    OutputSlotContract, ProducedEncoding, Role, UsersWires, ValueType,
};

fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

fn input(name: &str, value_type: ValueType) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        id(name),
        LeafType::single(value_type),
        AcceptedEncodings::only(Encoding::Number),
    ))
}

fn output(name: &str, leaf: LeafType) -> OutputSlot {
    OutputSlot::new(OutputSlotContract::new(
        id(name),
        leaf,
        ProducedEncoding::AtRuntime,
    ))
}

/// Takes `inputs`, numbers, and gives one Bool.
fn predicate(inputs: &[&str]) -> Interface {
    Interface {
        inputs: inputs
            .iter()
            .map(|name| input(name, ValueType::Number))
            .collect(),
        outputs: vec![output("passes", LeafType::single(ValueType::Bool))],
    }
}

/// Unroled parameters of different types are each found by type, whatever the order the
/// candidate declares its inputs in.
#[test]
fn unroled_inputs_declared_in_another_order_fit_by_type() {
    let of_a_number_and_a_text = Signature {
        inputs: vec![
            input("position", ValueType::Number).contract,
            input("label", ValueType::Text).contract,
        ],
        outputs: vec![output("distance", LeafType::single(ValueType::Number)).contract],
    };
    let mut reversed = predicate(&[]);
    reversed.inputs = vec![
        input("name", ValueType::Text),
        input("point", ValueType::Number),
    ];
    assert_eq!(
        wired_inputs(&of_a_number_and_a_text, &reversed),
        [id("point"), id("name")]
    );
}

/// Several inputs of one type are paired in order with the parameters of that type.
#[test]
fn unroled_inputs_of_one_type_are_paired_in_order() {
    let two_numbers = Signature {
        inputs: vec![
            input("x", ValueType::Number).contract,
            input("y", ValueType::Number).contract,
        ],
        outputs: vec![output("sum", LeafType::single(ValueType::Number)).contract],
    };
    let mut candidate = predicate(&["a", "b"]);
    candidate.inputs[0].contract.id = id("first");
    candidate.inputs[1].contract.id = id("second");
    candidate.outputs = vec![output("sum", LeafType::single(ValueType::Number))];
    let wired = wired_inputs(&two_numbers, &candidate);
    assert_eq!(wired, [id("first"), id("second")]);
}

fn wired_inputs(signature: &Signature, candidate: &Interface) -> Vec<SlotId> {
    let wired = signature.arguments_in(candidate).unwrap();
    wired
        .into_iter()
        .map(|input| input.contract.id.clone())
        .collect()
}

fn playing(slot: InputSlotContract, part: ArchetypePart) -> InputSlotContract {
    slot.with_role(Role::Archetype(part))
}

/// An input its code reads one value of `value_type` of.
fn code_input(name: &str, value_type: ValueType) -> InputSlotContract {
    let encoding = Encoding::of_cpu_value(value_type).unwrap();
    InputSlotContract::read_by_code(id(name), LeafType::single(value_type), encoding)
}

/// Mix Colors: `a` to `b` as `t` goes from 0 to 1, a transition of colours.
fn mix_colors() -> Interface {
    let color = |name: &str, part| playing(code_input(name, ValueType::Color), part);
    let output = OutputSlotContract::computed_by_code(
        id("main"),
        LeafType::single(ValueType::Color),
        Encoding::SRGB_STRAIGHT_IN_RANGE,
    )
    .with_role(Role::Archetype(ArchetypePart::TransitionOutput));
    Interface {
        inputs: vec![
            InputSlot::new(color("a", ArchetypePart::TransitionFrom)),
            InputSlot::new(color("b", ArchetypePart::TransitionTo)),
            InputSlot::new(playing(
                code_input("t", ValueType::Percentage),
                ArchetypePart::TransitionProgress,
            )),
        ],
        outputs: vec![OutputSlot::new(output)],
    }
}

/// `(<parameter>) -> Color`, its parameter and output unroled.
fn colour_of(parameter: InputSlotContract) -> Signature {
    Signature {
        inputs: vec![parameter],
        outputs: vec![output("colour", LeafType::single(ValueType::Color)).contract],
    }
}

/// A Number goes into Mix Colors' `t`, a Percentage it converts into, before its `a`, which would
/// read it as a grey: Mix Colors passed as a gradient from `a` to `b`. Whatever the parameter's
/// name: never matched by one.
#[test]
fn a_conversion_ranks_before_a_subtype_changing_the_meaning() {
    let mix = mix_colors();
    for name in ["t", "a", "position"] {
        let gradient = colour_of(input(name, ValueType::Number).contract);
        let arguments = gradient.arguments_in(&mix).unwrap();
        assert_eq!(
            arguments[0].contract.id,
            id("t"),
            "a parameter named '{name}'"
        );
    }
}

/// An input of the parameter's ValueType ranks before the main input taking it as a subtype.
#[test]
fn the_same_type_ranks_before_a_subtype_even_the_main_input_s() {
    let mut sine = sine();
    sine.inputs
        .push(InputSlot::new(code_input("count", ValueType::Integer)));
    let of_an_integer = Signature {
        inputs: vec![input("n", ValueType::Integer).contract],
        outputs: vec![output("height", LeafType::single(ValueType::Number)).contract],
    };
    let arguments = of_an_integer.arguments_in(&sine).unwrap();
    assert_eq!(arguments[0].contract.id, id("count"));
}

/// A Sine, its `x` the input of the modifier it is, declared after its `frequency`.
fn sine() -> Interface {
    let number = |name: &str| InputSlot::new(code_input(name, ValueType::Number));
    let x = playing(
        code_input("x", ValueType::Number),
        ArchetypePart::ModifierInput,
    );
    let wave = OutputSlotContract::computed_by_code(
        id("main"),
        LeafType::single(ValueType::Number),
        Encoding::Number,
    )
    .with_role(Role::Archetype(ArchetypePart::ModifierOutput));
    Interface {
        inputs: vec![number("frequency"), InputSlot::new(x), number("amplitude")],
        outputs: vec![OutputSlot::new(wave)],
    }
}

/// An unnamed parameter goes into the scene's main input before its first positional one.
#[test]
fn a_parameter_goes_into_the_main_input_before_the_positional_ones() {
    let curve = Signature {
        inputs: vec![input("position", ValueType::Number).contract],
        outputs: vec![output("height", LeafType::single(ValueType::Number)).contract],
    };
    let sine = sine();
    let arguments = curve.arguments_in(&sine).unwrap();
    assert_eq!(arguments[0].contract.id, id("x"));
}

/// A percentage goes into a Number input, which reads it as is, though it is no subtype of one:
/// a gradient's `t` takes a particle's age.
#[test]
fn a_percentage_parameter_goes_into_a_number_input() {
    let over_life = Signature {
        inputs: vec![input("age", ValueType::Percentage).contract],
        outputs: vec![output("height", LeafType::single(ValueType::Number)).contract],
    };
    let sine = sine();
    let arguments = over_life.arguments_in(&sine).unwrap();
    assert_eq!(arguments[0].contract.id, id("x"));
}

/// A parameter playing a role is taken by the input playing it, whatever its name, wherever it is
/// declared, and over an input of a better rank.
#[test]
fn a_parameter_playing_a_role_is_taken_by_the_input_playing_it() {
    let progress = playing(
        input("progress", ValueType::Number).contract,
        ArchetypePart::TransitionProgress,
    );
    let mut mix = mix_colors();
    mix.inputs
        .insert(0, InputSlot::new(code_input("amount", ValueType::Number)));
    let arguments = colour_of(progress).arguments_in(&mix).unwrap();
    assert_eq!(arguments[0].contract.id, id("t"));
}

/// The user's wire into an input taking an argument blocks passing the scene; a pick or a
/// default there does not, which the user's wires leave out.
#[test]
fn a_user_wire_into_an_argument_blocks_passing_a_pick_does_not() {
    let gradient = colour_of(input("t", ValueType::Percentage).contract);
    let wired = |input: &str| UsersWires::new([(id(input), SlotType::single(ValueType::Number))]);
    let mix = mix_colors();
    assert!(matches!(
        mix.arguments_for(&gradient, &wired("t")),
        Err(Blocked::Wired { .. })
    ));
    // A wire into `a`, which takes no argument, is captured with the scene.
    let arguments = (mix.arguments_for(&gradient, &wired("a")))
        .expect("a wire into another input leaves the scene passable");
    assert_eq!(arguments[0].contract.id, id("t"));
}

/// An input its scene reads as data, computed once before any point is, cannot take an argument.
#[test]
fn an_input_read_as_data_cannot_be_an_argument() {
    let mut sine = sine();
    sine.inputs[1] = InputSlot::new(playing(
        input("x", ValueType::Number).contract,
        ArchetypePart::ModifierInput,
    ));
    let curve = Signature {
        inputs: vec![input("position", ValueType::Number).contract],
        outputs: vec![output("height", LeafType::single(ValueType::Number)).contract],
    };
    assert!(matches!(
        sine.arguments_for(&curve, &UsersWires::default()),
        Err(Blocked::NotAnArgument {
            why: NotAnArgument::ReadAsData { by: None },
            ..
        })
    ));
}

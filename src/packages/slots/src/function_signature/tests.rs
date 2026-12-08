use super::*;
use crate::{
    AcceptedEncodings, ArchetypePart, BundleContract, Dimension, Encoding, Generic, GenericBound,
    GenericName, InputSlot, InputSlotContract, LeafType, OutputSlot, OutputSlotContract,
    ProducedEncoding, Role, Table, UsersWires, ValueType,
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

/// A Filter's predicate: one Bool from a row of `table`.
fn on_rows() -> FunctionSignature {
    on_rows_giving(ValueType::Bool)
}

fn on_rows_giving(value_type: ValueType) -> FunctionSignature {
    FunctionSignature::OnRowsOf {
        table: id("table"),
        returns: vec![output("passes", LeafType::single(value_type)).contract],
    }
}

/// `table` bound to a Table of the numbers `size` and `weight`.
fn bound_to_sizes_and_weights() -> BoundTypes {
    let column = |name: &str| Member {
        id: id(name),
        slot_type: SlotType::column_of(ValueType::Number),
        role: None,
    };
    let table =
        SlotType::bundle(Table::new(vec![column("size"), column("weight")], vec![]).unwrap());
    filter()
        .bind(None, |_| Some(Arriving::encoding_unknown(table.clone())))
        .unwrap()
}

/// A Filter: any Table, its predicate on each row.
fn filter() -> Interface {
    let any_table =
        InputSlotContract::bundle(id("table"), BundleContract::new(Vec::new(), true).unwrap())
            .generic();
    let kept = OutputSlotContract::same_as(id("kept"), &any_table);
    Interface {
        inputs: vec![
            InputSlot::new(any_table),
            InputSlot::new(InputSlotContract::function(id("predicate"), on_rows())),
        ],
        outputs: vec![OutputSlot::new(kept)],
    }
}

fn fit(signature: &FunctionSignature, candidate: &Interface, bound: &BoundTypes) -> Result<usize> {
    signature.fit(candidate, bound).map(|(output, _)| output)
}

#[test]
fn a_function_reading_some_members_of_the_row_fits() {
    let bound_types = bound_to_sizes_and_weights();
    fit(&on_rows(), &predicate(&["weight"]), &bound_types).unwrap();
    fit(&on_rows(), &predicate(&["size", "weight"]), &bound_types).unwrap();
}

/// The row's members follow what is wired into the Table input: a function reading a member
/// it lacks does not fit.
#[test]
fn a_function_reading_a_member_the_row_lacks_does_not_fit() {
    let bound_types = bound_to_sizes_and_weights();
    let missing = fit(&on_rows(), &predicate(&["size", "colour"]), &bound_types);
    assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::User);
    // A member of the right name but of another type does not either.
    let mut text = predicate(&[]);
    text.inputs.push(input("size", ValueType::Text));
    assert!(fit(&on_rows(), &text, &bound_types).is_err());
}

/// A function giving a Bool fits where a number is asked, as one giving a number does.
#[test]
fn a_function_giving_a_subtype_fits() {
    let bound_types = bound_to_sizes_and_weights();
    let gives_a_number = on_rows_giving(ValueType::Number);
    let mut number = predicate(&["size"]);
    number.outputs = vec![output("doubled", LeafType::single(ValueType::Number))];
    fit(&gives_a_number, &number, &bound_types).unwrap();
    fit(&gives_a_number, &predicate(&["size"]), &bound_types).unwrap();
}

#[test]
fn a_function_giving_another_type_does_not_fit() {
    let bound_types = bound_to_sizes_and_weights();
    let mut number = predicate(&["size"]);
    number.outputs = vec![output("passes", LeafType::single(ValueType::Number))];
    assert!(fit(&on_rows(), &number, &bound_types).is_err());
    let mut two = predicate(&["size"]);
    two.outputs
        .push(output("also", LeafType::single(ValueType::Bool)));
    assert!(fit(&on_rows(), &two, &bound_types).is_err());
}

/// A Brick computes its outputs by code alone, which nothing runs once per row yet: refused as
/// unsupported, with its reason, whatever it reads and gives.
#[test]
fn a_row_predicate_of_code_alone_is_refused_with_its_reason() {
    let mut brick = predicate(&["size"]);
    let output = &mut brick.outputs[0].contract;
    let leaf = output.leaf_in(Dimension::Two).unwrap().slot_type.clone();
    *output = OutputSlotContract::computed_by_code(output.id.clone(), leaf, Encoding::Bool);
    let refused = fit(&on_rows(), &brick, &bound_to_sizes_and_weights()).unwrap_err();
    assert_eq!(refused.kind(), utils::ErrorKind::Unsupported);
    assert!(!refused.fixes().is_empty());
}

/// Before a Table is wired, its row is unknown: any function reading single values fits, one
/// taking a whole image does not.
#[test]
fn an_unbound_row_takes_any_single_value() {
    let unbound = BoundTypes::default();
    fit(&on_rows(), &predicate(&["anything"]), &unbound).unwrap();
    let mut image = predicate(&[]);
    image.inputs.push(InputSlot::new(InputSlotContract::new(
        id("image"),
        LeafType::RADIANCE_IMAGE,
        AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
    )));
    assert!(fit(&on_rows(), &image, &unbound).is_err());
}

fn playing(slot: InputSlotContract, part: ArchetypePart) -> InputSlotContract {
    slot.with_role(Role::Archetype(part))
}

fn color_input(name: &str, leaf: LeafType) -> InputSlotContract {
    InputSlotContract::new(
        id(name),
        leaf,
        AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
    )
}

fn transition_output(leaf: LeafType) -> OutputSlotContract {
    OutputSlotContract::new(id("image"), leaf, ProducedEncoding::AtRuntime)
        .with_role(Role::Archetype(ArchetypePart::TransitionOutput))
}

/// `(from, to, progress) -> image`, each of `leaf` but the progress.
fn transition_of(leaf: LeafType) -> Signature {
    Signature {
        inputs: vec![
            playing(
                color_input("from", leaf.clone()),
                ArchetypePart::TransitionFrom,
            ),
            playing(color_input("to", leaf.clone()), ArchetypePart::TransitionTo),
            playing(
                input("progress", ValueType::Number).contract,
                ArchetypePart::TransitionProgress,
            ),
        ],
        outputs: vec![transition_output(leaf)],
    }
}

fn as_interface(signature: Signature) -> Interface {
    Interface {
        inputs: signature.inputs.into_iter().map(InputSlot::new).collect(),
        outputs: signature.outputs.into_iter().map(OutputSlot::new).collect(),
    }
}

fn image_transition() -> FunctionSignature {
    FunctionSignature::Of(transition_of(LeafType::COLOR_IMAGE))
}

#[test]
fn a_transition_fits_only_a_transition() {
    let unbound = BoundTypes::default();
    let transition = as_interface(transition_of(LeafType::COLOR_IMAGE));
    fit(&image_transition(), &transition, &unbound).unwrap();
    let modifier = Interface {
        inputs: vec![InputSlot::new(playing(
            color_input("from", LeafType::COLOR_IMAGE),
            ArchetypePart::ModifierInput,
        ))],
        outputs: vec![OutputSlot::new(
            OutputSlotContract::new(
                id("image"),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::AtRuntime,
            )
            .with_role(Role::Archetype(ArchetypePart::ModifierOutput)),
        )],
    };
    assert!(fit(&image_transition(), &modifier, &unbound).is_err());
}

/// A Brick blending two colours fits a transition between two images: wired the images, it is
/// lifted over their position, as a wire lifts it, and gives an image.
#[test]
fn a_colour_transition_brick_fits_an_image_transition_by_lifting() {
    let color = LeafType::single(ValueType::Color).with_alpha();
    let mut brick = transition_of(color.clone());
    for input in &mut brick.inputs {
        for leaf in input.leaves_mut() {
            let AcceptedEncodings::List(encodings) = &leaf.encodings else {
                panic!("a colour input of the transition lists its encodings");
            };
            leaf.code_encoding = Some(encodings[0].into());
        }
    }
    brick.outputs = vec![
        OutputSlotContract::computed_by_code(id("image"), color, Encoding::SRGB_STRAIGHT_IN_RANGE)
            .with_role(Role::Archetype(ArchetypePart::TransitionOutput)),
    ];
    let (_, bound) = image_transition()
        .fit(&as_interface(brick), &BoundTypes::default())
        .unwrap();
    assert!(bound.type_of(&id("from")).is_some_and(SlotType::is_image));
}

/// A generic candidate is bound by the signature's parameters, as by a wire: a Mix of any `T`
/// called with two 2D vectors mixes 2D vectors.
#[test]
fn a_generic_candidate_binds_to_the_signature_s_types() {
    let t = GenericName::new("T").unwrap();
    let of_t = |name: &str| {
        input(name, ValueType::Number)
            .contract
            .generic_over(Generic::new(t.clone(), GenericBound::Interpolable))
    };
    let mixed = OutputSlotContract::new(
        id("mixed"),
        LeafType::single(ValueType::Number),
        ProducedEncoding::AtRuntime,
    )
    .generic_over(Generic::new(t.clone(), GenericBound::Interpolable));
    let mix = Interface {
        inputs: vec![
            InputSlot::new(of_t("from")),
            InputSlot::new(of_t("to")),
            input("progress", ValueType::Number),
        ],
        outputs: vec![OutputSlot::new(mixed)],
    };
    let vector = LeafType::single(ValueType::Vector2);
    let mut vectors = transition_of(vector.clone());
    for parameter in &mut vectors.inputs {
        parameter.role = None;
    }
    vectors.outputs = vec![OutputSlotContract::new(
        id("mixed"),
        vector,
        ProducedEncoding::AtRuntime,
    )];
    let (_, bound) = FunctionSignature::Of(vectors)
        .fit(&mix, &BoundTypes::default())
        .unwrap();
    assert_eq!(bound.parameter(&t), Some(ValueType::Vector2));
}

#[test]
fn a_function_input_is_called_on_the_rows_of_a_generic_input() {
    filter().verify().unwrap();
    let mut not_generic = filter();
    not_generic.inputs[1] = InputSlot::new(InputSlotContract::function(
        id("predicate"),
        FunctionSignature::OnRowsOf {
            table: id("kept"),
            returns: Vec::new(),
        },
    ));
    assert!(not_generic.verify().is_err());
}

/// `(position) -> Number`, its parameter and its output unroled.
fn distance_field() -> FunctionSignature {
    FunctionSignature::Of(Signature {
        inputs: vec![input("position", ValueType::Number).contract],
        outputs: vec![output("distance", LeafType::single(ValueType::Number)).contract],
    })
}

/// A parameter no input plays the role of or is named after is the candidate's input of its
/// type: a shape taking its `point` fits a function of a `position`.
#[test]
fn an_unroled_parameter_is_found_by_type_not_by_id() {
    let mut shape = predicate(&["point"]);
    shape.outputs = vec![output("sdf", LeafType::single(ValueType::Number))];
    fit(&distance_field(), &shape, &BoundTypes::default()).unwrap();
    let mut takes_nothing = predicate(&[]);
    takes_nothing.outputs = shape.outputs.clone();
    assert!(fit(&distance_field(), &takes_nothing, &BoundTypes::default()).is_err());
}

/// A roled output is skipped by the positional count: the first unroled output is
/// the one returned, its index in all the outputs given.
#[test]
fn roled_outputs_do_not_count_among_the_positions() {
    let mut shape = predicate(&[]);
    shape.inputs.push(InputSlot::new(playing(
        color_input("image", LeafType::COLOR_IMAGE),
        ArchetypePart::ModifierInput,
    )));
    shape.inputs.push(input("point", ValueType::Number));
    shape.outputs = vec![
        OutputSlot::new(transition_output(LeafType::COLOR_IMAGE)),
        output("sdf", LeafType::single(ValueType::Number)),
    ];
    assert_eq!(
        fit(&distance_field(), &shape, &BoundTypes::default()).unwrap(),
        1
    );
}

/// `(position, label) -> Number`, its parameters and its output unroled.
fn of_a_number_and_a_text() -> FunctionSignature {
    FunctionSignature::Of(Signature {
        inputs: vec![
            input("position", ValueType::Number).contract,
            input("label", ValueType::Text).contract,
        ],
        outputs: vec![output("distance", LeafType::single(ValueType::Number)).contract],
    })
}

/// Unroled parameters of different types are each found by type, whatever the order the
/// candidate declares its inputs in.
#[test]
fn unroled_inputs_declared_in_another_order_fit_by_type() {
    let mut reversed = predicate(&[]);
    reversed.inputs = vec![
        input("name", ValueType::Text),
        input("point", ValueType::Number),
    ];
    reversed.outputs = vec![output("sdf", LeafType::single(ValueType::Number))];
    fit(&of_a_number_and_a_text(), &reversed, &BoundTypes::default()).unwrap();
    assert_eq!(
        wired_inputs(&of_a_number_and_a_text(), &reversed),
        [id("point"), id("name")]
    );
}

/// Several inputs of one type are paired in order with the parameters of that type.
#[test]
fn unroled_inputs_of_one_type_are_paired_in_order() {
    let two_numbers = FunctionSignature::Of(Signature {
        inputs: vec![
            input("x", ValueType::Number).contract,
            input("y", ValueType::Number).contract,
        ],
        outputs: vec![output("sum", LeafType::single(ValueType::Number)).contract],
    });
    let mut candidate = predicate(&["a", "b"]);
    candidate.inputs[0].contract.id = id("first");
    candidate.inputs[1].contract.id = id("second");
    candidate.outputs = vec![output("sum", LeafType::single(ValueType::Number))];
    let wired = wired_inputs(&two_numbers, &candidate);
    assert_eq!(wired, [id("first"), id("second")]);
}

fn wired_inputs(signature: &FunctionSignature, candidate: &Interface) -> Vec<SlotId> {
    let FunctionSignature::Of(signature) = signature else {
        panic!("a signature of named parameters");
    };
    let wired = signature.arguments_in(candidate).unwrap();
    wired
        .into_iter()
        .map(|input| input.contract.id.clone())
        .collect()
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

/// A row predicate's inputs are matched to the row's columns by name, by the rule a function
/// input's parameters are, whatever order either is in.
#[test]
fn a_row_predicate_s_inputs_are_matched_to_columns_by_name() {
    let bound_types = bound_to_sizes_and_weights();
    fit(&on_rows(), &predicate(&["weight", "size"]), &bound_types).unwrap();
    // Matched by name alone: an input of a column's type but of no column's name reads none.
    assert!(fit(&on_rows(), &predicate(&["height"]), &bound_types).is_err());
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

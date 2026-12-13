use super::*;
use crate::{Control, ControlKind, DeviceName, MappableValue, Mapping, RelativeEncoding, SetBy};
use slots::{EditingSpec, SoftRange, Step};
use wmidi::U7;

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn numbers(min: f64, max: f64, takeover: Takeover) -> Action {
    Action::Continuous {
        range: MappedRange::Numbers {
            range: ValueRange::new(min, max),
            step: None,
            scale: RangeScale::Linear,
        },
        takeover,
    }
}

const ABSOLUTE: Reading = Reading {
    mode: ReadingMode::Absolute,
    set_by: SetBy::Detected { settled: true },
};

fn relative(encoding: RelativeEncoding) -> Reading {
    Reading {
        mode: ReadingMode::Relative(encoding),
        set_by: SetBy::Chosen,
    }
}

/// `range` on `scale`, picked up.
fn numbers_on(range: ValueRange, scale: RangeScale, step: Option<Step>) -> Action {
    Action::Continuous {
        range: MappedRange::Numbers { range, step, scale },
        takeover: Takeover::Pickup,
    }
}

fn options() -> Vec<EnumOption> {
    ["a", "b", "c"]
        .iter()
        .enumerate()
        .map(|(index, label)| EnumOption {
            as_int: index as i64,
            as_string: label.to_string(),
            shown_as: None,
        })
        .collect()
}

fn selected(index: usize) -> Value {
    Value::Enum(EnumValue::from_index(index, &options()).unwrap())
}

/// Runs `motions` one after the other, each seeing the value the previous
/// one set, as the host applies each before the next: what each set.
fn run(action: &Action, start: Value, motions: &[Motion]) -> Vec<Option<Value>> {
    evaluate_in_turn(ABSOLUTE, action, start, motions)
}

/// What each of `motions` sets, read as `reading` says, in turn as [`run`] does.
fn evaluate_in_turn(
    reading: Reading,
    action: &Action,
    start: Value,
    motions: &[Motion],
) -> Vec<Option<Value>> {
    let mut state = TakeoverState::default();
    let mut current = start;
    motions
        .iter()
        .map(|motion| {
            let new = evaluate(*motion, reading, action, &current, &mut state).unwrap();
            if let Some(new) = &new {
                current = new.clone();
            }
            new
        })
        .collect()
}

/// `current`, edited as `editing` says, a control learned onto it spanning `display_range`.
fn mappable(current: Value, editing: EditingSpec, display_range: SoftRange) -> MappableValue {
    MappableValue {
        value_type: current.value_type(),
        editing,
        display_range,
        current,
    }
}

fn control_change(value: u8) -> Motion {
    Motion::ControlChange(U7::new(value).unwrap())
}

fn control(kind: ControlKind) -> Control {
    Control {
        device: DeviceName("Test".into()),
        channel: 0,
        kind,
    }
}

#[test]
fn a_position_is_mapped_through_the_range() {
    let action = numbers(10.0, 20.0, Takeover::Jump);
    assert_eq!(
        run(&action, number(0.0), &[Motion::Position(0.25)]),
        [Some(number(12.5))]
    );
}

#[test]
fn a_position_onto_an_integer_rounds_and_snaps_to_the_step() {
    let action = Action::Continuous {
        range: MappedRange::Numbers {
            range: ValueRange::new(1.0, 9.0),
            step: Some(Step::new(2.0, 1.0).unwrap()),
            scale: RangeScale::Linear,
        },
        takeover: Takeover::Jump,
    };
    let integer = |value| Value::Integer(IntegerValue(value));
    assert_eq!(
        run(
            &action,
            integer(5),
            &[
                Motion::Position(0.0),
                Motion::Position(0.3),
                Motion::Position(1.0)
            ]
        ),
        [Some(integer(1)), Some(integer(3)), Some(integer(9))]
    );
}

#[test]
fn a_position_onto_an_enum_spreads_its_options() {
    let action = Action::Continuous {
        range: MappedRange::Options(options()),
        takeover: Takeover::Jump,
    };
    assert_eq!(
        run(
            &action,
            selected(1),
            &[Motion::Position(0.0), Motion::Position(0.99)]
        ),
        [Some(selected(0)), Some(selected(2))]
    );
}

#[test]
fn a_position_onto_a_bool_is_true_past_the_middle() {
    let action = Action::Continuous {
        range: MappedRange::Bool,
        takeover: Takeover::Jump,
    };
    assert_eq!(
        run(
            &action,
            Value::Bool(BoolValue(false)),
            &[Motion::Position(0.7), Motion::Position(0.2)]
        ),
        [
            Some(Value::Bool(BoolValue(true))),
            Some(Value::Bool(BoolValue(false)))
        ]
    );
}

#[test]
fn pickup_waits_until_the_control_crosses_the_value_from_below() {
    let action = numbers(0.0, 1.0, Takeover::Pickup);
    assert_eq!(
        run(
            &action,
            number(0.5),
            &[
                Motion::Position(0.1),
                Motion::Position(0.3),
                Motion::Position(0.6),
                Motion::Position(0.4)
            ]
        ),
        [None, None, Some(number(0.6)), Some(number(0.4))]
    );
}

#[test]
fn pickup_waits_until_the_control_crosses_the_value_from_above() {
    let action = numbers(0.0, 1.0, Takeover::Pickup);
    assert_eq!(
        run(
            &action,
            number(0.5),
            &[Motion::Position(0.9), Motion::Position(0.45)]
        ),
        [None, Some(number(0.45))]
    );
}

#[test]
fn pickup_never_catches_with_a_control_not_yet_moved() {
    let action = numbers(0.0, 1.0, Takeover::Pickup);
    assert_eq!(run(&action, number(0.5), &[Motion::Position(0.2)]), [None]);
}

/// A soft range lets a value past its ends: the control catches it at the end it is past.
#[test]
fn pickup_catches_a_value_past_the_range_at_its_end() {
    let action = numbers(0.0, 1.0, Takeover::Pickup);
    assert_eq!(
        run(
            &action,
            number(2.0),
            &[Motion::Position(0.8), Motion::Position(1.0)]
        ),
        [None, Some(number(1.0))]
    );
}

/// An Enum off its options has no place to pass: the first move takes it.
#[test]
fn pickup_takes_an_enum_off_its_options_at_once() {
    let action = Action::Continuous {
        range: MappedRange::Options(options()),
        takeover: Takeover::Pickup,
    };
    let off_list = Value::Enum(EnumValue::label_only("gone"));
    assert_eq!(
        run(&action, off_list, &[Motion::Position(0.0)]),
        [Some(selected(0))]
    );
}

#[test]
fn pickup_lets_go_once_the_value_is_set_otherwise() {
    let action = numbers(0.0, 1.0, Takeover::Pickup);
    let mut state = TakeoverState::default();
    let mut evaluate_at = |position, current: f64| {
        evaluate(
            Motion::Position(position),
            ABSOLUTE,
            &action,
            &number(current),
            &mut state,
        )
        .unwrap()
    };
    assert_eq!(evaluate_at(0.5, 0.5), None);
    assert_eq!(evaluate_at(0.6, 0.5), Some(number(0.6)));
    // A mouse edit moved the value to 0.9 meanwhile.
    assert_eq!(evaluate_at(0.7, 0.9), None);
    assert_eq!(evaluate_at(0.95, 0.9), Some(number(0.95)));
}

#[test]
fn jump_goes_to_the_control_at_once() {
    let action = numbers(0.0, 1.0, Takeover::Jump);
    assert_eq!(
        run(&action, number(0.9), &[Motion::Position(0.1)]),
        [Some(number(0.1))]
    );
}

#[test]
fn value_scaling_meets_the_control_at_the_end_of_its_travel() {
    let action = numbers(0.0, 1.0, Takeover::ValueScaling);
    let set = run(
        &action,
        number(0.5),
        &[
            Motion::Position(0.0),
            Motion::Position(0.5),
            Motion::Position(1.0),
        ],
    );
    // The first event only tells where the control is.
    assert_eq!(set[0], None);
    // Half of the control's way up covers half of the value's.
    assert_eq!(set[1], Some(number(0.75)));
    assert_eq!(set[2], Some(number(1.0)));
}

#[test]
fn a_relative_step_never_jumps() {
    let integer = |value| Value::Integer(IntegerValue(value));
    let action = numbers(0.0, 10.0, Takeover::Pickup);
    // In two's complement, 120 is 8 detents down.
    assert_eq!(
        evaluate_in_turn(
            relative(RelativeEncoding::TwosComplement),
            &action,
            integer(5),
            &[control_change(1), control_change(120)]
        ),
        [Some(integer(6)), Some(integer(0))]
    );
}

#[test]
fn a_trigger_fires_on_press_only() {
    let action = Action::Button(ButtonAction::Trigger);
    let untriggered = Value::Event(EventValue::default());
    let mut state = TakeoverState::default();
    assert_eq!(
        evaluate(Motion::Press, ABSOLUTE, &action, &untriggered, &mut state).unwrap(),
        Some(Value::Event(EventValue::triggered_if(true)))
    );
    assert_eq!(
        evaluate(Motion::Release, ABSOLUTE, &action, &untriggered, &mut state).unwrap(),
        None
    );
}

#[test]
fn a_toggle_flips_on_press_only() {
    let action = Action::Button(ButtonAction::Toggle);
    let on = Value::Bool(BoolValue(true));
    let off = Value::Bool(BoolValue(false));
    assert_eq!(
        run(
            &action,
            off.clone(),
            &[Motion::Press, Motion::Release, Motion::Press]
        ),
        [Some(on), None, Some(off)]
    );
}

#[test]
fn a_hold_is_true_while_pressed() {
    let action = Action::Button(ButtonAction::Hold);
    let on = Value::Bool(BoolValue(true));
    let off = Value::Bool(BoolValue(false));
    assert_eq!(
        run(&action, off.clone(), &[Motion::Press, Motion::Release]),
        [Some(on), Some(off)]
    );
}

#[test]
fn a_set_recalls_its_value() {
    let action = Action::Button(ButtonAction::Set(number(3.0)));
    assert_eq!(
        run(&action, number(1.0), &[Motion::Press]),
        [Some(number(3.0))]
    );
}

#[test]
fn next_option_wraps_after_the_last() {
    let action = Action::Button(ButtonAction::NextOption(options()));
    assert_eq!(
        run(
            &action,
            selected(1),
            &[Motion::Press, Motion::Release, Motion::Press]
        ),
        [Some(selected(2)), None, Some(selected(0))]
    );
}

#[test]
fn a_fader_presses_a_button_past_its_middle() {
    let action = Action::Button(ButtonAction::Hold);
    let on = Value::Bool(BoolValue(true));
    let off = Value::Bool(BoolValue(false));
    assert_eq!(
        run(
            &action,
            off.clone(),
            &[
                Motion::Position(0.2),
                Motion::Position(0.8),
                Motion::Position(0.9),
                Motion::Position(0.1)
            ]
        ),
        [None, Some(on), None, Some(off)]
    );
}

#[test]
fn a_toggle_onto_a_number_errs() {
    let action = Action::Button(ButtonAction::Toggle);
    assert!(
        evaluate(
            Motion::Press,
            ABSOLUTE,
            &action,
            &number(1.0),
            &mut TakeoverState::default()
        )
        .is_err()
    );
}

/// Each convention's one-detent values, up then down, step a number by its step.
#[test]
fn each_relative_convention_steps_both_ways_by_the_step() {
    let step = Step::new(0.5, 0.0).unwrap();
    for (encoding, up, down) in [
        (RelativeEncoding::TwosComplement, 1, 127),
        (RelativeEncoding::BinaryOffset, 65, 63),
        (RelativeEncoding::SignMagnitude, 1, 65),
    ] {
        let action = numbers_on(ValueRange::new(0.0, 10.0), RangeScale::Linear, Some(step));
        assert_eq!(
            evaluate_in_turn(
                relative(encoding),
                &action,
                number(5.0),
                &[
                    control_change(up),
                    control_change(down),
                    control_change(down)
                ]
            ),
            [Some(number(5.5)), Some(number(5.0)), Some(number(4.5))],
            "{encoding:?}"
        );
    }
}

/// With no step, a detent is a 127th of the range, as a knob's.
#[test]
fn a_relative_step_with_no_step_moves_by_a_127th_of_the_range() {
    let action = numbers_on(ValueRange::new(0.0, 127.0), RangeScale::Linear, None);
    assert_eq!(
        evaluate_in_turn(
            relative(RelativeEncoding::TwosComplement),
            &action,
            number(10.0),
            &[control_change(3), control_change(127)]
        ),
        [Some(number(13.0)), Some(number(12.0))]
    );
}

/// A relative control moves from the value wherever it is, even with a pickup the control
/// never caught, and a value past the range's end only comes back.
#[test]
fn a_relative_step_never_jumps_whatever_the_takeover() {
    for takeover in [Takeover::Pickup, Takeover::Jump, Takeover::ValueScaling] {
        let action = Action::Continuous {
            range: MappedRange::Numbers {
                range: ValueRange::new(0.0, 1.0),
                step: Some(Step::new(0.1, 0.0).unwrap()),
                scale: RangeScale::Linear,
            },
            takeover,
        };
        let binary_offset = relative(RelativeEncoding::BinaryOffset);
        let set = evaluate_in_turn(binary_offset, &action, number(0.5), &[control_change(65)]);
        assert!(
            matches!(set[..], [Some(Value::Number(NumberValue(value)))] if (value - 0.6).abs() < 1e-9),
            "{takeover:?}: {set:?}"
        );
        let past = evaluate_in_turn(
            binary_offset,
            &action,
            number(3.0),
            &[control_change(65), control_change(63)],
        );
        assert!(
            matches!(past[..], [None, Some(Value::Number(NumberValue(value)))] if (value - 2.9).abs() < 1e-9),
            "{takeover:?}: {past:?}"
        );
    }
}

#[test]
fn an_absolute_control_change_is_a_position() {
    let action = numbers(0.0, 127.0, Takeover::Jump);
    assert_eq!(
        run(&action, number(0.0), &[control_change(64)]),
        [Some(number(64.0))]
    );
}

#[test]
fn a_logarithmic_range_has_its_geometric_mean_in_its_middle() {
    let action = Action::Continuous {
        range: MappedRange::Numbers {
            range: ValueRange::new(1.0, 100.0),
            step: None,
            scale: RangeScale::Logarithmic,
        },
        takeover: Takeover::Jump,
    };
    let set = run(&action, number(50.0), &[Motion::Position(0.5)]);
    assert!(
        matches!(set[..], [Some(Value::Number(NumberValue(value)))] if (value - 10.0).abs() < 1e-9),
        "{set:?}"
    );
    // A negative range is spread by its magnitudes.
    let negative = Action::Continuous {
        range: MappedRange::Numbers {
            range: ValueRange::new(-1.0, -100.0),
            step: None,
            scale: RangeScale::Logarithmic,
        },
        takeover: Takeover::Jump,
    };
    let set = run(&negative, number(0.0), &[Motion::Position(0.5)]);
    assert!(
        matches!(set[..], [Some(Value::Number(NumberValue(value)))] if (value + 10.0).abs() < 1e-9),
        "{set:?}"
    );
}

/// A detent of a logarithmic range multiplies the value: 127 of them cross the whole range.
#[test]
fn a_relative_step_on_a_logarithmic_range_moves_along_its_scale() {
    let action = numbers_on(ValueRange::new(1.0, 100.0), RangeScale::Logarithmic, None);
    // 63, 63 then 1 detents up, in two's complement.
    let set = evaluate_in_turn(
        relative(RelativeEncoding::TwosComplement),
        &action,
        number(1.0),
        &[control_change(63), control_change(63), control_change(1)],
    );
    assert!(
        matches!(set[..], [_, _, Some(Value::Number(NumberValue(value)))] if (value - 100.0).abs() < 1e-9),
        "{set:?}"
    );
}

#[test]
fn a_logarithmic_range_reaching_0_is_refused() {
    let mapping = Mapping::learned(
        control(ControlKind::ControlChange(1)),
        ABSOLUTE,
        &mappable(
            number(0.5),
            EditingSpec::of_soft_range(1.0, 10.0),
            EditingSpec::of_soft_range(1.0, 10.0).display_range(None, slots::ValueType::Number),
        ),
    )
    .unwrap();
    for (min, max) in [(-1.0, 1.0), (0.0, 1.0), (-2.0, 0.0)] {
        let action = numbers_on(ValueRange::new(min, max), RangeScale::Logarithmic, None);
        assert!(mapping.verify_action(&action).is_err(), "{min}..{max}");
        assert!(
            evaluate(
                Motion::Position(0.5),
                ABSOLUTE,
                &action,
                &number(0.5),
                &mut TakeoverState::default()
            )
            .is_err()
        );
    }
}

/// Learning copies the input's logarithmic scale: a range ending at 0 starts off it, one crossing 0
/// is spanned linearly.
#[test]
fn a_mapping_learned_on_a_logarithmic_input_is_logarithmic() {
    let span_of = |min: f64, max: f64| {
        let mut editing = EditingSpec::of_soft_range(min, max);
        editing.scale = slots::Scale::Logarithmic {
            drag_log_speed: None,
        };
        let mapping = Mapping::learned(
            control(ControlKind::ControlChange(1)),
            ABSOLUTE,
            &mappable(
                number(1.0),
                editing.clone(),
                editing.display_range(None, slots::ValueType::Number),
            ),
        )
        .unwrap();
        let Action::Continuous {
            range: MappedRange::Numbers { range, scale, .. },
            ..
        } = mapping.action
        else {
            panic!("a knob onto a number spans a range: {:?}", mapping.action);
        };
        (range, scale)
    };
    let logarithmic = |min, max| (ValueRange::new(min, max), RangeScale::Logarithmic);
    assert_eq!(span_of(0.1, 10.0), logarithmic(0.1, 10.0));
    assert_eq!(span_of(0.0, 10.0), logarithmic(0.01, 10.0));
    assert_eq!(span_of(-10.0, 0.0), logarithmic(-10.0, -0.01));
    assert_eq!(
        span_of(-1.0, 1.0),
        (ValueRange::new(-1.0, 1.0), RangeScale::Linear)
    );
}

#[test]
fn a_mapping_onto_a_vector_is_refused() {
    let vector = Value::Vector2(Vector2Value([0.0, 0.0].into()));
    assert!(
        Mapping::learned(
            control(ControlKind::ControlChange(1)),
            Reading::unheard(ControlKind::ControlChange(1)),
            &mappable(vector, EditingSpec::default(), SoftRange::default()),
        )
        .is_err()
    );
}

#[test]
fn a_continuous_control_learned_on_a_number_spans_its_soft_range() {
    let mapping = Mapping::learned(
        control(ControlKind::ControlChange(1)),
        Reading::unheard(ControlKind::ControlChange(1)),
        &mappable(
            number(5.0),
            EditingSpec::of_soft_range(2.0, 8.0),
            EditingSpec::of_soft_range(2.0, 8.0).display_range(None, slots::ValueType::Number),
        ),
    )
    .unwrap();
    assert_eq!(
        mapping.action,
        Action::Continuous {
            range: MappedRange::Numbers {
                range: ValueRange::new(2.0, 8.0),
                step: None,
                scale: RangeScale::Linear,
            },
            takeover: Takeover::Pickup,
        }
    );
}

#[test]
fn an_action_must_suit_the_value_it_was_learned_for() {
    let mapping = Mapping::learned(
        control(ControlKind::Button(0)),
        Reading::unheard(ControlKind::Button(0)),
        &mappable(
            Value::Bool(BoolValue(false)),
            EditingSpec::default(),
            SoftRange::default(),
        ),
    )
    .unwrap();
    assert!(
        mapping
            .verify_action(&Action::Button(ButtonAction::Hold))
            .is_ok()
    );
    assert!(
        mapping
            .verify_action(&Action::Button(ButtonAction::Trigger))
            .is_err()
    );
    assert!(
        mapping
            .verify_action(&numbers(0.0, 1.0, Takeover::Jump))
            .is_err()
    );
    assert!(
        mapping
            .verify_action(&Action::Button(ButtonAction::Set(number(1.0))))
            .is_err()
    );
    assert!(
        (mapping.verify_action(&Action::Button(ButtonAction::Set(Value::Bool(BoolValue(
            true
        ))))))
        .is_ok()
    );
}

#[test]
fn an_action_stepping_through_no_option_is_refused() {
    let mapping = Mapping::learned(
        control(ControlKind::Button(0)),
        Reading::unheard(ControlKind::Button(0)),
        &mappable(
            selected(0),
            EditingSpec::of_options(options()),
            SoftRange::default(),
        ),
    )
    .unwrap();
    assert!(
        mapping
            .verify_action(&Action::Button(ButtonAction::NextOption(options())))
            .is_ok()
    );
    assert!(
        mapping
            .verify_action(&Action::Button(ButtonAction::NextOption(Vec::new())))
            .is_err()
    );
}

#[test]
fn a_pickup_shows_where_its_control_waits_until_it_follows() {
    let action = numbers(0.0, 10.0, Takeover::Pickup);
    let mut state = TakeoverState::default();
    assert_eq!(pickup_position(&action, &number(5.0), &state), None);
    evaluate(
        Motion::Position(0.2),
        ABSOLUTE,
        &action,
        &number(5.0),
        &mut state,
    )
    .unwrap();
    assert_eq!(pickup_position(&action, &number(5.0), &state), Some(0.2));
    // Crossing the value catches it.
    let caught = evaluate(
        Motion::Position(0.6),
        ABSOLUTE,
        &action,
        &number(5.0),
        &mut state,
    )
    .unwrap();
    assert_eq!(caught, Some(number(6.0)));
    assert_eq!(pickup_position(&action, &number(6.0), &state), None);
}

/// An encoder onto a button presses on each turn, where a knob's position would have to pass
/// the middle.
#[test]
fn an_encoder_presses_a_button_on_each_turn() {
    let action = Action::Button(ButtonAction::Toggle);
    let off = Value::Bool(BoolValue(false));
    let on = Value::Bool(BoolValue(true));
    assert_eq!(
        evaluate_in_turn(
            relative(RelativeEncoding::TwosComplement),
            &action,
            off.clone(),
            &[control_change(1), control_change(127)]
        ),
        [Some(on), Some(off)]
    );
}

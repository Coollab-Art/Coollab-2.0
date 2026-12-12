use super::*;
use crate::{Control, ControlKind, DeviceName, Mapping};
use slots::{EditingSpec, SoftRange, Step};

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn numbers(min: f64, max: f64, takeover: Takeover) -> Action {
    Action::Continuous {
        range: MappedRange::Numbers {
            range: ValueRange::new(min, max),
            step: None,
        },
        takeover,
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
    let mut state = TakeoverState::default();
    let mut current = start;
    motions
        .iter()
        .map(|motion| {
            let new = evaluate(*motion, action, &current, &mut state).unwrap();
            if let Some(new) = &new {
                current = new.clone();
            }
            new
        })
        .collect()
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
    assert_eq!(
        run(&action, integer(5), &[Motion::Step(1), Motion::Step(-8)]),
        [Some(integer(6)), Some(integer(0))]
    );
}

#[test]
fn a_trigger_fires_on_press_only() {
    let action = Action::Button(ButtonAction::Trigger);
    let untriggered = Value::Event(EventValue::default());
    let mut state = TakeoverState::default();
    assert_eq!(
        evaluate(Motion::Press, &action, &untriggered, &mut state).unwrap(),
        Some(Value::Event(EventValue::triggered_if(true)))
    );
    assert_eq!(
        evaluate(Motion::Release, &action, &untriggered, &mut state).unwrap(),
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
            &action,
            &number(1.0),
            &mut TakeoverState::default()
        )
        .is_err()
    );
}

#[test]
fn learning_takes_the_first_control_moved_never_a_release() {
    let release = ControlEvent {
        control: control(ControlKind::Note(1)),
        motion: Motion::Release,
    };
    let moved = ControlEvent {
        control: control(ControlKind::ControlChange(14)),
        motion: Motion::Position(0.3),
    };
    assert_eq!(learned_control(&[release, moved.clone()]), Some(&moved));
}

#[test]
fn a_mapping_onto_a_vector_is_refused() {
    let vector = Value::Vector2(Vector2Value([0.0, 0.0].into()));
    assert!(
        Mapping::learned(
            control(ControlKind::ControlChange(1)),
            &vector,
            &EditingSpec::default(),
            SoftRange::default()
        )
        .is_err()
    );
}

#[test]
fn a_continuous_control_learned_on_a_number_spans_its_soft_range() {
    let mapping = Mapping::learned(
        control(ControlKind::ControlChange(1)),
        &number(5.0),
        &EditingSpec::of_soft_range(2.0, 8.0),
        EditingSpec::of_soft_range(2.0, 8.0).display_range(None, slots::ValueType::Number),
    )
    .unwrap();
    assert_eq!(
        mapping.action,
        Action::Continuous {
            range: MappedRange::Numbers {
                range: ValueRange::new(2.0, 8.0),
                step: None
            },
            takeover: Takeover::Pickup
        }
    );
}

#[test]
fn an_action_must_suit_the_value_it_was_learned_for() {
    let mapping = Mapping::learned(
        control(ControlKind::Button(0)),
        &Value::Bool(BoolValue(false)),
        &EditingSpec::default(),
        SoftRange::default(),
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
        &selected(0),
        &EditingSpec::of_options(options()),
        SoftRange::default(),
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
    evaluate(Motion::Position(0.2), &action, &number(5.0), &mut state).unwrap();
    assert_eq!(pickup_position(&action, &number(5.0), &state), Some(0.2));
    // Crossing the value catches it.
    let caught = evaluate(Motion::Position(0.6), &action, &number(5.0), &mut state).unwrap();
    assert_eq!(caught, Some(number(6.0)));
    assert_eq!(pickup_position(&action, &number(6.0), &state), None);
}

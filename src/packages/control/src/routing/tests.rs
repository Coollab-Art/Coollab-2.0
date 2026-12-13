use super::*;
use crate::{
    Action, DeviceName, MappedRange, RangeScale, ReadingMode, RelativeEncoding, SetBy, Takeover,
};
use slots::{Step, ValueRange, ValueType};
use wmidi::U7;

fn control(kind: ControlKind) -> Control {
    Control {
        device: DeviceName("Test".into()),
        channel: 0,
        kind,
    }
}

fn slider(index: u8) -> Control {
    control(ControlKind::Slider(index))
}

fn knob(number: u8) -> Control {
    control(ControlKind::ControlChange(number))
}

/// `control` onto a number of 0 to 10 on steps of 1, read as `reading`, jumping.
fn mapping(control: Control, reading: Reading) -> Mapping {
    Mapping {
        control,
        reading,
        action: Action::Continuous {
            range: MappedRange::Numbers {
                range: ValueRange::new(0.0, 10.0),
                step: Some(Step::new(1.0, 0.0).unwrap()),
                scale: RangeScale::Linear,
            },
            takeover: Takeover::Jump,
        },
        learned_for: ValueType::Number,
    }
}

fn moved(control: &Control, position: f64) -> ControlEvent {
    ControlEvent {
        control: control.clone(),
        motion: Motion::Position(position),
    }
}

fn sent(control: &Control, values: &[u8]) -> Vec<ControlEvent> {
    values
        .iter()
        .map(|&value| ControlEvent {
            control: control.clone(),
            motion: Motion::ControlChange(U7::new(value).unwrap()),
        })
        .collect()
}

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn detected(mode: ReadingMode, settled: bool) -> Reading {
    Reading {
        mode,
        set_by: SetBy::Detected { settled },
    }
}

/// Routes `events` at `now` through one mapping, `id` 0, onto a number now `current`.
fn route_one(
    router: &mut Router<u32>,
    events: &[ControlEvent],
    learning: bool,
    now: Instant,
    mapping: &Mapping,
    current: f64,
) -> Routed<u32, &'static str> {
    router.route(events, learning, now, &[(0, "value", mapping)], |_| {
        Some(number(current))
    })
}

/// A fader's many messages in one frame set its value once, to the last.
#[test]
fn a_target_is_set_once_per_frame() {
    let mapping = mapping(slider(0), Reading::unheard(ControlKind::Slider(0)));
    let events = [moved(&slider(0), 0.2), moved(&slider(0), 0.7)];
    let routed = route_one(
        &mut Router::new(),
        &events,
        false,
        Instant::now(),
        &mapping,
        0.0,
    );
    assert_eq!(routed.values, [("value", number(7.0))]);
}

/// Learning skips the learned control's events, never another's.
#[test]
fn learning_skips_only_the_learned_control() {
    let mapping = mapping(slider(1), Reading::unheard(ControlKind::Slider(1)));
    let events = [moved(&slider(0), 0.2), moved(&slider(1), 0.7)];
    let routed = route_one(
        &mut Router::new(),
        &events,
        true,
        Instant::now(),
        &mapping,
        0.0,
    );
    assert_eq!(
        routed.learned,
        Some((slider(0), Reading::unheard(ControlKind::Slider(0))))
    );
    assert_eq!(routed.values, [("value", number(7.0))]);
}

#[test]
fn learning_never_starts_on_a_release() {
    let note = control(ControlKind::Note(1));
    let events = [
        ControlEvent {
            control: note.clone(),
            motion: Motion::Release,
        },
        moved(&slider(0), 0.3),
    ];
    let routed = Router::<u32>::new().route(&events, true, Instant::now(), &[], |_: &()| None);
    assert_eq!(routed.learned.map(|(control, _)| control), Some(slider(0)));
}

/// An encoder's three messages tell it is one, and the other controls drive meanwhile.
#[test]
fn a_control_change_is_learned_at_its_third_message() {
    let now = Instant::now();
    let other = mapping(slider(0), Reading::unheard(ControlKind::Slider(0)));
    let mut router = Router::new();
    let mut events = sent(&knob(1), &[1, 1]);
    events.push(moved(&slider(0), 0.5));
    let routed = route_one(&mut router, &events, true, now, &other, 0.0);
    assert_eq!(routed.learned, None);
    assert_eq!(routed.values, [("value", number(5.0))]);
    let routed = route_one(&mut router, &sent(&knob(1), &[1]), true, now, &other, 5.0);
    assert_eq!(
        routed.learned,
        Some((
            knob(1),
            detected(
                ReadingMode::Relative(RelativeEncoding::TwosComplement),
                false
            )
        ))
    );
}

#[test]
fn a_knobs_climbing_values_are_learned_absolute() {
    let routed = Router::<u32>::new().route(
        &sent(&knob(1), &[40, 41, 42]),
        true,
        Instant::now(),
        &[],
        |_: &()| None,
    );
    assert_eq!(
        routed.learned,
        Some((knob(1), detected(ReadingMode::Absolute, true)))
    );
}

/// A single detent, a knob nudged once: learned as absolute a pause after it, from what it said.
#[test]
fn a_single_message_is_learned_absolute_at_the_pause() {
    let start = Instant::now();
    let mut router = Router::<u32>::new();
    let routed = router.route(&sent(&knob(1), &[1]), true, start, &[], |_: &()| None);
    assert_eq!(routed.learned, None);
    assert_eq!(router.learn_decides_at(), Some(start + LEARN_PAUSE));
    let before = start + LEARN_PAUSE / 2;
    assert_eq!(
        router.route(&[], true, before, &[], |_: &()| None).learned,
        None
    );
    let routed = router.route(&[], true, start + LEARN_PAUSE, &[], |_: &()| None);
    assert_eq!(
        routed.learned,
        Some((knob(1), detected(ReadingMode::Absolute, false)))
    );
    assert_eq!(router.learn_decides_at(), None);
}

/// Learned as two's complement from 1s, a 65 says sign-magnitude: it steps down by 1, never
/// by two's complement's 63.
#[test]
fn an_ambiguous_pick_is_revised_before_the_value_telling_it_is_evaluated() {
    let now = Instant::now();
    let mut router = Router::new();
    let routed = router.route(&sent(&knob(1), &[1, 1, 1]), true, now, &[], |_: &()| None);
    let (learned, reading) = routed.learned.unwrap();
    let mapping = mapping(learned, reading);
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[65]),
        false,
        now,
        &mapping,
        5.0,
    );
    let sign_magnitude = detected(ReadingMode::Relative(RelativeEncoding::SignMagnitude), true);
    assert_eq!(routed.revisions, [(0, sign_magnitude)]);
    assert_eq!(routed.values, [("value", number(4.0))]);
}

/// Learned absolute from one message, its repeats say it is an encoder: the repeat steps.
#[test]
fn an_absolute_read_from_one_message_is_revised_by_repeats() {
    let start = Instant::now();
    let mut router = Router::new();
    router.route(&sent(&knob(1), &[1]), true, start, &[], |_: &()| None);
    let (learned, reading) = (router.route(&[], true, start + LEARN_PAUSE, &[], |_: &()| None))
        .learned
        .unwrap();
    let mapping = mapping(learned, reading);
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[1]),
        false,
        start,
        &mapping,
        5.0,
    );
    assert_eq!(
        routed.revisions,
        [(
            0,
            detected(
                ReadingMode::Relative(RelativeEncoding::TwosComplement),
                false
            )
        )]
    );
    assert_eq!(routed.values, [("value", number(6.0))]);
}

#[test]
fn an_accelerating_encoder_is_never_revised_to_absolute() {
    let now = Instant::now();
    let mut router = Router::new();
    let routed = router.route(&sent(&knob(1), &[65, 65, 65]), true, now, &[], |_: &()| {
        None
    });
    let (learned, reading) = routed.learned.unwrap();
    let mapping = mapping(learned, reading);
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[66, 67, 68]),
        false,
        now,
        &mapping,
        0.0,
    );
    assert_eq!(routed.revisions, []);
    // Each a step of its detents: 2, 3 then 4.
    assert_eq!(routed.values, [("value", number(9.0))]);
}

/// Mapped by a command with no reading, never learned this session: its messages are still
/// detected.
#[test]
fn a_mapping_never_learned_this_session_is_detected() {
    let mapping = mapping(knob(1), Reading::unheard(ControlKind::ControlChange(1)));
    let routed = route_one(
        &mut Router::new(),
        &sent(&knob(1), &[1, 1]),
        false,
        Instant::now(),
        &mapping,
        5.0,
    );
    assert_eq!(
        routed.revisions,
        [(
            0,
            detected(
                ReadingMode::Relative(RelativeEncoding::TwosComplement),
                false
            )
        )]
    );
}

/// Reopened from a project with a pick still detected: the session's first message goes on
/// telling it apart.
#[test]
fn a_reopened_mapping_still_detecting_is_detected() {
    let reading = detected(
        ReadingMode::Relative(RelativeEncoding::TwosComplement),
        false,
    );
    let mapping = mapping(knob(1), reading);
    let routed = route_one(
        &mut Router::new(),
        &sent(&knob(1), &[65]),
        false,
        Instant::now(),
        &mapping,
        5.0,
    );
    let sign_magnitude = detected(ReadingMode::Relative(RelativeEncoding::SignMagnitude), true);
    assert_eq!(routed.revisions, [(0, sign_magnitude)]);
    assert_eq!(routed.values, [("value", number(4.0))]);
}

/// Learned as an encoder, then settled or chosen absolute: what the control says revises it
/// no more.
#[test]
fn a_settled_or_chosen_reading_is_never_revised() {
    let now = Instant::now();
    for set_by in [SetBy::Detected { settled: true }, SetBy::Chosen] {
        let mut router = Router::new();
        let learned = router.route(&sent(&knob(1), &[1, 1, 1]), true, now, &[], |_: &()| None);
        assert!(learned.learned.is_some());
        let reading = Reading {
            mode: ReadingMode::Absolute,
            set_by,
        };
        let mapping = mapping(knob(1), reading);
        let routed = route_one(
            &mut router,
            &sent(&knob(1), &[1]),
            false,
            now,
            &mapping,
            0.0,
        );
        assert_eq!(routed.revisions, [], "{set_by:?}");
    }
}

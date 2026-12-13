use super::*;
use crate::{
    Action, ControlKind, DeviceName, MappedRange, RangeScale, ReadingMode, RelativeEncoding, SetBy,
    Takeover,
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

/// The control change of [`knob`] `number`.
fn cc(number: u8) -> ControlChangeId {
    knob(number).control_change().unwrap()
}

/// `control` onto a number of 0 to 10 on steps of 1, jumping.
fn mapping(control: Control) -> Mapping {
    Mapping {
        control,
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

/// No reading of any control change yet, as a host that never heard one.
fn no_reading_yet(_: &ControlChangeId) -> Reading {
    Reading::unheard()
}

/// Routes `events` at `now` through one mapping, `id` 0, onto a number now `current`, its control
/// read as `reading` says.
fn route_one(
    router: &mut Router<u32>,
    events: &[ControlEvent],
    now: Instant,
    mapping: &Mapping,
    reading: Reading,
    current: f64,
) -> Routed<u32, &'static str> {
    router.route(
        events,
        false,
        now,
        &[(0, "value", mapping)],
        |_| reading,
        |_| Some(number(current)),
    )
}

/// Learns from `events` at `now`, with no mapping.
fn learn(router: &mut Router<u32>, events: &[ControlEvent], now: Instant) -> Routed<u32, ()> {
    router.route(events, true, now, &[], no_reading_yet, |_| None)
}

/// A fader's many messages in one frame set its value once, to the last.
#[test]
fn a_target_is_set_once_per_frame() {
    let mapping = mapping(slider(0));
    let events = [moved(&slider(0), 0.2), moved(&slider(0), 0.7)];
    let routed = route_one(
        &mut Router::new(),
        &events,
        Instant::now(),
        &mapping,
        Reading::unheard(),
        0.0,
    );
    assert_eq!(routed.values, [("value", number(7.0))]);
}

/// Learning skips the learned control's events, never another's.
#[test]
fn learning_skips_only_the_learned_control() {
    let mapping = mapping(slider(1));
    let events = [moved(&slider(0), 0.2), moved(&slider(1), 0.7)];
    let routed = Router::new().route(
        &events,
        true,
        Instant::now(),
        &[(0, "value", &mapping)],
        no_reading_yet,
        |_| Some(number(0.0)),
    );
    assert_eq!(routed.learned, Some(slider(0)));
    assert_eq!(routed.revisions, []);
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
    let routed = learn(&mut Router::new(), &events, Instant::now());
    assert_eq!(routed.learned, Some(slider(0)));
}

/// An encoder's three messages tell it is one, and the other controls drive meanwhile.
#[test]
fn a_control_change_is_learned_at_its_third_message() {
    let now = Instant::now();
    let other = mapping(slider(0));
    let mut router = Router::new();
    let mut events = sent(&knob(1), &[1, 1]);
    events.push(moved(&slider(0), 0.5));
    let route = |router: &mut Router<u32>, events: &[ControlEvent], current| {
        router.route(
            events,
            true,
            now,
            &[(0, "value", &other)],
            no_reading_yet,
            |_| Some(number(current)),
        )
    };
    let routed = route(&mut router, &events, 0.0);
    assert_eq!(routed.learned, None);
    assert_eq!(routed.values, [("value", number(5.0))]);
    let routed = route(&mut router, &sent(&knob(1), &[1]), 5.0);
    assert_eq!(routed.learned, Some(knob(1)));
    assert_eq!(
        routed.revisions,
        [(
            cc(1),
            detected(
                ReadingMode::Relative(RelativeEncoding::TwosComplement),
                false
            )
        )]
    );
}

#[test]
fn a_knobs_climbing_values_are_learned_absolute() {
    let routed = learn(
        &mut Router::new(),
        &sent(&knob(1), &[40, 41, 42]),
        Instant::now(),
    );
    assert_eq!(routed.learned, Some(knob(1)));
    assert_eq!(
        routed.revisions,
        [(cc(1), detected(ReadingMode::Absolute, true))]
    );
}

/// A single detent, a knob nudged once: learned a pause after it, still read as positions, which
/// a control never heard already is.
#[test]
fn a_single_message_is_learned_absolute_at_the_pause() {
    let start = Instant::now();
    let mut router = Router::new();
    let routed = learn(&mut router, &sent(&knob(1), &[1]), start);
    assert_eq!(routed.learned, None);
    assert_eq!(router.learn_decides_at(), Some(start + LEARN_PAUSE));
    let before = start + LEARN_PAUSE / 2;
    assert_eq!(learn(&mut router, &[], before).learned, None);
    let routed = learn(&mut router, &[], start + LEARN_PAUSE);
    assert_eq!(routed.learned, Some(knob(1)));
    assert_eq!(routed.revisions, []);
    assert_eq!(router.learn_decides_at(), None);
}

/// A control the host already reads for good - its reading chosen, here - is learned onto
/// another value keeping it.
#[test]
fn learning_a_control_keeps_its_reading_once_sure() {
    let chosen = Reading {
        mode: ReadingMode::Absolute,
        set_by: SetBy::Chosen,
    };
    let routed = Router::<u32>::new().route(
        &sent(&knob(1), &[1, 1, 1]),
        true,
        Instant::now(),
        &[],
        |_| chosen,
        |_: &()| None,
    );
    assert_eq!(routed.learned, Some(knob(1)));
    assert_eq!(routed.revisions, []);
}

/// Learned as two's complement from 1s, a 65 says sign-magnitude: it steps down by 1, never
/// by two's complement's 63.
#[test]
fn an_ambiguous_pick_is_revised_before_the_value_telling_it_is_evaluated() {
    let now = Instant::now();
    let mut router = Router::new();
    let routed = learn(&mut router, &sent(&knob(1), &[1, 1, 1]), now);
    let [(learned, reading)] = routed.revisions.as_slice() else {
        panic!("learned no reading");
    };
    let mapping = mapping(learned.clone().into());
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[65]),
        now,
        &mapping,
        *reading,
        5.0,
    );
    let sign_magnitude = detected(ReadingMode::Relative(RelativeEncoding::SignMagnitude), true);
    assert_eq!(routed.revisions, [(cc(1), sign_magnitude)]);
    assert_eq!(routed.values, [("value", number(4.0))]);
}

/// Learned absolute from one message, its repeats say it is an encoder: the repeat steps.
#[test]
fn an_absolute_read_from_one_message_is_revised_by_repeats() {
    let start = Instant::now();
    let mut router = Router::new();
    learn(&mut router, &sent(&knob(1), &[1]), start);
    let learned = (learn(&mut router, &[], start + LEARN_PAUSE).learned).unwrap();
    let mapping = mapping(learned);
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[1]),
        start,
        &mapping,
        Reading::unheard(),
        5.0,
    );
    assert_eq!(
        routed.revisions,
        [(
            cc(1),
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
    let routed = learn(&mut router, &sent(&knob(1), &[65, 65, 65]), now);
    let [(learned, reading)] = routed.revisions.as_slice() else {
        panic!("learned no reading");
    };
    let mapping = mapping(learned.clone().into());
    let routed = route_one(
        &mut router,
        &sent(&knob(1), &[66, 67, 68]),
        now,
        &mapping,
        *reading,
        0.0,
    );
    assert_eq!(routed.revisions, []);
    // Each a step of its detents: 2, 3 then 4.
    assert_eq!(routed.values, [("value", number(9.0))]);
}

/// Mapped with no reading yet, never learned this session: its messages are still detected.
#[test]
fn a_control_never_learned_this_session_is_detected() {
    let mapping = mapping(knob(1));
    let routed = route_one(
        &mut Router::new(),
        &sent(&knob(1), &[1, 1]),
        Instant::now(),
        &mapping,
        Reading::unheard(),
        5.0,
    );
    assert_eq!(
        routed.revisions,
        [(
            cc(1),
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
fn a_reopened_control_still_detecting_is_detected() {
    let reading = detected(
        ReadingMode::Relative(RelativeEncoding::TwosComplement),
        false,
    );
    let mapping = mapping(knob(1));
    let routed = route_one(
        &mut Router::new(),
        &sent(&knob(1), &[65]),
        Instant::now(),
        &mapping,
        reading,
        5.0,
    );
    let sign_magnitude = detected(ReadingMode::Relative(RelativeEncoding::SignMagnitude), true);
    assert_eq!(routed.revisions, [(cc(1), sign_magnitude)]);
    assert_eq!(routed.values, [("value", number(4.0))]);
}

/// Learned as an encoder, then settled or chosen absolute: what the control says revises it
/// no more.
#[test]
fn a_settled_or_chosen_reading_is_never_revised() {
    let now = Instant::now();
    for set_by in [SetBy::Detected { settled: true }, SetBy::Chosen] {
        let mut router = Router::new();
        let learned = learn(&mut router, &sent(&knob(1), &[1, 1, 1]), now);
        assert!(learned.learned.is_some());
        let reading = Reading {
            mode: ReadingMode::Absolute,
            set_by,
        };
        let mapping = mapping(knob(1));
        let routed = route_one(
            &mut router,
            &sent(&knob(1), &[1]),
            now,
            &mapping,
            reading,
            0.0,
        );
        assert_eq!(routed.revisions, [], "{set_by:?}");
    }
}

/// Routes `events` through two mappings of one control, onto two numbers now `current`, the
/// control read as `reading` says.
fn route_two(
    events: &[ControlEvent],
    control: &Control,
    reading: Reading,
    current: f64,
) -> Routed<u32, &'static str> {
    let (first, second) = (mapping(control.clone()), mapping(control.clone()));
    Router::new().route(
        events,
        false,
        Instant::now(),
        &[(0, "first", &first), (1, "second", &second)],
        |_| reading,
        |_| Some(number(current)),
    )
}

/// An encoder's convention is its firmware's: detected once for the control, both of its
/// mappings step with it.
#[test]
fn two_mappings_of_one_encoder_share_one_detected_reading() {
    let routed = route_two(&sent(&knob(1), &[1, 1]), &knob(1), Reading::unheard(), 5.0);
    assert_eq!(
        routed.revisions,
        [(
            cc(1),
            detected(
                ReadingMode::Relative(RelativeEncoding::TwosComplement),
                false
            )
        )]
    );
    // The first 1 a position near 0, the second a step up from it.
    assert_eq!(
        routed.values,
        [("first", number(1.0)), ("second", number(1.0))]
    );
}

/// A reading the user picked is the control's: both of its mappings read it so.
#[test]
fn a_chosen_reading_applies_to_every_mapping_of_its_control() {
    let chosen = Reading {
        mode: ReadingMode::Relative(RelativeEncoding::BinaryOffset),
        set_by: SetBy::Chosen,
    };
    // Two binary-offset steps up from 5 reach 7; read as positions, 65 would leave it near 5.
    let routed = route_two(&sent(&knob(1), &[65, 65]), &knob(1), chosen, 5.0);
    assert_eq!(routed.revisions, []);
    assert_eq!(
        routed.values,
        [("first", number(7.0)), ("second", number(7.0))]
    );
}

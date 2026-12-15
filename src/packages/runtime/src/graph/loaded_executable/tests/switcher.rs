//! A switcher's clips each on a clock of their own, derived from the clock it receives
//! (`WhileHidden`).

use super::*;
use crate::operations::prelude::ShownColumns;
use crate::{AuthoredId, UiNodePath};
use slots::SlotType;
use std::time::Duration;

/// A clock role parameter.
fn clock_parameter(role: ClockRole) -> Parameter {
    Parameter {
        data_type: DataType::Slot(SlotType::single(role.value_type())),
        role: Some(Role::Inherited(InheritedRole::Clock(role))),
        role_part: 0,
        name: None,
    }
}

/// A clip giving the time of its clock.
fn time_of_its_clock() -> DataFunctionCode {
    DataFunctionCode {
        parameters: BTreeMap::from([(0, clock_parameter(ClockRole::CurrentTime))]),
        outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
        ..DataFunctionCode::default()
    }
}

/// The parts of the clock the entry receives, in the order of its parameters.
const RECEIVED: [ClockRole; 4] = [
    ClockRole::CurrentTime,
    ClockRole::FrameDelta,
    ClockRole::FrameRate,
    ClockRole::TimeJump,
];

/// A switcher of two clips, each `clip` hidden `while_hidden`, selecting the column the value
/// `column` names, on the entry's clock, which `reads_time` says whether the clip reads.
fn switching_clips(
    clip: impl FnOnce(&mut ExecutableBuilder) -> DataFunctionCode,
    reads_time: bool,
    while_hidden: WhileHidden,
) -> Arc<Executable> {
    switching_clips_arranged(clip, reads_time, while_hidden, |_, _, _| {})
}

/// As [`switching_clips`], its switcher then changed by `arrange`.
fn switching_clips_arranged(
    clip: impl FnOnce(&mut ExecutableBuilder) -> DataFunctionCode,
    reads_time: bool,
    while_hidden: WhileHidden,
    arrange: impl FnOnce(&mut OpSwitcher, &mut ExecutableBuilder, &mut Pool),
) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let clip = clip(&mut functions);
    let clip = functions.add(clip).unwrap();
    let mut pool = Pool::default();
    let column = stored(&mut pool, "column", DataType::INTEGER);
    let read = if reads_time { vec![0] } else { Vec::new() };
    let roles = ForwardedRoles {
        inputs: vec![UntypedInputPin {
            from: Operand::Parameter(0),
        }],
        per_body: vec![read.clone(), read],
    };
    let mut switcher = switcher_op(&mut functions, &mut pool, column, vec![clip, clip], roles);
    for clip in &mut switcher.clips {
        clip.while_hidden = while_hidden;
    }
    switcher.call_site = Some(UiNodePath::of_ui_node(AuthoredId::new(0, 9)));
    arrange(&mut switcher, &mut functions, &mut pool);
    switcher.clock = crate::operations::ReceivedClock {
        current_time: InputPin::new(Operand::Parameter(0)),
        frame_delta: InputPin::new(Operand::Parameter(1)),
        frame_rate: InputPin::new(Operand::Parameter(2)),
        time_jump: InputPin::new(Operand::Parameter(3)),
    };
    let entry = DataFunctionCode {
        parameters: (0..)
            .zip(RECEIVED)
            .map(|(index, role)| (index, clock_parameter(role)))
            .collect(),
        operations: vec![Operation::Switcher(switcher)],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// Steps and renders `simulation` at `clock`, showing `column`: what it renders.
fn shown_at(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    clock: Clock,
    column: i64,
) -> Vec<Data> {
    set_int(simulation, "column", column);
    let roles = roles_only(|role: &InheritedRole| match role {
        InheritedRole::Clock(role) => Ok(vec![Data::Value(clock.value_of(*role))]),
        role => Err(internal_error!("no {role}")),
    });
    runtime
        .step::<Await>(simulation, &roles, None)
        .unwrap()
        .into_done()
        .unwrap();
    runtime
        .render::<Await>(simulation, &roles, None)
        .unwrap()
        .into_done()
        .unwrap()
}

/// The time clip 0 shows after being shown two frames, hidden two, then shown again, on a clock
/// moving half a second a frame.
fn time_on_return(while_hidden: WhileHidden) -> i64 {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(switching_clips(|_| time_of_its_clock(), true, while_hidden))
        .unwrap();
    let frame_delta = Duration::from_millis(500);
    let mut shown = Vec::new();
    for (frame, column) in [0, 0, 1, 1, 0].into_iter().enumerate() {
        let clock = Clock::of_fixed_step(0, frame as u64, frame_delta, 2.0);
        shown = shown_at(&mut runtime, &mut simulation, clock, column);
    }
    match shown.as_slice() {
        [Data::Value(Value::TimePoint(TimePointValue(time)))] => *time,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_clip_shows_the_time_of_its_own_clock() {
    assert_eq!(time_on_return(WhileHidden::Resume), 1_000_000_000);
    assert_eq!(time_on_return(WhileHidden::Restart), 0);
    assert_eq!(time_on_return(WhileHidden::ContinueTime), 2_000_000_000);
}

/// How many steps each clip ran, by its column.
fn clip_steps(simulation: &Simulation) -> Vec<u64> {
    let entry = simulation.executable().entry_function();
    (0..2_usize)
        .map(|clip| {
            let path =
                CallPath::entry().child(entry, OpIndex(0), CallIndex::Repeated(Key::of(&clip)));
            simulation.state.steps_of(&path)
        })
        .collect()
}

/// A clip's clock is kept under its key, not its position: a recompile putting the other clip
/// ahead of it keeps its time.
#[test]
fn a_clips_clock_follows_it_when_another_moves_ahead_of_it() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(switching_clips(
            |_| time_of_its_clock(),
            true,
            WhileHidden::Resume,
        ))
        .unwrap();
    let clock_at = |frame| Clock::of_fixed_step(0, frame, Duration::from_millis(500), 2.0);
    for frame in 0..2 {
        shown_at(&mut runtime, &mut previous, clock_at(frame), 0);
    }
    let reordered = switching_clips_arranged(
        |_| time_of_its_clock(),
        true,
        WhileHidden::Resume,
        |switcher, _, _| {
            switcher.clips.reverse();
            for (column, clip) in switcher.columns.iter_mut().zip([1, 0]) {
                column.clip = Some(clip);
            }
        },
    );
    let mut simulation = runtime.instantiate(reordered).unwrap();
    simulation.take_state_from(previous).unwrap();
    let shown = shown_at(&mut runtime, &mut simulation, clock_at(2), 0);
    match shown.as_slice() {
        [Data::Value(Value::TimePoint(TimePointValue(time)))] => {
            assert_eq!(*time, 1_000_000_000);
        }
        other => panic!("{other:?}"),
    }
}

/// A clip kept running steps while hidden; one resumed does not.
#[test]
fn only_a_clip_kept_running_steps_while_hidden() {
    for (while_hidden, hidden_steps) in [(WhileHidden::KeepRunning, 3), (WhileHidden::Resume, 1)] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(switching_clips(scene_with_a_state, false, while_hidden))
            .unwrap();
        for (frame, column) in [0, 1, 1].into_iter().enumerate() {
            let clock = Clock::of_fixed_step(0, frame as u64, Duration::from_millis(16), 60.0);
            shown_at(&mut runtime, &mut simulation, clock, column);
        }
        assert_eq!(clip_steps(&simulation), [hidden_steps, 2]);
    }
}

/// What a switcher a UiNode placed shows is published, by column, under that UiNode.
#[test]
fn what_a_placed_switcher_shows_is_published() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(switching_clips(
            |_| time_of_its_clock(),
            true,
            WhileHidden::Resume,
        ))
        .unwrap();
    let clock = Clock::of_fixed_step(0, 0, Duration::from_millis(16), 60.0);
    shown_at(&mut runtime, &mut simulation, clock, 1);
    let shown: Vec<_> = (simulation.switchers_shown().into_iter())
        .map(|(site, _, shown)| (site, shown))
        .collect();
    assert_eq!(
        shown,
        [(
            UiNodePath::of_ui_node(AuthoredId::new(0, 9)),
            ShownColumns {
                current: Some(column_id(1)),
                outgoing: None
            }
        )]
    );
}

/// As [`switching_clips`], clips giving their time, crossfading for a second through a
/// transition giving the incoming clip's, its switcher then changed by `arrange`.
fn crossfading_clips(arrange: impl FnOnce(&mut OpSwitcher)) -> Arc<Executable> {
    switching_clips_arranged(
        |_| time_of_its_clock(),
        true,
        WhileHidden::Resume,
        |switcher, functions, pool| {
            let image = Parameter {
                data_type: DataType::NUMBER,
                role: None,
                role_part: 0,
                name: None,
            };
            let transition = DataFunctionCode {
                parameters: (0..3).map(|index| (index, image.clone())).collect(),
                outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(1))],
                ..DataFunctionCode::default()
            };
            switcher.transition = Some(crate::operations::Transition {
                function: functions.add(transition).unwrap(),
                duration: InputPin::new(constant(pool, Value::Number(NumberValue(1.0)))),
            });
            // The transition's body sits after the clips'.
            switcher.roles.per_body.insert(2, Vec::new());
            arrange(switcher);
        },
    )
}

/// What the one switcher of `simulation` shows.
fn shown_by(simulation: &Simulation) -> ShownColumns {
    let [(_, _, shown)] = simulation.switchers_shown().try_into().unwrap();
    shown
}

/// The column 1 shown, then a recompile moving it first or removing the column 0 before it: what
/// the switcher shows follows the column, with no crossfade, both carried over and stepped on,
/// its selection now naming the column at its new place.
#[test]
fn moving_or_removing_a_column_keeps_its_clip_shown_with_no_crossfade() {
    let moved_first = |switcher: &mut OpSwitcher| switcher.columns.reverse();
    let removed_before = |switcher: &mut OpSwitcher| {
        switcher.columns.remove(0);
    };
    for arrange in [moved_first, removed_before] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut previous = runtime.instantiate(crossfading_clips(|_| {})).unwrap();
        let clock_at = |frame| Clock::of_fixed_step(0, frame, Duration::from_millis(500), 2.0);
        shown_at(&mut runtime, &mut previous, clock_at(0), 1);
        let mut simulation = runtime.instantiate(crossfading_clips(arrange)).unwrap();
        simulation.take_state_from(previous).unwrap();
        let column_1 = ShownColumns {
            current: Some(column_id(1)),
            outgoing: None,
        };
        assert_eq!(shown_by(&simulation), column_1);
        shown_at(&mut runtime, &mut simulation, clock_at(1), 0);
        assert_eq!(shown_by(&simulation), column_1);
    }
}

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
    let column = stored_selection(&mut pool, "column");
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
    column: usize,
) -> Vec<Data> {
    select(simulation, "column", column);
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
            let path = CallPath::entry().child(entry, OpIndex(0), CallIndex::Keyed(Key::of(&clip)));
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
    let shown: Vec<_> = simulation.switchers_shown().collect();
    assert_eq!(
        shown,
        [(
            &UiNodePath::of_ui_node(AuthoredId::new(0, 9)),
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
                duration: InputPin::new(constant(
                    pool,
                    Value::Duration(DurationValue::from_seconds_f64(1.0)),
                )),
            });
            // The transition's body sits after the clips'.
            switcher.roles.per_body.insert(2, Vec::new());
            arrange(switcher);
        },
    )
}

/// What the one switcher of `simulation` shows.
fn shown_by(simulation: &Simulation) -> ShownColumns {
    let [(_, shown)] = (simulation.switchers_shown().collect::<Vec<_>>())
        .try_into()
        .unwrap();
    shown
}

/// The column 1 shown, then a recompile moving it first or removing the column 0 before it: what
/// the switcher shows follows the column, with no crossfade, both carried over and stepped on
/// with its selection still naming it.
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
        shown_at(&mut runtime, &mut simulation, clock_at(1), 1);
        assert_eq!(shown_by(&simulation), column_1);
    }
}

/// A scene counting the steps it ran since its state was seeded: 1 on its first. Its count is
/// kept in a scene it calls when `nested`, which a restart reaches as one under the clip's call.
fn counting_steps(functions: &mut ExecutableBuilder, nested: bool) -> DataFunctionCode {
    const STATE: StateId = StateId(0);
    let seed = {
        let mut pool = Pool::default();
        let zero = constant(&mut pool, Value::Number(NumberValue(0.0)));
        functions
            .add(DataFunctionCode {
                outputs: vec![DataFunctionOutput::untyped(zero)],
                constants: pool.constants,
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let read = |pool: &mut Pool, steps_ago: i64| {
        Operation::StateRead(OpStateRead {
            id: STATE,
            steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        })
    };
    let operations = vec![
        read(&mut pool, 1),
        Operation::MathExpression(OpMathExpression {
            segments: bake_template("{x} + 1", &["x"]).unwrap(),
            inputs: vec![InputPin::new(output_of(0))],
        }),
        Operation::StateWrite(OpStateWrite {
            id: STATE,
            next: UntypedInputPin { from: output_of(1) },
            seed_arguments: Vec::new(),
        }),
        read(&mut pool, 0),
    ];
    let mut counter = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(3))],
        operations,
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    counter.states.insert(
        STATE,
        StateDeclaration {
            data_type: DataType::NUMBER,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
    if !nested {
        return counter;
    }
    let counter = functions.add(counter).unwrap();
    DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: counter,
            arguments: Vec::new(),
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    }
}

/// The count clip 0 shows after the frames showing `columns`, each frame's clock `clock_at` its
/// index.
fn count_shown(
    while_hidden: WhileHidden,
    nested: bool,
    columns: &[usize],
    clock_at: impl Fn(u64) -> Clock,
) -> f64 {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(switching_clips(
            |functions| counting_steps(functions, nested),
            false,
            while_hidden,
        ))
        .unwrap();
    let mut shown = Vec::new();
    for (frame, &column) in columns.iter().enumerate() {
        shown = shown_at(
            &mut runtime,
            &mut simulation,
            clock_at(frame as u64),
            column,
        );
    }
    match shown.as_slice() {
        [Data::Value(Value::Number(NumberValue(count)))] => *count,
        other => panic!("{other:?}"),
    }
}

fn every_half_second(frame: u64) -> Clock {
    Clock::of_fixed_step(0, frame, Duration::from_millis(500), 2.0)
}

/// A restarted clip starts as if freshly placed: its state, and that of the calls under it,
/// seeded again. A resumed one goes on from its state.
#[test]
fn a_restarted_clip_starts_its_state_over() {
    for nested in [false, true] {
        let shown =
            |while_hidden| count_shown(while_hidden, nested, &[0, 0, 1, 1, 0], every_half_second);
        assert_eq!(shown(WhileHidden::Restart), 1.0);
        assert_eq!(shown(WhileHidden::Resume), 3.0);
    }
}

/// A clip restarted on the frame of a received jump still starts its state over.
#[test]
fn a_clip_returning_on_a_received_jump_still_restarts() {
    let jumping_at_frame_4 = |frame| match frame {
        4 => every_half_second(3).jump_to(0),
        frame => every_half_second(frame),
    };
    assert_eq!(
        count_shown(
            WhileHidden::Restart,
            false,
            &[0, 0, 1, 1, 0],
            jumping_at_frame_4
        ),
        1.0
    );
}

/// A jump of the clock a switcher receives - a seek - keeps its clips' states, shown or hidden,
/// as the root keeps its own: only Reset time, restarting the whole simulation, starts them over.
#[test]
fn a_received_jump_keeps_the_clips_states() {
    let jumping_at_frame_2 = |frame| match frame {
        2 => every_half_second(1).jump_to(0),
        frame => every_half_second(frame),
    };
    for while_hidden in [WhileHidden::Restart, WhileHidden::Resume] {
        assert_eq!(
            count_shown(while_hidden, false, &[0, 0, 0], jumping_at_frame_2),
            3.0
        );
    }
    // Hidden through the jump, then resumed.
    assert_eq!(
        count_shown(
            WhileHidden::Resume,
            false,
            &[0, 0, 1, 0],
            jumping_at_frame_2
        ),
        3.0
    );
}

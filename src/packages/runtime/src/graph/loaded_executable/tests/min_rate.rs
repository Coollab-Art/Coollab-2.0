//! A call stepping its callee every frame, cut into substeps no longer than
//! one period of a minimum rate (`MinRate`): as many as each frame's delta
//! takes, each a step of its callee.

use super::*;
use crate::AuthoredId;
use crate::Clock;
use crate::UiNodePath;
use crate::operations::{CallRate, MinRate};
use slots::{ClockRole, SlotType};
use std::num::NonZeroU32;
use std::time::Duration;

/// An executable whose entry runs `unrelated_ops_before` flat colors, then calls
/// `scene_with_a_state`, which writes its state each step, every frame in
/// substeps at a minimum rate of `min_rate_in_hertz`, placed by UiNode 1.
fn calling_a_state_at_a_min_rate(
    min_rate_in_hertz: f64,
    unrelated_ops_before: usize,
) -> Arc<Executable> {
    calling_a_state_at_a_floored_min_rate(min_rate_in_hertz, None, None, unrelated_ops_before)
}

/// As [`calling_a_state_at_a_min_rate`], its rate never below
/// `floor_in_hertz` when it has one, and a live frame running at most
/// `max_substeps_per_frame` substeps.
fn calling_a_state_at_a_floored_min_rate(
    min_rate_in_hertz: f64,
    floor_in_hertz: Option<f64>,
    max_substeps_per_frame: Option<NonZeroU32>,
    unrelated_ops_before: usize,
) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let mut pool = Pool::default();
    let min_rate = constant(
        &mut pool,
        Value::Frequency(FrequencyValue(min_rate_in_hertz)),
    );
    let floor = floor_in_hertz
        .map(|floor| InputPin::new(constant(&mut pool, Value::Frequency(FrequencyValue(floor)))));
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let entry = DataFunctionCode {
        parameters: clock_parameters(),
        operations: (0..unrelated_ops_before)
            .map(|_| flat_color(color, size))
            .chain([Operation::Call(OpCall {
                function: scene,
                arguments: vec![],
                call_site: Some(UiNodePath::of_ui_node(AuthoredId::new(0, 1))),
                rate: CallRate::Min(MinRate {
                    rate: InputPin::new(min_rate),
                    floor,
                    max_substeps_per_frame,
                    current_time: InputPin::new(Operand::Parameter(0)),
                    frame_delta: InputPin::new(Operand::Parameter(1)),
                    frame_rate: InputPin::new(Operand::Parameter(2)),
                    time_jump: InputPin::new(Operand::Parameter(3)),
                }),
            })])
            .collect(),
        outputs: vec![DataFunctionOutput::untyped(output_of(unrelated_ops_before))],
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The parameters of a function reading its caller's clock, each playing
/// one of its parts.
fn clock_parameters() -> BTreeMap<usize, Parameter> {
    let clock_roles = [
        ClockRole::CurrentTime,
        ClockRole::FrameDelta,
        ClockRole::FrameRate,
        ClockRole::TimeJump,
    ];
    let parameters = clock_roles.iter().enumerate().map(|(index, &role)| {
        let parameter = Parameter {
            data_type: DataType::Slot(SlotType::single(role.value_type())),
            role: Some(Role::Inherited(InheritedRole::Clock(role))),
            role_part: 0,
            name: None,
        };
        (index, parameter)
    });
    parameters.collect()
}

/// Steps then renders frame `frame` of a clock moving 50 ms a frame.
fn step_and_render_frame(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    frame: u64,
) -> Result<()> {
    let frame_delta = Duration::from_millis(50);
    let clock = Clock::of_fixed_step(0, frame, frame_delta, 20.0);
    let at_size = roles_at(size());
    let roles = roles_only(|role: &InheritedRole| match role {
        InheritedRole::Clock(role) => Ok(vec![Data::Value(clock.value_of(*role))]),
        role => at_size(EntryParameter::Role(role)),
    });
    runtime
        .step::<Await>(simulation, &roles, None)?
        .into_done()
        .unwrap();
    runtime
        .render::<Await>(simulation, &roles, None)?
        .into_done()
        .unwrap();
    Ok(())
}

/// How many steps the scene ran, which index its substeps.
fn scene_steps(simulation: &Simulation) -> u64 {
    let state = &simulation.state;
    let scene = state
        .call_steps
        .keys()
        .find(|path| !path.is_entry())
        .unwrap();
    state.steps_of(scene)
}

/// Frame 0 runs one substep; each frame of 50 ms after it, 5 at 100 Hz.
#[test]
fn a_frame_runs_as_many_substeps_as_its_delta_takes() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_a_min_rate(100.0, 0))
        .unwrap();
    step_and_render_frame(&mut runtime, &mut simulation, 0).unwrap();
    assert_eq!(scene_steps(&simulation), 1);
    for frame in 1..4 {
        step_and_render_frame(&mut runtime, &mut simulation, frame).unwrap();
    }
    assert_eq!(scene_steps(&simulation), 16);
}

/// An edit moving the call to another op after a single frame - a
/// recompile on every keystroke - still runs the next frame's substeps,
/// counted on from the previous simulation's.
#[test]
fn a_recompile_after_one_frame_runs_the_next_frame_substeps() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(calling_a_state_at_a_min_rate(100.0, 0))
        .unwrap();
    step_and_render_frame(&mut runtime, &mut previous, 0).unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_a_min_rate(100.0, 2))
        .unwrap();
    simulation.take_state_from(previous).unwrap();
    step_and_render_frame(&mut runtime, &mut simulation, 1).unwrap();
    assert_eq!(scene_steps(&simulation), 6);
}

/// A fixed rate's schedule is dropped by a recompile placing the call at
/// another rate: back at a fixed rate, it ticks at once rather than
/// catching up on the ticks its old schedule had due.
#[test]
fn a_recompile_to_another_rate_drops_the_tick_schedule() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut fixed = runtime
        .instantiate(super::fixed_rate::calling_a_state_at_10_hertz(0))
        .unwrap();
    // Ticks at 0 and 100 ms, the next one due at 200 ms.
    for frame in 0..3 {
        step_and_render_frame(&mut runtime, &mut fixed, frame).unwrap();
    }
    let mut substepped = runtime
        .instantiate(calling_a_state_at_a_min_rate(100.0, 0))
        .unwrap();
    substepped.take_state_from(fixed).unwrap();
    for frame in 3..7 {
        step_and_render_frame(&mut runtime, &mut substepped, frame).unwrap();
    }
    assert_eq!(scene_steps(&substepped), 2 + 4 * 5);
    let mut fixed_again = runtime
        .instantiate(super::fixed_rate::calling_a_state_at_10_hertz(0))
        .unwrap();
    fixed_again.take_state_from(substepped).unwrap();
    // At 350 ms: one tick, not the two at 200 and 300 ms.
    step_and_render_frame(&mut runtime, &mut fixed_again, 7).unwrap();
    assert_eq!(scene_steps(&fixed_again), 2 + 4 * 5 + 1);
}

/// A minimum rate of 0 Hz asks for no substep: one step a frame, whatever
/// its delta.
#[test]
fn a_min_rate_of_zero_steps_once_a_frame() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_a_min_rate(0.0, 0))
        .unwrap();
    for frame in 0..3 {
        step_and_render_frame(&mut runtime, &mut simulation, frame).unwrap();
    }
    assert_eq!(scene_steps(&simulation), 3);
}

/// The higher of the rate and its floor, read each frame: 5 substeps of a
/// 50 ms frame at 100 Hz, whichever of the two says it.
#[test]
fn a_min_rate_substeps_at_the_higher_of_its_rate_and_its_floor() {
    for (rate, floor) in [(0.0, 100.0), (100.0, 20.0)] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(calling_a_state_at_a_floored_min_rate(
                rate,
                Some(floor),
                None,
                0,
            ))
            .unwrap();
        step_and_render_frame(&mut runtime, &mut simulation, 0).unwrap();
        step_and_render_frame(&mut runtime, &mut simulation, 1).unwrap();
        assert_eq!(
            scene_steps(&simulation),
            1 + 5,
            "{rate} Hz, floor {floor} Hz"
        );
    }
}

/// A negative or NaN rate is an error, though its floor is higher: the
/// floor never hides it.
#[test]
fn a_rate_below_zero_or_nan_is_an_error_whatever_its_floor() {
    for rate in [-5.0, f64::NAN] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(calling_a_state_at_a_floored_min_rate(
                rate,
                Some(100.0),
                None,
                0,
            ))
            .unwrap();
        assert!(
            step_and_render_frame(&mut runtime, &mut simulation, 0).is_err(),
            "{rate} Hz"
        );
    }
}

/// A live frame its cap cuts into substeps longer than one period warns,
/// located on the UiNode placing the call, as an error crossing it is.
#[test]
fn a_capped_frame_warns_on_the_node_placing_the_call() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_a_floored_min_rate(
            100.0,
            None,
            NonZeroU32::new(1),
            0,
        ))
        .unwrap();
    let warnings = live_step_warnings(&mut runtime, &mut simulation, 1);
    assert!(!warnings.is_empty());
    for warning in warnings {
        assert_eq!(warning.find_all::<AuthoredId>(), [&AuthoredId::new(0, 1)]);
    }
}

/// A capped frame warns though the call's output is the one it kept from
/// the frame before, its callee showing a constant: the plan warns, not
/// the output.
#[test]
fn a_capped_frame_warns_though_the_call_output_is_kept() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_a_floored_min_rate(
            100.0,
            None,
            NonZeroU32::new(1),
            0,
        ))
        .unwrap();
    // One substep, of no delta.
    assert!(live_step_warnings(&mut runtime, &mut simulation, 0).is_empty());
    for frame in 1..3 {
        assert!(
            !live_step_warnings(&mut runtime, &mut simulation, frame).is_empty(),
            "frame {frame}"
        );
    }
}

/// A call capped in each substep of another call warns, though a substep
/// gives no output: located on both UiNodes, the outermost last.
#[test]
fn a_call_capped_inside_a_substep_warns_on_both_nodes() {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    // 1000 Hz in a substep of 10 ms takes 10 substeps, capped to 1.
    let inner = calling_at_a_min_rate(
        scene,
        false,
        AuthoredId::new(0, 2),
        1000.0,
        NonZeroU32::new(1),
    );
    let inner = functions.add(inner).unwrap();
    let outer = calling_at_a_min_rate(inner, true, AuthoredId::new(0, 1), 100.0, None);
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(outer).unwrap()))
        .unwrap();
    let warnings = live_step_warnings(&mut runtime, &mut simulation, 1);
    assert!(!warnings.is_empty());
    for warning in warnings {
        assert_eq!(
            warning.find_all::<AuthoredId>(),
            [&AuthoredId::new(0, 2), &AuthoredId::new(0, 1)]
        );
    }
}

/// A function of the four parts of a clock calling `callee`, placed by
/// `call_site`, at a minimum rate of `min_rate_in_hertz`, a live frame
/// running at most `max_substeps_per_frame` substeps, and passing it the
/// clock's parts when it `passes_the_clock`.
fn calling_at_a_min_rate(
    callee: DataFunctionId,
    passes_the_clock: bool,
    call_site: AuthoredId,
    min_rate_in_hertz: f64,
    max_substeps_per_frame: Option<NonZeroU32>,
) -> DataFunctionCode {
    let mut pool = Pool::default();
    let min_rate = constant(
        &mut pool,
        Value::Frequency(FrequencyValue(min_rate_in_hertz)),
    );
    let clock = clock_parameters();
    DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: callee,
            arguments: (0..clock.len())
                .filter(|_| passes_the_clock)
                .map(|index| UntypedInputPin {
                    from: Operand::Parameter(index),
                })
                .collect(),
            call_site: Some(UiNodePath::of_ui_node(call_site)),
            rate: CallRate::Min(MinRate {
                rate: InputPin::new(min_rate),
                floor: None,
                max_substeps_per_frame,
                current_time: InputPin::new(Operand::Parameter(0)),
                frame_delta: InputPin::new(Operand::Parameter(1)),
                frame_rate: InputPin::new(Operand::Parameter(2)),
                time_jump: InputPin::new(Operand::Parameter(3)),
            }),
        })],
        parameters: clock,
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        constants: pool.constants,
        ..DataFunctionCode::default()
    }
}

/// Steps frame `frame` of a clock moving 50 ms a frame, live: the warnings
/// it leaves.
fn live_step_warnings(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    frame: u64,
) -> Vec<Error> {
    let clock = Clock::of_fixed_step(0, frame, Duration::from_millis(50), 20.0);
    let at_size = roles_at(size());
    let roles = roles_only(|role: &InheritedRole| match role {
        InheritedRole::Clock(role) => Ok(vec![Data::Value(clock.value_of(*role))]),
        role => at_size(EntryParameter::Role(role)),
    });
    runtime
        .step::<crate::jobs::Live>(simulation, &roles, None)
        .unwrap();
    simulation.warnings()
}

/// A call failing while it is decided - its minimum rate below 0 - fails
/// the op reading it, which the run reaches: the error names the call, not
/// its reader.
#[test]
fn a_call_failing_while_decided_is_named_in_its_reader_s_error() {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let mut placing = DataFunction::from(calling_at_a_min_rate(
        scene,
        false,
        AuthoredId::new(0, 1),
        -1.0,
        None,
    ));
    placing
        .code
        .operations
        .push(Operation::ImageSize(OpImageSize {
            image: InputPin::new(output_of(0)),
        }));
    placing.code.outputs = vec![DataFunctionOutput::untyped(output_of(1))];
    placing.origins = ["the call", "its reader"]
        .map(|label| OpOrigin {
            label: Some(label.to_owned()),
            ui_node: None,
        })
        .into();
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(placing).unwrap()))
        .unwrap();
    let error = step_and_render_frame(&mut runtime, &mut simulation, 0)
        .unwrap_err()
        .to_string();
    assert!(error.contains("the call"), "{error}");
    assert!(!error.contains("its reader"), "{error}");
}

/// A call at a minimum rate inside a scene its caller calls every frame,
/// passing its callee an image the scene makes at its render size: its
/// substeps read their argument while the call is decided, so the scene's
/// caller gives it the render size's data, not only its key.
#[test]
fn a_substepped_call_inside_a_call_reads_what_it_passes() {
    let mut functions = ExecutableBuilder::new();
    let mut scene = DataFunctionCode {
        operations: vec![Operation::StateWrite(OpStateWrite {
            seed_arguments: Vec::new(),
            id: StateId(7),
            next: UntypedInputPin {
                from: Operand::Parameter(0),
            },
        })],
        parameters: BTreeMap::from([(0, Parameter::new(DataType::COLOR_IMAGE))]),
        outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
        ..DataFunctionCode::default()
    };
    declare_image_state(&mut functions, &mut scene, StateId(7), red());
    let scene = functions.add(scene).unwrap();
    let render_size = clock_parameters().len();
    let parameters = || {
        let mut parameters = clock_parameters();
        parameters.insert(render_size, render_size_parameter());
        parameters
    };
    let mut pool = Pool::default();
    let color = constant(&mut pool, green());
    let min_rate = constant(&mut pool, Value::Frequency(FrequencyValue(100.0)));
    let substepping = DataFunctionCode {
        operations: vec![
            flat_color(color, Operand::Parameter(render_size)),
            Operation::Call(OpCall {
                function: scene,
                arguments: vec![UntypedInputPin { from: output_of(0) }],
                call_site: Some(UiNodePath::of_ui_node(AuthoredId::new(0, 1))),
                rate: CallRate::Min(MinRate {
                    rate: InputPin::new(min_rate),
                    floor: None,
                    max_substeps_per_frame: None,
                    current_time: InputPin::new(Operand::Parameter(0)),
                    frame_delta: InputPin::new(Operand::Parameter(1)),
                    frame_rate: InputPin::new(Operand::Parameter(2)),
                    time_jump: InputPin::new(Operand::Parameter(3)),
                }),
            }),
        ],
        parameters: parameters(),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    let substepping = functions.add(substepping).unwrap();
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: substepping,
            arguments: (0..=render_size)
                .map(|index| UntypedInputPin {
                    from: Operand::Parameter(index),
                })
                .collect(),
            call_site: Some(UiNodePath::of_ui_node(AuthoredId::new(0, 2))),
            rate: CallRate::EveryFrame,
        })],
        parameters: parameters(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    for frame in 0..3 {
        step_and_render_frame(&mut runtime, &mut simulation, frame).unwrap();
    }
    // The scene's, its caller stepping once a frame.
    let most_steps = (simulation.state.call_steps.keys())
        .map(|path| simulation.state.steps_of(path))
        .max();
    assert_eq!(most_steps, Some(1 + 2 * 5));
}

//! A call stepping its callee at a fixed rate (`FixedRate`): its ticks fall
//! on its caller's clock, whatever the frame rate.

use super::*;
use crate::AuthoredId;
use crate::Clock;
use crate::UiNodePath;
use crate::operations::{CallRate, FixedRate};
use slots::prelude::FrequencyValue;
use slots::{ClockRole, SlotType};
use std::time::Duration;

/// An executable whose entry runs `unrelated_ops_before` flat colors, then calls
/// `scene_with_a_state`, which writes its state each step, at 10 Hz on the
/// entry's clock, placed by UiNode 1.
pub(super) fn calling_a_state_at_10_hertz(unrelated_ops_before: usize) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let clock_parameter = |role: ClockRole| Parameter {
        data_type: DataType::Slot(SlotType::single(role.value_type())),
        role: Some(Role::Inherited(InheritedRole::Clock(role))),
        role_part: 0,
        name: None,
    };
    let mut pool = Pool::default();
    let rate = constant(&mut pool, Value::Frequency(FrequencyValue(10.0)));
    let entry = DataFunctionCode {
        parameters: BTreeMap::from([
            (0, clock_parameter(ClockRole::CurrentTime)),
            (1, clock_parameter(ClockRole::TimeJump)),
        ]),
        operations: unrelated_flat_colors(&mut pool, unrelated_ops_before)
            .chain([Operation::Call(OpCall {
                function: scene,
                arguments: vec![],
                call_site: Some(UiNodePath::of_ui_node(AuthoredId::new(0, 1))),
                rate: CallRate::Fixed(FixedRate {
                    rate: InputPin::new(rate),
                    max_ticks_per_frame: None,
                    current_time: InputPin::new(Operand::Parameter(0)),
                    time_jump: InputPin::new(Operand::Parameter(1)),
                }),
            })])
            .collect(),
        outputs: vec![DataFunctionOutput::untyped(output_of(unrelated_ops_before))],
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

fn unrelated_flat_colors(pool: &mut Pool, count: usize) -> impl Iterator<Item = Operation> {
    let color = constant(pool, green());
    let size = constant(pool, Value::ImageSize(ImageSizeValue(size())));
    (0..count).map(move |_| flat_color(color, size))
}

/// Steps then renders frame `frame` of a clock moving `frame_delta` a
/// frame, checking the scene's output: its state's red.
fn step_and_render_frame(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    frame: u64,
    frame_delta: Duration,
) {
    let clock = Clock::of_fixed_step(0, frame, frame_delta, 1.0 / frame_delta.as_secs_f64());
    let at_size = roles_at(size());
    let roles = roles_only(|role: &InheritedRole| match role {
        InheritedRole::Clock(role) => Ok(vec![Data::Value(clock.value_of(*role))]),
        role => at_size(EntryParameter::Role(role)),
    });
    runtime
        .step::<Await>(simulation, &roles, None)
        .unwrap()
        .into_done()
        .unwrap();
    let image = only_image(
        runtime
            .render::<Await>(simulation, &roles, None)
            .unwrap()
            .into_done()
            .unwrap(),
    );
    assert_eq!(first_pixel(runtime, &image), [255, 0, 0, 255]);
}

/// How many steps the scene ran.
fn scene_steps(simulation: &Simulation) -> u64 {
    let state = &simulation.state;
    let scene = state
        .call_steps
        .keys()
        .find(|path| !path.is_entry())
        .unwrap();
    state.steps_of(scene)
}

/// A second of frames ticks a 10 Hz scene 10 times, at 20 frames per second
/// as at 40.
#[test]
fn a_fixed_rate_call_ticks_as_often_whatever_the_frame_rate() {
    for (frames, frame_delta) in [
        (20, Duration::from_millis(50)),
        (40, Duration::from_millis(25)),
    ] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(calling_a_state_at_10_hertz(0)).unwrap();
        for frame in 0..frames {
            step_and_render_frame(&mut runtime, &mut simulation, frame, frame_delta);
        }
        assert_eq!(scene_steps(&simulation), 10);
    }
}

/// An edit moving the call to another op keeps when it ticks next: it does
/// not start ticking again from its first tick.
#[test]
fn a_recompile_keeps_when_a_fixed_rate_call_ticks_next() {
    let frame_delta = Duration::from_millis(50);
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime.instantiate(calling_a_state_at_10_hertz(0)).unwrap();
    for frame in 0..3 {
        step_and_render_frame(&mut runtime, &mut previous, frame, frame_delta);
    }
    assert_eq!(scene_steps(&previous), 2);
    let mut simulation = runtime.instantiate(calling_a_state_at_10_hertz(2)).unwrap();
    simulation.take_state_from(previous).unwrap();
    // At 150 ms, between two ticks.
    step_and_render_frame(&mut runtime, &mut simulation, 3, frame_delta);
    assert_eq!(scene_steps(&simulation), 2);
    step_and_render_frame(&mut runtime, &mut simulation, 4, frame_delta);
    assert_eq!(scene_steps(&simulation), 3);
}

//! A call stepping its callee at a fixed rate (`FixedRate`): its ticks fall
//! on its caller's clock, whatever the frame rate.

use super::*;
use crate::Clock;
use crate::operations::FixedRate;
use slots::{ClockRole, SlotType};
use std::time::Duration;

/// A module whose entry calls `scene_with_a_state`, which writes its state
/// each step, at 10 Hz on the entry's clock.
fn calling_a_state_at_10_hertz() -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let clock_parameter = |role: ClockRole| Parameter {
        data_type: DataType::Slot(SlotType::single(role.type_kind())),
        role: Some(Role::Inherited(InheritedRole::Clock(role))),
    };
    let entry = Function {
        parameters: BTreeMap::from([
            (0, clock_parameter(ClockRole::CurrentTime)),
            (1, clock_parameter(ClockRole::TimeJump)),
        ]),
        operations: vec![Operation::Call(OpCall {
            label: None,
            function: scene,
            arguments: vec![],
            placed_by: None,
            fixed_rate: Some(FixedRate {
                period: Duration::from_millis(100),
                max_ticks_per_frame: None,
                current_time: InputPin::new(Operand::Parameter(0)),
                time_jump: InputPin::new(Operand::Parameter(1)),
                clock_parameters: vec![],
                tick_progress_parameters: vec![],
            }),
        })],
        output: Some(FunctionOutput::untyped(output_of(0))),
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// How many steps the scene ran over `frames` frames `frame_delta` apart,
/// each stepped then rendered.
fn scene_steps_over(frames: u64, frame_delta: Duration) -> u64 {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(calling_a_state_at_10_hertz()).unwrap();
    let mut blackboard = Blackboard::default();
    for frame in 0..frames {
        let clock = Clock::of_fixed_step(frame, frame_delta, 1.0 / frame_delta.as_secs_f64());
        let at_size = roles_at(size());
        let roles = |role: &InheritedRole| match role {
            InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
            role => at_size(role),
        };
        runtime
            .step::<Await>(&mut simulation, &mut blackboard, &roles, None)
            .unwrap()
            .into_done()
            .unwrap();
        let image = runtime
            .render::<Await>(&simulation, &blackboard, &roles, None)
            .unwrap()
            .into_done()
            .unwrap()
            .unwrap();
        assert_eq!(first_pixel(&mut runtime, &image), [255, 0, 0, 255]);
    }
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
    assert_eq!(scene_steps_over(20, Duration::from_millis(50)), 10);
    assert_eq!(scene_steps_over(40, Duration::from_millis(25)), 10);
}

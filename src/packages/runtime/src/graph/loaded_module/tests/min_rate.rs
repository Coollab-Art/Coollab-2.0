//! A call stepping its callee every frame in substeps of at most one over a
//! least rate (`Substeps`): as many as each frame's delta takes, counted on
//! across frames and across a recompile.

use super::*;
use crate::Clock;
use crate::NodeId;
use crate::operations::{CallRate, Substeps};
use slots::{ClockRole, SlotType};
use std::time::Duration;

/// A module whose entry runs `unrelated_ops_before` flat colors, then calls
/// `scene_with_a_state`, which writes its state each step, every frame in
/// substeps of at least `min_rate_in_hertz`, placed by UiNode 1.
fn calling_a_state_at_least_at(min_rate_in_hertz: f64, unrelated_ops_before: usize) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let clock_roles = [
        ClockRole::CurrentTime,
        ClockRole::FrameDelta,
        ClockRole::FrameRate,
        ClockRole::TimeJump,
    ];
    let parameters = clock_roles.iter().enumerate().map(|(index, &role)| {
        let parameter = Parameter {
            data_type: DataType::Slot(SlotType::single(role.type_kind())),
            role: Some(Role::Inherited(InheritedRole::Clock(role))),
            name: None,
        };
        (index, parameter)
    });
    let mut pool = Pool::default();
    let min_rate = constant(
        &mut pool,
        Value::Frequency(FrequencyValue(min_rate_in_hertz)),
    );
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let entry = Function {
        parameters: parameters.collect(),
        operations: (0..unrelated_ops_before)
            .map(|_| flat_color(color, size))
            .chain([Operation::Call(OpCall {
                label: None,
                function: scene,
                arguments: vec![],
                placed_by: Some(NodeId::new(0, 1)),
                rate: CallRate::AtLeast(Substeps {
                    min_rate: InputPin::new(min_rate),
                    current_time: InputPin::new(Operand::Parameter(0)),
                    frame_delta: InputPin::new(Operand::Parameter(1)),
                    frame_rate: InputPin::new(Operand::Parameter(2)),
                    time_jump: InputPin::new(Operand::Parameter(3)),
                }),
            })])
            .collect(),
        outputs: vec![FunctionOutput::untyped(output_of(unrelated_ops_before))],
        constants: pool.constants,
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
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
        InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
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

/// The scene's steps: how many it ran, and its next substep's index.
fn scene_steps(simulation: &Simulation) -> (u64, i64) {
    let state = &simulation.state;
    let (path, steps) = state
        .call_steps
        .iter()
        .find(|(path, _)| !path.is_entry())
        .unwrap();
    (state.steps_of(path), steps.next_substep_index)
}

/// Frame 0 runs one substep; each frame of 50 ms after it, 5 at 100 Hz.
#[test]
fn a_frame_runs_as_many_substeps_as_its_delta_takes() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_least_at(100.0, 0))
        .unwrap();
    step_and_render_frame(&mut runtime, &mut simulation, 0).unwrap();
    assert_eq!(scene_steps(&simulation), (1, 1));
    for frame in 1..4 {
        step_and_render_frame(&mut runtime, &mut simulation, frame).unwrap();
    }
    assert_eq!(scene_steps(&simulation), (16, 16));
}

/// An edit moving the call to another op keeps its substep index running
/// on: it does not count its substeps again from 0.
#[test]
fn a_recompile_keeps_the_substep_index() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(calling_a_state_at_least_at(100.0, 0))
        .unwrap();
    for frame in 0..2 {
        step_and_render_frame(&mut runtime, &mut previous, frame).unwrap();
    }
    let mut simulation = runtime
        .instantiate(calling_a_state_at_least_at(100.0, 2))
        .unwrap();
    simulation.take_state_from(previous).unwrap();
    step_and_render_frame(&mut runtime, &mut simulation, 2).unwrap();
    assert_eq!(scene_steps(&simulation), (11, 11));
}

#[test]
fn a_least_rate_of_zero_fails_the_step() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_state_at_least_at(0.0, 0))
        .unwrap();
    assert!(step_and_render_frame(&mut runtime, &mut simulation, 0).is_err());
}

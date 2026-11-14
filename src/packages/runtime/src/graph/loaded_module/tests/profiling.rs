use super::*;
use crate::{OpOutcome, OpProfiler, OpSample, SampleId};

/// Steps one frame, measured into `profiler`, and the step's samples.
fn profiled_step<'a>(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
    profiler: &'a mut OpProfiler,
) -> &'a [OpSample] {
    runtime
        .step_by::<Await>(
            simulation,
            blackboard,
            Duration::from_millis(16),
            Some(size()),
            Some(profiler),
        )
        .unwrap()
        .into_done()
        .unwrap();
    &profiler.latest(PullKind::Step).unwrap().samples
}

fn outcome_of(samples: &[OpSample], op: usize) -> OpOutcome {
    samples
        .iter()
        .find(|sample| sample.id.op == OpIndex(op) && sample.id.call_path == CallPath::entry())
        .map(|sample| sample.outcome)
        .unwrap_or_else(|| panic!("no sample of op {op} in {samples:?}"))
}

/// What re-evaluating an unchanged frame must cost: nothing runs, the output
/// is served, and what it is made of is not even asked for.
#[test]
fn a_frame_that_changed_nothing_runs_nothing_and_serves_its_output() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(module_of(constant_size_variable_color())).unwrap();
    let mut blackboard = system_blackboard();
    set(
        &mut blackboard,
        "tint",
        ValueWithMetadata::Color(
            ColorValue {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            ColorMetadata::default(),
        ),
    );
    let mut profiler = OpProfiler::new();
    let first = profiled_step(&mut runtime, &mut simulation, &mut blackboard, &mut profiler);
    // The output ran, on the size the warm-up published.
    assert_eq!(outcome_of(first, 2), OpOutcome::Executed);
    assert_eq!(outcome_of(first, 1), OpOutcome::CacheHit);
    assert_eq!(outcome_of(first, 0), OpOutcome::NotPulled);

    let second = profiled_step(&mut runtime, &mut simulation, &mut blackboard, &mut profiler);
    assert_eq!(outcome_of(second, 2), OpOutcome::CacheHit);
    assert!(
        second.iter().all(|sample| sample.outcome != OpOutcome::Executed),
        "{second:?}"
    );
    let output = SampleId {
        function: simulation.loaded.module().entry(),
        op: OpIndex(2),
        call_path: CallPath::entry(),
    };
    assert_eq!(profiler.cpu_statistics(&output).unwrap().runs, 1);
}

#[test]
fn a_scene_the_switcher_does_not_show_has_no_sample() {
    let (module, hidden) = switcher_hiding_a_missing_file();
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(module).unwrap();
    let mut profiler = OpProfiler::new();
    let samples = profiled_step(
        &mut runtime,
        &mut simulation,
        &mut system_blackboard(),
        &mut profiler,
    );
    assert!(samples.iter().all(|sample| sample.id.function != hidden), "{samples:?}");
}

/// One function called from two places is two rows: each call's cost is its
/// own.
#[test]
fn two_calls_of_one_function_give_two_samples() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(two_calls_of_one_scene()).unwrap();
    let mut profiler = OpProfiler::new();
    let samples = profiled_step(
        &mut runtime,
        &mut simulation,
        &mut system_blackboard(),
        &mut profiler,
    );
    let state_writes: Vec<&OpSample> = samples
        .iter()
        .filter(|sample| sample.kind == "State Write")
        .collect();
    assert_eq!(state_writes.len(), 2, "{samples:?}");
    assert_ne!(state_writes[0].id.call_path, state_writes[1].id.call_path);
}

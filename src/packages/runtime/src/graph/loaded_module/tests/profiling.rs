use super::*;
use crate::NodeId;
use crate::{
    Counter, OpCallId, OpOutcome, OpProfiler, OpSample, OperationKind, PullGpuTime, PullOutcome,
    PullProfile,
};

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
    let mut simulation = runtime
        .instantiate(module_of(constant_size_variable_color()))
        .unwrap();
    let mut blackboard = Blackboard::default();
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
    let first = profiled_step(
        &mut runtime,
        &mut simulation,
        &mut blackboard,
        &mut profiler,
    );
    // The output ran, on the size the warm-up published.
    assert_eq!(outcome_of(first, 2), OpOutcome::Executed);
    assert_eq!(outcome_of(first, 1), OpOutcome::CacheHit);
    assert_eq!(outcome_of(first, 0), OpOutcome::NotPulled);

    let (counted, second) = counted(&mut runtime, |runtime| {
        profiled_step(runtime, &mut simulation, &mut blackboard, &mut profiler)
    });
    assert_eq!(counted.get(Counter::OpsExecuted), 0);
    assert!(counted.get(Counter::CacheHits) > 0);
    assert_eq!(outcome_of(second, 2), OpOutcome::CacheHit);
    assert!(
        second
            .iter()
            .all(|sample| sample.outcome != OpOutcome::Executed),
        "{second:?}"
    );
    let output = OpCallId {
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
        &mut Blackboard::default(),
        &mut profiler,
    );
    assert!(
        samples.iter().all(|sample| sample.id.function != hidden),
        "{samples:?}"
    );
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
        &mut Blackboard::default(),
        &mut profiler,
    );
    let state_writes: Vec<&OpSample> = samples
        .iter()
        .filter(|sample| sample.kind == OperationKind::StateWrite)
        .collect();
    assert_eq!(state_writes.len(), 2, "{samples:?}");
    assert_ne!(state_writes[0].id.call_path, state_writes[1].id.call_path);
}

/// wgpu counts only with its `counters` feature: without it, every number
/// of the report is zero.
#[test]
fn the_resource_report_counts_what_a_frame_holds() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_of(color_at_render_size(red())))
        .unwrap();
    let image = step_and_render(&mut runtime, &mut simulation, &mut Blackboard::default());
    runtime.to_gpu_texture(&image).unwrap();
    let report = runtime.gpu_resource_report();
    // Not `textures`: some backends leave that count at zero.
    assert!(report.texture_bytes > 0 && report.buffers > 0, "{report:?}");
}

/// A benchmark's warm first frame: the shader is found, the image made again.
#[test]
fn keeping_only_device_objects_keeps_the_shader_and_drops_the_image() {
    let mut runtime = Runtime::new_headless().unwrap();
    let shader = module_of(shader_module_function(
        "@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }",
    ));
    let image = module_of(constant_size_variable_color());
    let _caches_the_shader = runtime.instantiate(shader.clone()).unwrap();
    let mut blackboard = Blackboard::default();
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
    let mut with_image = runtime.instantiate(image.clone()).unwrap();
    step_and_render(&mut runtime, &mut with_image, &mut blackboard);

    runtime.keep_only_device_objects_in_cache();
    assert_eq!(runtime.instantiate(shader).unwrap().loaded.warmed_ops(), []);
    assert!(
        !runtime
            .instantiate(image)
            .unwrap()
            .loaded
            .warmed_ops()
            .is_empty()
    );
}

/// A UiNode's cost is its call and everything its scene runs, charged to the
/// UiNode that placed it; the flat colors no UiNode placed are nobody's.
#[test]
fn each_placed_scene_costs_its_node() {
    let module = super::carry_over::placing(&[11, 22], 2);
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(module).unwrap();
    let mut profiler = OpProfiler::new();
    let samples = profiled_step(
        &mut runtime,
        &mut simulation,
        &mut Blackboard::default(),
        &mut profiler,
    )
    .to_vec();
    let profile = PullProfile {
        index: 0,
        kind: PullKind::Step,
        outcome: PullOutcome::Ran,
        samples,
        reused_calls: Vec::new(),
        total_cpu_time: std::time::Duration::ZERO,
        gpu_time: PullGpuTime::Untimed,
    };
    let costs = profile.cost_by_node();
    assert_eq!(
        costs.keys().copied().collect::<Vec<_>>(),
        [NodeId::new(0, 11), NodeId::new(0, 22)]
    );
    // Each UiNode's own call op, in the entry, is its, as are its scene's ops.
    for node in [NodeId::new(0, 11), NodeId::new(0, 22)] {
        let placed: Vec<&OpSample> = profile
            .samples
            .iter()
            .filter(|sample| sample.placed_by == Some(node))
            .collect();
        assert!(
            placed
                .iter()
                .any(|sample| sample.kind == OperationKind::Call),
            "{placed:?}"
        );
        assert!(
            placed
                .iter()
                .any(|sample| sample.kind != OperationKind::Call),
            "{placed:?}"
        );
    }
}

/// A reused call decides nothing, so it has no sample: the profile names it,
/// at the entry as below it, rather than listing none of its ops.
#[test]
fn a_reused_call_is_named_by_the_profile() {
    let mut functions = ModuleBuilder::new();
    let scene = functions.add(color_at_render_size(red())).unwrap();
    let mut pool = Pool::default();
    let tinted = variable(&mut pool, "tint");
    let entry = Function {
        operations: vec![
            Operation::Call(OpCall {
                label: None,
                function: scene,
                arguments: vec![UntypedInputPin {
                    from: Operand::Parameter(0),
                }],
                placed_by: Some(NodeId::new(0, 7)),
                fixed_rate: None,
            }),
            Operation::ImageSize(OpImageSize {
                label: None,
                image: InputPin::new(output_of(0)),
            }),
            flat_color(tinted, output_of(1)),
        ],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(2))],
        ..Function::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    let mut blackboard = Blackboard::default();
    let mut profiler = OpProfiler::new();
    let mut step_with_tint = |blue: f64| {
        set(
            &mut blackboard,
            "tint",
            ValueWithMetadata::Color(
                ColorValue {
                    r: 1.0,
                    g: 0.0,
                    b: blue as f32,
                    a: 1.0,
                },
                ColorMetadata::default(),
            ),
        );
        profiled_step(
            &mut runtime,
            &mut simulation,
            &mut blackboard,
            &mut profiler,
        );
        profiler.latest(PullKind::Step).unwrap().clone()
    };
    for _ in 0..3 {
        step_with_tint(0.0);
    }
    let still = step_with_tint(0.0);
    assert_eq!(still.outcome, PullOutcome::Reused, "{still:?}");
    assert!(still.samples.is_empty());

    let moved = step_with_tint(1.0);
    assert_eq!(moved.outcome, PullOutcome::Ran);
    assert!(moved.has_executed_any());
    assert_eq!(moved.reused_calls, [Some(NodeId::new(0, 7))]);
}

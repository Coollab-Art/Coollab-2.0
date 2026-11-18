//! Calls planned from the data the pull computes: a call op is keyed by
//! what its plan decided and by its callees' outputs, so a selector, a
//! state's steps or an audio buffer computed by an op key it as precisely as
//! a constant would.

use super::*;
use crate::jobs::Live;
use crate::operations::OpPerChannel;

/// Steps one `Live` frame at `size()`.
fn live_step(runtime: &mut Runtime, simulation: &mut Simulation, blackboard: &mut Blackboard) {
    runtime
        .step_by::<Live>(
            simulation,
            blackboard,
            Duration::from_millis(16),
            &roles_at(size()),
            None,
        )
        .unwrap();
}

/// A function of one argument it never reads, outputting a red image.
fn ignoring_its_argument() -> Function {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    Function {
        operations: vec![flat_color(color, size)],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
        output: Some(FunctionOutput::untyped(output_of(0))),
        ..Function::default()
    }
}

/// A callee's output key says which arguments it read: an argument it does
/// not read moves neither the call nor what reads it.
#[test]
fn a_call_keeps_its_key_when_an_argument_its_callee_ignores_moves() {
    let mut functions = ModuleBuilder::new();
    let callee = functions.add(ignoring_its_argument()).unwrap();
    let mut pool = Pool::default();
    let argument = variable(&mut pool, "x");
    let entry = Function {
        operations: vec![Operation::Call(OpCall {
            label: None,
            function: callee,
            arguments: vec![UntypedInputPin { from: argument }],
            placed_by: None,
        })],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::new(),
        output: Some(FunctionOutput::untyped(output_of(0))),
        ..Function::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    let mut blackboard = system_blackboard();
    set_int(&mut blackboard, "x", 1);
    let before = step_and_render(&mut runtime, &mut simulation, &mut blackboard).key();
    set_int(&mut blackboard, "x", 2);
    let after = step_and_render(&mut runtime, &mut simulation, &mut blackboard).key();
    assert_eq!(after, before);
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// A switcher of two scenes selected by the variable `scene`, through an
/// op: the switcher is op 1.
fn switcher_selected_by_an_op() -> (Runtime, Simulation, Blackboard) {
    let mut scenes = ModuleBuilder::new();
    let red_scene = scenes.add(color_at_render_size(red())).unwrap();
    let green_scene = scenes.add(color_at_render_size(green())).unwrap();
    let mut pool = Pool::default();
    let selector = int_from_an_op(&mut pool, "scene");
    let reset = constant(&mut pool, Value::Bool(BoolValue(false)));
    let entry = Function {
        operations: vec![
            selector,
            Operation::Switcher(OpSwitcher {
                label: None,
                active_scene: InputPin::new(output_of(0)),
                reset_time_on_scene_change: InputPin::new(reset),
                scenes: vec![red_scene, green_scene],
                transition: None,
                roles: forwarding_render_size(Operand::Parameter(0), 2),
            }),
        ],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        output: Some(FunctionOutput::untyped(output_of(1))),
        ..Function::default()
    };
    let runtime = Runtime::new_headless().unwrap();
    let simulation = runtime
        .instantiate(Arc::new(scenes.finish(entry).unwrap()))
        .unwrap();
    let mut blackboard = system_blackboard();
    set_float(&mut blackboard, "scene", 1.0);
    (runtime, simulation, blackboard)
}

/// Selectors that wrap to the same scene show the same thing: the switcher
/// is keyed by the scene it shows, not by its selector.
#[test]
fn a_switcher_keys_the_same_for_two_selectors_wrapping_to_one_scene() {
    let (mut runtime, mut simulation, mut blackboard) = switcher_selected_by_an_op();
    let before = step_and_render(&mut runtime, &mut simulation, &mut blackboard).key();
    set_float(&mut blackboard, "scene", 3.0);
    let after = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(after.key(), before);
    assert_eq!(first_pixel(&mut runtime, &after), [0, 255, 0, 255]);
    // The selector, computed again; the switcher found.
    assert_eq!(simulation.state.executed_ops(), [OpIndex(0)]);
}

/// The step that switches scenes remembers it before keying the switcher:
/// the render after it, at the step's size, finds the step's output.
#[test]
fn a_render_right_after_a_switching_step_finds_its_output() {
    let (mut runtime, mut simulation, mut blackboard) = switcher_selected_by_an_op();
    step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    set_float(&mut blackboard, "scene", 0.0);
    step(&mut runtime, &mut simulation, &mut blackboard);
    let ran_in_the_step = executed_anywhere(&simulation);
    let shown = render_at(&mut runtime, &simulation, &blackboard, size());
    assert_eq!(executed_anywhere(&simulation), ran_in_the_step);
    assert_eq!(first_pixel(&mut runtime, &shown), [255, 0, 0, 255]);
}

/// A `Live` pull keys a switcher by what its scene outputs, its selector
/// computed by an op.
#[test]
fn a_live_switcher_selected_by_an_op_runs_nothing_when_nothing_moved() {
    let (mut runtime, mut simulation, mut blackboard) = switcher_selected_by_an_op();
    live_step(&mut runtime, &mut simulation, &mut blackboard);
    live_step(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// Each channel's volume of the audio the entry is called with, computed by
/// a body called per channel, added to `functions`.
fn volume_per_channel_in(functions: &mut ModuleBuilder) -> Function {
    let body = functions
        .add(Function {
            operations: vec![Operation::AudioVolume(OpAudioVolume {
                label: None,
                audio: InputPin::new(Operand::Parameter(0)),
            })],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::BUFFER))]),
            output: Some(FunctionOutput::untyped(output_of(0))),
            ..Function::default()
        })
        .unwrap();
    Function {
        operations: vec![Operation::PerChannel(OpPerChannel {
            roles: ForwardedRoles::default(),
            label: None,
            audio: InputPin::new(Operand::Parameter(0)),
            body,
        })],
        parameters: BTreeMap::from([(0, Parameter::new(DataType::MULTI_CHANNEL_BUFFER))]),
        output: Some(FunctionOutput::untyped(output_of(0))),
        ..Function::default()
    }
}

/// Called with the same audio, in `Live`: its channels' keys hold, and so
/// does what their bodies computed.
#[test]
fn a_live_per_channel_body_does_not_run_again_while_the_audio_is_unchanged() {
    let mut functions = ModuleBuilder::new();
    let entry = volume_per_channel_in(&mut functions);
    let runtime = Runtime::new_headless().unwrap();
    let module = LoadedModule::load(
        &runtime.handle(),
        Arc::new(functions.finish(entry).unwrap()),
        &mut SimulationState::new(),
    )
    .unwrap();
    let store = CacheStore::default();
    let mut state = SimulationState::new();
    let no_variables = Blackboard::default();
    let table = JobTable::default();
    let jobs = PullJobs::new(&table, &InlineSpawn, ModeKind::Live);
    let audio = KeyedData {
        key: Key::of(&1u64),
        data: Data::MultiChannelBuffer(
            crate::audio::MultiChannelBufferData::new(vec![
                Arc::new(vec![0.5; 4]),
                Arc::new(vec![0.25; 4]),
            ])
            .unwrap(),
        ),
    };
    let step = |state: &mut SimulationState| {
        let mut frame = FrameEncoder::with_new_belt(runtime.gpu().clone(), store.clone());
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            variables: &no_variables,
            frame: &mut frame,
            store: &store,
            audio_capture: None,
            files: &crate::files::Files::default(),
            jobs: &jobs,
            op_samples: None,
        };
        state.begin_step();
        output_of_pull(module.pull(
            StateAccess::Step(state),
            call_arguments(std::slice::from_ref(&audio)),
            &mut shared,
        ));
        lock(&state.executed).len()
    };
    assert_ne!(step(&mut state), 0);
    assert_eq!(step(&mut state), 0);
}

/// A state written the same red image every step, read the number of steps
/// the variable `steps` holds, through an op.
fn reading_a_state_steps_from_an_op() -> Arc<Module> {
    const STATE: StateId = StateId(3);
    let mut functions = ModuleBuilder::new();
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let steps = int_from_an_op(&mut pool, "steps");
    let mut entry = Function {
        operations: vec![
            flat_color(color, Operand::Parameter(0)),
            Operation::StateWrite(OpStateWrite {
                label: None,
                id: STATE,
                next: UntypedInputPin { from: output_of(0) },
            }),
            steps,
            Operation::StateRead(OpStateRead {
                label: None,
                id: STATE,
                steps_ago: InputPin::new(output_of(2)),
                roles: forwarding_render_size(Operand::Parameter(0), 1),
            }),
        ],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        output: Some(FunctionOutput::untyped(output_of(3))),
        ..Function::default()
    };
    declare_image_state(&mut functions, &mut entry, STATE, green());
    Arc::new(functions.finish(entry).unwrap())
}

/// Keyed by the entry it samples, not by the step it runs in.
#[test]
fn a_state_read_whose_steps_come_from_an_op_is_found_while_its_entry_holds() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(reading_a_state_steps_from_an_op())
        .unwrap();
    let mut blackboard = system_blackboard();
    set_float(&mut blackboard, "steps", 1.0);
    let initial = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(first_pixel(&mut runtime, &initial), [0, 255, 0, 255]);
    let written = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(first_pixel(&mut runtime, &written), [255, 0, 0, 255]);
    let again = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(again.key(), written.key());
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// A scene writing the `color` variable into its state, and showing what it
/// wrote a step ago, placed by a call.
fn calling_a_scene_delaying_a_variable() -> Arc<Module> {
    const STATE: StateId = StateId(4);
    let mut functions = ModuleBuilder::new();
    let mut pool = Pool::default();
    let color = variable(&mut pool, "color");
    let one_step = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut scene = Function {
        operations: vec![
            flat_color(color, size),
            Operation::StateWrite(OpStateWrite {
                label: None,
                id: STATE,
                next: UntypedInputPin { from: output_of(0) },
            }),
            Operation::StateRead(OpStateRead {
                label: None,
                id: STATE,
                steps_ago: InputPin::new(one_step),
                roles: forwarding_render_size(Operand::Parameter(0), 1),
            }),
        ],
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        output: Some(FunctionOutput::untyped(output_of(2))),
        ..Function::default()
    };
    declare_image_state(&mut functions, &mut scene, STATE, red());
    let scene = functions.add(scene).unwrap();
    let entry = Function {
        operations: vec![Operation::Call(OpCall {
            label: None,
            function: scene,
            arguments: vec![UntypedInputPin {
                from: Operand::Parameter(0),
            }],
            placed_by: None,
        })],
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        output: Some(FunctionOutput::untyped(output_of(0))),
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The scene's write moves while what it shows does not, the call is found:
/// a step still makes it, for the write.
#[test]
fn a_step_writes_a_called_scenes_state_while_the_call_is_found() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(calling_a_scene_delaying_a_variable())
        .unwrap();
    let mut blackboard = system_blackboard();
    set(
        &mut blackboard,
        "color",
        ValueWithMetadata::Color(GREEN_COLOR, ColorMetadata::default()),
    );
    for _ in 0..3 {
        step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    }
    let blue = ColorValue {
        r: 0.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    };
    set(
        &mut blackboard,
        "color",
        ValueWithMetadata::Color(blue, ColorMetadata::default()),
    );
    step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    let shown = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(first_pixel(&mut runtime, &shown), [0, 0, 255, 255]);
}

const GREEN_COLOR: ColorValue = ColorValue {
    r: 0.0,
    g: 1.0,
    b: 0.0,
    a: 1.0,
};

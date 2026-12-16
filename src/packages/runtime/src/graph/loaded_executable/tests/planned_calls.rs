//! Calls planned from the data the pull computes: a call op is keyed by
//! what its plan decided and by its callees' outputs, so a selector, a
//! state's steps or an audio buffer computed by an op key it as precisely as
//! a constant would.

use super::*;
use crate::jobs::Live;

/// Steps one `Live` frame at `size()`.
fn live_step(runtime: &mut Runtime, simulation: &mut Simulation) {
    runtime
        .step::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
}

/// A function of one argument it never reads, outputting a red image.
fn ignoring_its_argument() -> DataFunctionCode {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    DataFunctionCode {
        operations: vec![flat_color(color, size)],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    }
}

/// A callee's output key says which arguments it read: an argument it does
/// not read moves neither the call nor what reads it.
#[test]
fn a_call_keeps_its_key_when_an_argument_its_callee_ignores_moves() {
    let mut functions = ExecutableBuilder::new();
    let callee = functions.add(ignoring_its_argument()).unwrap();
    let mut pool = Pool::default();
    let argument = stored(&mut pool, "x", DataType::INTEGER);
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: callee,
            arguments: vec![UntypedInputPin { from: argument }],
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    set_int(&mut simulation, "x", 1);
    let before = step_and_render(&mut runtime, &mut simulation).key();
    set_int(&mut simulation, "x", 2);
    let after = step_and_render(&mut runtime, &mut simulation).key();
    assert_eq!(after, before);
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// A switcher of two scenes selected by the selection `scene`, through an op:
/// the switcher is op 1.
fn switcher_selected_by_an_op() -> (Runtime, Simulation) {
    let mut scenes = ExecutableBuilder::new();
    let red_scene = scenes.add(color_at_render_size(red())).unwrap();
    let green_scene = scenes.add(color_at_render_size(green())).unwrap();
    let mut pool = Pool::default();
    let selector = selection_from_an_op(&mut pool, "scene");
    let entry = DataFunctionCode {
        operations: vec![
            selector,
            Operation::Switcher(switcher_op(
                &mut scenes,
                &mut pool,
                output_of(0),
                vec![red_scene, green_scene],
                forwarding_render_size(Operand::Parameter(0), 2),
            )),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        ..DataFunctionCode::default()
    };
    let runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(scenes.finish(entry).unwrap()))
        .unwrap();
    select(&mut simulation, "scene", 1);
    (runtime, simulation)
}

/// Two selections naming the same column show the same thing: the switcher
/// is keyed by the scene it shows, not by its selection.
#[test]
fn a_switcher_keys_the_same_for_two_selections_naming_one_column() {
    let (mut runtime, mut simulation) = switcher_selected_by_an_op();
    let before = step_and_render(&mut runtime, &mut simulation).key();
    // The column's label, at another int: a value saved before the columns moved.
    let stale = EnumOption {
        as_int: 7,
        as_string: column_label(1),
        shown_as: None,
    };
    set(
        &mut simulation,
        "scene",
        Value::Enum(EnumValue::from_option(&stale)),
    );
    let after = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(after.key(), before);
    assert_eq!(first_pixel(&mut runtime, &after), [0, 255, 0, 255]);
    // The selector, computed again; the switcher found.
    assert_eq!(simulation.state.executed_ops(), [OpIndex(0)]);
}

/// The step that switches scenes remembers it before keying the switcher:
/// the render after it, at the step's size, finds the step's output.
#[test]
fn a_render_right_after_a_switching_step_finds_its_output() {
    let (mut runtime, mut simulation) = switcher_selected_by_an_op();
    step_and_render(&mut runtime, &mut simulation);
    select(&mut simulation, "scene", 0);
    step(&mut runtime, &mut simulation);
    let ran_in_the_step = executed_anywhere(&simulation);
    let shown = render_at(&mut runtime, &simulation, size());
    assert_eq!(executed_anywhere(&simulation), ran_in_the_step);
    assert_eq!(first_pixel(&mut runtime, &shown), [255, 0, 0, 255]);
}

/// A `Live` pull keys a switcher by what its scene outputs, its selector
/// computed by an op.
#[test]
fn a_live_switcher_selected_by_an_op_runs_nothing_when_nothing_moved() {
    let (mut runtime, mut simulation) = switcher_selected_by_an_op();
    live_step(&mut runtime, &mut simulation);
    live_step(&mut runtime, &mut simulation);
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// The volume of the audio the entry is called with, computed by a body it
/// calls, added to `functions`.
fn volume_called_in(functions: &mut ExecutableBuilder) -> DataFunctionCode {
    let body = functions
        .add(DataFunctionCode {
            operations: vec![Operation::AudioVolume(OpAudioVolume {
                audio: InputPin::new(Operand::Parameter(0)),
            })],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    DataFunctionCode {
        operations: vec![call(body, Operand::Parameter(0))],
        parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    }
}

/// Called with the same audio, in `Live`: its key holds, and so does what
/// the body computed.
#[test]
fn a_live_called_body_does_not_run_again_while_the_audio_is_unchanged() {
    let mut functions = ExecutableBuilder::new();
    let entry = volume_called_in(&mut functions);
    let runtime = Runtime::new_headless().unwrap();
    let executable = LoadedExecutable::load(
        &runtime.handle(),
        Arc::new(functions.finish(entry).unwrap()),
        &mut SimulationState::new(),
    )
    .unwrap();
    let store = CacheStore::default();
    let mut state = SimulationState::new();
    let no_values = ValueStore::default();
    let table = JobTable::default();
    let jobs = PullJobs::new(&table, &InlineSpawn, ModeKind::Live);
    let audio = KeyedData {
        key: Key::of(&1u64),
        data: Data::Buffer(BufferData::from_cpu(Key::of(&0u8), vec![0.5f32; 4])),
    };
    let step = |state: &mut SimulationState| {
        let mut frame = FrameEncoder::with_new_belt(runtime.gpu().clone(), store.clone());
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            values: &no_values,
            frame: &mut frame,
            store: &store,
            files: &crate::files::Files::default(),
            tables: &crate::tables::AuthoredTables::default(),
            jobs: &jobs,
            op_samples: None,
        };
        state.begin_step();
        output_of_pull(executable.pull(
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
fn reading_a_state_steps_from_an_op() -> Arc<Executable> {
    const STATE: StateId = StateId(3);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let steps = int_from_an_op(&mut pool, "steps");
    let mut entry = DataFunctionCode {
        operations: vec![
            flat_color(color, Operand::Parameter(0)),
            Operation::StateWrite(OpStateWrite {
                seed_arguments: Vec::new(),
                id: STATE,
                next: UntypedInputPin { from: output_of(0) },
            }),
            steps,
            Operation::StateRead(OpStateRead {
                seed_arguments: Vec::new(),
                id: STATE,
                steps_ago: InputPin::new(output_of(2)),
                roles: forwarding_render_size(Operand::Parameter(0), 1),
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(3))],
        ..DataFunctionCode::default()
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
    set_float(&mut simulation, "steps", 1.0);
    let initial = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &initial), [0, 255, 0, 255]);
    let written = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &written), [255, 0, 0, 255]);
    let again = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(again.key(), written.key());
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// A scene writing the `color` variable into its state, and showing what it
/// wrote a step ago, placed by a call.
fn calling_a_scene_delaying_a_variable() -> Arc<Executable> {
    const STATE: StateId = StateId(4);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let color = stored(&mut pool, "color", DataType::COLOR);
    let one_step = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut scene = DataFunctionCode {
        operations: vec![
            flat_color(color, size),
            Operation::StateWrite(OpStateWrite {
                seed_arguments: Vec::new(),
                id: STATE,
                next: UntypedInputPin { from: output_of(0) },
            }),
            Operation::StateRead(OpStateRead {
                seed_arguments: Vec::new(),
                id: STATE,
                steps_ago: InputPin::new(one_step),
                roles: forwarding_render_size(Operand::Parameter(0), 1),
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    };
    declare_image_state(&mut functions, &mut scene, STATE, red());
    let scene = functions.add(scene).unwrap();
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: scene,
            arguments: vec![UntypedInputPin {
                from: Operand::Parameter(0),
            }],
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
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
    set(&mut simulation, "color", Value::Color(GREEN_COLOR));
    for _ in 0..3 {
        step_and_render(&mut runtime, &mut simulation);
    }
    let blue = ColorValue {
        r: 0.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    };
    set(&mut simulation, "color", Value::Color(blue));
    step_and_render(&mut runtime, &mut simulation);
    let shown = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &shown), [0, 0, 255, 255]);
}

const GREEN_COLOR: ColorValue = ColorValue {
    r: 0.0,
    g: 1.0,
    b: 0.0,
    a: 1.0,
};

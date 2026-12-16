use super::loaded_function::FunctionAnalysis;
use super::*;
use crate::graph::pin_resolver::CallArgument;
use crate::jobs::{Await, InlineSpawn, JobTable, ModeKind, Placeholder, PullJobs};
use crate::operations::input_pin::{InputPin, UntypedInputPin};
use crate::operations::{
    CallRate, Clip, OpAudioVolume, OpCall, OpConvert, OpDecodeImage, OpFlatColorImage, OpImageSize,
    OpLoadFile, OpMatchOption, OpSplitImageSize, OpStateRead, OpStateWrite, OpSwitcher,
    StateDeclaration, StateId, SwitcherColumn, WhileHidden,
};
use crate::operations::{EncodedField, OpUniformBuffer, Uniform};
use crate::operations::{OpShaderModule, ShaderLanguage, ShaderStage};
use crate::{
    AuthoredId, Clock, EntryDeclaration, EntryParameter, OpProfiler, OpSample, Runtime, SceneId,
    SetOutcome, Simulation, StoredRead, ValueKey, WriteOrigin, audio_argument, roles_only,
};
use slots::prelude::*;
use slots::{ClockRole, InheritedRole, Role, audio_table};
use slots::{ResolvedConversion, ValueType, ValueTypeStep};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use utils::{internal_error, lock};

mod authored_tables;
mod call_outputs;
mod call_steps;
mod carry_over;
mod compute;
mod device_objects;
mod fixed_rate;
mod for_each_row;
mod fork;
mod in_place;
mod jobs;
mod last_step;
mod min_rate;
mod origins;
mod planned_calls;
mod profiling;
mod runtime_encodings;
mod switcher;

fn shader_module_function(code: &str) -> DataFunctionCode {
    DataFunctionCode {
        operations: vec![Operation::ShaderModule(OpShaderModule {
            code: code.to_owned(),
            language: ShaderLanguage::Wgsl,
            stage: ShaderStage::Fragment,
            entry_point: "main".to_owned(),
        })],
        constants: vec![],
        parameters: BTreeMap::from([]),
        stored_reads: vec![],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    }
}

/// The parameter a function reads the render size through.
fn render_size_parameter() -> Parameter {
    Parameter {
        data_type: DataType::IMAGE_SIZE,
        role: Some(Role::Inherited(InheritedRole::render_size())),
        role_part: 0,
        name: None,
    }
}

/// What a driver rendering at `size` gives: the render size, and no other
/// role.
fn roles_at(size: ImageSize) -> impl Fn(EntryParameter<'_>) -> Result<Vec<Data>> {
    roles_only(move |role: &InheritedRole| match role {
        InheritedRole::RenderSize { .. } => {
            Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
        }
        role => Err(internal_error!("no {role}")),
    })
}

/// A container's `render_size` pin, forwarded to the role parameter of
/// each of its first `callees` callees.
fn forwarding_render_size(render_size: Operand, callees: usize) -> ForwardedRoles {
    ForwardedRoles {
        inputs: vec![UntypedInputPin { from: render_size }],
        per_body: vec![vec![0]; callees],
    }
}

/// The arguments of a pull of a function called with `arguments`.
fn call_arguments(arguments: &[KeyedData]) -> Vec<CallArgument> {
    arguments
        .iter()
        .map(|argument| CallArgument {
            key: argument.key,
            data: Some(argument.data.clone()),
            lineage: Lineage::default(),
        })
        .collect()
}

/// An executable of `entry` alone.
fn executable_of(entry: DataFunctionCode) -> Arc<Executable> {
    Arc::new(ExecutableBuilder::new().finish(entry).unwrap())
}

/// An executable of `entry`, which declares the state `id`: one image, red at
/// the render size until written.
fn executable_with_image_state(mut entry: DataFunctionCode, id: StateId) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    declare_image_state(&mut functions, &mut entry, id, red());
    Arc::new(functions.finish(entry).unwrap())
}

/// Declares on `function` the state `id` of images, 1 step deep, whose
/// seed, `color` at the render size, is added to `functions`: a read of
/// it forwards the render size (`forwarding_render_size`).
fn declare_image_state(
    functions: &mut ExecutableBuilder,
    function: &mut DataFunctionCode,
    id: StateId,
    color: Value,
) {
    let seed = functions.add(color_at_render_size(color)).unwrap();
    function.states.insert(
        id,
        StateDeclaration {
            data_type: DataType::COLOR_IMAGE,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
}

/// A switcher selecting the column `selection` names among `scenes`, one per column, the column
/// of scene `n` named by [`selecting`]`(n)`, each resumed while hidden, cutting, on a still clock at 60 Hz, its scenes' role arguments from
/// `roles`. It shows a transparent pixel while it shows no scene, a function added to
/// `functions`.
fn switcher_op(
    functions: &mut ExecutableBuilder,
    pool: &mut Pool,
    selection: Operand,
    scenes: Vec<DataFunctionId>,
    mut roles: ForwardedRoles,
) -> OpSwitcher {
    let transparent_fill = {
        let mut fill_pool = Pool::default();
        let color = constant(&mut fill_pool, Value::Color(ColorValue::TRANSPARENT));
        let size = constant(&mut fill_pool, Value::ImageSize(ImageSizeValue(size())));
        functions
            .add(DataFunctionCode {
                operations: vec![flat_color(color, size)],
                constants: fill_pool.constants,
                outputs: vec![DataFunctionOutput::untyped(output_of(0))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    roles.per_body.resize(scenes.len(), Vec::new());
    roles.per_body.push(Vec::new());
    let still = Clock::starting_at(0, 60.0);
    let mut clock_part = |role: ClockRole| constant(pool, still.value_of(role));
    let clock = crate::operations::ReceivedClock {
        current_time: InputPin::new(clock_part(ClockRole::CurrentTime)),
        frame_delta: InputPin::new(clock_part(ClockRole::FrameDelta)),
        frame_rate: InputPin::new(clock_part(ClockRole::FrameRate)),
        time_jump: InputPin::new(clock_part(ClockRole::TimeJump)),
    };
    OpSwitcher {
        call_site: None,
        selection: InputPin::new(selection),
        columns: (0..scenes.len())
            .map(|clip| SwitcherColumn {
                id: column_id(clip),
                label: column_label(clip),
                clip: Some(clip),
            })
            .collect(),
        clips: (scenes.into_iter().enumerate())
            .map(|(clip, scene)| Clip {
                key: Key::of(&clip),
                scene,
                while_hidden: WhileHidden::Resume,
            })
            .collect(),
        transition: None,
        transparent_fill,
        clock,
        roles,
    }
}

/// The id of the column `switcher_op` puts its clip `clip` in.
fn column_id(clip: usize) -> AuthoredId {
    AuthoredId::new(3, clip as u64)
}

/// The label of the option naming the column `switcher_op` puts its clip `clip` in.
fn column_label(clip: usize) -> String {
    format!("column {clip}")
}

/// A selection of `switcher_op`, naming the column of its clip `clip`.
fn selecting(clip: usize) -> Value {
    Value::Enum(EnumValue::label_only(column_label(clip)))
}

/// A read of the value `id`, a selection of `switcher_op`, naming its clip 0 until [`select`].
fn stored_selection(pool: &mut Pool, id: &str) -> Operand {
    pool.stored_reads.push(StoredRead {
        key: value_key(id),
        declaration: EntryDeclaration {
            default: selecting(0),
            data_type: DataType::ENUM,
            label: id.to_owned(),
        },
    });
    Operand::Stored(StoredReadIndex(pool.stored_reads.len() - 1))
}

/// Writes into the selection `id` of `simulation` the column of the clip `clip`, for its next
/// step.
fn select(simulation: &mut Simulation, id: &str, clip: usize) {
    set(simulation, id, selecting(clip));
}

/// The selection `id` passed through an op: what only the pull computes.
fn selection_from_an_op(pool: &mut Pool, id: &str) -> Operation {
    Operation::Convert(OpConvert {
        input: UntypedInputPin {
            from: stored_selection(pool, id),
        },
        to: DataType::ENUM,
        conversion: ResolvedConversion::default(),
    })
}

fn color_at_render_size(color: Value) -> DataFunctionCode {
    let mut pool = Pool::default();
    let color = constant(&mut pool, color);
    DataFunctionCode {
        operations: vec![flat_color(color, Operand::Parameter(0))],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    }
}

/// An executable of `entry` alone, loaded through `runtime`.
fn loaded_executable_of(runtime: &Runtime, entry: DataFunctionCode) -> Result<LoadedExecutable> {
    LoadedExecutable::load(
        &runtime.handle(),
        Arc::new(ExecutableBuilder::new().finish(entry)?),
        &mut SimulationState::new(),
    )
}

impl LoadedExecutable {
    fn entry_analysis(&self) -> &FunctionAnalysis {
        &self.functions[&self.executable.entry()].analysis
    }
}

#[test]
fn a_constant_shader_module_is_warmed_at_load() {
    let runtime = Runtime::new_headless().unwrap();
    let loaded = loaded_executable_of(
        &runtime,
        shader_module_function("@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }"),
    )
    .unwrap();
    assert_eq!(loaded.warmed_ops(), [OpIndex(0)]);
}

/// A call of a scene reading nothing a frame provides is warmed, one of a
/// scene reading the render size is left for the first frame.
#[test]
fn a_call_is_warmed_only_when_its_callee_reads_nothing_a_frame_provides() {
    let runtime = Runtime::new_headless().unwrap();
    // The entry passes `scene` its render size when `scene` reads it.
    let warmed_calling = |scene: DataFunctionCode| {
        let arguments = scene
            .parameters
            .keys()
            .map(|_| UntypedInputPin {
                from: Operand::Parameter(0),
            })
            .collect();
        let mut functions = ExecutableBuilder::new();
        let scene = functions.add(scene).unwrap();
        let entry = DataFunctionCode {
            operations: vec![Operation::Call(OpCall {
                function: scene,
                arguments,
                call_site: None,
                rate: CallRate::EveryFrame,
            })],
            parameters: BTreeMap::from([(0, render_size_parameter())]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        };
        LoadedExecutable::load(
            &runtime.handle(),
            Arc::new(functions.finish(entry).unwrap()),
            &mut SimulationState::new(),
        )
        .unwrap()
        .warmed_ops()
    };
    let constant_scene = {
        let mut pool = Pool::default();
        let color = constant(&mut pool, red());
        let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
        DataFunctionCode {
            operations: vec![flat_color(color, size)],
            constants: pool.constants,
            stored_reads: pool.stored_reads,
            parameters: BTreeMap::new(),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        }
    };
    assert_eq!(warmed_calling(constant_scene), [OpIndex(0)]);
    assert!(warmed_calling(color_at_render_size(red())).is_empty());
}

#[test]
fn a_shader_the_gpu_rejects_fails_instantiate_on_a_worker_thread() {
    let runtime = Runtime::new_headless().unwrap();
    let handle = runtime.handle();
    let function = shader_module_function("this is not WGSL");
    let instantiated = std::thread::Builder::new()
        .name("worker".into())
        .spawn(move || handle.instantiate(executable_of(function)))
        .unwrap()
        .join()
        .unwrap();
    assert!(instantiated.is_err());
}

/// The constants and stored values a function under test reads, gathered
/// while its ops are built.
#[derive(Default)]
struct Pool {
    constants: Vec<Value>,
    stored_reads: Vec<StoredRead>,
}

fn constant(pool: &mut Pool, value: Value) -> Operand {
    pool.constants.push(value);
    Operand::Constant(ConstantIndex(pool.constants.len() - 1))
}

/// A read of the value `id`, of `data_type`, at its type's default until
/// [`set`].
fn stored(pool: &mut Pool, id: &str, data_type: DataType) -> Operand {
    pool.stored_reads.push(declared(id, data_type));
    Operand::Stored(StoredReadIndex(pool.stored_reads.len() - 1))
}

/// What a read of the value `id`, of `data_type`, declares: its type's
/// default.
fn declared(id: &str, data_type: DataType) -> StoredRead {
    StoredRead {
        key: value_key(id),
        declaration: EntryDeclaration {
            default: data_type.default_value().unwrap(),
            data_type,
            label: id.to_owned(),
        },
    }
}

/// What a test names the value `id` by.
fn value_key(id: &str) -> ValueKey {
    ValueKey::AuthoredValue {
        scene: SceneId::from_raw(0),
        of: AuthoredId::new(0, 0),
        slot: slots::SlotPath::of_slot(slots::SlotId::new(id).unwrap()),
    }
}

/// Writes `value` into the value `id` of `simulation`, for its next step.
fn set(simulation: &mut Simulation, id: &str, value: Value) {
    let outcome = simulation
        .values_mut()
        .set(value_key(id), value, WriteOrigin::Test)
        .unwrap();
    assert_eq!(outcome, SetOutcome::Queued);
}

/// Every op that ran since the last step began, whatever call it ran in.
fn executed_anywhere(simulation: &Simulation) -> usize {
    lock(&simulation.state.executed).len()
}

/// An int computed by an op from the number `id`: what only the pull
/// computes.
fn int_from_an_op(pool: &mut Pool, id: &str) -> Operation {
    Operation::Convert(OpConvert {
        input: UntypedInputPin {
            from: stored(pool, id, DataType::NUMBER),
        },
        to: DataType::INTEGER,
        conversion: ResolvedConversion::of_value_type_step(
            ValueTypeStep::between(&ValueType::Number, &Form::Value, &ValueType::Integer).unwrap(),
        ),
    })
}

fn set_float(simulation: &mut Simulation, id: &str, value: f64) {
    set(simulation, id, Value::Number(NumberValue(value)));
}

fn set_int(simulation: &mut Simulation, id: &str, value: i64) {
    set(simulation, id, Value::Integer(IntegerValue(value)));
}

fn first_pixel(runtime: &mut Runtime, image: &ImageData) -> [u8; 4] {
    runtime.to_cpu_image_rgba8(image).unwrap().get_pixel(0, 0).0
}

/// The one output a render gave, an image.
fn only_image(outputs: Vec<Data>) -> ImageData {
    let [Data::Image(image)] = <[Data; 1]>::try_from(outputs).unwrap() else {
        panic!("the render gave no image");
    };
    image
}

fn output_of(op: usize) -> Operand {
    Operand::Op {
        op: OpIndex(op),
        output: 0,
    }
}

fn red() -> Value {
    Value::Color(ColorValue {
        r: 1.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    })
}

fn green() -> Value {
    Value::Color(ColorValue {
        r: 0.0,
        g: 1.0,
        b: 0.0,
        a: 1.0,
    })
}

fn blue() -> Value {
    Value::Color(ColorValue {
        r: 0.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    })
}

fn size() -> ImageSize {
    ImageSize::new(4, 4).unwrap()
}

fn flat_color(color: Operand, size: Operand) -> Operation {
    Operation::FlatColorImage(OpFlatColorImage {
        color: InputPin::new(color),
        size: InputPin::new(size),
        declared_stored: None,
    })
}

/// The image at `path`, as the compiler loads one, as a function's first
/// two ops: a file read, then a match decoding what it read, or with no file
/// picked giving one transparent pixel - the image is op 1's output. The cases' functions are added to `functions`.
fn load_image(
    functions: &mut ExecutableBuilder,
    path: Operand,
    content_hash: Option<u64>,
) -> [Operation; 2] {
    let decode = functions
        .add(DataFunctionCode {
            operations: vec![Operation::DecodeImage(OpDecodeImage {
                data: InputPin::new(Operand::Parameter(0)),
                pixels: FilePixels::Color,
            })],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::BYTES))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let nothing = {
        let mut pool = Pool::default();
        let color = constant(&mut pool, Value::Color(ColorValue::TRANSPARENT));
        let pixel = constant(
            &mut pool,
            Value::ImageSize(ImageSizeValue(ImageSize::ONE_PIXEL)),
        );
        functions
            .add(DataFunctionCode {
                operations: vec![flat_color(color, pixel)],
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(0))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    [
        Operation::LoadFile(OpLoadFile {
            path: InputPin::new(path),
            is_hot_reloaded: false,
            content_hash,
        }),
        Operation::MatchOption(OpMatchOption {
            roles: ForwardedRoles::default(),
            option: vec![UntypedInputPin { from: output_of(0) }],
            some: decode,
            none: nothing,
            placeholder_while_pending: Some(Placeholder::TransparentImage),
        }),
    ]
}

/// Steps and renders one frame; the ops that ran.
fn frame(runtime: &mut Runtime, simulation: &mut Simulation) -> Vec<OpIndex> {
    step_and_render(runtime, simulation);
    simulation.state.executed_ops()
}

/// Steps one 16 ms frame at `size()`, awaiting what it needs: the inline
/// spawner leaves nothing pending.
fn step(runtime: &mut Runtime, simulation: &mut Simulation) {
    runtime
        .step::<Await>(simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
}

/// Steps one frame, measured into `profiler`, and the step's samples.
fn profiled_step<'a>(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    profiler: &'a mut OpProfiler,
) -> &'a [OpSample] {
    runtime
        .step::<Await>(simulation, &roles_at(size()), Some(profiler))
        .unwrap()
        .into_done()
        .unwrap();
    &profiler.latest(PullKind::Step).unwrap().samples
}

/// Renders the simulation as its last step left it, at `render_size`.
fn render_at(runtime: &mut Runtime, simulation: &Simulation, render_size: ImageSize) -> ImageData {
    only_image(
        runtime
            .render::<Await>(simulation, &roles_at(render_size), None)
            .unwrap()
            .into_done()
            .unwrap(),
    )
}

/// [`step`], then [`render_at`] the step's size: the frame's output.
fn step_and_render(runtime: &mut Runtime, simulation: &mut Simulation) -> ImageData {
    step(runtime, simulation);
    render_at(runtime, simulation, size())
}

/// What the runtime counted over `pull`, and what it gave.
fn counted<T>(
    runtime: &mut Runtime,
    pull: impl FnOnce(&mut Runtime) -> T,
) -> (crate::CounterSnapshot, T) {
    let before = runtime.counter_snapshot();
    let pulled = pull(runtime);
    (runtime.counter_snapshot().since(&before), pulled)
}

/// The one output of a pull that gave one.
fn output_of_pull(pulled: Result<Pulled>) -> PulledOutput {
    let Pulled::Ready { outputs, .. } = pulled.unwrap() else {
        panic!("the pull is pending");
    };
    let [Some(output)] = <[Option<PulledOutput>; 1]>::try_from(outputs).unwrap() else {
        panic!("the pull gave no output");
    };
    output
}

#[test]
fn a_constant_graph_runs_at_instantiation_and_never_again() {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let function = DataFunctionCode {
        operations: vec![flat_color(color, size)],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(function)).unwrap();
    assert_eq!(simulation.loaded.warmed_ops(), [OpIndex(0)]);
    assert_eq!(frame(&mut runtime, &mut simulation), []);
    assert_eq!(frame(&mut runtime, &mut simulation), []);
}

/// `0` constant, `1` its size, `2` a color read from a stored value at that
/// size: `1` is warmed and published (`2` depends on the stored value, which
/// `1` does not), `0` is not (its only reader `1` re-runs only when `0`
/// changes), and `2`, the output, is.
fn constant_size_variable_color() -> DataFunctionCode {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let tint = stored(&mut pool, "tint", DataType::COLOR);
    DataFunctionCode {
        operations: vec![
            flat_color(color, size),
            Operation::ImageSize(OpImageSize {
                image: InputPin::new(output_of(0)),
            }),
            flat_color(tint, output_of(1)),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        states: BTreeMap::new(),
    }
}

#[test]
fn an_output_is_published_when_a_reader_depends_on_more_than_it() {
    let runtime = Runtime::new_headless().unwrap();
    let loaded = loaded_executable_of(&runtime, constant_size_variable_color()).unwrap();
    assert_eq!(loaded.entry_analysis().publishes, [false, true, true]);
}

#[test]
fn an_output_whose_readers_depend_on_nothing_more_stays_transient() {
    let mut pool = Pool::default();
    let tint = stored(&mut pool, "tint", DataType::COLOR);
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let color = constant(&mut pool, red());
    let function = DataFunctionCode {
        operations: vec![
            flat_color(tint, size),
            Operation::ImageSize(OpImageSize {
                image: InputPin::new(output_of(0)),
            }),
            flat_color(color, output_of(1)),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        states: BTreeMap::new(),
    };
    let runtime = Runtime::new_headless().unwrap();
    let loaded = loaded_executable_of(&runtime, function).unwrap();
    assert_eq!(loaded.entry_analysis().publishes, [false, false, true]);
}

/// Two ops configured alike, each reading another output of one op, are
/// keyed apart: one never serves the other's output from the store - the
/// width and the height of a size stay two numbers.
#[test]
fn two_outputs_of_one_op_key_their_readers_apart() {
    let mut pool = Pool::default();
    let four_by_two = constant(
        &mut pool,
        Value::ImageSize(ImageSizeValue(ImageSize::new(4, 2).unwrap())),
    );
    let as_number = |output| {
        Operation::Convert(OpConvert {
            input: UntypedInputPin {
                from: Operand::Op {
                    op: OpIndex(0),
                    output,
                },
            },
            to: DataType::NUMBER,
            conversion: ResolvedConversion::of_value_type_step(ValueTypeStep::Subtype),
        })
    };
    let function = DataFunctionCode {
        operations: vec![
            Operation::SplitImageSize(OpSplitImageSize {
                size: InputPin::new(four_by_two),
            }),
            as_number(0),
            as_number(1),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![
            DataFunctionOutput::untyped(output_of(1)),
            DataFunctionOutput::untyped(output_of(2)),
        ],
        states: BTreeMap::new(),
    };
    let mut runtime = Runtime::new_headless().unwrap();
    for _ in 0..3 {
        let mut simulation = runtime
            .instantiate(executable_of(function.clone()))
            .unwrap();
        step(&mut runtime, &mut simulation);
        let outputs = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap();
        let numbers: Vec<f64> = outputs
            .iter()
            .map(|output| match output {
                Data::Value(Value::Number(NumberValue(number))) => *number,
                other => panic!("a number, not {other:?}"),
            })
            .collect();
        assert_eq!(numbers, [4.0, 2.0]);
    }
}

/// The store is the runtime's: a second simulation of the same executable finds
/// what the first warmed.
#[test]
fn a_second_simulation_of_an_executable_warms_nothing() {
    let runtime = Runtime::new_headless().unwrap();
    let first = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    assert_eq!(first.loaded.warmed_ops(), [OpIndex(0), OpIndex(1)]);
    let second = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    assert_eq!(second.loaded.warmed_ops(), []);
}

/// The output is published once its key is asked for again, so a recompile
/// of the same code, or another simulation of it, reuses it: a stored value
/// is keyed by what it holds, so the same value set in each keys alike.
#[test]
fn a_recompiled_function_runs_nothing_once_its_key_is_asked_for_again() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut first = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut first, "tint", green());
    assert_eq!(frame(&mut runtime, &mut first), [OpIndex(2)]);
    assert_eq!(frame(&mut runtime, &mut first), []);
    let mut recompiled = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut recompiled, "tint", green());
    assert_eq!(frame(&mut runtime, &mut recompiled), []);
}

#[test]
fn a_stored_value_change_reruns_only_its_consumers() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut simulation, "tint", green());
    assert_eq!(frame(&mut runtime, &mut simulation), [OpIndex(2)]);
    set(
        &mut simulation,
        "tint",
        Value::Color(ColorValue {
            r: 0.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }),
    );
    assert_eq!(frame(&mut runtime, &mut simulation), [OpIndex(2)]);
}

/// A value written after a step reaches the next step, never the renders
/// before it: an export between two frames shows the values the preview
/// shows.
#[test]
fn a_render_reads_the_values_its_step_ran_with() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut simulation, "tint", green());
    step(&mut runtime, &mut simulation);
    set(&mut simulation, "tint", red());
    let rendered = render_at(&mut runtime, &simulation, size());
    assert_eq!(first_pixel(&mut runtime, &rendered), [0, 255, 0, 255]);
    let stepped = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &stepped), [255, 0, 0, 255]);
}

/// Advances `simulation` to `clock`, at `size()`, and how many steps it ran since instantiated.
fn advance(runtime: &mut Runtime, simulation: &mut Simulation, clock: Clock) -> u64 {
    runtime
        .advance_to(simulation, clock, &roles_at(size()), None)
        .unwrap();
    simulation.state.step_count
}

/// A live driver steps once per frame of its clock: a paused one gives the same frame again,
/// which steps nothing; one never stepped, or restarted since, steps on it.
#[test]
fn a_simulation_steps_once_per_clock() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    let frame_0 = Clock::starting_at(0, 60.0);
    assert_eq!(advance(&mut runtime, &mut simulation, frame_0), 1);
    assert_eq!(advance(&mut runtime, &mut simulation, frame_0), 1);
    let frame_1 = frame_0.next(std::time::Duration::ZERO);
    assert_eq!(advance(&mut runtime, &mut simulation, frame_1), 2);
    simulation.restart();
    assert_eq!(advance(&mut runtime, &mut simulation, frame_1), 1);
}

/// A paused preview shows an edit: its values applied without a step reach the render.
#[test]
fn values_applied_without_a_step_reach_the_render() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    let clock = Clock::starting_at(0, 60.0);
    set(&mut simulation, "tint", green());
    advance(&mut runtime, &mut simulation, clock);
    set(&mut simulation, "tint", red());
    assert_eq!(advance(&mut runtime, &mut simulation, clock), 1);
    let rendered = render_at(&mut runtime, &simulation, size());
    assert_eq!(first_pixel(&mut runtime, &rendered), [255, 0, 0, 255]);
}

/// A Trigger clicked while the preview is paused fires at its next step, not lost to the frames
/// holding meanwhile.
#[test]
fn a_trigger_written_without_a_step_fires_at_the_next_step() {
    let untriggered = Value::Event(EventValue::default());
    let mut pool = Pool::default();
    stored(&mut pool, "fire", DataType::of_value(&untriggered));
    let function = DataFunctionCode {
        stored_reads: pool.stored_reads,
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(function)).unwrap();
    let is_triggered = |simulation: &Simulation| matches!(simulation.values().value(&value_key("fire")), Some(Value::Event(event)) if event.triggered());
    let clock = Clock::starting_at(0, 60.0);
    advance(&mut runtime, &mut simulation, clock);
    set(
        &mut simulation,
        "fire",
        Value::Event(EventValue::triggered_if(true)),
    );
    for _ in 0..2 {
        advance(&mut runtime, &mut simulation, clock);
        assert!(!is_triggered(&simulation));
    }
    advance(
        &mut runtime,
        &mut simulation,
        clock.next(std::time::Duration::ZERO),
    );
    assert!(is_triggered(&simulation));
}

/// A held frame after a jump renders as the frame after the jump: told to the jump's step only.
#[test]
fn a_held_frame_is_no_jump() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    let jumped = Clock::starting_at(0, 60.0).jump_to(5_000);
    let stepped_on = runtime
        .advance_to(&mut simulation, jumped, &roles_at(size()), None)
        .unwrap();
    assert!(stepped_on.time_jump);
    let held = runtime
        .advance_to(&mut simulation, jumped, &roles_at(size()), None)
        .unwrap();
    assert!(!held.time_jump);
}

/// A paused preview recompiled keeps its clock, so steps nothing: its first held frame renders
/// what the edit changed, and the frames after it run nothing again.
#[test]
fn a_held_frame_after_a_recompile_runs_its_render_once() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut previous, "tint", green());
    let clock = Clock::starting_at(0, 60.0);
    advance(&mut runtime, &mut previous, clock);
    render_at(&mut runtime, &previous, size());
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    simulation.take_state_from(previous).unwrap();
    let held_frame = |runtime: &mut Runtime, simulation: &mut Simulation| {
        let (counts, rendered) = counted(runtime, |runtime| {
            advance(runtime, simulation, clock);
            render_at(runtime, simulation, size())
        });
        assert_eq!(first_pixel(runtime, &rendered), [0, 255, 0, 255]);
        counts.get(crate::Counter::OpsExecuted)
    };
    assert_eq!(held_frame(&mut runtime, &mut simulation), 1);
    assert_eq!(held_frame(&mut runtime, &mut simulation), 0);
    assert_eq!(held_frame(&mut runtime, &mut simulation), 0);
}

/// Restarting starts the states over, never the values set.
#[test]
fn a_restart_keeps_the_values() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    set(&mut simulation, "tint", green());
    step(&mut runtime, &mut simulation);
    simulation.restart();
    let restarted = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &restarted), [0, 255, 0, 255]);
}

/// A switcher showing one of two scenes with the same code, a scene with a
/// state, by the value `scene`, at 0.
fn switching_between_two_states() -> (Runtime, Simulation) {
    let mut scenes = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut scenes);
    let scene = scenes.add(scene).unwrap();
    let again = scene_with_a_state(&mut scenes);
    assert_eq!(scenes.add(again).unwrap(), scene);
    let mut pool = Pool::default();
    let selected = stored_selection(&mut pool, "scene");
    let function = DataFunctionCode {
        operations: vec![Operation::Switcher(switcher_op(
            &mut scenes,
            &mut pool,
            selected,
            vec![scene, scene],
            ForwardedRoles::default(),
        ))],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let runtime = Runtime::new_headless().unwrap();
    let simulation = runtime
        .instantiate(Arc::new(scenes.finish(function).unwrap()))
        .unwrap();
    (runtime, simulation)
}

/// One function called from two places keeps a state per call.
#[test]
fn the_same_function_called_from_two_places_keeps_two_states() {
    let (mut runtime, mut simulation) = switching_between_two_states();
    frame(&mut runtime, &mut simulation);
    select(&mut simulation, "scene", 1);
    frame(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.states.history_count(), 2);
}

/// A scene no longer shown keeps its states, but no outputs past the next
/// step: what a step does not pull holds no GPU memory.
#[test]
fn a_call_a_step_does_not_pull_is_forgotten_by_the_next_one() {
    let (mut runtime, mut simulation) = switching_between_two_states();
    frame(&mut runtime, &mut simulation);
    select(&mut simulation, "scene", 1);
    frame(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.calls.len(), 3);
    frame(&mut runtime, &mut simulation);
    let scene_0 = {
        let entry = simulation.executable().entry_function();
        CallPath::entry().child(entry, OpIndex(0), CallIndex::Fixed(0))
    };
    assert!(!simulation.state.calls.contains_key(&scene_0));
    assert_eq!(simulation.state.calls.len(), 2);
    assert_eq!(simulation.state.states.history_count(), 2);
}

/// A scene writing a red image into its state 7, its seed added to
/// `functions`: built twice, the same code is the same function.
fn scene_with_a_state(functions: &mut ExecutableBuilder) -> DataFunctionCode {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut scene = DataFunctionCode {
        operations: vec![
            flat_color(color, size),
            Operation::StateWrite(OpStateWrite {
                seed_arguments: Vec::new(),
                id: StateId(7),
                next: UntypedInputPin { from: output_of(0) },
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    declare_image_state(functions, &mut scene, StateId(7), red());
    scene
}

/// A switcher showing scene 0, a flat color; scene 1 loads a file that does
/// not exist: were it pulled, the render would fail. Scene 1's id comes
/// with it.
fn switcher_hiding_a_missing_file() -> (Arc<Executable>, DataFunctionId) {
    let scene_0 = {
        let mut pool = Pool::default();
        let color = constant(&mut pool, red());
        let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
        DataFunctionCode {
            operations: vec![flat_color(color, size)],
            constants: pool.constants,
            stored_reads: pool.stored_reads,
            parameters: BTreeMap::new(),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            states: BTreeMap::new(),
        }
    };
    let mut scenes = ExecutableBuilder::new();
    let scene_1 = {
        let mut pool = Pool::default();
        let path = constant(
            &mut pool,
            Value::Path(PathValue::new("/this/file/does/not/exist.png")),
        );
        DataFunctionCode {
            operations: load_image(&mut scenes, path, None).into(),
            constants: pool.constants,
            stored_reads: pool.stored_reads,
            parameters: BTreeMap::new(),
            outputs: vec![DataFunctionOutput::untyped(output_of(1))],
            states: BTreeMap::new(),
        }
    };
    let scenes_ids = vec![scenes.add(scene_0).unwrap(), scenes.add(scene_1).unwrap()];
    let hidden = scenes_ids[1];
    let mut pool = Pool::default();
    let active = constant(&mut pool, selecting(0));
    let function = DataFunctionCode {
        operations: vec![Operation::Switcher(switcher_op(
            &mut scenes,
            &mut pool,
            active,
            scenes_ids,
            ForwardedRoles::default(),
        ))],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    (Arc::new(scenes.finish(function).unwrap()), hidden)
}

#[test]
fn an_unselected_switcher_scene_never_executes() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(switcher_hiding_a_missing_file().0)
        .unwrap();
    frame(&mut runtime, &mut simulation);
    frame(&mut runtime, &mut simulation);
}

/// This crate's manifest, read with `content_hash`.
fn load_manifest(content_hash: Option<u64>) -> Arc<Executable> {
    let mut pool = Pool::default();
    let path = constant(&mut pool, Value::Path(PathValue::new(manifest_path())));
    executable_of(DataFunctionCode {
        operations: vec![Operation::LoadFile(OpLoadFile {
            path: InputPin::new(path),
            is_hot_reloaded: false,
            content_hash,
        })],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    })
}

#[test]
fn a_hashed_file_is_read_once_for_every_instance_and_again_when_its_hash_changes() {
    let runtime = Runtime::new_headless().unwrap();
    let warmed = |executable| runtime.instantiate(executable).unwrap().loaded.warmed_ops();
    assert_eq!(warmed(load_manifest(Some(1))), [OpIndex(0)]);
    assert_eq!(warmed(load_manifest(Some(1))), []);
    assert_eq!(warmed(load_manifest(Some(2))), [OpIndex(0)]);
}

/// Keyed by its version, not by the simulation reading it: a recompile, a
/// new simulation, finds it, until the app says it changed.
#[test]
fn an_unhashed_file_is_read_once_for_every_instance_and_again_once_it_changed() {
    let runtime = Runtime::new_headless().unwrap();
    let warmed = |executable| runtime.instantiate(executable).unwrap().loaded.warmed_ops();
    assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
    assert_eq!(warmed(load_manifest(None)), []);
    runtime.files_changed([manifest_path()]);
    assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
    runtime.files_changed([Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md")]);
    assert_eq!(warmed(load_manifest(None)), []);
}

/// A simulation reading a file the app says changed reads it again at its
/// next step; restarting it reads nothing.
#[test]
fn a_running_simulation_reads_a_changed_file_again() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(load_manifest(None)).unwrap();
    step(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.executed_ops(), []);
    simulation.restart();
    step(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.executed_ops(), []);
    runtime.files_changed([manifest_path()]);
    step(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.executed_ops(), [OpIndex(0)]);
}

/// What `operations` output, the path the stored value `path` holds fed to
/// them; their functions added to `functions`.
fn reading_a_stored_path(
    operations: impl FnOnce(&mut ExecutableBuilder, Operand) -> Vec<Operation>,
) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let path = stored(&mut pool, "path", DataType::PATH);
    let operations = operations(&mut functions, path);
    let output = output_of(operations.len() - 1);
    Arc::new(
        functions
            .finish(DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output)],
                ..DataFunctionCode::default()
            })
            .unwrap(),
    )
}

fn load_file(path: Operand) -> Operation {
    Operation::LoadFile(OpLoadFile {
        path: InputPin::new(path),
        is_hot_reloaded: false,
        content_hash: None,
    })
}

/// A function of one path argument, which it `reads` or returns.
fn of_a_path(functions: &mut ExecutableBuilder, reads: bool) -> DataFunctionId {
    let argument = Operand::Parameter(0);
    let (operations, output) = if reads {
        (vec![load_file(argument)], output_of(0))
    } else {
        (Vec::new(), argument)
    };
    functions
        .add(DataFunctionCode {
            operations,
            parameters: BTreeMap::from([(0, Parameter::new(DataType::PATH))]),
            outputs: vec![DataFunctionOutput::untyped(output)],
            ..DataFunctionCode::default()
        })
        .unwrap()
}

fn call(function: DataFunctionId, argument: Operand) -> Operation {
    Operation::Call(OpCall {
        function,
        arguments: vec![UntypedInputPin { from: argument }],
        call_site: None,
        rate: CallRate::EveryFrame,
    })
}

/// Runs each job at once, as `InlineSpawn` does, counting them.
#[derive(Debug, Default)]
struct CountingSpawn(std::sync::atomic::AtomicUsize);

impl crate::Spawn for CountingSpawn {
    fn spawn(
        &self,
        kind: OperationKind,
        priority: crate::JobPriority,
        job: crate::Job,
    ) -> crate::JobHandle {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        crate::InlineSpawn.spawn(kind, priority, job)
    }

    fn is_inline(&self) -> bool {
        true
    }
}

/// Steps `executable`, its variable `path` naming `a.txt`: under a root, again,
/// under another root, and after `a.txt` changed there. Whether each step
/// read a file, and the files read in the end.
fn reads_of_a_file(executable: Arc<Executable>) -> (Vec<bool>, Vec<PathBuf>) {
    let roots = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    for root in &roots {
        std::fs::write(root.path().join("a.txt"), b"a").unwrap();
    }
    let mut runtime = Runtime::new_headless().unwrap();
    let spawner = Arc::new(CountingSpawn::default());
    runtime.set_spawner(spawner.clone());
    runtime.set_files_root(roots[0].path());
    let mut simulation = runtime.instantiate(executable).unwrap();
    set(
        &mut simulation,
        "path",
        Value::Path(PathValue::new("a.txt")),
    );
    let mut reads = Vec::new();
    for change in 0..4 {
        if change == 2 {
            runtime.set_files_root(roots[1].path());
        }
        if change == 3 {
            runtime.files_changed([roots[1].path().join("a.txt")]);
        }
        let spawned = spawner.0.load(std::sync::atomic::Ordering::Relaxed);
        step(&mut runtime, &mut simulation);
        reads.push(spawner.0.load(std::sync::atomic::Ordering::Relaxed) > spawned);
    }
    let read = runtime
        .files_read()
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    (reads, read)
}

/// The expected: read, found, read under the new root, read once changed;
/// the files read are the last root's.
fn assert_follows_its_file(executable: Arc<Executable>) {
    let (reads, read) = reads_of_a_file(executable);
    assert_eq!(reads, [true, false, true, true]);
    assert_eq!(read.len(), 1);
    assert!(read[0].ends_with("a.txt"));
}

#[test]
fn a_file_a_variable_names_follows_its_version_and_its_root() {
    assert_follows_its_file(reading_a_stored_path(|_, path| vec![load_file(path)]));
}

/// The path reaches the read as a call's argument: the call decides its
/// callee with the path's data.
#[test]
fn a_file_a_callee_reads_by_its_argument_follows_its_version() {
    assert_follows_its_file(reading_a_stored_path(|functions, path| {
        vec![call(of_a_path(functions, true), path)]
    }));
}

/// The path is what an op outputs: deciding the read runs it first.
#[test]
fn a_file_whose_path_an_op_computes_follows_its_version() {
    assert_follows_its_file(reading_a_stored_path(|functions, path| {
        vec![
            call(of_a_path(functions, false), path),
            load_file(output_of(0)),
        ]
    }));
}

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")
}

/// The warm-up keys the read, which its first step then finds done.
#[test]
fn a_file_with_no_content_hash_warmed_at_instantiation_is_not_read_again_by_the_first_step() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(load_manifest(None)).unwrap();
    assert_eq!(simulation.loaded.warmed_ops(), [OpIndex(0)]);
    step(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.executed_ops(), []);
}

#[test]
fn a_forward_operand_reference_is_refused() {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let function = DataFunctionCode {
        operations: vec![
            Operation::ImageSize(OpImageSize {
                image: InputPin::new(output_of(1)),
            }),
            flat_color(color, size),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let runtime = Runtime::new_headless().unwrap();
    assert!(loaded_executable_of(&runtime, function).is_err());
}

/// A body reading a stored value, which the op calling it does not see
/// among its inputs: the value moving still re-runs it. The body's output is
/// the value itself, an operand.
#[test]
fn a_call_reruns_when_what_its_callee_reads_moves() {
    let mut functions = ExecutableBuilder::new();
    let body = functions
        .add(DataFunctionCode {
            operations: vec![],
            constants: vec![],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
            stored_reads: vec![declared("gain", DataType::NUMBER)],
            outputs: vec![DataFunctionOutput::untyped(Operand::Stored(
                StoredReadIndex(0),
            ))],
            states: BTreeMap::new(),
        })
        .unwrap();
    let entry = DataFunctionCode {
        operations: vec![call(body, Operand::Parameter(0))],
        constants: vec![],
        parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
        stored_reads: vec![],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let runtime = Runtime::new_headless().unwrap();
    let handle = runtime.handle();
    let store = handle.store().clone();
    let loaded = LoadedExecutable::load(
        &handle,
        Arc::new(functions.finish(entry).unwrap()),
        &mut SimulationState::new(),
    )
    .unwrap();
    let mut state = SimulationState::new();
    let mut values = ValueStore::seeded(loaded.executable()).unwrap();
    let set_gain = |values: &mut ValueStore, gain: f64| {
        let outcome = values
            .set(
                value_key("gain"),
                Value::Number(NumberValue(gain)),
                WriteOrigin::Test,
            )
            .unwrap();
        assert_eq!(outcome, SetOutcome::Queued);
        values.apply_queued_writes();
    };
    let audio = KeyedData {
        key: Key::of(&1u64),
        data: Data::Buffer(BufferData::from_cpu(Key::of(&0u8), vec![0.0f32; 4])),
    };
    let table = JobTable::default();
    let jobs = PullJobs::new(&table, &InlineSpawn, ModeKind::Await);
    let mut gain_out = |values: &ValueStore| {
        let mut frame = FrameEncoder::with_new_belt(runtime.gpu().clone(), store.clone());
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            values,
            frame: &mut frame,
            store: &store,
            files: &crate::files::Files::default(),
            tables: &crate::tables::AuthoredTables::default(),
            jobs: &jobs,
            op_samples: None,
        };
        let output = output_of_pull(loaded.pull(
            StateAccess::Step(&mut state),
            call_arguments(std::slice::from_ref(&audio)),
            &mut shared,
        ));
        let Data::Value(Value::Number(NumberValue(gain))) = output.data.data else {
            panic!("the body outputs the gain");
        };
        gain
    };
    set_gain(&mut values, 0.5);
    assert_eq!(gain_out(&values), 0.5);
    set_gain(&mut values, 0.25);
    assert_eq!(gain_out(&values), 0.25);
}

/// A function called with another argument recomputes, and with the same
/// one again does nothing.
#[test]
fn a_call_with_another_argument_recomputes() {
    let function = DataFunctionCode {
        operations: vec![Operation::AudioVolume(OpAudioVolume {
            audio: InputPin::new(Operand::Parameter(0)),
        })],
        constants: vec![],
        parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
        stored_reads: vec![],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let executable = loaded_executable_of(&runtime, function).unwrap();
    let mut state = SimulationState::new();
    let no_values = ValueStore::default();
    let table = JobTable::default();
    let jobs = PullJobs::new(&table, &InlineSpawn, ModeKind::Await);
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
    let argument = |samples: Vec<f32>, key: u64| KeyedData {
        key: Key::of(&key),
        data: Data::Buffer(BufferData::from_cpu(Key::of(&key), samples)),
    };
    let mut call = |argument: KeyedData, state: &mut SimulationState| {
        state.begin_step();
        output_of_pull(executable.pull(
            StateAccess::Step(state),
            call_arguments(&[argument]),
            &mut shared,
        ))
    };
    call(argument(vec![0.5; 8], 1), &mut state);
    assert_eq!(state.executed_ops(), [OpIndex(0)]);
    let output = call(argument(vec![0.25; 8], 2), &mut state);
    assert_eq!(state.executed_ops(), [OpIndex(0)]);
    let Data::Value(Value::Number(NumberValue(volume))) = output.data.data else {
        panic!("a volume is a float");
    };
    assert!((volume - 0.25).abs() < 1e-6);
    call(argument(vec![0.25; 8], 2), &mut state);
    assert_eq!(state.executed_ops(), []);
}

/// A feedback graph whose state holds an image of the render size: each
/// frame shows what the step before wrote.
fn render_size_feedback() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let steps_ago = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let mut entry = DataFunctionCode {
        operations: vec![
            flat_color(color, Operand::Parameter(0)),
            Operation::StateWrite(OpStateWrite {
                seed_arguments: Vec::new(),
                id: StateId(3),
                next: UntypedInputPin { from: output_of(0) },
            }),
            Operation::StateRead(OpStateRead {
                seed_arguments: Vec::new(),
                id: StateId(3),
                steps_ago: InputPin::new(steps_ago),
                roles: forwarding_render_size(Operand::Parameter(0), 1),
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        states: BTreeMap::new(),
    };
    declare_image_state(&mut functions, &mut entry, StateId(3), red());
    Arc::new(functions.finish(entry).unwrap())
}

/// The keys of what a simulation of `render_size_feedback` shows over three
/// frames, with an export at `export_size` rendered after each step.
fn shown_keys(runtime: &mut Runtime, export_size: Option<ImageSize>) -> Vec<Key> {
    let mut simulation = runtime.instantiate(render_size_feedback()).unwrap();
    (0..3)
        .map(|_| {
            step(runtime, &mut simulation);
            if let Some(export_size) = export_size {
                render_at(runtime, &simulation, export_size);
            }
            render_at(runtime, &simulation, size()).key()
        })
        .collect()
}

#[test]
fn an_export_between_two_frames_leaves_the_next_one_as_it_would_have_been() {
    let mut runtime = Runtime::new_headless().unwrap();
    let without_export = shown_keys(&mut runtime, None);
    let with_export = shown_keys(&mut runtime, Some(ImageSize::new(8, 8).unwrap()));
    assert_eq!(with_export, without_export);
}

#[test]
fn a_render_at_the_size_of_the_step_runs_nothing() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(render_size_feedback()).unwrap();
    step(&mut runtime, &mut simulation);
    let stepped = simulation.state.executed_ops();
    render_at(&mut runtime, &simulation, size());
    assert_eq!(simulation.state.executed_ops(), stepped);
}

/// Two functions reading one state id, which only their seeds tell apart:
/// on a miss, each shows its own seed, though one store serves both.
#[test]
fn two_functions_reading_one_state_with_two_seeds_show_two_values() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut red = runtime
        .instantiate(reading_a_state(red(), None, 1))
        .unwrap();
    let mut green = runtime
        .instantiate(reading_a_state(green(), None, 1))
        .unwrap();
    // Twice: a key asked for in a second step is published.
    pixel_of_a_frame(&mut runtime, &mut red);
    let red_shown = pixel_of_a_frame(&mut runtime, &mut red);
    let green_shown = pixel_of_a_frame(&mut runtime, &mut green);
    assert_ne!(red_shown, green_shown);
}

/// A state 1 step deep, written green each step, read 2 steps ago: past its
/// depth, the read shows the seed, red, every frame - even once the entry
/// it would land on is kept - and says why.
#[test]
fn a_read_past_the_depth_shows_the_seed_and_warns() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(reading_a_state(red(), Some(green()), 2))
        .unwrap();
    for _ in 0..3 {
        let shown = pixel_of_a_frame(&mut runtime, &mut simulation);
        assert_eq!(shown, [255, 0, 0, 255]);
        assert!(!simulation.warnings().is_empty());
    }
}

/// A state written green each step, seeded with the colour its seed is
/// called with: the seed runs on the first read, then the history is read
/// while the colour keeps its key, and a new colour re-seeds the state,
/// once.
#[test]
fn a_state_is_seeded_first_then_again_only_when_its_seed_arguments_change() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(seeded_state(WrittenFrom::Green, 1))
        .unwrap();
    set(&mut simulation, "seed", red());
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut simulation),
        [255, 0, 0, 255]
    );
    assert!(seed_ops_run(&simulation) > 0);
    for _ in 0..2 {
        assert_eq!(
            pixel_of_a_frame(&mut runtime, &mut simulation),
            [0, 255, 0, 255]
        );
        assert_eq!(seed_ops_run(&simulation), 0);
    }
    set(&mut simulation, "seed", blue());
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut simulation),
        [0, 0, 255, 255]
    );
    assert!(seed_ops_run(&simulation) > 0);
    for _ in 0..2 {
        assert_eq!(
            pixel_of_a_frame(&mut runtime, &mut simulation),
            [0, 255, 0, 255]
        );
        assert_eq!(seed_ops_run(&simulation), 0);
    }
}

/// Seed arguments changed and changed back re-seed the state each time: what
/// was written under the first ones, still kept, is another past.
#[test]
fn seed_arguments_changed_back_re_seed_the_state_rather_than_resume_it() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(seeded_state(WrittenFrom::Green, 1))
        .unwrap();
    let shown = [red(), red(), blue(), red()].map(|seed| {
        set(&mut simulation, "seed", seed);
        pixel_of_a_frame(&mut runtime, &mut simulation)
    });
    assert_eq!(
        shown,
        [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 0, 0, 255]
        ]
    );
}

/// Read 0 steps ago by what another state's write is fed, or by a call of a
/// scene with a state of its own, a state is read in its step half, before
/// its step writes: it shows its seed, and says why.
#[test]
fn a_read_of_this_step_feeding_what_the_step_changes_shows_the_seed_and_warns() {
    for fed in [
        ReadNowFeeds::AnotherStatesWrite,
        ReadNowFeeds::AStatefulCall,
    ] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(read_now_feeding(fed)).unwrap();
        for _ in 0..2 {
            assert_eq!(
                pixel_of_a_frame(&mut runtime, &mut simulation),
                [255, 0, 0, 255]
            );
            assert!(!simulation.warnings().is_empty());
        }
    }
}

/// What a state read 0 steps ago feeds, besides the output.
#[derive(Clone, Copy)]
enum ReadNowFeeds {
    AnotherStatesWrite,
    AStatefulCall,
}

/// An executable showing its state 3, seeded red and written green each step,
/// read 0 steps ago (op 2), which also feeds what `fed` says.
fn read_now_feeding(fed: ReadNowFeeds) -> Arc<Executable> {
    const STATE: StateId = StateId(3);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let green = constant(&mut pool, green());
    let steps_ago = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let write = |id, next| {
        Operation::StateWrite(OpStateWrite {
            id,
            next: UntypedInputPin { from: next },
            seed_arguments: Vec::new(),
        })
    };
    let mut operations = vec![
        flat_color(green, Operand::Parameter(0)),
        write(STATE, output_of(0)),
        Operation::StateRead(OpStateRead {
            id: STATE,
            steps_ago: InputPin::new(steps_ago),
            seed_arguments: Vec::new(),
            roles: forwarding_render_size(Operand::Parameter(0), 1),
        }),
    ];
    let mut entry_states = vec![STATE];
    match fed {
        ReadNowFeeds::AnotherStatesWrite => {
            operations.push(write(StateId(4), output_of(2)));
            entry_states.push(StateId(4));
        }
        ReadNowFeeds::AStatefulCall => {
            let mut scene = DataFunctionCode {
                operations: vec![write(StateId(7), Operand::Parameter(0))],
                parameters: BTreeMap::from([(0, Parameter::new(DataType::COLOR_IMAGE))]),
                outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
                ..DataFunctionCode::default()
            };
            declare_image_state(&mut functions, &mut scene, StateId(7), red());
            let scene = functions.add(scene).unwrap();
            operations.push(call(scene, output_of(2)));
        }
    }
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        operations,
        constants: pool.constants,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        ..DataFunctionCode::default()
    };
    for id in entry_states {
        declare_image_state(&mut functions, &mut entry, id, red());
    }
    Arc::new(functions.finish(entry).unwrap())
}

/// Read 0 steps ago by the output alone, a state shows what its step just
/// wrote, from the first frame, and warns of nothing: the step makes that
/// output, so the render after it runs nothing.
#[test]
fn a_read_of_this_step_in_the_output_half_shows_what_the_step_wrote() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(seeded_state(WrittenFrom::Green, 0))
        .unwrap();
    set(&mut simulation, "seed", red());
    for _ in 0..2 {
        step(&mut runtime, &mut simulation);
        let stepped = executed_anywhere(&simulation);
        let rendered = render_at(&mut runtime, &simulation, size());
        assert_eq!(executed_anywhere(&simulation), stepped);
        assert_eq!(first_pixel(&mut runtime, &rendered), [0, 255, 0, 255]);
        assert!(simulation.warnings().is_empty());
    }
}

/// Read 0 steps ago by what feeds its own write, a state would read what
/// its step is writing: it shows its seed, and says why.
#[test]
fn a_read_of_this_step_in_the_step_half_shows_the_seed_and_warns() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(seeded_state(WrittenFrom::TheRead, 0))
        .unwrap();
    set(&mut simulation, "seed", red());
    for _ in 0..2 {
        assert_eq!(
            pixel_of_a_frame(&mut runtime, &mut simulation),
            [255, 0, 0, 255]
        );
        assert!(!simulation.warnings().is_empty());
    }
}

/// A scene whose state alternates between 0 and 1, shown 0 steps ago, placed
/// by an entry with no state of its own: each frame shows what its step
/// wrote, though nothing the entry reads moves between the step and the
/// render.
#[test]
fn a_scene_showing_what_its_step_wrote_shows_it_through_a_caller_without_state() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(placing_an_alternating_scene()).unwrap();
    for written in [1.0, 0.0, 1.0, 0.0] {
        step(&mut runtime, &mut simulation);
        let rendered = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap();
        assert_eq!(only_number(rendered), written);
    }
}

/// A scene showing what its step wrote, stepped as halves, called inside a
/// call passing it an image made at its own render size: its step half reads
/// every argument while the call is decided, so the outer call gives that
/// render size's data, not only its key.
#[test]
fn a_scene_stepped_as_halves_inside_a_call_reads_what_it_is_passed() {
    const STATE: StateId = StateId(7);
    let mut functions = ExecutableBuilder::new();
    let mut scene = {
        let mut pool = Pool::default();
        let now = constant(&mut pool, Value::Integer(IntegerValue(0)));
        DataFunctionCode {
            operations: vec![
                Operation::StateWrite(OpStateWrite {
                    id: STATE,
                    next: UntypedInputPin {
                        from: Operand::Parameter(0),
                    },
                    seed_arguments: Vec::new(),
                }),
                Operation::StateRead(OpStateRead {
                    id: STATE,
                    steps_ago: InputPin::new(now),
                    seed_arguments: Vec::new(),
                    roles: forwarding_render_size(Operand::Parameter(1), 1),
                }),
            ],
            parameters: BTreeMap::from([
                (0, Parameter::new(DataType::COLOR_IMAGE)),
                (1, render_size_parameter()),
            ]),
            outputs: vec![DataFunctionOutput::untyped(output_of(1))],
            constants: pool.constants,
            ..DataFunctionCode::default()
        }
    };
    declare_image_state(&mut functions, &mut scene, STATE, red());
    let scene = functions.add(scene).unwrap();
    let placing = {
        let mut pool = Pool::default();
        let green = constant(&mut pool, green());
        DataFunctionCode {
            operations: vec![
                flat_color(green, Operand::Parameter(0)),
                Operation::Call(OpCall {
                    function: scene,
                    arguments: vec![
                        UntypedInputPin { from: output_of(0) },
                        UntypedInputPin {
                            from: Operand::Parameter(1),
                        },
                    ],
                    call_site: None,
                    rate: CallRate::EveryFrame,
                }),
            ],
            parameters: BTreeMap::from([
                (0, render_size_parameter()),
                (1, render_size_parameter()),
            ]),
            outputs: vec![DataFunctionOutput::untyped(output_of(1))],
            constants: pool.constants,
            ..DataFunctionCode::default()
        }
    };
    let placing = functions.add(placing).unwrap();
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: placing,
            arguments: vec![
                UntypedInputPin {
                    from: Operand::Parameter(0),
                };
                2
            ],
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    step(&mut runtime, &mut simulation);
    let rendered = render_at(&mut runtime, &simulation, size());
    assert_eq!(first_pixel(&mut runtime, &rendered), [0, 255, 0, 255]);
}

/// The one output a render gave, a number.
fn only_number(outputs: Vec<Data>) -> f64 {
    let [Data::Value(Value::Number(NumberValue(number)))] = <[Data; 1]>::try_from(outputs).unwrap()
    else {
        panic!("the render gave no number");
    };
    number
}

/// An entry calling, every frame, a scene whose number state, seeded with 0,
/// is written `1 - ` what it was a step ago, and shown 0 steps ago.
fn placing_an_alternating_scene() -> Arc<Executable> {
    const STATE: StateId = StateId(0);
    let mut functions = ExecutableBuilder::new();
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
    let scene = {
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
                segments: bake_template("1 - {x}", &["x"]).unwrap(),
                inputs: vec![InputPin::new(output_of(0))],
            }),
            Operation::StateWrite(OpStateWrite {
                id: STATE,
                next: UntypedInputPin { from: output_of(1) },
                seed_arguments: Vec::new(),
            }),
            read(&mut pool, 0),
        ];
        let mut scene = DataFunctionCode {
            outputs: vec![DataFunctionOutput::untyped(output_of(3))],
            operations,
            constants: pool.constants,
            ..DataFunctionCode::default()
        };
        scene.states.insert(
            STATE,
            StateDeclaration {
                data_type: DataType::NUMBER,
                history_depth: NonZeroUsize::MIN,
                seed,
                seeded_together_with: Vec::new(),
            },
        );
        functions.add(scene).unwrap()
    };
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: scene,
            arguments: Vec::new(),
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The only read of a state 1 step deep, 1 step ago, feeding the state's
/// write, lends its entry - each other read showing what the step wrote - so
/// its reader writes it in place; a value written as it was read would be
/// skipped as unchanged, so it lends nothing, nor does a read another read
/// shares, one a render pulls again for the output, or a deeper state's.
#[test]
fn only_the_one_read_feeding_its_state_s_write_lends_its_entry() {
    let runtime = Runtime::new_headless().unwrap();
    let lends = |shape: LendingShape| {
        let loaded = LoadedExecutable::load(
            &runtime.handle(),
            incremented_state(shape),
            &mut SimulationState::new(),
        )
        .unwrap();
        loaded.entry_analysis().lends_its_entry.clone()
    };
    assert_eq!(lends(LendingShape::Lending), [true, false, false, false]);
    for shape in [
        LendingShape::ShownAStepAgo,
        LendingShape::WrittenAsRead,
        LendingShape::ShownAsIncremented,
        LendingShape::TwoStepsDeep,
    ] {
        assert!(!lends(shape).contains(&true));
    }
}

/// A step failing after a read lent its entry, before the update that would
/// write it ran, keeps the state: the next step goes on from it rather than
/// seeding it again.
#[test]
fn a_step_failing_after_a_read_lent_its_entry_keeps_the_state() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(incremented_through_a_file()).unwrap();
    {
        let loaded = LoadedExecutable::load(
            &runtime.handle(),
            incremented_through_a_file(),
            &mut SimulationState::new(),
        )
        .unwrap();
        assert!(loaded.entry_analysis().lends_its_entry[0]);
    }
    let mut frame_with_path = |path: &str| {
        set(&mut simulation, "path", Value::Path(PathValue::new(path)));
        runtime
            .step::<Await>(&mut simulation, &roles_at(size()), None)
            .and_then(|stepped| stepped.into_done())?;
        let rendered = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)?
            .into_done()?;
        Ok::<_, Error>(only_number(rendered))
    };
    assert_eq!(frame_with_path("").unwrap(), 1.0);
    assert_eq!(frame_with_path("").unwrap(), 2.0);
    assert!(frame_with_path("/this/file/does/not/exist.txt").is_err());
    assert_eq!(frame_with_path("").unwrap(), 3.0);
}

/// A number state, seeded with 0, read 1 step ago (op 0) and written one
/// more (op 3) by a call (op 2) also passed what the file at the stored
/// `path` holds (op 1) - failing when it is missing - and shown 0 steps ago
/// (op 4).
fn incremented_through_a_file() -> Arc<Executable> {
    const STATE: StateId = StateId(0);
    let mut functions = ExecutableBuilder::new();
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
    let incremented = functions
        .add(DataFunctionCode {
            operations: vec![Operation::MathExpression(OpMathExpression {
                segments: bake_template("{x} + 1", &["x"]).unwrap(),
                inputs: vec![InputPin::new(Operand::Parameter(0))],
            })],
            parameters: BTreeMap::from([
                (0, Parameter::new(DataType::NUMBER)),
                (1, Parameter::new(DataType::BYTES.optional())),
            ]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let read = |pool: &mut Pool, steps_ago: i64| {
        Operation::StateRead(OpStateRead {
            id: STATE,
            steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        })
    };
    let path = stored(&mut pool, "path", DataType::PATH);
    let operations = vec![
        read(&mut pool, 1),
        load_file(path),
        Operation::Call(OpCall {
            function: incremented,
            arguments: vec![
                UntypedInputPin { from: output_of(0) },
                UntypedInputPin { from: output_of(1) },
            ],
            call_site: None,
            rate: CallRate::EveryFrame,
        }),
        Operation::StateWrite(OpStateWrite {
            id: STATE,
            next: UntypedInputPin { from: output_of(2) },
            seed_arguments: Vec::new(),
        }),
        read(&mut pool, 0),
    ];
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(4))],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        ..DataFunctionCode::default()
    };
    entry.states.insert(
        STATE,
        StateDeclaration {
            data_type: DataType::NUMBER,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
    Arc::new(functions.finish(entry).unwrap())
}

/// How `incremented_state` departs from a state lending its entry.
#[derive(Clone, Copy, PartialEq)]
enum LendingShape {
    Lending,
    /// Its output reads it 1 step ago too.
    ShownAStepAgo,
    /// Its write is fed the read itself.
    WrittenAsRead,
    /// Its output is what feeds its write.
    ShownAsIncremented,
    TwoStepsDeep,
}

/// A number state read 1 step ago (op 0), incremented (op 1) and written (op
/// 2), shown 0 steps ago (op 3), seeded with 0.
fn incremented_state(shape: LendingShape) -> Arc<Executable> {
    const STATE: StateId = StateId(0);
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
            next: UntypedInputPin {
                from: output_of(match shape {
                    LendingShape::WrittenAsRead => 0,
                    _ => 1,
                }),
            },
            seed_arguments: Vec::new(),
        }),
        read(
            &mut pool,
            match shape {
                LendingShape::ShownAStepAgo => 1,
                _ => 0,
            },
        ),
    ];
    let mut functions = ExecutableBuilder::new();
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
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(match shape {
            LendingShape::ShownAsIncremented => 1,
            _ => 3,
        }))],
        operations,
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    let history_depth = match shape {
        LendingShape::TwoStepsDeep => NonZeroUsize::new(2).unwrap(),
        _ => NonZeroUsize::MIN,
    };
    entry.states.insert(
        STATE,
        StateDeclaration {
            data_type: DataType::NUMBER,
            history_depth,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
    Arc::new(functions.finish(entry).unwrap())
}

/// What a state's write is fed.
enum WrittenFrom {
    Green,
    /// The read showing the state, which is then of the step half.
    TheRead,
}

/// An executable showing its state 3, read `steps_ago` back: an image 1
/// step deep, seeded with the colour `seed` - a stored value, the argument of
/// the seed - at the render size, and written each step from `written`.
fn seeded_state(written: WrittenFrom, steps_ago: i64) -> Arc<Executable> {
    const STATE: StateId = StateId(3);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let seed_color = stored(&mut pool, "seed", DataType::COLOR);
    let seed_arguments = vec![UntypedInputPin { from: seed_color }];
    let steps_ago = constant(&mut pool, Value::Integer(IntegerValue(steps_ago)));
    let read = Operation::StateRead(OpStateRead {
        id: STATE,
        steps_ago: InputPin::new(steps_ago),
        seed_arguments: seed_arguments.clone(),
        roles: forwarding_render_size(Operand::Parameter(0), 1),
    });
    let write = |next| {
        Operation::StateWrite(OpStateWrite {
            id: STATE,
            next: UntypedInputPin { from: next },
            seed_arguments: seed_arguments.clone(),
        })
    };
    let (operations, shown) = match written {
        WrittenFrom::Green => {
            let green = constant(&mut pool, green());
            (
                vec![
                    flat_color(green, Operand::Parameter(0)),
                    write(output_of(0)),
                    read,
                ],
                output_of(2),
            )
        }
        WrittenFrom::TheRead => (vec![read, write(output_of(0))], output_of(0)),
    };
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(shown)],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        ..DataFunctionCode::default()
    };
    let seed = functions.add(argument_at_render_size()).unwrap();
    entry.states.insert(
        STATE,
        StateDeclaration {
            data_type: DataType::COLOR_IMAGE,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
    Arc::new(functions.finish(entry).unwrap())
}

/// The colour it is called with, at the render size its role parameter
/// gives.
fn argument_at_render_size() -> DataFunctionCode {
    let color = Parameter {
        data_type: DataType::COLOR,
        role: None,
        role_part: 0,
        name: None,
    };
    DataFunctionCode {
        operations: vec![flat_color(Operand::Parameter(0), Operand::Parameter(1))],
        parameters: BTreeMap::from([(0, color), (1, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    }
}

/// How many ops ran in calls since the last step began: in a seed, for a
/// executable whose only calls are its state's seed.
fn seed_ops_run(simulation: &Simulation) -> usize {
    lock(&simulation.state.executed)
        .iter()
        .filter(|(path, _)| !path.is_entry())
        .count()
}

/// An integer a uniform clamps warns once: the same warning while it keeps
/// not fitting, though it changes and the op runs again, none once it fits,
/// and a new one when it no longer does.
#[test]
fn a_clamped_uniform_integer_warns_once_while_it_lasts() {
    let mut pool = Pool::default();
    let count = stored(&mut pool, "count", DataType::INTEGER);
    let function = DataFunctionCode {
        operations: vec![Operation::UniformBuffer(OpUniformBuffer {
            size_in_bytes: 4,
            uniforms: vec![Uniform {
                name: "count".to_owned(),
                offset_in_bytes: 0,
                value: UntypedInputPin { from: count },
                field: EncodedField::new(Stored::INTEGER_I32).unwrap(),
                narrowing: slots::Narrowing::Clamp,
            }],
        })],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        states: BTreeMap::new(),
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(function)).unwrap();
    let mut warnings_at = |count: i64| {
        set_int(&mut simulation, "count", count);
        step(&mut runtime, &mut simulation);
        simulation.warnings()
    };
    let too_big = i64::from(i32::MAX) + 1;

    let first = warnings_at(too_big);
    assert_eq!(first.len(), 1);
    assert!(first[0].to_string().contains(&too_big.to_string()));
    let again = warnings_at(too_big + 1);
    assert_eq!(again.len(), 1);
    assert!(again[0].same_text(&first[0]));
    assert!(warnings_at(1).is_empty());
    let after_fitting = warnings_at(too_big + 2);
    assert!(
        after_fitting[0]
            .to_string()
            .contains(&(too_big + 2).to_string())
    );
}

/// An executable showing its state 3 `steps_ago` back: an image 1 step deep,
/// `seed` at the render size until written, and written `written` at the
/// render size each step, if given.
fn reading_a_state(seed: Value, written: Option<Value>, steps_ago: i64) -> Arc<Executable> {
    const STATE: StateId = StateId(3);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let steps_ago = constant(&mut pool, Value::Integer(IntegerValue(steps_ago)));
    let mut operations = Vec::new();
    if let Some(written) = written {
        let color = constant(&mut pool, written);
        operations.push(flat_color(color, Operand::Parameter(0)));
        operations.push(Operation::StateWrite(OpStateWrite {
            seed_arguments: Vec::new(),
            id: STATE,
            next: UntypedInputPin { from: output_of(0) },
        }));
    }
    operations.push(Operation::StateRead(OpStateRead {
        seed_arguments: Vec::new(),
        id: STATE,
        steps_ago: InputPin::new(steps_ago),
        roles: forwarding_render_size(Operand::Parameter(0), 1),
    }));
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(operations.len() - 1))],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        ..DataFunctionCode::default()
    };
    declare_image_state(&mut functions, &mut entry, STATE, seed);
    Arc::new(functions.finish(entry).unwrap())
}

/// Steps and renders one frame; its output's first pixel.
fn pixel_of_a_frame(runtime: &mut Runtime, simulation: &mut Simulation) -> [u8; 4] {
    let output = step_and_render(runtime, simulation);
    first_pixel(runtime, &output)
}

/// An output whose key changes every step is never asked for twice, so its
/// render after the step does not publish it either.
#[test]
fn an_animated_output_leaves_nothing_in_the_store() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(constant_size_variable_color()))
        .unwrap();
    let mut ram_after_each_frame = Vec::new();
    for frame_index in 0..4 {
        let tint = ColorValue {
            r: 0.0,
            g: frame_index as f32 / 4.0,
            b: 0.0,
            a: 1.0,
        };
        set(&mut simulation, "tint", Value::Color(tint));
        frame(&mut runtime, &mut simulation);
        ram_after_each_frame.push(runtime.memory_caps_and_use().1.ram);
    }
    assert_eq!(ram_after_each_frame[1], ram_after_each_frame[3]);
}

/// `scene_with_a_state` called twice, and a function passing its first
/// argument through, calling both: each call keeps its own state.
fn two_calls_of_one_scene() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let first_of_two = functions
        .add(DataFunctionCode {
            operations: vec![],
            constants: vec![],
            parameters: BTreeMap::from([
                (0, Parameter::new(DataType::COLOR_IMAGE)),
                (1, Parameter::new(DataType::COLOR_IMAGE)),
            ]),
            stored_reads: vec![],
            outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
            states: BTreeMap::new(),
        })
        .unwrap();
    let call = |function, arguments: Vec<Operand>| {
        Operation::Call(OpCall {
            function,
            arguments: arguments
                .into_iter()
                .map(|from| UntypedInputPin { from })
                .collect(),
            call_site: None,
            rate: CallRate::EveryFrame,
        })
    };
    let entry = DataFunctionCode {
        operations: vec![
            call(scene, vec![]),
            call(scene, vec![]),
            call(first_of_two, vec![output_of(0), output_of(1)]),
        ],
        constants: vec![],
        parameters: BTreeMap::from([]),
        stored_reads: vec![],
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        states: BTreeMap::new(),
    };
    Arc::new(functions.finish(entry).unwrap())
}

#[test]
fn two_calls_of_one_function_keep_two_states() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(two_calls_of_one_scene()).unwrap();
    frame(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.states.history_count(), 2);
}

/// A call's output is its callee's, which the callee keeps: the call is never
/// published, so one output is one store entry.
#[test]
fn a_call_is_never_published() {
    let runtime = Runtime::new_headless().unwrap();
    let executable = two_calls_of_one_scene();
    let loaded =
        LoadedExecutable::load(&runtime.handle(), executable, &mut SimulationState::new()).unwrap();
    let publishes = &loaded.entry_analysis().publishes;
    assert!(!publishes[0] && !publishes[1] && !publishes[2]);
}

/// An entry reading the render size steps only when its driver gives one.
#[test]
fn a_step_whose_driver_gives_no_render_size_errors() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(color_at_render_size(red())))
        .unwrap();
    let stepped = runtime.step::<Await>(
        &mut simulation,
        &roles_only(|role: &InheritedRole| Err(internal_error!("no {role}"))),
        None,
    );
    assert!(stepped.is_err());
}

/// An entry parameter playing no inherited role - an input of the root
/// itself - is asked of its driver by its name, and a role by the role.
#[test]
fn the_driver_gives_the_root_s_own_inputs_by_name() {
    let entry = DataFunctionCode {
        operations: vec![flat_color(Operand::Parameter(0), Operand::Parameter(1))],
        parameters: BTreeMap::from([
            (0, Parameter::new(DataType::of_value(&red())).named("color")),
            (1, render_size_parameter()),
        ]),
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(entry)).unwrap();
    let at_size = roles_at(size());
    let arguments = |parameter: EntryParameter<'_>| match parameter {
        EntryParameter::Input("color") => Ok(vec![Data::Value(green())]),
        parameter => at_size(parameter),
    };
    runtime
        .step::<Await>(&mut simulation, &arguments, None)
        .unwrap()
        .into_done()
        .unwrap();
    let image = only_image(
        runtime
            .render::<Await>(&simulation, &arguments, None)
            .unwrap()
            .into_done()
            .unwrap(),
    );
    assert_eq!(first_pixel(&mut runtime, &image), [0, 255, 0, 255]);
}

/// A role of several parts, the audio, is asked of its driver once, and each part it gives
/// reaches the parameter of its index, keyed by its content.
#[test]
fn a_bundle_role_s_parts_reach_its_parameters_in_order() {
    let audio = InheritedRole::Audio {
        history: std::time::Duration::from_millis(100),
    };
    let parts = audio_table().slot_type().leaf_types();
    let entry = DataFunctionCode {
        parameters: (parts.iter().enumerate())
            .map(|(part, leaf)| {
                let parameter = Parameter {
                    data_type: DataType::Slot(leaf.clone().into()),
                    role: Some(Role::Inherited(audio.clone())),
                    role_part: part,
                    name: None,
                };
                (part, parameter)
            })
            .collect(),
        outputs: (0..parts.len())
            .map(|part| DataFunctionOutput::untyped(Operand::Parameter(part)))
            .collect(),
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(entry)).unwrap();
    let asked = std::cell::Cell::new(0);
    let arguments = |parameter: EntryParameter<'_>| {
        assert!(matches!(parameter, EntryParameter::Role(role) if *role == audio));
        asked.set(asked.get() + 1);
        Ok(audio_argument([vec![1.0, 2.0], vec![3.0, 4.0]], 44_100.0))
    };
    runtime
        .step::<Await>(&mut simulation, &arguments, None)
        .unwrap()
        .into_done()
        .unwrap();
    let outputs = runtime
        .render::<Await>(&simulation, &arguments, None)
        .unwrap()
        .into_done()
        .unwrap();
    assert_eq!(asked.get(), 2, "asked once per pull, not once per part");
    let [Data::Buffer(left), Data::Buffer(right), Data::Value(rate)] =
        <[Data; 3]>::try_from(outputs).unwrap()
    else {
        panic!("the parts come back in the order of the parameters");
    };
    let key_of = |samples: Vec<f32>| BufferData::from_cpu_keyed_by_content(samples).key();
    assert_eq!(left.key(), key_of(vec![1.0, 2.0]));
    assert_eq!(right.key(), key_of(vec![3.0, 4.0]));
    assert_eq!(rate, Value::Frequency(FrequencyValue(44_100.0)));
}

/// The loss stays until a recovery succeeds: a pull after it renders again,
/// on the new device, once its simulation is instantiated again.
#[test]
fn a_lost_device_is_recovered_by_the_next_pull() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(color_at_render_size(red())))
        .unwrap();
    runtime.gpu().device.destroy();
    // The loss is told on the device's next poll.
    let _ = runtime.poll_device();
    let lost = runtime.step::<Await>(&mut simulation, &roles_at(size()), None);
    assert!(lost.unwrap_err().find::<crate::DeviceLost>().is_some());
    let mut simulation = runtime
        .instantiate(executable_of(color_at_render_size(red())))
        .unwrap();
    let image = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &image), [255, 0, 0, 255]);
}

/// A render gives the graph's output as it is, whatever render size its
/// driver gives: fitting the root to it is the graph's work
/// (`253-Root Fitted to the Render Size.md`). A graph reading no render size
/// is never asked one.
#[test]
fn a_render_gives_the_output_as_it_is_and_asks_only_what_the_entry_reads() {
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let own_size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let entry = DataFunctionCode {
        operations: vec![flat_color(color, own_size)],
        constants: pool.constants,
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable_of(entry)).unwrap();
    let no_role = roles_only(|role: &InheritedRole| Err(internal_error!("asked for the {role}")));
    runtime
        .step::<Await>(&mut simulation, &no_role, None)
        .unwrap()
        .into_done()
        .unwrap();
    let image = only_image(
        runtime
            .render::<Await>(&simulation, &no_role, None)
            .unwrap()
            .into_done()
            .unwrap(),
    );
    assert_eq!(image.size().unwrap(), size());
}

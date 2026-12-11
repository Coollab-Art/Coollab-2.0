//! A readback is a job: what a `Live` pull shows while it is in flight, and
//! what an `Await` one waits for.

use super::*;
use crate::operations::{CallRate, OpCountFromInteger, OpGrowBuffer, OpReadBack, OpZeroedBuffer};
use std::num::NonZeroUsize;

/// A zeroed buffer as long as the stored value `length`, read back.
fn read_back_zeros() -> Arc<Executable> {
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    executable_of(DataFunctionCode {
        operations: vec![
            Operation::CountFromInteger(OpCountFromInteger {
                integer: InputPin::new(length),
                fed_pin: "count".to_owned(),
            }),
            Operation::ZeroedBuffer(OpZeroedBuffer {
                element: Stored::NUMBER_F32,
                length: BufferLength::Count(InputPin::new(output_of(0))),
            }),
            Operation::ReadBack(OpReadBack {
                data: vec![UntypedInputPin { from: output_of(1) }],
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    })
}

/// Steps and renders one `Live` frame of `read_back_zeros` at `length`: how
/// many zeros it shows - none before a readback landed - and whether it was
/// loading.
fn live_zeros(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    length: i64,
) -> (Option<usize>, bool) {
    set_int(simulation, "length", length);
    runtime
        .step::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let rendered = runtime
        .render::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let loading = matches!(rendered, LiveEvaluation::Loading(_));
    // The readback is the entry's first output.
    let Some(Data::Option(zeros)) = rendered.into_value().into_iter().next() else {
        panic!("the readback gave no option");
    };
    let length = zeros.map(|zeros| match *zeros {
        Data::Buffer(zeros) => zeros.known_len().unwrap(),
        other => panic!("not a buffer read back: {other:?}"),
    });
    (length, loading)
}

/// A `Live` readback shows nothing read back, then the latest readback done,
/// though the step asking for it is long past, while one more is in flight -
/// never a second, which would be dropped before it is done every time the
/// readback's key moves. Only nothing read back yet is loading: the latest
/// done is how a readback always lags.
#[test]
fn a_live_readback_shows_the_latest_one_done_with_one_in_flight() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    spawner.release();
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 2),
        (Some(1), false)
    );
    assert_eq!(spawner.spawned(), 2);
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 3),
        (Some(1), false)
    );
    assert_eq!(spawner.spawned(), 2);
    spawner.release();
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 3),
        (Some(2), false)
    );
    spawner.release();
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 3),
        (Some(3), false)
    );
}

/// A `Live` readback that failed is reported, though the step that started
/// it is past and the next one asks for another key; the pull after starts
/// the next readback.
#[test]
fn a_failed_live_readback_is_reported() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    spawner.fail();
    set_int(&mut simulation, "length", 2);
    assert!(
        runtime
            .step::<Live>(&mut simulation, &roles_at(size()), None)
            .is_err()
    );
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (None, true));
    assert_eq!(spawner.spawned(), 2);
}

const SEEDED: StateId = StateId(5);

/// Zeros as many as its integer argument: the seed of the `SEEDED` state.
fn zeros_seed(functions: &mut ExecutableBuilder) -> DataFunctionId {
    functions
        .add(DataFunctionCode {
            operations: vec![
                Operation::CountFromInteger(OpCountFromInteger {
                    integer: InputPin::new(Operand::Parameter(0)),
                    fed_pin: "count".to_owned(),
                }),
                Operation::ZeroedBuffer(OpZeroedBuffer {
                    element: Stored::NUMBER_F32,
                    length: BufferLength::Count(InputPin::new(output_of(0))),
                }),
            ],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(1))],
            ..DataFunctionCode::default()
        })
        .unwrap()
}

/// A read of the `SEEDED` state `steps_ago`, its seed called with the
/// scene's first parameter, in `pool`.
fn read_seeded(pool: &mut Pool, steps_ago: i64) -> Operation {
    Operation::StateRead(OpStateRead {
        id: SEEDED,
        steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
        seed_arguments: vec![UntypedInputPin {
            from: Operand::Parameter(0),
        }],
        roles: ForwardedRoles::default(),
    })
}

/// The write of the `SEEDED` state from `next`, its seed called with the
/// scene's first parameter.
fn write_seeded(next: Operand) -> Operation {
    Operation::StateWrite(OpStateWrite {
        id: SEEDED,
        next: UntypedInputPin { from: next },
        seed_arguments: vec![UntypedInputPin {
            from: Operand::Parameter(0),
        }],
    })
}

/// A scene of `operations`, reading `parameters`, keeping the `SEEDED`
/// state, 1 step deep, seeded with zeros as many as its first parameter.
fn seeded_scene(
    functions: &mut ExecutableBuilder,
    operations: Vec<Operation>,
    pool: Pool,
    parameters: BTreeMap<usize, Parameter>,
    outputs: Vec<DataFunctionOutput>,
) -> DataFunctionId {
    let seed = zeros_seed(functions);
    let mut scene = DataFunctionCode {
        operations,
        constants: pool.constants,
        parameters,
        outputs,
        ..DataFunctionCode::default()
    };
    scene.states.insert(
        SEEDED,
        StateDeclaration {
            data_type: DataType::NUMBER_BUFFER,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: Vec::new(),
        },
    );
    functions.add(scene).unwrap()
}

/// A scene keeping the `SEEDED` state as it is, seeded with zeros as many as
/// its argument, and showing it.
fn kept_seeded_state(functions: &mut ExecutableBuilder) -> DataFunctionId {
    let mut pool = Pool::default();
    let operations = vec![read_seeded(&mut pool, 1), write_seeded(output_of(0))];
    seeded_scene(
        functions,
        operations,
        pool,
        BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
        vec![DataFunctionOutput::untyped(output_of(0))],
    )
}

/// A readback of `data`.
fn read_back(data: Operand) -> Operation {
    Operation::ReadBack(OpReadBack {
        data: vec![UntypedInputPin { from: data }],
    })
}

/// A call of `function`, every frame, with `arguments`.
fn call(function: DataFunctionId, arguments: &[Operand]) -> Operation {
    Operation::Call(OpCall {
        function,
        arguments: (arguments.iter())
            .map(|&from| UntypedInputPin { from })
            .collect(),
        call_site: None,
        rate: CallRate::EveryFrame,
    })
}

/// An entry of `operations`, reading the stored values `pool` declares,
/// returning `outputs`.
fn entry_of(
    functions: ExecutableBuilder,
    operations: Vec<Operation>,
    pool: Pool,
    outputs: Vec<DataFunctionOutput>,
) -> Arc<Executable> {
    let entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs,
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The entry calls `kept_seeded_state` with the stored value `length`, and
/// reads back what it shows.
fn read_back_a_seeded_state() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = kept_seeded_state(&mut functions);
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    let operations = vec![call(scene, &[length]), read_back(output_of(0))];
    entry_of(
        functions,
        operations,
        pool,
        vec![DataFunctionOutput::untyped(output_of(1))],
    )
}

/// A state seeded again stands in with nothing read back before: the
/// readback of what it held then is another run's (a pool's snapshot,
/// which would grow the fresh pool back and finish it).
#[test]
fn a_live_readback_of_a_state_seeded_again_never_shows_what_it_held_before() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_a_seeded_state()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    for _ in 0..3 {
        spawner.release();
        assert_eq!(live_zeros(&mut runtime, &mut simulation, 1).0, Some(1));
    }
    for _ in 0..2 {
        assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (None, true));
    }
    // The readback started before the state was seeded again keeps the next
    // one from starting until it lands, and is not shown.
    assert_eq!(spawner.spawned(), 4);
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (None, true));
    assert_eq!(spawner.spawned(), 5);
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3).0, Some(3));
}

/// The entry calls `kept_seeded_state` with the stored value `length`, and
/// passes what it shows to a call reading it back.
fn read_back_a_seeded_state_in_another_call() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = kept_seeded_state(&mut functions);
    let reader = functions
        .add(DataFunctionCode {
            operations: vec![read_back(Operand::Parameter(0))],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    let operations = vec![call(scene, &[length]), call(reader, &[output_of(0)])];
    entry_of(
        functions,
        operations,
        pool,
        vec![DataFunctionOutput::untyped(output_of(1))],
    )
}

/// What a call made downstream of a state seeded again derives from it too,
/// though that call is not under the state's: its readback stands in with
/// nothing read back before.
#[test]
fn a_live_readback_in_a_call_reading_a_state_seeded_again_never_shows_what_it_held_before() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(read_back_a_seeded_state_in_another_call())
        .unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    for _ in 0..3 {
        spawner.release();
        assert_eq!(live_zeros(&mut runtime, &mut simulation, 1).0, Some(1));
    }
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (None, true));
    // The readback started before lands, and is not shown: the next starts.
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (None, true));
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3).0, Some(3));
}

/// The entry calls a scene keeping the `SEEDED` state as it is - seeded with
/// zeros as many as the stored value `length` - which also loads the file at
/// the stored `path`, and reads back the state the scene shows: the call
/// waits on the file's job while the state is already seeded again.
fn read_back_a_seeded_state_beside_a_file() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = {
        let mut pool = Pool::default();
        let operations = vec![
            read_seeded(&mut pool, 1),
            write_seeded(output_of(0)),
            load_file(Operand::Parameter(1)),
        ];
        seeded_scene(
            &mut functions,
            operations,
            pool,
            BTreeMap::from([
                (0, Parameter::new(DataType::INTEGER)),
                (1, Parameter::new(DataType::PATH)),
            ]),
            vec![
                DataFunctionOutput::untyped(output_of(0)),
                DataFunctionOutput::untyped(output_of(2)),
            ],
        )
    };
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    let path = stored(&mut pool, "path", DataType::PATH);
    let operations = vec![call(scene, &[length, path]), read_back(output_of(0))];
    let file = Operand::Op {
        op: OpIndex(0),
        output: 1,
    };
    entry_of(
        functions,
        operations,
        pool,
        vec![
            DataFunctionOutput::untyped(output_of(1)),
            DataFunctionOutput::untyped(file),
        ],
    )
}

/// A call waiting on a job of its callee stands in with nothing from before
/// a state of its callee was seeded again, nor does what reads it: the
/// readback of the state's previous run is not what the step decides from
/// while the new one waits - a pool's snapshot would grow from it. The step
/// is what is looked at: the entry waits on the file too, so a render shows
/// nothing then.
#[test]
fn a_call_waiting_on_a_job_beside_a_state_seeded_again_never_shows_what_it_held_before() {
    let folder = tempfile::tempdir().unwrap();
    let files = ["first.png", "second.png"].map(|name| image_file(folder.path(), name, [0; 4], 1));
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(read_back_a_seeded_state_beside_a_file())
        .unwrap();
    // The readback the step kept as the entry's root output.
    let mut step_with = |file: &Path, length| {
        set_int(&mut simulation, "length", length);
        set(
            &mut simulation,
            "path",
            Value::Path(PathValue::new(file.to_str().unwrap())),
        );
        runtime
            .step::<Live>(&mut simulation, &roles_at(size()), None)
            .unwrap();
        let memory = &simulation.state.calls[&CallPath::entry()];
        let read_back = memory.root_outputs[1].as_ref().unwrap().outputs[0].clone();
        let Some(Data::Option(zeros)) = read_back else {
            panic!("the readback gave no option");
        };
        zeros.map(|zeros| match *zeros {
            Data::Buffer(zeros) => zeros.known_len().unwrap(),
            other => panic!("not a buffer read back: {other:?}"),
        })
    };
    assert_eq!(step_with(&files[0], 1), None);
    spawner.release();
    assert_eq!(step_with(&files[0], 1), None);
    spawner.release();
    assert_eq!(step_with(&files[0], 1), Some(1));
    assert_eq!(step_with(&files[1], 3), None);
    // The readback started before the state was seeded again lands, and is
    // not shown: the next one starts.
    spawner.release();
    assert_eq!(step_with(&files[1], 3), None);
    spawner.release();
    assert_eq!(step_with(&files[1], 3), Some(3));
}

/// The entry calls a scene keeping the `SEEDED` state, seeded with zeros as
/// many as the stored value `length` (op 0), grown to 1 (op 2) - which
/// takes the entry it lent - then to the stored value `capacity` (op 4),
/// failing when it is negative (op 3): the entry is lost, and the scene
/// forgets its states. The entry reads back what it shows (op 6).
fn read_back_a_state_losing_its_lent_entry() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = {
        let mut pool = Pool::default();
        let count = |integer| {
            Operation::CountFromInteger(OpCountFromInteger {
                integer: InputPin::new(integer),
                fed_pin: "capacity".to_owned(),
            })
        };
        let grow = |buffer, capacity| {
            Operation::GrowBuffer(OpGrowBuffer {
                buffer: InputPin::new(buffer),
                capacity: InputPin::new(capacity),
            })
        };
        let one = constant(&mut pool, Value::Integer(IntegerValue(1)));
        let operations = vec![
            read_seeded(&mut pool, 1),
            count(one),
            grow(output_of(0), output_of(1)),
            count(Operand::Parameter(1)),
            grow(output_of(2), output_of(3)),
            write_seeded(output_of(4)),
            read_seeded(&mut pool, 0),
        ];
        seeded_scene(
            &mut functions,
            operations,
            pool,
            BTreeMap::from([
                (0, Parameter::new(DataType::INTEGER)),
                (1, Parameter::new(DataType::INTEGER)),
            ]),
            vec![DataFunctionOutput::untyped(output_of(6))],
        )
    };
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    let capacity = stored(&mut pool, "capacity", DataType::INTEGER);
    let operations = vec![call(scene, &[length, capacity]), read_back(output_of(0))];
    entry_of(
        functions,
        operations,
        pool,
        vec![DataFunctionOutput::untyped(output_of(1))],
    )
}

/// A call forgetting its states, its lent entry lost, starts another run of
/// them: nothing read back before stands in.
#[test]
fn a_live_readback_of_a_state_forgotten_never_shows_what_it_held_before() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(read_back_a_state_losing_its_lent_entry())
        .unwrap();
    set_int(&mut simulation, "capacity", 3);
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1).0, Some(3));
    set_int(&mut simulation, "capacity", -1);
    assert!(
        runtime
            .step::<Live>(&mut simulation, &roles_at(size()), None)
            .is_err()
    );
    set_int(&mut simulation, "capacity", 2);
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1).0, Some(2));
}

/// An `Await` readback waits for this step's.
#[test]
fn an_awaited_readback_gives_this_steps() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    set_int(&mut simulation, "length", 2);
    let step = |runtime: &mut Runtime, simulation: &mut Simulation| {
        runtime
            .step::<Await>(simulation, &roles_at(size()), None)
            .unwrap()
    };
    assert!(matches!(
        step(&mut runtime, &mut simulation),
        AwaitedEvaluation::Pending(_)
    ));
    spawner.release();
    assert!(matches!(
        step(&mut runtime, &mut simulation),
        AwaitedEvaluation::Done(())
    ));
    let rendered = runtime
        .render::<Await>(&simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
    let [Data::Option(Some(zeros))] = <[Data; 1]>::try_from(rendered).unwrap() else {
        panic!("nothing read back");
    };
    let Data::Buffer(zeros) = *zeros else {
        panic!("not a buffer read back");
    };
    assert_eq!(zeros.known_len().unwrap(), 2);
}

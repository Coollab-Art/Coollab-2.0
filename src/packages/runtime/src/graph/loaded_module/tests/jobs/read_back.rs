//! A readback is a job: what a `Live` pull shows while it is in flight, and
//! what an `Await` one waits for.

use super::*;
use crate::operations::{CallRate, OpCountFromInteger, OpReadBack, OpZeroedBuffer};
use std::num::NonZeroUsize;

/// A zeroed buffer as long as the stored value `length`, read back.
fn read_back_zeros() -> Arc<Module> {
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    module_of(Function {
        operations: vec![
            Operation::CountFromInteger(OpCountFromInteger {
                label: None,
                integer: InputPin::new(length),
                fed_pin: "count".to_owned(),
            }),
            Operation::ZeroedBuffer(OpZeroedBuffer {
                label: None,
                element: Encoding::Number(FloatWidth::F32),
                length: InputPin::new(output_of(0)),
            }),
            Operation::ReadBack(OpReadBack {
                label: None,
                data: vec![UntypedInputPin { from: output_of(1) }],
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![FunctionOutput::untyped(output_of(2))],
        ..Function::default()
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
    let [Data::Option(zeros)] = <[Data; 1]>::try_from(rendered.into_value()).unwrap() else {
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
/// readback's key moves.
#[test]
fn a_live_readback_shows_the_latest_one_done_with_one_in_flight() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (None, true));
    spawner.release();
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 2),
        (Some(1), true)
    );
    assert_eq!(spawner.spawned(), 2);
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 3),
        (Some(1), true)
    );
    assert_eq!(spawner.spawned(), 2);
    spawner.release();
    assert_eq!(
        live_zeros(&mut runtime, &mut simulation, 3),
        (Some(2), true)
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

/// The entry calls a scene keeping a buffer state, seeded with zeros as many
/// as the stored value `length` - its seed's argument - and kept as it is,
/// and reads back what the scene shows of it.
fn read_back_a_seeded_state() -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let zeros = functions
        .add(Function {
            operations: vec![
                Operation::CountFromInteger(OpCountFromInteger {
                    label: None,
                    integer: InputPin::new(Operand::Parameter(0)),
                    fed_pin: "count".to_owned(),
                }),
                Operation::ZeroedBuffer(OpZeroedBuffer {
                    label: None,
                    element: Encoding::Number(FloatWidth::F32),
                    length: InputPin::new(output_of(0)),
                }),
            ],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
            outputs: vec![FunctionOutput::untyped(output_of(1))],
            ..Function::default()
        })
        .unwrap();
    let scene = {
        let mut pool = Pool::default();
        let one_step_ago = constant(&mut pool, Value::Integer(IntegerValue(1)));
        let seed_arguments = vec![UntypedInputPin {
            from: Operand::Parameter(0),
        }];
        let mut scene = Function {
            operations: vec![
                Operation::StateRead(OpStateRead {
                    label: None,
                    id: SEEDED,
                    steps_ago: InputPin::new(one_step_ago),
                    seed_arguments: seed_arguments.clone(),
                    roles: ForwardedRoles::default(),
                }),
                Operation::StateWrite(OpStateWrite {
                    label: None,
                    id: SEEDED,
                    next: UntypedInputPin { from: output_of(0) },
                    seed_arguments,
                }),
            ],
            constants: pool.constants,
            parameters: BTreeMap::from([(0, Parameter::new(DataType::INTEGER))]),
            outputs: vec![FunctionOutput::untyped(output_of(0))],
            ..Function::default()
        };
        scene.states.insert(
            SEEDED,
            StateDeclaration {
                data_type: DataType::NUMBER_BUFFER,
                history_depth: NonZeroUsize::MIN,
                seed: zeros,
            },
        );
        functions.add(scene).unwrap()
    };
    let mut pool = Pool::default();
    let length = stored(&mut pool, "length", DataType::INTEGER);
    let entry = Function {
        operations: vec![
            Operation::Call(OpCall {
                label: None,
                function: scene,
                arguments: vec![UntypedInputPin { from: length }],
                placed_by: None,
                rate: CallRate::EveryFrame,
            }),
            Operation::ReadBack(OpReadBack {
                label: None,
                data: vec![UntypedInputPin { from: output_of(0) }],
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![FunctionOutput::untyped(output_of(1))],
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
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
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3).0, Some(3));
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

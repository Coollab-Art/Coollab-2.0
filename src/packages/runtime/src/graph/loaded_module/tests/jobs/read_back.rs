//! A readback is a job: what a `Live` pull shows while it is in flight, and
//! what an `Await` one waits for.

use super::*;
use crate::operations::{OpCountFromInteger, OpReadBack, OpZeroedBuffer};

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
                placeholders_while_pending: vec![ReadbackPlaceholder::EmptyBuffer(
                    Encoding::Number(FloatWidth::F32),
                )],
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![FunctionOutput::untyped(output_of(2))],
        ..Function::default()
    })
}

/// Steps and renders one `Live` frame of `read_back_zeros` at `length`: how
/// many zeros it shows, and whether it was loading.
fn live_zeros(runtime: &mut Runtime, simulation: &mut Simulation, length: i64) -> (usize, bool) {
    set_int(simulation, "length", length);
    runtime
        .step::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let rendered = runtime
        .render::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let loading = matches!(rendered, LiveEvaluation::Loading(_));
    let [Data::Buffer(zeros)] = <[Data; 1]>::try_from(rendered.into_value()).unwrap() else {
        panic!("the readback gave no buffer");
    };
    (zeros.known_len().unwrap(), loading)
}

/// A `Live` readback shows its placeholder, then the latest readback done,
/// though the step asking for it is long past, while one more is in flight -
/// never a second, which would be dropped before it is done every time the
/// readback's key moves.
#[test]
fn a_live_readback_shows_the_latest_one_done_with_one_in_flight() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (0, true));
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 2), (1, true));
    assert_eq!(spawner.spawned(), 2);
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (1, true));
    assert_eq!(spawner.spawned(), 2);
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (2, true));
    spawner.release();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (3, false));
}

/// A `Live` readback that failed is reported, though the step that started
/// it is past and the next one asks for another key; the pull after starts
/// the next readback.
#[test]
fn a_failed_live_readback_is_reported() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(read_back_zeros()).unwrap();
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 1), (0, true));
    spawner.fail();
    set_int(&mut simulation, "length", 2);
    assert!(
        runtime
            .step::<Live>(&mut simulation, &roles_at(size()), None)
            .is_err()
    );
    assert_eq!(live_zeros(&mut runtime, &mut simulation, 3), (0, true));
    assert_eq!(spawner.spawned(), 2);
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
    let [Data::Buffer(zeros)] = <[Data; 1]>::try_from(rendered).unwrap() else {
        panic!("the readback gave no buffer");
    };
    assert_eq!(zeros.known_len().unwrap(), 2);
}

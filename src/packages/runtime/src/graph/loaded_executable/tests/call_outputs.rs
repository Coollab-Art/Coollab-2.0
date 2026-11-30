//! A function of several outputs: a call of it computes only those its
//! caller reads.

use super::*;

/// A scene of two outputs, each a flat color of a stored value of its own:
/// `first`, then `second`. Not warmed: it reads stored values.
fn two_colors(functions: &mut ExecutableBuilder) -> DataFunctionId {
    let mut pool = Pool::default();
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let first = stored(&mut pool, "first", DataType::COLOR);
    let second = stored(&mut pool, "second", DataType::COLOR);
    functions
        .add(DataFunctionCode {
            operations: vec![flat_color(first, size), flat_color(second, size)],
            constants: pool.constants,
            stored_reads: pool.stored_reads,
            outputs: vec![
                DataFunctionOutput::untyped(output_of(0)),
                DataFunctionOutput::untyped(output_of(1)),
            ],
            ..DataFunctionCode::default()
        })
        .unwrap()
}

/// An entry calling `two_colors`, returning the outputs of the call at
/// `read`.
fn reading_outputs(read: &[usize]) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = two_colors(&mut functions);
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: scene,
            arguments: Vec::new(),
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        outputs: read
            .iter()
            .map(|&output| {
                DataFunctionOutput::untyped(Operand::Op {
                    op: OpIndex(0),
                    output,
                })
            })
            .collect(),
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// Sets `first` red, `second` green.
fn set_colors(simulation: &mut Simulation) {
    set_color(simulation, "first", ColorValue::new(1.0, 0.0, 0.0, 1.0));
    set_color(simulation, "second", ColorValue::new(0.0, 1.0, 0.0, 1.0));
}

fn set_color(simulation: &mut Simulation, id: &str, color: ColorValue) {
    set(simulation, id, Value::Color(color));
}

/// The ops the calls ran since the last step began, the entry's left out.
fn executed_in_calls(simulation: &Simulation) -> Vec<OpIndex> {
    let mut executed: Vec<OpIndex> = lock(&simulation.state.executed)
        .iter()
        .filter(|(path, _)| !path.is_entry())
        .map(|(_, op)| *op)
        .collect();
    executed.sort_by_key(|op| op.0);
    executed
}

/// What only the output nobody reads depends on is never decided, nor run.
#[test]
fn a_call_runs_only_the_ops_of_the_outputs_its_caller_reads() {
    for (read, pixel) in [(0, [255, 0, 0, 255]), (1, [0, 255, 0, 255])] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(reading_outputs(&[read])).unwrap();
        set_colors(&mut simulation);
        let image = step_and_render(&mut runtime, &mut simulation);
        assert_eq!(executed_in_calls(&simulation), [OpIndex(read)]);
        assert_eq!(first_pixel(&mut runtime, &image), pixel);
    }
}

/// Read both, the call computes both, each its own.
#[test]
fn a_call_read_at_each_output_runs_them_all() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(reading_outputs(&[1, 0])).unwrap();
    set_colors(&mut simulation);
    step(&mut runtime, &mut simulation);
    assert_eq!(executed_in_calls(&simulation), [OpIndex(0), OpIndex(1)]);
    let outputs = runtime
        .render::<Await>(&simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
    let pixels: Vec<[u8; 4]> = outputs
        .iter()
        .map(|output| {
            let Data::Image(image) = output else {
                panic!("an image");
            };
            first_pixel(&mut runtime, image)
        })
        .collect();
    assert_eq!(pixels, [[0, 255, 0, 255], [255, 0, 0, 255]]);
}

/// The output nobody reads moving keys nothing: the call is still reused.
#[test]
fn an_output_nobody_reads_moving_reruns_nothing() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(reading_outputs(&[0])).unwrap();
    set_colors(&mut simulation);
    step_and_render(&mut runtime, &mut simulation);
    set_color(
        &mut simulation,
        "second",
        ColorValue::new(0.0, 0.0, 1.0, 1.0),
    );
    let image = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(executed_anywhere(&simulation), 0);
    assert_eq!(first_pixel(&mut runtime, &image), [255, 0, 0, 255]);
}

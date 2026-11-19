//! A function of several outputs: a call of it computes only those its
//! caller reads.

use super::*;

/// A scene of two outputs, each a flat color of a variable of its own:
/// `first`, then `second`. Not warmed: it reads variables.
fn two_colors(functions: &mut ModuleBuilder) -> FunctionId {
    let mut pool = Pool::default();
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let first = variable(&mut pool, "first");
    let second = variable(&mut pool, "second");
    functions
        .add(Function {
            operations: vec![flat_color(first, size), flat_color(second, size)],
            constants: pool.constants,
            variables_read: pool.variables_read,
            outputs: vec![
                FunctionOutput::untyped(output_of(0)),
                FunctionOutput::untyped(output_of(1)),
            ],
            ..Function::default()
        })
        .unwrap()
}

/// An entry calling `two_colors`, returning the outputs of the call at
/// `read`.
fn reading_outputs(read: &[usize]) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = two_colors(&mut functions);
    let entry = Function {
        operations: vec![Operation::Call(OpCall {
            label: None,
            function: scene,
            arguments: Vec::new(),
            placed_by: None,
            fixed_rate: None,
        })],
        outputs: read
            .iter()
            .map(|&output| {
                FunctionOutput::untyped(Operand::Op {
                    op: OpIndex(0),
                    output,
                })
            })
            .collect(),
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// `first` red, `second` green.
fn colors() -> Blackboard {
    let mut blackboard = Blackboard::default();
    set_color(
        &mut blackboard,
        "first",
        ColorValue::new(1.0, 0.0, 0.0, 1.0),
    );
    set_color(
        &mut blackboard,
        "second",
        ColorValue::new(0.0, 1.0, 0.0, 1.0),
    );
    blackboard
}

fn set_color(blackboard: &mut Blackboard, id: &str, color: ColorValue) {
    set(
        blackboard,
        id,
        ValueWithMetadata::Color(color, ColorMetadata::default()),
    );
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
        let mut blackboard = colors();
        let image = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
        assert_eq!(executed_in_calls(&simulation), [OpIndex(read)]);
        assert_eq!(first_pixel(&mut runtime, &image), pixel);
    }
}

/// Read both, the call computes both, each its own.
#[test]
fn a_call_read_at_each_output_runs_them_all() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(reading_outputs(&[1, 0])).unwrap();
    let mut blackboard = colors();
    step(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(executed_in_calls(&simulation), [OpIndex(0), OpIndex(1)]);
    let outputs = runtime
        .render::<Await>(&simulation, &blackboard, &roles_at(size()), None)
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
    let mut blackboard = colors();
    step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    set_color(
        &mut blackboard,
        "second",
        ColorValue::new(0.0, 0.0, 1.0, 1.0),
    );
    let image = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    assert_eq!(executed_anywhere(&simulation), 0);
    assert_eq!(first_pixel(&mut runtime, &image), [255, 0, 0, 255]);
}

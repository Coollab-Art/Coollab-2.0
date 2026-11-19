use super::*;
use crate::Counter;

fn tint(blue: f32) -> ValueWithMetadata {
    ValueWithMetadata::Color(
        ColorValue {
            r: 1.0,
            g: 0.0,
            b: blue,
            a: 1.0,
        },
        ColorMetadata::default(),
    )
}

/// A simulation of `constant_size_variable_color`, stepped until its call
/// settled: the second step asks again for its output, which publishes it.
fn settled_tinted() -> (Runtime, Simulation, Blackboard) {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_of(constant_size_variable_color()))
        .unwrap();
    let mut blackboard = Blackboard::default();
    set(&mut blackboard, "tint", tint(0.0));
    for _ in 0..2 {
        step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    }
    (runtime, simulation, blackboard)
}

#[test]
fn a_still_frame_decides_nothing_and_shows_the_same() {
    let (mut runtime, mut simulation, mut blackboard) = settled_tinted();
    let before = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    let (counts, still) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation, &mut blackboard)
    });
    assert_eq!(counts.get(Counter::OpsDecided), 0);
    assert_eq!(
        first_pixel(&mut runtime, &still),
        first_pixel(&mut runtime, &before)
    );
}

#[test]
fn a_moved_variable_the_call_reads_decides_it_again() {
    let (mut runtime, mut simulation, mut blackboard) = settled_tinted();
    let before = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    set(&mut blackboard, "tint", tint(1.0));
    let (counts, moved) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation, &mut blackboard)
    });
    assert!(counts.get(Counter::OpsDecided) > 0);
    assert_ne!(
        first_pixel(&mut runtime, &moved),
        first_pixel(&mut runtime, &before)
    );
}

#[test]
fn a_variable_the_call_does_not_read_keeps_it_still() {
    let (mut runtime, mut simulation, mut blackboard) = settled_tinted();
    set_float(&mut blackboard, "unread", 1.0);
    step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    set_float(&mut blackboard, "unread", 2.0);
    let (counts, _) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation, &mut blackboard)
    });
    assert_eq!(counts.get(Counter::OpsDecided), 0);
}

#[test]
fn a_render_at_another_size_than_its_step_decides() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_of(color_at_render_size(red())))
        .unwrap();
    let mut blackboard = Blackboard::default();
    for _ in 0..3 {
        step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    }
    let (counts, rendered) = counted(&mut runtime, |runtime| {
        render_at(
            runtime,
            &simulation,
            &blackboard,
            ImageSize::new(3, 5).unwrap(),
        )
    });
    assert!(counts.get(Counter::OpsDecided) > 0);
    assert_eq!(rendered.size().unwrap(), ImageSize::new(3, 5).unwrap());
}

/// The scene reads only the render size: the entry reading a moving tint
/// is decided again, its call to the scene is not.
#[test]
fn a_call_whose_arguments_did_not_move_is_reused_in_a_moving_graph() {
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
                placed_by: None,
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
    set(&mut blackboard, "tint", tint(0.0));
    for _ in 0..3 {
        step(&mut runtime, &mut simulation, &mut blackboard);
    }
    set(&mut blackboard, "tint", tint(1.0));
    let (counts, ()) = counted(&mut runtime, |runtime| {
        step(runtime, &mut simulation, &mut blackboard);
    });
    assert_eq!(counts.get(Counter::CallsReused), 1);
}

/// Only the color reads the tint: the constant image and its size keep
/// their keys.
#[test]
fn a_moved_variable_keys_again_only_the_ops_below_it() {
    let (mut runtime, mut simulation, mut blackboard) = settled_tinted();
    set(&mut blackboard, "tint", tint(1.0));
    let (counts, ()) = counted(&mut runtime, |runtime| {
        step(runtime, &mut simulation, &mut blackboard);
    });
    assert_eq!(counts.get(Counter::OpsDecided), 1);
}

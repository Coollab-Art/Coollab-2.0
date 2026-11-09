//! A recompiled simulation takes the states of the one it replaces whose
//! call it still makes (`SimulationState::carry_over`).

use super::*;
use crate::graph::loaded_module::CallSite;
use crate::operations::AuthoredId;

const STATE: StateId = StateId(7);

/// A module whose entry runs `unrelated` flat colors, then places
/// `scene_with_a_state` once per site, and outputs the first placement
/// through a function reading them all, so every placement runs.
fn placing(sites: &[u64], unrelated: usize) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let first_of_all = functions
        .add(Function {
            sources: (0..sites.len())
                .map(|slot| Source::GraphInput {
                    slot,
                    data_type: DataType::Image,
                })
                .collect(),
            output: Some(OutputPinRef::Source(SourceIndex(0))),
            ..Function::default()
        })
        .unwrap();
    let call = |function, arguments: Vec<OutputPinRef>, site| {
        Operation::Call(OpCall {
            label: None,
            function,
            arguments: arguments
                .into_iter()
                .map(|from| UntypedInputPin { from })
                .collect(),
            site,
        })
    };
    let mut sources = Vec::new();
    let color = constant(&mut sources, green());
    let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
    let mut operations: Vec<Operation> = (0..unrelated).map(|_| flat_color(color, size)).collect();
    for site in sites {
        operations.push(call(scene, vec![], Some(AuthoredId(*site))));
    }
    let placements = (unrelated..operations.len()).map(output_of).collect();
    operations.push(call(first_of_all, placements, None));
    let entry = Function {
        output: Some(output_of(operations.len() - 1)),
        operations,
        sources,
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The path of the scene placed by `site` in the entry.
fn placed_by(site: u64) -> CallPath {
    CallPath::entry().child(CallSite::Authored(AuthoredId(site)), 0)
}

/// A simulation of `before`, stepped `steps` times, then one of `after`
/// taking its state.
fn recompiled(before: Arc<Module>, steps: usize, after: Arc<Module>) -> (Runtime, Simulation) {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = blackboard();
    let mut previous = runtime.instantiate(before).unwrap();
    for _ in 0..steps {
        step(&mut runtime, &mut previous, &mut blackboard);
    }
    let mut simulation = runtime.instantiate(after).unwrap();
    simulation.take_state_from(previous).unwrap();
    (runtime, simulation)
}

#[test]
fn a_state_whose_call_survived_the_edit_is_kept_with_the_step_count() {
    let (mut runtime, mut simulation) = recompiled(placing(&[1], 0), 3, placing(&[1, 2], 0));
    assert!(simulation.state.states.history(placed_by(1), STATE).is_some());
    assert_eq!(simulation.state.step_count, 3);
    step(&mut runtime, &mut simulation, &mut blackboard());
    assert_eq!(simulation.state.step_count, 4);
}

#[test]
fn a_call_moved_to_another_op_keeps_its_state() {
    let (_, simulation) = recompiled(placing(&[1], 0), 1, placing(&[1], 2));
    assert!(simulation.state.states.history(placed_by(1), STATE).is_some());
}

#[test]
fn the_state_of_a_removed_call_is_dropped() {
    let (_, simulation) = recompiled(placing(&[1, 2], 0), 1, placing(&[2], 0));
    assert!(simulation.state.states.history(placed_by(1), STATE).is_none());
    assert_eq!(simulation.state.states.history_count(), 1);
}

#[test]
fn two_placements_of_one_scene_keep_two_states() {
    let (_, simulation) = recompiled(placing(&[1, 2], 0), 1, placing(&[2, 1], 1));
    assert!(simulation.state.states.history(placed_by(1), STATE).is_some());
    assert!(simulation.state.states.history(placed_by(2), STATE).is_some());
}

/// The entry's own state 7, written red each step, declared to hold
/// `data_type`.
fn entry_state_of(data_type: DataType) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let mut entry = scene_with_a_state(&mut functions);
    if let Some(declaration) = entry.states.get_mut(&STATE) {
        declaration.data_type = data_type;
    }
    Arc::new(functions.finish(entry).unwrap())
}

#[test]
fn a_state_now_declared_of_another_data_type_is_dropped() {
    let image = || entry_state_of(DataType::Image);
    let (_, kept) = recompiled(image(), 1, image());
    assert!(kept.state.states.history(CallPath::entry(), STATE).is_some());
    let (_, dropped) = recompiled(image(), 1, entry_state_of(DataType::Buffer));
    assert_eq!(dropped.state.states.history_count(), 0);
}

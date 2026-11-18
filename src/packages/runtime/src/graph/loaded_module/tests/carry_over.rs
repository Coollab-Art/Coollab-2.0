//! A recompiled simulation takes the states of the one it replaces whose
//! call it still makes (`SimulationState::carry_over`).

use super::*;
use crate::operations::AuthoredId;

const STATE: StateId = StateId(7);

/// A module whose entry runs `unrelated_ops_before` flat colors, then
/// places `scene_with_a_state` once per node of `placed_by`, and outputs the
/// first placement through a function reading them all, so every placement
/// runs.
pub(super) fn placing(placed_by: &[u64], unrelated_ops_before: usize) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let first_of_all = functions
        .add(Function {
            parameters: (0..placed_by.len())
                .map(|index| (index, Parameter::new(DataType::IMAGE)))
                .collect(),
            output: Some(FunctionOutput::untyped(Operand::Parameter(0))),
            ..Function::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut operations: Vec<Operation> = (0..unrelated_ops_before)
        .map(|_| flat_color(color, size))
        .collect();
    for node in placed_by {
        operations.push(call(scene, vec![], Some(AuthoredId(*node))));
    }
    let placements = (unrelated_ops_before..operations.len())
        .map(output_of)
        .collect();
    operations.push(call(first_of_all, placements, None));
    let entry = Function {
        output: Some(FunctionOutput::untyped(output_of(operations.len() - 1))),
        operations,
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::new(),
        ..Function::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

fn call(function: FunctionId, arguments: Vec<Operand>, placed_by: Option<AuthoredId>) -> Operation {
    Operation::Call(OpCall {
        label: None,
        function,
        arguments: arguments
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect(),
        placed_by,
        fixed_rate: None,
    })
}

/// The path of the scene `node` places in the entry of `module`.
fn path_placed_by(module: &Module, node: u64) -> CallPath {
    let entry = module.function(module.entry()).unwrap();
    let op = entry
        .operations
        .iter()
        .position(|operation| {
            matches!(operation, Operation::Call(OpCall { placed_by: Some(placed_by), .. }) if *placed_by == AuthoredId(node))
        })
        .unwrap();
    CallPath::entry().child(entry, OpIndex(op), 0)
}

/// A simulation of `before`, stepped `steps` times, then one of `after`
/// taking its state.
fn recompiled(before: Arc<Module>, steps: usize, after: Arc<Module>) -> (Runtime, Simulation) {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = Blackboard::default();
    let mut previous = runtime.instantiate(before).unwrap();
    for _ in 0..steps {
        step(&mut runtime, &mut previous, &mut blackboard);
    }
    let mut simulation = runtime.instantiate(after).unwrap();
    simulation.take_state_from(previous).unwrap();
    (runtime, simulation)
}

fn has_state(simulation: &Simulation, path: &CallPath) -> bool {
    simulation.state.states.history(path, STATE).is_some()
}

#[test]
fn a_state_whose_call_survived_the_edit_is_kept_with_the_step_count() {
    let after = placing(&[1, 2], 0);
    let (mut runtime, mut simulation) = recompiled(placing(&[1], 0), 3, after.clone());
    assert!(has_state(&simulation, &path_placed_by(&after, 1)));
    assert_eq!(simulation.state.step_count, 3);
    step(&mut runtime, &mut simulation, &mut Blackboard::default());
    assert_eq!(simulation.state.step_count, 4);
}

#[test]
fn a_call_moved_to_another_op_keeps_its_state() {
    let after = placing(&[1], 2);
    let (_, simulation) = recompiled(placing(&[1], 0), 1, after.clone());
    assert!(has_state(&simulation, &path_placed_by(&after, 1)));
}

#[test]
fn the_state_of_a_removed_call_is_dropped() {
    let (_, simulation) = recompiled(placing(&[1, 2], 0), 1, placing(&[2], 0));
    assert_eq!(simulation.state.states.history_count(), 1);
}

#[test]
fn two_placements_of_one_scene_keep_two_states() {
    let after = placing(&[2, 1], 1);
    let (_, simulation) = recompiled(placing(&[1, 2], 0), 1, after.clone());
    assert!(has_state(&simulation, &path_placed_by(&after, 1)));
    assert!(has_state(&simulation, &path_placed_by(&after, 2)));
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
    let image = || entry_state_of(DataType::IMAGE);
    let (_, kept) = recompiled(image(), 1, image());
    assert!(has_state(&kept, &CallPath::entry()));
    let (_, dropped) = recompiled(image(), 1, entry_state_of(DataType::BUFFER));
    assert_eq!(dropped.state.states.history_count(), 0);
}

/// The entry calls `scene_with_a_state` from its op 0, which no node
/// placed: a call, or a switcher showing it.
fn unauthored_caller(through_a_switcher: bool) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let mut pool = Pool::default();
    let caller = match through_a_switcher {
        false => call(scene, vec![], None),
        true => switcher(&mut pool, vec![scene], ForwardedRoles::default()),
    };
    Arc::new(
        functions
            .finish(Function {
                operations: vec![caller],
                constants: pool.constants,
                variables_read: pool.variables_read,
                parameters: BTreeMap::new(),
                output: Some(FunctionOutput::untyped(output_of(0))),
                ..Function::default()
            })
            .unwrap(),
    )
}

/// Shows scene 0 of `scenes`, then whatever the `active` variable selects.
fn switcher(pool: &mut Pool, scenes: Vec<FunctionId>, roles: ForwardedRoles) -> Operation {
    let active = variable(pool, "active");
    Operation::Switcher(OpSwitcher {
        label: None,
        active_scene: InputPin::new(active),
        scenes,
        transition: None,
        roles,
    })
}

/// An op no node placed is found again by its index, which another kind of
/// op may hold after the edit: its slot 0 running the same function does
/// not make it the same call.
#[test]
fn another_kind_of_op_at_the_index_of_a_call_does_not_take_its_state() {
    let (_, kept) = recompiled(unauthored_caller(false), 1, unauthored_caller(false));
    assert_eq!(kept.state.states.history_count(), 1);
    let (_, dropped) = recompiled(unauthored_caller(false), 1, unauthored_caller(true));
    assert_eq!(dropped.state.states.history_count(), 0);
}

/// A switcher between two scenes of `colors`, followed by
/// `unrelated_ops_after` flat colors.
fn switching(colors: [Value; 2], unrelated_ops_after: usize) -> Arc<Module> {
    let mut functions = ModuleBuilder::new();
    let scenes = colors
        .map(|color| functions.add(color_at_render_size(color)).unwrap())
        .to_vec();
    let mut pool = Pool::default();
    let roles = forwarding_render_size(Operand::Parameter(0), scenes.len());
    let mut operations = vec![switcher(&mut pool, scenes, roles)];
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    operations.extend((0..unrelated_ops_after).map(|_| flat_color(color, size)));
    Arc::new(
        functions
            .finish(Function {
                operations,
                constants: pool.constants,
                variables_read: pool.variables_read,
                parameters: BTreeMap::from([(0, render_size_parameter())]),
                output: Some(FunctionOutput::untyped(output_of(0))),
                ..Function::default()
            })
            .unwrap(),
    )
}

/// A blackboard whose `active` variable selects scene 1.
fn selecting_scene_1() -> Blackboard {
    let mut blackboard = Blackboard::default();
    set_int(&mut blackboard, "active", 1);
    blackboard
}

#[test]
fn a_switchers_selection_survives_an_unrelated_edit() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = selecting_scene_1();
    let mut previous = runtime.instantiate(switching([red(), green()], 0)).unwrap();
    step(&mut runtime, &mut previous, &mut blackboard);
    let selected = |simulation: &Simulation| {
        simulation
            .state
            .switchers
            .get(&(CallPath::entry(), OpIndex(0)))
            .map(|state| state.active_index())
    };
    let before = selected(&previous);
    assert!(before.is_some());

    let mut simulation = runtime.instantiate(switching([red(), green()], 2)).unwrap();
    simulation.take_state_from(previous).unwrap();
    assert_eq!(selected(&simulation), before);
}

/// A call steps only when a step pulls it: a scene the switcher hides keeps
/// its states' past in its own steps, and finds it as it left it when shown
/// again.
#[test]
fn a_scene_the_switcher_hides_does_not_step() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(switching([red(), green()], 0)).unwrap();
    let mut blackboard = Blackboard::default();
    for active in [0, 0, 0, 1, 1] {
        set_int(&mut blackboard, "active", active);
        step(&mut runtime, &mut simulation, &mut blackboard);
    }
    let state = &simulation.state;
    let mut scene_steps: Vec<u64> = state
        .call_steps
        .keys()
        .filter(|path| !path.is_entry())
        .map(|path| state.steps_of(path))
        .collect();
    scene_steps.sort_unstable();
    assert_eq!(scene_steps, [2, 3]);
    assert_eq!(state.steps_of(&CallPath::entry()), 5);
}

//! A recompiled simulation takes the states of the one it replaces whose
//! call it still makes (`SimulationState::carry_over`).

use super::*;
use crate::AuthoredId;
use crate::UiNodePath;

const STATE: StateId = StateId(7);

/// An executable whose entry runs `unrelated_ops_before` flat colors, then
/// places `scene_with_a_state` once per UiNode of `call_sites`, and outputs the
/// first placement through a function reading them all, so every placement
/// runs.
pub(super) fn placing(call_sites: &[u64], unrelated_ops_before: usize) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let first_of_all = functions
        .add(DataFunctionCode {
            parameters: (0..call_sites.len())
                .map(|index| (index, Parameter::new(DataType::COLOR_IMAGE)))
                .collect(),
            outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut operations: Vec<Operation> = (0..unrelated_ops_before)
        .map(|_| flat_color(color, size))
        .collect();
    for node in call_sites {
        operations.push(call(scene, vec![], Some(AuthoredId::new(0, *node))));
    }
    let placements = (unrelated_ops_before..operations.len())
        .map(output_of)
        .collect();
    operations.push(call(first_of_all, placements, None));
    let entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(operations.len() - 1))],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

fn call(
    function: DataFunctionId,
    arguments: Vec<Operand>,
    call_site: Option<AuthoredId>,
) -> Operation {
    Operation::Call(OpCall {
        function,
        arguments: arguments
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect(),
        call_site: call_site.map(UiNodePath::of_ui_node),
        rate: CallRate::EveryFrame,
    })
}

/// The path of the scene `node` places in the entry of `executable`.
pub(super) fn path_of_call_site(executable: &Executable, node: u64) -> CallPath {
    let entry = executable.function(executable.entry()).unwrap();
    let op = entry
        .code.operations
        .iter()
        .position(|operation| {
            matches!(operation, Operation::Call(OpCall { call_site: Some(call_site), .. }) if *call_site == UiNodePath::of_ui_node(AuthoredId::new(0, node)))
        })
        .unwrap();
    CallPath::entry().child(entry, OpIndex(op), CallIndex::Fixed(0))
}

/// A simulation of `before`, stepped `steps` times, then one of `after`
/// taking its state.
fn recompiled(
    before: Arc<Executable>,
    steps: usize,
    after: Arc<Executable>,
) -> (Runtime, Simulation) {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime.instantiate(before).unwrap();
    for _ in 0..steps {
        step(&mut runtime, &mut previous);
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
    let path = path_of_call_site(&after, 1);
    assert!(has_state(&simulation, &path));
    assert_eq!(simulation.state.step_count, 3);
    // The call's own steps too, which its state's past is counted in.
    assert_ne!(simulation.state.steps_of(&path), 0);
    step(&mut runtime, &mut simulation);
    assert_eq!(simulation.state.step_count, 4);
}

#[test]
fn a_call_moved_to_another_op_keeps_its_state() {
    let after = placing(&[1], 2);
    let (_, simulation) = recompiled(placing(&[1], 0), 1, after.clone());
    assert!(has_state(&simulation, &path_of_call_site(&after, 1)));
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
    assert!(has_state(&simulation, &path_of_call_site(&after, 1)));
    assert!(has_state(&simulation, &path_of_call_site(&after, 2)));
}

/// The entry's own state 7, written red each step, declared to hold
/// `data_type`.
fn entry_state_of(data_type: DataType) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut entry = scene_with_a_state(&mut functions);
    if let Some(declaration) = entry.states.get_mut(&STATE) {
        declaration.data_type = data_type;
    }
    Arc::new(functions.finish(entry).unwrap())
}

#[test]
fn a_state_now_declared_of_another_data_type_is_dropped() {
    let image = || entry_state_of(DataType::COLOR_IMAGE);
    let (_, kept) = recompiled(image(), 1, image());
    assert!(has_state(&kept, &CallPath::entry()));
    let (_, dropped) = recompiled(image(), 1, entry_state_of(DataType::NUMBER_BUFFER));
    assert_eq!(dropped.state.states.history_count(), 0);
}

/// The entry calls `scene_with_a_state` from its op 0, which no UiNode
/// placed: a call, or a switcher showing it.
fn unauthored_caller(through_a_switcher: bool) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = scene_with_a_state(&mut functions);
    let scene = functions.add(scene).unwrap();
    let mut pool = Pool::default();
    let caller = if through_a_switcher {
        switcher(
            &mut functions,
            &mut pool,
            vec![scene],
            ForwardedRoles::default(),
        )
    } else {
        call(scene, vec![], None)
    };
    Arc::new(
        functions
            .finish(DataFunctionCode {
                operations: vec![caller],
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(0))],
                ..DataFunctionCode::default()
            })
            .unwrap(),
    )
}

/// Shows scene 0 of `scenes`, then whatever the value `active` selects.
fn switcher(
    functions: &mut ExecutableBuilder,
    pool: &mut Pool,
    scenes: Vec<DataFunctionId>,
    roles: ForwardedRoles,
) -> Operation {
    let active = stored(pool, "active", DataType::INTEGER);
    Operation::Switcher(switcher_op(functions, pool, active, scenes, roles))
}

/// An op no UiNode placed is found again by its index, which another kind of
/// op may hold after the edit: its slot 0 running the same function does
/// not make it the same call.
#[test]
fn another_kind_of_op_at_the_index_of_a_call_does_not_take_its_state() {
    let (_, kept) = recompiled(unauthored_caller(false), 1, unauthored_caller(false));
    assert_eq!(kept.state.states.history_count(), 1);
    let (_, dropped) = recompiled(unauthored_caller(false), 1, unauthored_caller(true));
    assert_eq!(dropped.state.states.history_count(), 0);
}

/// A switcher between two scenes of `colors`, placed by the layer 9, after
/// `unrelated_ops_before` flat colors.
pub(super) fn switching(colors: [Value; 2], unrelated_ops_before: usize) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scenes = colors
        .map(|color| functions.add(color_at_render_size(color)).unwrap())
        .to_vec();
    let mut pool = Pool::default();
    let color = constant(&mut pool, green());
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let mut operations: Vec<Operation> = (0..unrelated_ops_before)
        .map(|_| flat_color(color, size))
        .collect();
    let roles = forwarding_render_size(Operand::Parameter(0), scenes.len());
    let mut switcher = switcher(&mut functions, &mut pool, scenes, roles);
    if let Operation::Switcher(switcher) = &mut switcher {
        switcher.call_site = Some(UiNodePath::of_ui_node(AuthoredId::new(0, 9)));
    }
    operations.push(switcher);
    Arc::new(
        functions
            .finish(DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::from([(0, render_size_parameter())]),
                outputs: vec![DataFunctionOutput::untyped(output_of(unrelated_ops_before))],
                ..DataFunctionCode::default()
            })
            .unwrap(),
    )
}

/// What a switcher shows survives an edit adding ops before it: it is found again by its site.
#[test]
fn a_switchers_selection_survives_an_unrelated_edit() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime.instantiate(switching([red(), green()], 0)).unwrap();
    set_int(&mut previous, "active", 1);
    step(&mut runtime, &mut previous);
    let selected = |simulation: &Simulation| {
        (simulation.switchers_shown().first()).map(|(_, _, shown)| *shown)
    };
    let before = selected(&previous);
    assert!(before.is_some());

    let mut simulation = runtime.instantiate(switching([red(), green()], 2)).unwrap();
    simulation.take_state_from(previous).unwrap();
    assert_eq!(selected(&simulation), before);
}

/// A recompile keeps the values set, those written since the last step
/// still queued, and its first step shows them.
#[test]
fn a_recompile_keeps_the_values() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime.instantiate(switching([red(), green()], 0)).unwrap();
    step(&mut runtime, &mut previous);
    set_int(&mut previous, "active", 1);
    let mut simulation = runtime.instantiate(switching([red(), green()], 2)).unwrap();
    simulation.take_state_from(previous).unwrap();
    assert_eq!(
        simulation.values().pending_or_current(&value_key("active")),
        Some(&Value::Integer(IntegerValue(1)))
    );
    let shown = step_and_render(&mut runtime, &mut simulation);
    assert_eq!(first_pixel(&mut runtime, &shown), [0, 255, 0, 255]);
}

/// The entry's state 7, seeded with a red image `seed_label` names, then
/// written green each step, and shown 1 step ago, after
/// `unrelated_ops_before` flat colors nothing reads.
fn seeded_by_a_labelled_op(seed_label: &str, unrelated_ops_before: usize) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let [red, green] = [red(), green()].map(|color| constant(&mut pool, color));
    let mut operations: Vec<Operation> = (0..unrelated_ops_before)
        .map(|_| flat_color(green, size))
        .collect();
    let seed_color = operations.len();
    operations.push(Operation::FlatColorImage(OpFlatColorImage {
        color: InputPin::new(red),
        size: InputPin::new(size),
        declared_stored: None,
    }));
    let seed_arguments = vec![UntypedInputPin {
        from: output_of(seed_color),
    }];
    operations.push(flat_color(green, size));
    operations.push(Operation::StateWrite(OpStateWrite {
        id: STATE,
        next: UntypedInputPin {
            from: output_of(seed_color + 1),
        },
        seed_arguments: seed_arguments.clone(),
    }));
    let one_step_ago = constant(&mut pool, Value::Integer(IntegerValue(1)));
    operations.push(Operation::StateRead(OpStateRead {
        id: STATE,
        steps_ago: InputPin::new(one_step_ago),
        seed_arguments,
        roles: ForwardedRoles::default(),
    }));
    // The image it is called with, as it is.
    let seed = functions
        .add(DataFunctionCode {
            parameters: BTreeMap::from([(0, Parameter::new(DataType::COLOR_IMAGE))]),
            outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut entry = DataFunction::from(DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(operations.len() - 1))],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        ..DataFunctionCode::default()
    });
    entry.origins[seed_color] = labelled(seed_label);
    entry.code.states.insert(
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

fn labelled(label: &str) -> OpOrigin {
    OpOrigin {
        label: Some(label.to_owned()),
        ui_node: None,
    }
}

/// A seed's arguments are matched by their keys, which say what was
/// computed, not where: a recompile that only relabels and moves what feeds
/// them does not seed the state again.
#[test]
fn a_recompile_moving_and_relabelling_what_feeds_a_seed_keeps_the_state() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(seeded_by_a_labelled_op("seed", 0))
        .unwrap();
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut previous),
        [255, 0, 0, 255]
    );
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut previous),
        [0, 255, 0, 255]
    );
    let mut simulation = runtime
        .instantiate(seeded_by_a_labelled_op("renamed", 2))
        .unwrap();
    simulation.take_state_from(previous).unwrap();
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut simulation),
        [0, 255, 0, 255]
    );
}

/// The entry places a scene drawing a red image `label` names, after
/// `unrelated_ops_before` flat colors nothing reads.
fn placing_a_labelled_scene(label: &str, unrelated_ops_before: usize) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let red = constant(&mut pool, red());
    let scene = functions
        .add(DataFunction {
            code: DataFunctionCode {
                operations: vec![Operation::FlatColorImage(OpFlatColorImage {
                    color: InputPin::new(red),
                    size: InputPin::new(size),
                    declared_stored: None,
                })],
                constants: pool.constants.clone(),
                outputs: vec![DataFunctionOutput::untyped(output_of(0))],
                ..DataFunctionCode::default()
            },
            origins: vec![labelled(label)],
        })
        .unwrap();
    let mut operations: Vec<Operation> = (0..unrelated_ops_before)
        .map(|_| flat_color(red, size))
        .collect();
    operations.push(call(scene, vec![], Some(AuthoredId::new(0, 1))));
    Arc::new(
        functions
            .finish(DataFunctionCode {
                outputs: vec![DataFunctionOutput::untyped(output_of(operations.len() - 1))],
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                ..DataFunctionCode::default()
            })
            .unwrap(),
    )
}

/// What a recompile changed - a label, where the call sits - is nothing
/// the scene's output depends on: it is found in the store, nothing of the
/// scene runs - only the call, handing it over.
#[test]
fn a_recompile_relabelling_and_moving_a_scene_runs_nothing_of_it() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime
        .instantiate(placing_a_labelled_scene("red", 0))
        .unwrap();
    // Twice: a key asked for in a second step is published.
    for _ in 0..2 {
        step_and_render(&mut runtime, &mut previous);
    }
    let mut simulation = runtime
        .instantiate(placing_a_labelled_scene("crimson", 2))
        .unwrap();
    simulation.take_state_from(previous).unwrap();
    step_and_render(&mut runtime, &mut simulation);
    let ran_in_the_scene = lock(&simulation.state.executed)
        .iter()
        .filter(|(path, _)| !path.is_entry())
        .count();
    assert_eq!(ran_in_the_scene, 0);
}

/// What seeds the entry's two states: each a seed of its own, drawing its
/// colour with an op of its label.
struct Seeds {
    shown: (Value, &'static str),
    other: (Value, &'static str),
    /// The two states are seeded together
    /// (`StateDeclaration::seeded_together_with`).
    together: bool,
}

/// The entry's states 7 (shown 1 step ago) and 8, each seeded by its own
/// seed taking no argument, written green each step.
fn seeded_by_seeds(seeds: Seeds) -> Arc<Executable> {
    const OTHER: StateId = StateId(8);
    let mut functions = ExecutableBuilder::new();
    let mut seed = |(color, label): (Value, &str)| {
        let mut seed_pool = Pool::default();
        let size = constant(&mut seed_pool, Value::ImageSize(ImageSizeValue(size())));
        let color = constant(&mut seed_pool, color);
        functions
            .add(DataFunction {
                code: DataFunctionCode {
                    operations: vec![Operation::FlatColorImage(OpFlatColorImage {
                        color: InputPin::new(color),
                        size: InputPin::new(size),
                        declared_stored: None,
                    })],
                    constants: seed_pool.constants,
                    outputs: vec![DataFunctionOutput::untyped(output_of(0))],
                    ..DataFunctionCode::default()
                },
                origins: vec![labelled(label)],
            })
            .unwrap()
    };
    let (shown_seed, other_seed) = (seed(seeds.shown), seed(seeds.other));
    let mut pool = Pool::default();
    let size = constant(&mut pool, Value::ImageSize(ImageSizeValue(size())));
    let green = constant(&mut pool, green());
    let one_step_ago = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let mut operations = vec![flat_color(green, size)];
    for id in [STATE, OTHER] {
        operations.push(Operation::StateWrite(OpStateWrite {
            id,
            next: UntypedInputPin { from: output_of(0) },
            seed_arguments: Vec::new(),
        }));
    }
    operations.push(Operation::StateRead(OpStateRead {
        id: STATE,
        steps_ago: InputPin::new(one_step_ago),
        seed_arguments: Vec::new(),
        roles: ForwardedRoles::default(),
    }));
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(operations.len() - 1))],
        operations,
        constants: pool.constants,
        ..DataFunctionCode::default()
    };
    for (id, seed, together) in [(STATE, shown_seed, OTHER), (OTHER, other_seed, STATE)] {
        let declaration = StateDeclaration {
            data_type: DataType::COLOR_IMAGE,
            history_depth: NonZeroUsize::MIN,
            seed,
            seeded_together_with: if seeds.together {
                vec![together]
            } else {
                Vec::new()
            },
        };
        entry.states.insert(id, declaration);
    }
    Arc::new(functions.finish(entry).unwrap())
}

/// Two frames of `seeds`, then the first frame of `edited`, taking its
/// state: what it shows.
fn shown_after_a_recompile(seeds: Seeds, edited: Seeds) -> [u8; 4] {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut previous = runtime.instantiate(seeded_by_seeds(seeds)).unwrap();
    pixel_of_a_frame(&mut runtime, &mut previous);
    assert_eq!(
        pixel_of_a_frame(&mut runtime, &mut previous),
        [0, 255, 0, 255]
    );
    let mut simulation = runtime.instantiate(seeded_by_seeds(edited)).unwrap();
    simulation.take_state_from(previous).unwrap();
    pixel_of_a_frame(&mut runtime, &mut simulation)
}

/// The seed is the state's first value: editing it shows at once, as
/// editing its arguments does; relabelling what it runs changes nothing.
#[test]
fn an_edited_seed_seeds_its_state_again_and_a_relabelled_one_does_not() {
    let seeds = |shown| Seeds {
        shown,
        other: (red(), "other"),
        together: false,
    };
    let edited = shown_after_a_recompile(seeds((red(), "seed")), seeds((blue(), "seed")));
    assert_eq!(edited, [0, 0, 255, 255]);
    let relabelled = shown_after_a_recompile(seeds((red(), "seed")), seeds((red(), "renamed")));
    assert_eq!(relabelled, [0, 255, 0, 255]);
}

/// States seeded together seed again together: an edit of another's seed
/// seeds the shown one again, which it does not when they are seeded apart.
#[test]
fn states_seeded_together_seed_again_together() {
    let seeds = |other, together| Seeds {
        shown: (red(), "seed"),
        other,
        together,
    };
    for (together, shown) in [(true, [255, 0, 0, 255]), (false, [0, 255, 0, 255])] {
        let edited = shown_after_a_recompile(
            seeds((red(), "other"), together),
            seeds((blue(), "other"), together),
        );
        assert_eq!(edited, shown, "seeded together: {together}");
    }
}

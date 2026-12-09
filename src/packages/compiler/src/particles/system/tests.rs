use super::*;
use crate::CodeEnvironment;
use crate::particles::ParticleRule;
use crate::particles::shape::{is_shape_member, shape_member};
use crate::particles::sprites::test_sprite;
use crate::particles::ui_node_path;
use crate::particles::{HirParticleSprites, RADIUS_INPUT, TestRule, test_rule, test_rule_source};
use crate::pin::{IntoOutputPin, OutputPin};
use crate::test_utils::compile_blocking;
use runtime::{NodeId, UiNodePath};
use slots::SimulationRole;
use slots::prelude::{EnumValue, LengthValue, NumberValue};
use slots::{
    AlphaEncoding, CodeEncoding, ColorSpaceId, DeclaredEncoding, DeclaredSpace, ElementRole, Form,
    InputKind, Member, NamedTable, Parameter, Parameters, SlotType,
};
use std::num::NonZeroU32;
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::ErrorKind;

const GRAVITY: TestRule = TestRule {
    wgsl: r"
fn force() -> Vector { var down = Vector(); down.y = -strength(); return down; }
",
    declaration: r#"{"outputs": [{"role": "force"}]}"#,
};
const INIT_VELOCITY: TestRule = TestRule {
    wgsl: r"
fn init() -> Vector { var sideways = Vector(); sideways.x = speed(); return sideways; }
",
    declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "velocity"}}}]}"#,
};

/// A system codegens: its population and rule inputs reach a call whose callee steps the
/// update kernel over states seeded by their own kernels.
#[test]
fn a_system_compiles_into_one_call_of_its_callee() {
    let mut graph = HirGraph::new();
    let table = words();
    let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![
                instance(1, GRAVITY, "strength", None),
                instance(2, INIT_VELOCITY, "speed", None),
            ],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system.population().unwrap().connect(population).unwrap();
    for (rule, slot) in [(1, "strength"), (2, "speed")] {
        system
            .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
    }
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    graph.set_output(particles);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert!(
        (executable.entry_function().code.operations.iter())
            .any(|operation| matches!(operation, Operation::Call(_)))
    );
}

const DARKEN: TestRule = TestRule {
    wgsl: r"
fn evolve(color: vec4<f32>, opacity: f32) -> vec4<f32> { return color * amount() * opacity; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "color", "space": "linear_srgb", "alpha": "Straight"}, {"role": "opacity"}], "returns": {"role": "color", "space": "linear_srgb", "alpha": "Straight"}}}]}"#,
};

/// A Table's colours play `color` as the colours they are, and its numbers `opacity`: the
/// system compiles, each column bound converted into what its kernels read - its colours
/// decoded into linear light - and its particle Table's colours drawn as sprites.
#[test]
fn a_colour_column_plays_the_colour_role_and_a_number_one_the_opacity() {
    let table = Table::new(
        vec![
            column("position", ValueType::Vector2, Some(ElementRole::Position)),
            column("tint", ValueType::Color, Some(ElementRole::Color)),
            column("alpha", ValueType::Number, Some(ElementRole::Opacity)),
        ],
        vec![],
    )
    .unwrap();
    let mut graph = HirGraph::new();
    let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, DARKEN, "amount", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system.population().unwrap().connect(population).unwrap();
    system
        .rule_input(&ui_node_path(0, 1), &SlotId::new("amount").unwrap())
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
        .unwrap();
    let output_table = system.output_table().clone();
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    let mut sprites = HirParticleSprites::new(output_table).unwrap();
    sprites.particles.connect(particles).unwrap();
    sprites
        .sprite
        .connect(graph.add_node(test_sprite()))
        .unwrap();
    crate::plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites).unwrap();
    let image = graph.add_node(sprites);
    graph.set_output(image);
    compile_blocking(Box::new(graph)).unwrap();
}

const COLOR_FROM_IMAGE: TestRule = TestRule {
    wgsl: r"
fn evolve(position: Vector) -> vec4<f32> { return image(position); }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "position"}], "returns": {"role": "color", "space": "linear_srgb", "alpha": "Straight"}}}]}"#,
};

/// An image wired into a rule's function input is an argument of the call, bound as a
/// texture by the kernel calling its stage, read through a function filtering it: the system
/// compiles, a pass binding the image.
#[test]
fn a_rule_sampling_an_image_binds_it_in_its_kernel() {
    let mut graph = HirGraph::new();
    let table = words();
    let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    let image = graph.add_parameter_dyn("image", DataType::COLOR_IMAGE);
    const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}}"#;
    let rule = ParticleRuleInstance::new(
        ui_node_path(0, 1),
        Arc::new(test_rule(COLOR_FROM_IMAGE, &[IMAGE_INPUT])),
        Dimension::Two,
    )
    .unwrap();
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![rule],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system.population().unwrap().connect(population).unwrap();
    system
        .rule_input(&ui_node_path(0, 1), &SlotId::new("image").unwrap())
        .unwrap()
        .connect(image)
        .unwrap();
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    graph.set_output(particles);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let binds_a_texture = |operation: &Operation| match operation {
        Operation::ComputePass(pass) => (pass.bindings.iter())
            .any(|binding| matches!(binding.resource, BindingResource::Texture(_))),
        _ => false,
    };
    assert!(
        (executable.functions()).any(|(_, function)| function
            .code
            .operations
            .iter()
            .any(binds_a_texture))
    );
}

/// A function reading a Table's colours in the space its input `space` names, known only at
/// runtime - a Color Gradient's keys - wired into a rule's function input: its kernel packs the
/// rows in the space the leaf holding it gives, as a fullscreen pass does.
#[test]
fn a_rule_reading_a_tables_colours_in_a_runtime_space_packs_them_in_it() {
    const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}}"#;
    let executable =
        compiled_with_wired(COLOR_FROM_IMAGE, &[IMAGE_INPUT], "image", None, |graph| {
            let space = SlotId::new("space").unwrap();
            let mut gradient = HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return keys_value(keys_segment(position.x)); }",
                "main",
                ValueFunctionType {
                    encoding: CodeEncoding::ColorSpaceAtRuntime {
                        alpha: AlphaEncoding::Premultiplied,
                    },
                    form: Form::FUNCTION_OF_A_POSITION_2D,
                },
                vec![(
                    space.clone(),
                    ValueFunctionType {
                        encoding: Encoding::of_shader_value(ValueType::Enum).unwrap().into(),
                        form: Form::Value,
                    },
                    InputKind::Ordinary,
                )],
                CodeEnvironment::none(),
            )
            .unwrap();
            let keys = RowLayout::of_named(
                &NamedTable::KeyframeTable(ValueType::Color),
                &DeclaredEncoding {
                    space: Some(DeclaredSpace::Input {
                        input: space.clone(),
                    }),
                    alpha: Some(AlphaEncoding::Premultiplied),
                    ..DeclaredEncoding::default()
                },
            )
            .unwrap();
            let keys_type = keys.table().slot_type();
            gradient
                .add_table(SlotId::new("keys").unwrap(), keys)
                .unwrap();
            gradient.read_in_space_of("keys", &space).unwrap();
            gradient.compute_in_space_of(&space).unwrap();
            let table = graph.add_parameter_dyn("keys", DataType::Slot(keys_type));
            gradient.input_pin("keys").unwrap().connect(table).unwrap();
            // Numbered by its position among the `ColorSpace` Enum's options
            // (`CodeEncoding::possible_encodings`).
            let oklab = ColorSpaceId::iter().position(|space| space == ColorSpaceId::Oklab);
            let oklab = EnumValue::from_int(oklab.unwrap() as i64, &[]);
            let oklab = graph.add_node(HirConstant::new(oklab));
            gradient.input_pin("space").unwrap().connect(oklab).unwrap();
            graph.add_node(gradient)
        })
        .unwrap();
    let packs_in_a_runtime_space = |operation: &Operation| matches!(operation, Operation::PackRows(pack) if pack.space.is_some());
    assert!((executable.functions()).any(|(_, function)| {
        function
            .code
            .operations
            .iter()
            .any(packs_in_a_runtime_space)
    }));
}

const RANDOM_SPRAY: TestRule = TestRule {
    wgsl: r"
import test::random::random_direction;
fn emit_count() -> u32 { return u32(speed()); }
fn spawn(rng: ptr<function, u32>) -> Vector { return random_direction(rng); }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "velocity"}}}]}"#,
};

/// A system drawing random numbers takes its placement as a value passed into its call, never
/// written into its code: a scene holding it, placed by two UiNodes, compiles into one
/// function both calls share, which takes the placement as a parameter.
#[test]
fn two_placements_of_a_scene_drawing_random_numbers_share_its_function() {
    let mut scene = HirGraph::new();
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, RANDOM_SPRAY, "speed", None)],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system
        .rule_input(&ui_node_path(0, 1), &SlotId::new("speed").unwrap())
        .unwrap()
        .connect(scene.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    let outputs = system.readable_outputs().to_vec();
    let particles = scene
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    scene.add_output("particles", particles);
    assert!(scene.role_parameters().contains(&&InheritedRole::Placement));
    let interface = Interface {
        inputs: (scene.role_parameters().into_iter())
            .map(|role| InputSlot::of_inherited_role(role.clone()))
            .collect(),
        outputs: outputs.into_iter().take(1).collect(),
    };
    let callee = Callee::compiling("a particle scene", scene);
    let mut graph = HirGraph::new();
    let mut placed = Vec::new();
    for counter in [7, 8] {
        let mut call = HirCall::new(
            "particles",
            &interface,
            &BoundTypes::default(),
            callee.clone(),
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.call_site = Some(UiNodePath::of_ui_node(NodeId::new(0, counter)));
        placed.push(graph.add_node(call).output_pin().unwrap());
    }
    graph.set_output(placed[0].clone());
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let callees: Vec<_> = (executable.entry_function().code.operations.iter())
        .filter_map(|operation| match operation {
            Operation::Call(call) => Some(call.function),
            _ => None,
        })
        .collect();
    let [first, second] = callees[..] else {
        panic!("expected two calls, got {callees:?}");
    };
    assert_eq!(first, second);
}

const INIT_POSITION: TestRule = TestRule {
    wgsl: r"
fn init() -> Vector { var at = Vector(); at.x = offset(); return at; }
",
    declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "position"}}}]}"#,
};

/// An Init rule setting what a column of the population seeds writes over it: the system
/// compiles, and says which column the rule overrides.
#[test]
fn an_init_rule_overrides_a_population_column_and_says_so() {
    let table = words();
    let population = ParticlePopulation {
        id: ui_node_path(0, 3),
        table: table.clone(),
    };
    let sources = ParticleSources {
        rules: vec![instance(1, INIT_POSITION, "offset", None)],
        populations: vec![population],
        ..ParticleSources::default()
    };
    assert_eq!(
        HirParticleSystem::overridden_columns(Dimension::Two, &sources.declared()).unwrap(),
        [ColumnOverride {
            ui_node: ui_node_path(0, 3),
            column: SlotId::new("position").unwrap(),
            rule: ui_node_path(0, 1),
        }]
    );
    let untouched = ParticleSources {
        rules: vec![instance(1, GRAVITY, "strength", None)],
        ..sources.clone()
    };
    assert_eq!(
        HirParticleSystem::overridden_columns(Dimension::Two, &untouched.declared()).unwrap(),
        []
    );

    let mut graph = HirGraph::new();
    let parameter = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    let mut system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules).unwrap();
    system.population().unwrap().connect(parameter).unwrap();
    system
        .rule_input(&ui_node_path(0, 1), &SlotId::new("offset").unwrap())
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    graph.set_output(particles);
    compile_blocking(Box::new(graph)).unwrap();
}

const SPRAY: TestRule = TestRule {
    wgsl: r"
fn emit_count() -> u32 { return 2u; }
fn ended() -> bool { return speed() < 0.0; }
fn spawn(element_id: u32) -> Vector { var up = Vector(); up.y = speed() * f32(element_id); return up; }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "ended"}, {"role": "spawn", "type": {"parameters": [{"role": "element_id"}], "returns": {"role": "velocity"}}}]}"#,
};

/// A pool codegens: its spawner's and its rules' inputs reach a call whose callee grows the
/// pool, gives birth and updates, outputting its Table and the event of its finishing.
#[test]
fn a_pool_compiles_into_one_call_with_its_finished_event() {
    let mut graph = HirGraph::new();
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![
                instance(1, SPRAY, "speed", None),
                instance(2, GRAVITY, "strength", None),
            ],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    assert!(system.population().is_err());
    for (rule, slot) in [(1, "speed"), (2, "strength")] {
        system
            .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
    }
    let table = system.output_table().clone();
    for role in [
        ElementRole::Position,
        ElementRole::Velocity,
        ElementRole::Id,
    ] {
        assert!(table.column_with_role(role).is_some(), "{role:?}");
    }
    let outputs = graph.add_node(system);
    assert!(outputs.output_pin_named("finished").is_ok());
    graph.set_output(outputs.output_pin_named("particles").unwrap());
    compile_blocking(Box::new(graph)).unwrap();
}

/// A filtered renderer's Table, of a pool by its source and a condition, and of a fixed
/// population by a condition, codegens beside the particle Table, and is no output its author
/// reads among the others.
#[test]
fn a_filtered_renderer_s_table_compiles_in_both_modes() {
    let filter = |sources: Vec<UiNodePath>| ParticleFilter {
        sources,
        condition: Some("position.y > 0.0".to_owned()),
    };
    let pool = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, SPRAY, "speed", None)],
            renderer_filters: vec![filter(vec![ui_node_path(0, 1)]), filter(Vec::new())],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let table = words();
    let fixed = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: table.clone(),
            }],
            renderer_filters: vec![filter(vec![ui_node_path(0, 3)])],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    for (mut system, rule, slot) in [(pool, 1, "speed"), (fixed, 1, "strength")] {
        let mut graph = HirGraph::new();
        if let Ok(population) = system.population() {
            population
                .connect(graph.add_parameter_dyn("population", DataType::Slot(table.slot_type())))
                .unwrap();
        }
        system
            .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let (drawn, _) = system.drawn_output(0).unwrap();
        assert!(!(system.readable_outputs().iter()).any(|output| output.contract.id == drawn));
        let outputs = graph.add_node(system);
        graph.set_output(outputs.output_pin_named(drawn.as_str()).unwrap());
        compile_blocking(Box::new(graph)).unwrap();
    }
}

const CLICK: TestRule = TestRule {
    wgsl: r"
fn emit_count() -> u32 { return 1u; }
fn spawn() -> Vector { return Vector(); }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"returns": {"role": "position"}}}]}"#,
};

/// A pool none of whose kernels reads the step's duration - a spawner placing its births,
/// nothing moving them - codegens: a kernel with no `dt` is given none.
#[test]
fn a_pool_whose_kernels_read_no_step_duration_compiles() {
    let mut graph = HirGraph::new();
    let rule = test_rule(CLICK, &[]);
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![
                ParticleRuleInstance::new(ui_node_path(0, 1), Arc::new(rule), Dimension::Two)
                    .unwrap(),
            ],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let outputs = graph.add_node(system);
    graph.set_output(outputs.output_pin_named("particles").unwrap());
    compile_blocking(Box::new(graph)).unwrap();
}

/// A rate input reaches a fixed population's call and a pool's steps alike: both codegen
/// with nothing else feeding the rate.
#[test]
fn a_rate_input_steps_both_modes() {
    for population in [false, true] {
        let mut graph = HirGraph::new();
        let table = words();
        let population = population.then(|| ParticlePopulation {
            id: ui_node_path(0, 3),
            table: table.clone(),
        });
        let fixed = population.is_some();
        // Its rules' rate a floor under the input.
        let stiff = Some(FrequencyValue(60.0));
        let rules = if fixed {
            vec![instance(2, GRAVITY, "strength", stiff)]
        } else {
            vec![
                instance(1, SPRAY, "speed", None),
                instance(2, GRAVITY, "strength", stiff),
            ]
        };
        let sources = ParticleSources {
            rules,
            populations: population.into_iter().collect(),
            ..ParticleSources::default()
        };
        let mut system =
            HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Input).unwrap();
        if fixed {
            let population =
                graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
            system.population().unwrap().connect(population).unwrap();
        }
        let inputs: &[(u64, &str)] = if fixed {
            &[(2, "strength")]
        } else {
            &[(1, "speed"), (2, "strength")]
        };
        for (rule, slot) in inputs {
            system
                .rule_input(&ui_node_path(0, *rule), &SlotId::new(*slot).unwrap())
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
                .unwrap();
        }
        system
            .min_rate_input()
            .unwrap()
            .connect(graph.add_node(HirConstant::new(FrequencyValue(90.0))));
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        compile_blocking(Box::new(graph)).unwrap();
    }
}

/// Its attributes' states are seeded together: an edit of one Init rule seeds every
/// attribute again, never one while the others keep running.
#[test]
fn a_fixed_populations_states_are_seeded_together() {
    let table = words();
    let mut graph = HirGraph::new();
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(2, GRAVITY, "strength", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: table.clone(),
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    system.population().unwrap().connect(population).unwrap();
    system
        .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    graph.set_output(particles);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let states = (executable.functions())
        .find(|(_, function)| function.code.states.len() >= 2)
        .map(|(_, function)| function.code.states.clone())
        .expect("a function holds the attributes' states");
    for (id, state) in &states {
        let mut together = state.seeded_together_with.clone();
        together.push(*id);
        together.sort();
        assert_eq!(together, states.keys().copied().collect::<Vec<_>>());
    }
}

/// A role-less column named like a role or like a WGSL builtin is left out, with a warning:
/// copied, it would be a second column of the role's name, or a name a filter's condition
/// reads as the builtin.
#[test]
fn a_column_named_like_a_role_or_a_builtin_is_not_copied() {
    let table = Table::new(
        vec![
            column("age", ValueType::Number, None),
            column("length", ValueType::Number, None),
            column("weight", ValueType::Number, None),
            column("position", ValueType::Vector2, Some(ElementRole::Position)),
        ],
        vec![],
    )
    .unwrap();
    let sources = ParticleSources {
        rules: vec![instance(2, GRAVITY, "strength", None)],
        table_spawners: vec![ParticleTableSpawner {
            id: ui_node_path(0, 3),
            table,
        }],
        ..ParticleSources::default()
    };
    let copied: Vec<String> =
        (HirParticleSystem::copied_columns(Dimension::Two, &sources.table_spawners)
            .unwrap()
            .into_iter())
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(copied, ["weight"]);
    let system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules).unwrap();
    assert_eq!(system.left_out_columns().len(), 1);
}

/// A pool of a Table spawner codegens: its Table reaches a call whose callee gives birth to
/// a particle per row, outputting its particle Table - the Table's role-less number column
/// copied into each particle, its words not, which it warns of - and its deaths Table. An
/// Init rule setting the column's role says it overrides it.
#[test]
fn a_pool_spawning_from_a_table_compiles_and_copies_its_numbers() {
    let table = Table::new(
        vec![
            column("text", ValueType::Text, None),
            column("weight", ValueType::Number, None),
            column("position", ValueType::Vector2, Some(ElementRole::Position)),
        ],
        vec![],
    )
    .unwrap();
    let spawner = ParticleTableSpawner {
        id: ui_node_path(0, 3),
        table: table.clone(),
    };
    let overriding = ParticleSources {
        rules: vec![instance(1, INIT_POSITION, "offset", None)],
        table_spawners: vec![spawner.clone()],
        ..ParticleSources::default()
    };
    assert_eq!(
        HirParticleSystem::overridden_columns(Dimension::Two, &overriding.declared()).unwrap(),
        [ColumnOverride {
            ui_node: ui_node_path(0, 3),
            column: SlotId::new("position").unwrap(),
            rule: ui_node_path(0, 1),
        }]
    );

    let mut graph = HirGraph::new();
    let parameter = graph.add_parameter_dyn("table", DataType::Slot(table.slot_type()));
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(2, GRAVITY, "strength", None)],
            table_spawners: vec![spawner],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system
        .table_spawner(&ui_node_path(0, 3))
        .unwrap()
        .connect(parameter)
        .unwrap();
    system
        .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    let members = system.output_table().members();
    assert!(members.iter().any(|member| member.id.as_str() == "weight"));
    assert!(!members.iter().any(|member| member.id.as_str() == "text"));
    let left_out = system.left_out_columns();
    assert!(
        matches!(&left_out[..], [(spawner, _)] if *spawner == ui_node_path(0, 3)),
        "{left_out:?}"
    );
    let outputs = graph.add_node(system);
    graph.set_output(outputs.output_pin_named("deaths").unwrap());
    graph.add_output("particles", outputs.output_pin_named("particles").unwrap());
    compile_blocking(Box::new(graph)).unwrap();
}

/// Two Table spawners' role-less columns, each particle copying its own row's: a name both
/// have, of one ValueType, is one column of the particle Table; a name the first has in another
/// ValueType is left out of the second's, which warns of it. A filter's condition reads them by
/// their name - a rule's and a renderer's, whose drawn Table carries them too - and it all
/// codegens.
#[test]
fn two_table_spawners_copy_their_columns_into_their_particles() {
    let table = |heading| {
        Table::new(
            vec![
                column("position", ValueType::Vector2, Some(ElementRole::Position)),
                column("weight", ValueType::Number, None),
                column("heading", heading, None),
            ],
            vec![],
        )
        .unwrap()
    };
    let (first, second) = (ui_node_path(0, 3), ui_node_path(0, 4));
    let weighted = ParticleFilter {
        sources: Vec::new(),
        condition: Some("weight > 1.0 && heading.x > 0.0".to_owned()),
    };
    let sources = ParticleSources {
        rules: vec![ParticleRuleInstance {
            filter: weighted.clone(),
            ..instance(2, GRAVITY, "strength", None)
        }],
        table_spawners: vec![
            ParticleTableSpawner {
                id: first,
                table: table(ValueType::Vector2),
            },
            ParticleTableSpawner {
                id: second.clone(),
                table: table(ValueType::Number),
            },
        ],
        renderer_filters: vec![weighted.clone()],
        ..ParticleSources::default()
    };
    let columns =
        HirParticleSystem::copied_columns(Dimension::Two, &sources.table_spawners).unwrap();
    weighted.verify(&columns, Dimension::Two).unwrap();

    let mut graph = HirGraph::new();
    let mut system =
        HirParticleSystem::new(Dimension::Two, sources.clone(), MinRateFrom::Rules).unwrap();
    for (index, spawner) in sources.table_spawners.iter().enumerate() {
        let parameter = graph.add_parameter_dyn(
            format!("table{index}"),
            DataType::Slot(spawner.table.slot_type()),
        );
        system
            .table_spawner(&spawner.id)
            .unwrap()
            .connect(parameter)
            .unwrap();
    }
    system
        .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    let has = |table: &Table, id: &str, value_type: ValueType| {
        (table.members().iter()).any(|member| {
            member.id.as_str() == id
                && member.slot_type.column_type().map(LeafType::value_type) == Some(&value_type)
        })
    };
    let output_table = system.output_table().clone();
    assert!(has(&output_table, "weight", ValueType::Number));
    assert!(has(&output_table, "heading", ValueType::Vector2));
    let (drawn_id, drawn_table) = system.drawn_output(0).unwrap();
    assert!(has(&drawn_table, "weight", ValueType::Number));
    let left_out = system.left_out_columns();
    assert!(
        matches!(&left_out[..], [(spawner, _)] if *spawner == second),
        "{left_out:?}"
    );
    let outputs = graph.add_node(system);
    graph.set_output(outputs.output_pin_named("particles").unwrap());
    graph.add_output(
        drawn_id.as_str(),
        outputs.output_pin_named(drawn_id.as_str()).unwrap(),
    );
    compile_blocking(Box::new(graph)).unwrap();
}

/// With neither a population nor a spawner, nothing would ever live in it.
#[test]
fn a_pool_without_a_spawner_is_refused() {
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", None)],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    );
    assert!(system.is_err());
}

/// Its Table: a column per stored role, the population's role-less columns forwarded.
#[test]
fn the_particle_table_holds_the_roles_and_forwards_the_other_columns() {
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", Some(FrequencyValue(60.0)))],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: words(),
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let table = system.output_table();
    for role in [
        ElementRole::Position,
        ElementRole::Velocity,
        ElementRole::Id,
    ] {
        assert!(table.column_with_role(role).is_some(), "{role:?}");
    }
    assert!((table.members().iter()).any(|member| member.id.as_str() == "text"));
    assert_eq!(system.min_rate, Some(FrequencyValue(60.0)));
}

/// A population's role-less column named like a role (`position` with its role taken away)
/// is left out of the particle Table, whose column playing that role holds the name, and
/// warned of - never forwarded beside it, two members of one id.
#[test]
fn a_population_column_named_like_a_role_it_does_not_play_is_left_out() {
    let population = Table::new(
        vec![
            column("text", ValueType::Text, None),
            column("position", ValueType::Vector2, None),
        ],
        vec![],
    )
    .unwrap();
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: population,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let members = system.output_table().members();
    let positions: Vec<&Member> = (members.iter())
        .filter(|member| member.id.as_str() == "position")
        .collect();
    assert!(
        matches!(&positions[..], [member] if member.role == Some(Role::Element(ElementRole::Position))),
        "{positions:?}"
    );
    assert!(members.iter().any(|member| member.id.as_str() == "text"));
    let left_out = system.left_out_columns();
    assert!(
        matches!(&left_out[..], [(population, _)] if *population == ui_node_path(0, 3)),
        "{left_out:?}"
    );
}

/// The particle Table carries its system's shape, never the one its population's Table
/// carries - another system's particle Table - and so does each Table drawn of it.
#[test]
fn the_particle_table_carries_its_system_s_shape() {
    let words = words();
    let columns = words.members().to_vec();
    let population = Table::new(columns, vec![shape_member().unwrap()]).unwrap();
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            shape: ParticleShape::Square,
            rules: vec![instance(1, GRAVITY, "strength", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: population,
            }],
            renderer_filters: vec![ParticleFilter::default()],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    let shapes = |table: &Table| {
        (table.members().iter())
            .filter(|member| is_shape_member(member))
            .count()
    };
    assert_eq!(shapes(system.output_table()), 1);
    let (_, drawn) = system.drawn_output(0).unwrap();
    assert_eq!(shapes(&drawn), 1);
}

#[test]
fn a_population_column_not_holding_its_role_is_refused() {
    let table = Table::new(
        vec![column(
            "position",
            ValueType::Number,
            Some(ElementRole::Position),
        )],
        vec![],
    )
    .unwrap();
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    );
    assert!(system.is_err());
}

/// Pulls each particle toward the mean of its neighbours' positions.
const COHESION: TestRule = TestRule {
    wgsl: r"
struct Neighborhood { offset: Vector, count: f32 }
fn interact(position: Vector, other_position: Vector) -> Neighborhood {
    return Neighborhood(other_position - position, 1.0);
}
fn force(position: Vector, neighbors: Neighborhood) -> Vector {
    return neighbors.offset / max(neighbors.count, 1.0);
}
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"id": "other_position", "role": "position", "of": "other"}]}}, {"role": "force", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}]}}]}"#,
};

/// A neighbour rule placed by the UiNode `counter`, its radius its one input.
fn neighbor_rule(counter: u64) -> ParticleRuleInstance {
    let mut source = test_rule_source(COHESION, &[RADIUS_INPUT]);
    source.read_neighbors_within_radius();
    let rule = ParticleRule::new(source).unwrap();
    ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
}

/// The key words of each sort `executable` runs.
fn key_word_counts_of_sorts(executable: &Executable) -> Vec<usize> {
    (executable.functions())
        .flat_map(|(_, function)| function.code.operations.iter())
        .filter_map(|operation| match operation {
            Operation::SortByKeys(sort) => Some(sort.keys.len()),
            _ => None,
        })
        .collect()
}

/// Two neighbour rules share one grid, built once a step: one sort, of a fixed population by
/// the cell alone - its slots are in `element_id` order already - of a pool by the cell then
/// the `element_id`, its slots in no fixed order. Both compile.
#[test]
fn neighbor_rules_share_one_grid_sorted_by_one_key_word_or_two() {
    for pool in [false, true] {
        let mut graph = HirGraph::new();
        let mut rules = vec![neighbor_rule(1), neighbor_rule(2)];
        let mut populations = Vec::new();
        if pool {
            rules.push(instance(3, SPRAY, "speed", None));
        } else {
            populations.push(ParticlePopulation {
                id: ui_node_path(0, 3),
                table: words(),
            });
        }
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules,
                populations,
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        if !pool {
            let table = graph.add_parameter_dyn("population", DataType::Slot(words().slot_type()));
            system.population().unwrap().connect(table).unwrap();
        }
        let mut inputs = vec![
            (
                1,
                "radius",
                graph
                    .add_node(HirConstant::new(LengthValue(0.2)))
                    .into_output_pin(),
            ),
            (
                2,
                "radius",
                graph
                    .add_node(HirConstant::new(LengthValue(0.2)))
                    .into_output_pin(),
            ),
        ];
        if pool {
            inputs.push((
                3,
                "speed",
                graph
                    .add_node(HirConstant::new(NumberValue(0.2)))
                    .into_output_pin(),
            ));
        }
        for (rule, slot, value) in inputs {
            system
                .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                .unwrap()
                .connect(value)
                .unwrap();
        }
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let expected = if pool { 2 } else { 1 };
        assert_eq!(
            key_word_counts_of_sorts(&executable),
            [expected],
            "pool: {pool}"
        );
    }
}

/// Pushes each particle out of the neighbours it touches, read where the integration put them,
/// over three passes.
const COLLIDE: TestRule = TestRule {
    wgsl: r"
import test::dimension::largest_side;
struct Push { away: Vector, count: f32 }
fn interact(position: Vector, size: Vector, other_position: Vector, other_size: Vector) -> Push {
    let offset = position - other_position;
    let overlap = 0.5 * (largest_side(size) + largest_side(other_size)) - length(offset);
    return Push(select(Vector(), 0.5 * overlap * normalize(offset), overlap > 0.0), 1.0);
}
fn constraint(position: Vector, neighbors: Push) -> Vector {
    return position + neighbors.away / max(neighbors.count, 1.0);
}
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"role": "size"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_size", "role": "size", "of": "other"}]}}, {"role": "constraint", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}], "returns": {"role": "position"}}}]}"#,
};

fn collision_rule(counter: u64) -> ParticleRuleInstance {
    let mut source = test_rule_source(COLLIDE, &[]);
    source.read_touching_neighbors();
    source.constraint_options_mut().hard = true;
    source.constraint_options_mut().iterations = NonZeroU32::new(3);
    let rule = ParticleRule::new(source).unwrap();
    ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
}

/// A step builds a grid for its neighbour forces, before the update, and one for its
/// neighbour constraints, after the integration: one, one, or two sorts a step, in both
/// modes, each compiling. A constraint's grid is built once whatever its iterations.
#[test]
fn a_step_builds_a_grid_for_its_forces_and_one_for_its_constraints() {
    for pool in [false, true] {
        for (forces, constraints, sorts) in [(true, false, 1), (false, true, 1), (true, true, 2)] {
            let mut graph = HirGraph::new();
            let mut rules = Vec::new();
            let mut inputs = Vec::new();
            if forces {
                rules.push(neighbor_rule(1));
                inputs.push((
                    1,
                    "radius",
                    graph
                        .add_node(HirConstant::new(LengthValue(0.2)))
                        .into_output_pin(),
                ));
            }
            if constraints {
                rules.push(collision_rule(2));
            }
            let mut populations = Vec::new();
            if pool {
                rules.push(instance(3, SPRAY, "speed", None));
                inputs.push((
                    3,
                    "speed",
                    graph
                        .add_node(HirConstant::new(NumberValue(0.2)))
                        .into_output_pin(),
                ));
            } else {
                populations.push(ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: words(),
                });
            }
            let mut system = HirParticleSystem::new(
                Dimension::Two,
                ParticleSources {
                    rules,
                    populations,
                    ..ParticleSources::default()
                },
                MinRateFrom::Rules,
            )
            .unwrap();
            if !pool {
                let table =
                    graph.add_parameter_dyn("population", DataType::Slot(words().slot_type()));
                system.population().unwrap().connect(table).unwrap();
            }
            for (rule, slot, value) in inputs {
                system
                    .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                    .unwrap()
                    .connect(value)
                    .unwrap();
            }
            let particles = graph
                .add_node(system)
                .output_pin_named("particles")
                .unwrap();
            graph.set_output(particles);
            let executable = compile_blocking(Box::new(graph)).unwrap();
            assert_eq!(
                key_word_counts_of_sorts(&executable).len(),
                sorts,
                "pool: {pool}, forces: {forces}, constraints: {constraints}"
            );
        }
    }
}

/// Words at positions: a `text` column, playing no role, and a `position` one.
fn words() -> Table {
    Table::new(
        vec![
            column("text", ValueType::Text, None),
            column("position", ValueType::Vector2, Some(ElementRole::Position)),
        ],
        vec![],
    )
    .unwrap()
}

fn column(id: &str, value_type: ValueType, role: Option<ElementRole>) -> Member {
    Member {
        id: SlotId::new(id).unwrap(),
        slot_type: SlotType::column_of(value_type),
        role: role.map(Role::Element),
    }
}

fn instance(
    counter: u64,
    rule: TestRule,
    input: &str,
    min_rate: Option<FrequencyValue>,
) -> ParticleRuleInstance {
    let declared =
        format!(r#"{{"id": "{input}", "type": {{"value_type": "Number"}}, "default": 1.0}}"#);
    let mut source = test_rule_source(rule, &[&declared]);
    if let Some(min_rate) = min_rate {
        source.set_min_rate(SimulationRole::Force, min_rate);
    }
    let rule = ParticleRule::new(source).unwrap();
    ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
}

const SHAPE_INPUT: &str = r#"{"id": "shape", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "SignedDistance"}}}"#;
const ATTRACTED_BY_A_SHAPE: TestRule = TestRule {
    wgsl: r"
fn force(position: Vector) -> Vector { return -shape(position) * normalize(position + 1e-6); }
",
    declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "position"}]}}]}"#,
};
const CURVE_INPUT: &str = r#"{"id": "curve", "type": {"parameters": [{"id": "t", "type": "Number"}], "returns": {"type": "Number"}}}"#;
const PUSHED_ALONG_A_CURVE: TestRule = TestRule {
    wgsl: r"
fn force() -> Vector { var pushed = Vector(); pushed.x = curve(0.5); return pushed; }
",
    declaration: r#"{"outputs": [{"role": "force"}]}"#,
};

/// A system of one rule `rule` declaring `inputs`, over a population, its input `slot` wired
/// to what `wired` adds to the graph - lifted, as a function of `lifted`, when it is a value
/// input - compiled.
fn compiled_with_wired(
    rule: TestRule,
    inputs: &[&str],
    slot: &str,
    lifted: Option<Form>,
    wired: impl FnOnce(&mut HirGraph) -> OutputPin<TypedAtConstruction>,
) -> Result<Executable> {
    let lifted: Vec<_> = lifted.into_iter().map(|form| (slot, form)).collect();
    compiled_with_each_wired(rule, inputs, &lifted, |graph| vec![(slot, wired(graph))])
}

/// A system of one rule `rule` declaring `inputs`, over a population, each input `wired` names
/// wired to what it adds to the graph - lifted, as a function of a form, where `lifted` names
/// it - compiled.
fn compiled_with_each_wired<'a>(
    rule: TestRule,
    inputs: &[&str],
    lifted: &[(&str, Form)],
    wired: impl FnOnce(&mut HirGraph) -> Vec<(&'a str, OutputPin<TypedAtConstruction>)>,
) -> Result<Executable> {
    let mut graph = HirGraph::new();
    let table = words();
    let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
    let mut rule = ParticleRuleInstance::new(
        ui_node_path(0, 1),
        Arc::new(test_rule(rule, inputs)),
        Dimension::Two,
    )
    .unwrap();
    for (slot, form) in lifted {
        rule.lift_into(&SlotId::new(*slot).unwrap(), form.clone())
            .unwrap();
    }
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![rule],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    system.population().unwrap().connect(population).unwrap();
    for (slot, producer) in wired(&mut graph) {
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new(slot).unwrap())
            .unwrap()
            .connect(producer)
            .unwrap();
    }
    crate::plug_unwired_value_inputs_with_constants(&mut graph, &mut system).unwrap();
    let particles = graph
        .add_node(system)
        .output_pin_named("particles")
        .unwrap();
    graph.set_output(particles);
    compile_blocking(Box::new(graph))
}

/// A ValueFunction of `form`, computing `encoding`, `wgsl`'s `main`.
fn function(
    graph: &mut HirGraph,
    wgsl: &str,
    encoding: Encoding,
    form: Form,
) -> OutputPin<TypedAtConstruction> {
    let function = HirValueFunction::new(
        wgsl,
        "main",
        ValueFunctionType {
            encoding: encoding.into(),
            form,
        },
        vec![],
        CodeEnvironment::none(),
    )
    .unwrap();
    graph.add_node(function)
}

/// The code of each shader module `executable` creates, by its stage.
fn shader_modules(executable: &Executable) -> Vec<(ShaderStage, String)> {
    (executable.functions())
        .flat_map(|(_, function)| function.code.operations.iter())
        .filter_map(|operation| match operation {
            Operation::ShaderModule(module) => Some((module.stage, module.code.clone())),
            _ => None,
        })
        .collect()
}

fn is_fragment((stage, _): &(ShaderStage, String)) -> bool {
    *stage == ShaderStage::Fragment
}

/// A shape wired into a rule's function input runs in any stage: composed into the kernel,
/// with no bake.
#[test]
fn a_disk_wired_into_a_rules_shape_is_composed_into_its_kernel() {
    let executable = compiled_with_wired(
        ATTRACTED_BY_A_SHAPE,
        &[SHAPE_INPUT],
        "shape",
        None,
        |graph| {
            function(
                graph,
                "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
                Encoding::SignedDistance,
                Form::FUNCTION_OF_A_POSITION_2D,
            )
        },
    )
    .unwrap();
    let modules = shader_modules(&executable);
    assert!(!modules.iter().any(is_fragment), "{modules:?}");
}

/// A function needing the fragment stage, of a 2D position, is baked, at the reference
/// frame, and read from its image.
#[test]
fn a_function_calling_a_derivative_wired_into_a_rule_is_baked() {
    const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}}"#;
    let executable =
        compiled_with_wired(COLOR_FROM_IMAGE, &[IMAGE_INPUT], "image", None, |graph| {
            function(
                graph,
                "fn main(position: vec2f) -> vec4f { return vec4f(dpdx(position.x)); }",
                Encoding::linear_color(AlphaEncoding::Premultiplied),
                Form::FUNCTION_OF_A_POSITION_2D,
            )
        })
        .unwrap();
    let modules = shader_modules(&executable);
    let baked = (modules.iter()).find(|module| is_fragment(module));
    assert!(
        baked.is_some_and(|(_, code)| code.contains("dpdx")),
        "{modules:?}"
    );
}

/// A rule reading its image around the particle, as far as its `reach` says - a Length or a
/// Number, `reach_type`.
fn reading_around(reach_type: &str) -> [String; 2] {
    [
        r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}, "bounds": {"dilate": "{reach}"}}"#.to_owned(),
        format!(r#"{{"id": "reach", "type": {{"value_type": "{reach_type}"}}, "default": 0.1}}"#),
    ]
}

const READING_AROUND: TestRule = TestRule {
    wgsl: r"
fn evolve(position: Vector) -> vec4<f32> { return image(position + Vector(reach(), 0.0)); }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "position"}], "returns": {"role": "color", "space": "linear_srgb", "alpha": "Straight"}}}]}"#,
};

/// A function needing the fragment stage, of a 2D position.
fn calling_a_derivative(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
    function(
        graph,
        "fn main(position: vec2f) -> vec4f { return vec4f(dpdx(position.x)); }",
        Encoding::linear_color(AlphaEncoding::Premultiplied),
        Form::FUNCTION_OF_A_POSITION_2D,
    )
}

/// A baked function input read as far as a Length says is baked that much wider: the Length
/// read as its number of scene units.
#[test]
fn a_bake_read_as_far_as_a_length_says_compiles() {
    let inputs = reading_around("Length");
    let inputs: Vec<_> = inputs.iter().map(String::as_str).collect();
    compiled_with_wired(READING_AROUND, &inputs, "image", None, calling_a_derivative).unwrap();
}

/// How far a baked function input is read is one number per frame: a function lifted into the
/// input its `dilate` names is the user's to fix.
#[test]
fn a_function_lifted_into_what_a_dilation_reads_is_the_users_error() {
    let inputs = reading_around("Number");
    let inputs: Vec<_> = inputs.iter().map(String::as_str).collect();
    let compiled = compiled_with_each_wired(
        READING_AROUND,
        &inputs,
        &[("reach", Form::FUNCTION_OF_A_POSITION_2D)],
        |graph| {
            let reach = function(
                graph,
                "fn main(position: vec2f) -> f32 { return position.x; }",
                Encoding::Number,
                Form::FUNCTION_OF_A_POSITION_2D,
            );
            vec![("image", calling_a_derivative(graph)), ("reach", reach)]
        },
    );
    assert_eq!(
        compiled.map_err(|error| error.kind()).err(),
        Some(ErrorKind::User)
    );
}

/// A function needing the fragment stage that nothing bakes - of a Number - is refused, naming
/// what needs it.
#[test]
fn a_function_calling_a_derivative_nothing_bakes_is_refused_with_its_reason() {
    let compiled = compiled_with_wired(
        PUSHED_ALONG_A_CURVE,
        &[CURVE_INPUT],
        "curve",
        None,
        |graph| {
            let parameters = Parameters::new(vec![Parameter {
                id: "t".into(),
                value_type: ValueType::Number,
            }])
            .unwrap();
            function(
                graph,
                "fn main(t: f32) -> f32 { return dpdx(t); }",
                Encoding::Number,
                Form::Function { parameters },
            )
        },
    );
    let error = compiled.expect_err("a derivative in a compute kernel");
    assert!(error.to_string().contains("dpdx"), "{error}");
}

/// A drawn shape composed into a kernel antialiases its edge over the footprint, which a
/// kernel declares too: it composes, with no bake.
#[test]
fn a_shape_drawn_into_a_particle_kernel_reads_the_systems_footprint() {
    const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}}"#;
    let executable =
        compiled_with_wired(COLOR_FROM_IMAGE, &[IMAGE_INPUT], "image", None, |graph| {
            function(
                graph,
                "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
                Encoding::SignedDistance,
                Form::FUNCTION_OF_A_POSITION_2D,
            )
        })
        .unwrap();
    let modules = shader_modules(&executable);
    assert!(!modules.iter().any(is_fragment), "{modules:?}");
}

/// A function of the position lifted into a value input is composed into the kernel, called
/// at each particle's position, with no bake.
#[test]
fn a_function_lifted_into_gravitys_strength_is_bound_to_the_position() {
    let executable = compiled_with_wired(
        GRAVITY,
        &[r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 1.0}"#],
        "strength",
        Some(Form::FUNCTION_OF_A_POSITION_2D),
        |graph| {
            function(
                graph,
                "fn main(position: vec2f) -> f32 { return position.x; }",
                Encoding::Number,
                Form::FUNCTION_OF_A_POSITION_2D,
            )
        },
    )
    .unwrap();
    let modules = shader_modules(&executable);
    assert!(!modules.iter().any(is_fragment), "{modules:?}");
}

/// A function lifted into an input of a rule reads the particle's position, so the rule runs
/// after the one setting it, whatever their ids.
#[test]
fn a_rule_reading_a_lifted_input_runs_after_the_rule_setting_the_position() {
    let mut lifting = instance(1, INIT_VELOCITY, "speed", None);
    (lifting.lift_into(
        &SlotId::new("speed").unwrap(),
        Form::FUNCTION_OF_A_POSITION_2D,
    ))
    .unwrap();
    let system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![lifting, instance(2, INIT_POSITION, "offset", None)],
            populations: vec![ParticlePopulation {
                id: ui_node_path(0, 3),
                table: words(),
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )
    .unwrap();
    assert_eq!(
        system.plan.births[0].init_order,
        [ui_node_path(0, 2), ui_node_path(0, 1)]
    );
}

/// Only a function of the particle's position is lifted into a value input.
#[test]
fn a_function_of_a_number_lifted_into_a_value_input_is_refused() {
    let mut rule = instance(1, GRAVITY, "strength", None);
    let parameters = Parameters::new(vec![Parameter {
        id: "t".into(),
        value_type: ValueType::Number,
    }])
    .unwrap();
    let lifted = rule.lift_into(
        &SlotId::new("strength").unwrap(),
        Form::Function { parameters },
    );
    assert!(lifted.is_err());
}

/// A function wired into a neighbour rule's radius, which the system's grid reads, once a
/// step, is the user's to fix: no particle's position is there to call it at.
#[test]
fn a_function_lifted_into_a_neighbor_rules_radius_is_the_users_error() {
    let mut rule = neighbor_rule(1);
    let lifted = rule.lift_into(
        &SlotId::new("radius").unwrap(),
        Form::FUNCTION_OF_A_POSITION_2D,
    );
    assert_eq!(lifted.map_err(|error| error.kind()), Err(ErrorKind::User));
}

/// A function wired into an input a spawner's `emit_count` reads, once a step for the
/// spawner, is the user's to fix.
#[test]
fn a_function_lifted_into_an_input_emit_count_reads_is_the_users_error() {
    let mut rule = instance(1, RANDOM_SPRAY, "speed", None);
    let lifted = rule.lift_into(
        &SlotId::new("speed").unwrap(),
        Form::FUNCTION_OF_A_POSITION_2D,
    );
    assert_eq!(lifted.map_err(|error| error.kind()), Err(ErrorKind::User));
}

use super::*;
use crate::particles::ParticleShape;
use crate::particles::shape::SHAPE_CONSTANT;
use crate::particles::system::binding_of;
use crate::particles::{
    DeclaredAttribute, ParticleFilter, ParticleRuleSource, PerDimension, Population, ReflectedRule,
    TableSpawner, neighbors_within_radius, plan_particle_system, reflect_rule,
};
use crate::particles::{Derived, touching_neighbors, ui_node_path};
use slots::{ColorSpace, DeclaredInput, declared_input_slots};
use std::collections::HashSet;
use std::num::NonZeroU32;

const GRAVITY: &str = r"
struct ForceOut { force: Vec }
fn force() -> ForceOut { var down = Vec(); down.y = -strength(); return ForceOut(down); }
";
const DRAG: &str = r"
struct ForceIn { velocity: Vec }
struct ForceOut { force: Vec }
fn force(p: ForceIn) -> ForceOut { return ForceOut(-amount() * p.velocity); }
";
const FADE: &str = r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(0.99); }
";
const INIT_VELOCITY: &str = r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { var sideways = Vec(); sideways.x = speed(); return InitOut(sideways); }
";
/// Halves the opacity and keeps the position in a box.
const BOX: &str = r"
struct ConstrainIn { opacity: f32, position: Vec }
struct ConstrainOut { opacity: f32, position: Vec }
fn constrain(p: ConstrainIn) -> ConstrainOut {
    return ConstrainOut(0.5 * p.opacity, clamp(p.position, Vec(-size()), Vec(size())));
}
";

/// Each attribute is seeded by a kernel of its own, binding its buffer and the population's
/// columns; only the Init rules reach it, and only they have parameters in it.
#[test]
fn a_seeding_kernel_stores_one_attribute_from_the_columns_and_the_init_rules() {
    let gravity = rule(GRAVITY, "strength");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![instance(1, &gravity), instance(2, &init_velocity)],
        populations: vec![Population {
            id: ui_node_path(0, 9),
            seeded: vec![AttributeKey::Role(ElementRole::Position)],
        }],
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let velocity = AttributeKey::Role(ElementRole::Velocity);
    let kernel = seed_kernel(&source, &plan, &velocity).unwrap();
    verify_valid(&kernel);
    assert_eq!(
        (kernel.attribute_bindings.iter())
            .map(|(key, _)| key)
            .collect::<Vec<_>>(),
        vec![&velocity]
    );
    assert_eq!(kernel.column_bindings.len(), 1);
    assert!(
        (kernel.bound_inputs.iter()).all(|parameter| parameter.rule == ui_node_path(0, 2)),
        "{:?}",
        kernel.bound_inputs
    );
    assert!(
        update_kernel(&source, &plan, UpdatePart::Whole)
            .unwrap()
            .bound_inputs
            .iter()
            .all(|parameter| parameter.rule == ui_node_path(0, 1))
    );
}

#[test]
fn the_update_kernel_composes_forces_integration_and_evolve() {
    let gravity = rule(GRAVITY, "strength");
    let drag = rule(DRAG, "amount");
    let fade = rule(FADE, "unused");
    let kernel = update_kernel_of(vec![
        instance(1, &gravity),
        instance(2, &drag),
        instance(3, &fade),
    ]);
    // Fade never reads its input.
    assert_eq!(kernel.bound_inputs.len(), 2);
    assert!(
        (kernel.attribute_bindings.iter())
            .any(|(key, _)| *key == AttributeKey::Role(ElementRole::Position))
    );
}

/// An attribute is composed once its last writer ran - the Set, then the Multiply, then the
/// Add - before the rules reading it are called.
#[test]
fn evolve_writes_that_multiply_and_add_compose_after_their_writers() {
    let fade = rule(FADE, "unused");
    let flicker = rule_with(
        r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(amount()); }
",
        "amount",
        |source| source.multiply = vec![SlotId::new("opacity").unwrap()],
    );
    let glow = rule_with(
        r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(amount()); }
",
        "amount",
        |source| source.add = vec![SlotId::new("opacity").unwrap()],
    );
    let size_by_opacity = rule(
        r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { scale: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(Vec(p.opacity * amount())); }
",
        "amount",
    );
    let kernel = update_kernel_of(vec![
        instance(1, &glow),
        instance(2, &flicker),
        instance(3, &fade),
        instance(4, &size_by_opacity),
    ]);
    let lines: Vec<&str> = kernel.wgsl.lines().collect();
    let writes = writes_of(&kernel, "opacity");
    let [set, multiply, add] = writes[..] else {
        panic!("{writes:?} in\n{}", kernel.wgsl);
    };
    assert!(set < multiply && multiply < add, "{}", kernel.wgsl);
    assert!(lines[multiply].contains(" * ") && lines[add].contains(" + "));
    // The reader is the fourth part composed.
    let reader_call = (lines.iter())
        .position(|line| line.contains("= p3_evolve("))
        .unwrap();
    assert!(add < reader_call, "{}", kernel.wgsl);
}

/// The particle Table's `size` is `base_size * scale` as the step left them: the kernel stores
/// their product, and a rule reading `size` - declared before the rule writing `scale` - is
/// called after `scale` is written.
#[test]
fn the_stored_size_is_the_product_of_its_parts_after_the_step() {
    let reader = rule(
        r"
struct EvolveIn { size: Vec }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.size.x * amount()); }
",
        "amount",
    );
    let shrink = rule(
        r"
struct EvolveIn { normalized_age: f32 }
struct EvolveOut { scale: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(Vec(amount() * p.normalized_age)); }
",
        "amount",
    );
    let kernel = update_kernel_of(vec![instance(1, &reader), instance(2, &shrink)]);
    let module = naga::front::wgsl::parse_str(&kernel.wgsl).unwrap();
    let entry = &module.entry_points[0].function;
    let size_binding = binding_of(&kernel, &AttributeKey::Derived(Derived::Size)).unwrap();
    let statements: Vec<&naga::Statement> = entry.body.iter().collect();
    // Where the local `scale` is last assigned, and where the rule reading `size` is called.
    let scale_written = (statements.iter())
        .rposition(|statement| match statement {
            naga::Statement::Store { pointer, .. } => local_named(entry, *pointer) == Some("scale"),
            _ => false,
        })
        .unwrap_or_else(|| panic!("`scale` is never written in\n{}", kernel.wgsl));
    let reader_called = (statements.iter())
        .position(|statement| match statement {
            naga::Statement::Call { function, .. } => {
                takes_member(&module, &module.functions[*function], "size")
            }
            _ => false,
        })
        .unwrap_or_else(|| panic!("the reader is never called in\n{}", kernel.wgsl));
    assert!(scale_written < reader_called, "{}", kernel.wgsl);
    let stored = (statements.iter()).find_map(|statement| match statement {
        naga::Statement::Store { pointer, value }
            if stored_global(&module, entry, *pointer) == Some(size_binding) =>
        {
            Some(&entry.expressions[*value])
        }
        _ => None,
    });
    assert!(
        matches!(
            stored,
            Some(naga::Expression::Binary {
                op: naga::BinaryOperator::Multiply,
                ..
            })
        ),
        "{}",
        kernel.wgsl
    );
}

/// `size` equal to `base_size` while `scale` folds is bound by no kernel; and only a kernel
/// composing a rule naming `PARTICLE_SHAPE_IS_BOX` declares it, so that the others stay as
/// they are whatever the shape.
#[test]
fn a_kernel_binds_and_declares_only_what_its_rules_need() {
    let grow = rule(
        r"
struct EvolveOut { base_size: Vec }
fn evolve() -> EvolveOut { return EvolveOut(Vec(amount())); }
",
        "amount",
    );
    let kernel = update_kernel_of(vec![instance(1, &grow)]);
    assert!(binding_of(&kernel, &AttributeKey::Derived(Derived::Size)).is_err());
    assert!(!kernel.wgsl.contains(SHAPE_CONSTANT), "{}", kernel.wgsl);
    let boxed = rule(
        r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(select(amount(), 1.0, PARTICLE_SHAPE_IS_BOX)); }
",
        "amount",
    );
    let kernel = update_kernel_of(vec![instance(1, &boxed)]);
    assert!(kernel.wgsl.contains(SHAPE_CONSTANT), "{}", kernel.wgsl);
}

/// The name of the local variable `pointer` points to, if it does.
fn local_named(function: &naga::Function, pointer: naga::Handle<naga::Expression>) -> Option<&str> {
    match function.expressions[pointer] {
        naga::Expression::LocalVariable(local) => function.local_variables[local].name.as_deref(),
        _ => None,
    }
}

/// The name of the global array an element of which `pointer` points to, if it does.
fn stored_global<'a>(
    module: &'a naga::Module,
    function: &naga::Function,
    pointer: naga::Handle<naga::Expression>,
) -> Option<&'a str> {
    let (naga::Expression::Access { base, .. } | naga::Expression::AccessIndex { base, .. }) =
        function.expressions[pointer]
    else {
        return None;
    };
    match function.expressions[base] {
        naga::Expression::GlobalVariable(global) => module.global_variables[global].name.as_deref(),
        _ => None,
    }
}

/// Whether `function`'s first argument is a struct with a member named `member`.
fn takes_member(module: &naga::Module, function: &naga::Function, member: &str) -> bool {
    (function.arguments.first()).is_some_and(|argument| match &module.types[argument.ty].inner {
        naga::TypeInner::Struct { members, .. } => {
            (members.iter()).any(|candidate| candidate.name.as_deref() == Some(member))
        }
        _ => false,
    })
}

/// The second constraint reads what the first wrote, each write assigned as it returns.
#[test]
fn two_constraints_compose_in_sequence() {
    let soft = rule(BOX, "size");
    let hard = rule_with(BOX, "size", |source| source.hard = true);
    let kernel = update_kernel_of(vec![instance(1, &hard), instance(2, &soft)]);
    assert_eq!(writes_of(&kernel, "position").len(), 2, "{}", kernel.wgsl);
}

/// A constraint's role whose `drive_<role>` toggle is off keeps the value it had.
#[test]
fn an_undriven_role_of_a_constraint_is_not_assigned() {
    let bounds = rule(BOX, "size");
    let mut constraint = instance(1, &bounds);
    constraint.undriven = HashSet::from([ElementRole::Opacity]);
    let kernel = update_kernel_of(vec![constraint]);
    assert!(writes_of(&kernel, "opacity").is_empty(), "{}", kernel.wgsl);
    assert_eq!(writes_of(&kernel, "position").len(), 1, "{}", kernel.wgsl);
}

/// A custom attribute named like a stage's result still has a local of its own.
#[test]
fn a_custom_attribute_named_like_a_stage_result_does_not_clash_with_it() {
    let phase = rule_with(
        r"
struct EvolveIn { evolve_out: f32 }
struct EvolveOut { evolve_out: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.evolve_out + amount()); }
",
        "amount",
        |source| {
            source.attributes = vec![DeclaredAttribute::custom(
                SlotId::new("evolve_out").unwrap(),
                false,
            )];
        },
    );
    update_kernel_of(vec![instance(1, &phase)]);
}

const SPRAY: &str = r"
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 3u; }
fn ended() -> bool { return speed() < 0.0; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed() * f32(p.element_id % 3u); return SpawnOut(up); }
";
const AGE: &str = r"
struct EvolveIn { age: f32 }
struct EvolveOut { age: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.age + dt()); }
";
const KILL_OLD: &str = r"
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > lifetime(); }
";

/// A pool's kernels validate: the emit kernel serving two spawners, each one's spawning
/// kernel running its `spawn` then the Init rules reaching it, the update over the alive list
/// ending with the kill rule, the gather of the output Table and the push of a grown pool's
/// slots.
#[test]
fn a_pools_kernels_validate() {
    let spray = rule(SPRAY, "speed");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let gravity = rule(GRAVITY, "strength");
    let age = rule(AGE, "unused");
    let kill = rule(KILL_OLD, "lifetime");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            instance(1, &spray),
            instance(2, &spray),
            instance(3, &gravity),
            instance(4, &age),
            instance(5, &kill),
        ],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    verify_valid(&emit_kernel(&source, &plan).unwrap());
    for index in 0..2 {
        let kernel = spawn_kernel(&source, &plan, index).unwrap();
        verify_valid(&kernel);
        // The spawner's and the Init rules' inputs alone.
        assert_eq!(kernel.bound_inputs.len(), 1);
    }
    let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&update);
    assert!(update.wgsl.contains("_kill("), "{}", update.wgsl);
    let rules = sorted(&source.rules);
    let gathered: Vec<(AttributeKey, slots::Encoding)> = (plan.attributes.iter())
        .map(|attribute| (attribute.key.clone(), attribute.encoding))
        .collect();
    verify_valid_wgsl(&gather_kernel(&gathered, &rules).unwrap().wgsl);
    verify_valid_wgsl(PUSH_SLOTS_WGSL);
    // An Init rule reaching every spawner is in each spawning kernel, the spawner's own
    // velocity turned off.
    let mut sprayed = instance(1, &spray);
    sprayed.undriven = HashSet::from([ElementRole::Velocity]);
    let source = SystemSource {
        rules: vec![sprayed, instance(2, &init_velocity)],
        ..source
    };
    let plan = plan_particle_system(&source).unwrap();
    let kernel = spawn_kernel(&source, &plan, 0).unwrap();
    verify_valid(&kernel);
    assert!(kernel.wgsl.contains("_init("), "{}", kernel.wgsl);
}

/// A pool's kernels validate with a Table spawner beside a spawner rule: the emit kernel
/// reading its Table's rows, its spawning kernel its columns - its role-less one copied into
/// its particles, the spawner rule's holding zero - the update appending the deaths, and the
/// gather the copied column with the roles.
#[test]
fn a_pools_kernels_validate_with_a_table_spawner() {
    // Ending in a digit, which no binding does.
    let weight = SlotId::new("weight2").unwrap();
    let number = slots::Encoding::Number(slots::FloatWidth::F32);
    let spray = rule(SPRAY, "speed");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..instance(1, &spray)
            },
            instance(2, &init_velocity),
        ],
        populations: Vec::new(),
        table_spawners: vec![TableSpawner {
            id: ui_node_path(0, 5),
            given: vec![
                AttributeKey::Role(ElementRole::Position),
                AttributeKey::Role(ElementRole::Color),
            ],
            copied_columns: vec![(weight.clone(), number)],
        }],
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let emit = emit_kernel(&source, &plan).unwrap();
    verify_valid(&emit);
    assert!(emit.wgsl.contains(&rows_binding(1)), "{}", emit.wgsl);
    let table = spawn_kernel(&source, &plan, 1).unwrap();
    verify_valid(&table);
    assert_eq!(table.column_bindings.len(), 3);
    assert!(!table.wgsl.contains("_spawn("), "{}", table.wgsl);
    let mut pass = table.unwired_pass("spawn").unwrap();
    for (_, binding) in table
        .attribute_bindings
        .iter()
        .chain(&table.column_bindings)
    {
        assert!(
            pass.input_pin(binding).is_ok(),
            "{binding}:\n{}",
            table.wgsl
        );
    }
    let column = AttributeKey::Column(weight);
    let rule_spawn = spawn_kernel(&source, &plan, 0).unwrap();
    verify_valid(&rule_spawn);
    assert!(
        rule_spawn
            .attribute_bindings
            .iter()
            .any(|(key, _)| *key == column),
        "{}",
        rule_spawn.wgsl
    );
    let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&update);
    assert!(update.wgsl.contains(DEATHS_COUNT), "{}", update.wgsl);
    let gathered: Vec<(AttributeKey, slots::Encoding)> = (plan.table_columns().into_iter())
        .map(|(_, attribute)| (attribute.key.clone(), attribute.encoding))
        .chain([(column, number)])
        .collect();
    let gather = gather_kernel(&gathered, &sorted(&source.rules)).unwrap();
    verify_valid_wgsl(&gather.wgsl);
    verify_valid_wgsl(&deaths_copy_wgsl(&stored_roles(&plan)).unwrap());
}

const JITTER: &str = r"
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(amount() * random_direction()); }
";
const INIT_RANDOM_VELOCITY: &str = r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(speed() * random_in_ball()); }
";
const RANDOM_SPRAY: &str = r"
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return u32(speed() * random()); }
fn spawn() -> SpawnOut { return SpawnOut(random_direction()); }
";

/// A kernel calling a rule drawing random numbers in a step takes the step index, which
/// seeds them anew each step - the emit kernel too, which runs for no particle; one whose
/// rules draw none takes none, nor does a seeding kernel, which runs outside any step.
#[test]
fn a_kernel_takes_the_step_index_when_it_draws_random_numbers_in_a_step() {
    let takes_step = |kernel: &Kernel| {
        verify_valid(kernel);
        (HirAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE)
            .unwrap()
            .input_pins()
            .iter())
        .any(|pin| pin.name() == STEP)
    };
    let jitter = rule(JITTER, "amount");
    let gravity = rule(GRAVITY, "strength");
    assert!(takes_step(&update_kernel_of(vec![instance(1, &jitter)])));
    assert!(!takes_step(&update_kernel_of(vec![instance(1, &gravity)])));

    let init_velocity = rule(INIT_RANDOM_VELOCITY, "speed");
    let velocity = AttributeKey::Role(ElementRole::Velocity);
    for dimension in [Dimension::Two, Dimension::Three] {
        let source = SystemSource {
            dimension,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, &init_velocity), instance(2, &jitter)],
            populations: vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![AttributeKey::Role(ElementRole::Position)],
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let seed = seed_kernel(&source, &plan, &velocity).unwrap();
        verify_valid(&seed);
        verify_valid(&update_kernel(&source, &plan, UpdatePart::Whole).unwrap());
        // A pass binds no 3D vector yet.
        if dimension == Dimension::Two {
            assert!(!takes_step(&seed));
        }
    }

    let spray = rule(RANDOM_SPRAY, "speed");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![instance(1, &spray)],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    assert!(takes_step(&emit_kernel(&source, &plan).unwrap()));
    assert!(takes_step(&spawn_kernel(&source, &plan, 0).unwrap()));
}

/// A kernel takes what the stages it calls need, not what the rest of their rules do: the
/// update of a rule drawing only in `init` takes no step index nor placement, and only the
/// inputs its own stages read; a spawning kernel, the spawner's `spawn` inputs and not those
/// only its `emit_count` reads.
#[test]
fn a_kernel_takes_only_what_the_stages_it_calls_need() {
    let names = |kernel: &Kernel| -> Vec<String> {
        verify_valid(kernel);
        (HirAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE)
            .unwrap()
            .input_pins()
            .iter())
        .map(|pin| pin.name().to_owned())
        .collect()
    };
    let declared: Vec<DeclaredInput> = serde_json::from_str(
        r#"[{"id": "speed", "type": {"value_type": "Number"}, "default": 1.0},
                {"id": "fade", "type": {"value_type": "Number"}, "default": 0.5}]"#,
    )
    .unwrap();
    let born_moving = reflect_rule(&ParticleRuleSource {
        wgsl: r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(speed() * random_direction()); }
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(fade()); }
"
        .to_owned(),
        inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
        attributes: Vec::new(),
        multiply: Vec::new(),
        add: Vec::new(),
        hard: false,
        min_rate: None,
        needs: Vec::new(),
        iterations: None,
    })
    .unwrap();
    let update = update_kernel_of(vec![instance(1, &born_moving)]);
    let taken = names(&update);
    assert!(!taken.iter().any(|name| name == STEP || name == PLACEMENT));
    assert_eq!(update.bound_inputs.len(), 1, "{:?}", update.bound_inputs);
    assert_eq!(update.bound_inputs[0].slot.as_str(), "fade");

    let spray = rule(RANDOM_SPRAY, "speed");
    let reads_speed_in_emit_only = rule(
        r"
fn emit_count() -> u32 { return u32(speed()); }
fn spawn() -> SpawnOut { return SpawnOut(Vec()); }
struct SpawnOut { velocity: Vec }
",
        "speed",
    );
    for spawner in [&spray, &reads_speed_in_emit_only] {
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, spawner)],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let spawn = spawn_kernel(&source, &plan, 0).unwrap();
        verify_valid(&spawn);
        assert!(spawn.bound_inputs.is_empty(), "{:?}", spawn.bound_inputs);
        let emit = emit_kernel(&source, &plan).unwrap();
        verify_valid(&emit);
        assert_eq!(emit.bound_inputs.len(), 1);
    }
}

/// A stage reading `normalized_age` is given its age over its lifetime, the age advanced by
/// the built-in aging; a pool's update kills a particle whose age reached its lifetime, with
/// its kill rules, through one death.
#[test]
fn the_built_in_aging_and_death_compose() {
    let over_life = rule(
        r"
struct EvolveIn { normalized_age: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(amount() * p.normalized_age); }
",
        "amount",
    );
    let fixed = update_kernel_of(vec![instance(1, &over_life)]);
    assert!(
        (fixed.attribute_bindings.iter())
            .any(|(key, _)| *key == AttributeKey::Role(ElementRole::Age)),
        "{}",
        fixed.wgsl
    );

    let spray = rule(SPRAY, "speed");
    let kill = rule(KILL_OLD, "lifetime");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            instance(1, &spray),
            instance(2, &over_life),
            instance(3, &kill),
        ],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&update);
    assert_eq!(
        update.wgsl.matches("(&dead_count)").count(),
        1,
        "{}",
        update.wgsl
    );
}

/// A neighbour rule drawing random numbers as it meets its neighbours.
const JOSTLE: &str = r"
struct InteractIn { position: Vec, opacity: f32 }
struct Jostle { push: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Jostle {
    return Jostle((p.position - other.position) * other.opacity + random_direction(), 1.0);
}
struct ForceIn { velocity: Vec }
struct ForceOut { force: Vec }
fn force(p: ForceIn, neighbors: Jostle) -> ForceOut { return ForceOut(neighbors.push - p.velocity); }
";

/// The update traversing the grid validates in both dimensions - the 27 cells around a
/// particle in 3D, which no system runs yet - reading its radius, and the grid's copy of the
/// neighbours' `position`, their `opacity` folded.
#[test]
fn the_update_traverses_the_grid_in_both_dimensions() {
    let jostle = rule_with(JOSTLE, "radius", |source| {
        source.needs = neighbors_within_radius();
    });
    for dimension in [Dimension::Two, Dimension::Three] {
        let source = SystemSource {
            dimension,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, &jostle)],
            populations: vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![AttributeKey::Role(ElementRole::Position)],
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&kernel);
        assert_eq!(kernel.bound_inputs.len(), 1, "{:?}", kernel.bound_inputs);
        let neighbor_reads: Vec<&AttributeKey> = (kernel.neighbor_bindings.iter())
            .map(|(key, _)| key)
            .collect();
        assert_eq!(neighbor_reads, [&AttributeKey::Role(ElementRole::Position)]);
    }
}

/// Collision: each particle pushed out of the neighbours it touches.
const COLLIDE: &str = r"
struct InteractIn { position: Vec, size: Vec }
struct Push { away: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Push {
    let offset = p.position - other.position;
    let overlap = 0.5 * (largest_side(p.size) + largest_side(other.size)) - length(offset);
    return Push(select(Vec(), 0.5 * overlap * normalize(offset), overlap > 0.0), 1.0);
}
struct ConstrainIn { position: Vec }
struct ConstrainOut { position: Vec }
fn constrain(p: ConstrainIn, neighbors: Push) -> ConstrainOut {
    return ConstrainOut(p.position + neighbors.away / max(neighbors.count, 1.0));
}
";

/// A system whose constraint reads its neighbours is cut after the integration, in both modes
/// and both dimensions: the prediction integrates and traverses no grid; each pass of the
/// constraints before the last copies the positions it moves for the next; the last evolves, and
/// a pool's kills.
#[test]
fn a_neighbor_constraint_cuts_the_update_into_valid_kernels() {
    let collide = rule_with(COLLIDE, "unused", |source| {
        source.needs = vec![touching_neighbors()];
        source.iterations = NonZeroU32::new(3);
    });
    let gravity = rule(GRAVITY, "strength");
    let spray = rule(SPRAY, "speed");
    let position = AttributeKey::Role(ElementRole::Position);
    for dimension in [Dimension::Two, Dimension::Three] {
        let system = |rules, populations| SystemSource {
            dimension,
            shape: ParticleShape::Box,
            rules,
            populations,
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let fixed = system(
            vec![instance(1, &gravity), instance(2, &collide)],
            vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![position.clone()],
            }],
        );
        let pool = system(
            vec![
                instance(1, &gravity),
                instance(2, &collide),
                instance(3, &spray),
            ],
            Vec::new(),
        );
        for source in [fixed, pool] {
            let plan = plan_particle_system(&source).unwrap();
            let kernels = update_kernels(&source, &plan).unwrap();
            let passes = kernels.passes();
            let parts: Vec<UpdatePart> = passes.iter().map(|(part, _)| *part).collect();
            assert_eq!(
                parts,
                [
                    UpdatePart::Prediction,
                    UpdatePart::IntermediateConstraints,
                    UpdatePart::IntermediateConstraints,
                    UpdatePart::LastConstraints
                ]
            );
            for (part, kernel) in &passes {
                verify_valid(kernel);
                let traverses = !kernel.neighbor_bindings.is_empty();
                assert_eq!(traverses, *part != UpdatePart::Prediction, "{part:?}");
                let copies: Vec<&AttributeKey> = (kernel.next_neighbor_bindings.iter())
                    .map(|(key, _)| key)
                    .collect();
                match part {
                    UpdatePart::IntermediateConstraints => assert_eq!(copies, [&position]),
                    _ => assert!(copies.is_empty(), "{part:?}"),
                }
            }
        }
    }
}

/// A rule reads and writes `color` in the encoding it declares: one in sRGB has what it sets
/// decoded into the linear storage, and what it multiplies by combined in sRGB - the stored
/// colour encoded first; one in the storage's encoding converts nothing.
#[test]
fn a_rule_reads_and_writes_a_colour_in_the_space_it_declares() {
    let tint = |space: ColorSpace, mode: Option<&str>| {
        rule_with(
            r"
struct EvolveIn { color: vec4<f32> }
struct EvolveOut { color: vec4<f32> }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.color * amount()); }
",
            "amount",
            |source| {
                source.attributes = vec![DeclaredAttribute {
                    space: Some(slots::DeclaredSpace::Color(space)),
                    alpha: Some(slots::AlphaEncoding::Straight),
                    ..DeclaredAttribute::custom(ElementRole::Color.slot_id(), false)
                }];
                if mode.is_some() {
                    source.multiply = vec![ElementRole::Color.slot_id()];
                }
            },
        )
    };
    let calls = |rule: &ReflectedRule| -> (bool, bool) {
        let kernel = update_kernel_of(vec![instance(1, rule)]);
        let (module, _) =
            crate::parse_wgsl::parse_validated_wgsl(&kernel.wgsl, "the kernel").unwrap();
        let has = |name: &str| {
            (module.functions.iter()).any(|(_, function)| function.name.as_deref() == Some(name))
        };
        (has("texel_decoded_from_srgb"), has("texel_encoded_to_srgb"))
    };
    assert_eq!(calls(&tint(ColorSpace::Srgb, None)), (true, true));
    assert_eq!(
        calls(&tint(ColorSpace::Srgb, Some("multiply"))),
        (true, true)
    );
    assert_eq!(calls(&tint(ColorSpace::LinearSrgb, None)), (false, false));
    let set_in_srgb = rule_with(
        r"
struct EvolveOut { color: vec4<f32> }
fn evolve() -> EvolveOut { return EvolveOut(vec4<f32>(amount())); }
",
        "amount",
        |source| {
            source.attributes = vec![DeclaredAttribute {
                space: Some(slots::DeclaredSpace::Color(ColorSpace::Srgb)),
                alpha: Some(slots::AlphaEncoding::Straight),
                ..DeclaredAttribute::custom(ElementRole::Color.slot_id(), false)
            }];
        },
    );
    // Set, never read: decoded into the storage alone.
    assert_eq!(calls(&set_in_srgb), (true, false));
}

/// A Multiply in sRGB multiplies the sRGB colour: the stored one encoded, multiplied, decoded
/// back - never the linear one by what the rule wrote.
#[test]
fn a_multiply_in_srgb_combines_in_srgb() {
    let stored = role_encoding(ElementRole::Color, Dimension::Two);
    let srgb = Encoding::Color {
        storage: slots::ColorStorage::float(slots::FloatWidth::F32, slots::ColorRange::Overshoot),
        space: ColorSpace::Srgb,
        alpha: slots::AlphaEncoding::Straight,
    };
    let combined = format!(
        "{} * written",
        converted_wgsl("color", &stored, &srgb).unwrap()
    );
    assert!(
        combined.starts_with("texel_encoded_to_srgb(color)"),
        "{combined}"
    );
    assert!(
        converted_wgsl(&combined, &srgb, &stored)
            .unwrap()
            .starts_with("texel_decoded_from_srgb(")
    );
    assert_eq!(converted_wgsl("color", &stored, &stored).unwrap(), "color");
}

/// The update kernel of a system of `rules` over a population seeding nothing, validated.
fn update_kernel_of(rules: Vec<RuleInstance>) -> Kernel {
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules,
        populations: vec![Population {
            id: ui_node_path(0, 99),
            seeded: Vec::new(),
        }],
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&kernel);
    kernel
}

/// The lines of `kernel` writing a stage's result to `attribute`'s local, as naga writes the
/// kernel back: `opacity = _e24.opacity;`, `opacity = (_e26 * _e21.opacity);`.
fn writes_of(kernel: &Kernel, attribute: &str) -> Vec<usize> {
    (kernel.wgsl.lines().enumerate())
        .filter(|(_, line)| {
            line.trim_start().starts_with(&format!("{attribute} = "))
                && line.contains(&format!(".{attribute}"))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Panics, showing the WGSL, unless naga parses and validates it.
fn verify_valid(kernel: &Kernel) {
    verify_valid_wgsl(&kernel.wgsl);
}

fn verify_valid_wgsl(wgsl: &str) {
    crate::parse_wgsl::parse_validated_wgsl(wgsl, "the kernel")
        .unwrap_or_else(|error| panic!("{error}\n{wgsl}"));
}

fn rule(wgsl: &str, input: &str) -> ReflectedRule {
    rule_with(wgsl, input, |_| {})
}

/// A filtered stage's writes count only for the particles passing its filter, tested where
/// the stage runs: a force filtered by source and condition, a kill by condition, and an Init
/// filtered by condition validate, each write behind its test.
#[test]
fn a_filtered_stage_s_writes_count_only_for_the_particles_passing_it() {
    let spray = rule(SPRAY, "speed");
    let gravity = rule(GRAVITY, "strength");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let kill = rule(KILL_OLD, "lifetime");
    let filtered = |counter, rule, sources: Vec<UiNodePath>, condition: &str| RuleInstance {
        filter: ParticleFilter {
            sources,
            condition: Some(condition.to_owned()),
        },
        ..instance(counter, rule)
    };
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..instance(1, &spray)
            },
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..instance(2, &spray)
            },
            filtered(3, &gravity, vec![ui_node_path(0, 2)], "position.y > 0.0"),
            filtered(4, &init_velocity, Vec::new(), "age < 1.0"),
            filtered(5, &kill, Vec::new(), "velocity.y < 0.0"),
        ],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let binds_its_source = |kernel: &Kernel| {
        (kernel.attribute_bindings.iter()).any(|(key, _)| *key == AttributeKey::Source)
    };
    let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&update);
    // The source the force tests.
    assert!(binds_its_source(&update), "{}", update.wgsl);
    for index in 0..2 {
        let spawn = spawn_kernel(&source, &plan, index).unwrap();
        verify_valid(&spawn);
        // Its source stored, for the force to test.
        assert!(binds_its_source(&spawn), "{}", spawn.wgsl);
    }
}

/// A particle's hidden source is its source's own, whatever the system's other sources: a
/// spawner added before it, shifting its place among the births, leaves what it writes, so
/// the living particles keep theirs across the recompile.
#[test]
fn a_particle_s_source_is_written_whatever_the_other_sources() {
    let spray = rule(SPRAY, "speed");
    let gravity = rule(GRAVITY, "strength");
    let written_source = |spawners: &[u64]| {
        let mut rules: Vec<RuleInstance> = (spawners.iter())
            .map(|counter| RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..instance(*counter, &spray)
            })
            .collect();
        rules.push(RuleInstance {
            filter: ParticleFilter {
                sources: vec![ui_node_path(0, 3)],
                condition: None,
            },
            ..instance(10, &gravity)
        });
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules,
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let index = (spawner_births(&plan).iter())
            .position(|birth| *birth.source.id() == ui_node_path(0, 3))
            .unwrap();
        spawn_kernel(&source, &plan, index).unwrap().wgsl
    };
    let hash = format!("{}u", source_hash(&ui_node_path(0, 3)));
    let alone = written_source(&[3]);
    let after_another = written_source(&[1, 3]);
    assert!(alone.contains(&hash), "{alone}");
    assert!(after_another.contains(&hash), "{after_another}");
}

/// A user's id ending in a digit - a custom attribute's, a column's, a rule input's - is
/// renamed by naga's writer in a binding or a uniform member: each is bound by the name the
/// kernel's WGSL gives it.
#[test]
fn bindings_of_ids_ending_in_a_digit_are_bound_by_their_written_names() {
    let declared: Vec<DeclaredInput> = serde_json::from_str(
            r#"[
                {"id": "scale2", "type": {"value_type": "Number"}, "default": 1.0},
                {"id": "texture2", "type": {"value_type": "Color", "parameters": [{"id": "position", "type": "Position2D"}], "with_alpha": true}, "space": "LinearSrgb", "alpha": "Straight"}
            ]"#,
        )
        .unwrap();
    let phased = reflect_rule(&ParticleRuleSource {
        wgsl: r"
struct EvolveIn { position: Vec, phase2: f32 }
struct EvolveOut { phase2: f32, color: vec4<f32> }
fn evolve(p: EvolveIn) -> EvolveOut {
    return EvolveOut(p.phase2 + scale2(), sample_texture2(p.position));
}
"
        .to_owned(),
        inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
        attributes: vec![
            DeclaredAttribute::custom(SlotId::new("phase2").unwrap(), false),
            crate::particles::declared_roles_of("color: ").remove(0),
        ],
        multiply: Vec::new(),
        add: Vec::new(),
        hard: false,
        min_rate: None,
        needs: Vec::new(),
        iterations: None,
    })
    .unwrap();
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![instance(1, &phased)],
        populations: Vec::new(),
        table_spawners: vec![TableSpawner {
            id: ui_node_path(0, 5),
            given: vec![AttributeKey::Role(ElementRole::Position)],
            copied_columns: vec![(
                SlotId::new("weight2").unwrap(),
                slots::Encoding::Number(slots::FloatWidth::F32),
            )],
        }],
        external_reads: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    assert_eq!(update.bound_inputs.len(), 2, "{}", update.wgsl);
    for kernel in [update, spawn_kernel(&source, &plan, 0).unwrap()] {
        verify_valid(&kernel);
        let mut pass = kernel.unwired_pass("kernel").unwrap();
        let names = (kernel.attribute_bindings.iter())
            .chain(&kernel.column_bindings)
            .map(|(_, name)| name)
            .chain(kernel.bound_inputs.iter().map(|input| &input.name));
        for name in names {
            assert!(pass.input_pin(name).is_ok(), "{name}:\n{}", kernel.wgsl);
        }
    }
}

/// The rule `wgsl` reading the Number input `input`, its source edited by `edit` first.
fn rule_with(wgsl: &str, input: &str, edit: impl FnOnce(&mut ParticleRuleSource)) -> ReflectedRule {
    let declared: Vec<DeclaredInput> = serde_json::from_str(&format!(
        r#"[{{"id": "{input}", "type": {{"value_type": "Number"}}, "default": 1.0}}]"#
    ))
    .unwrap();
    let mut source = ParticleRuleSource {
        wgsl: wgsl.to_owned(),
        inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
        attributes: crate::particles::declared_roles_of(wgsl),
        multiply: Vec::new(),
        add: Vec::new(),
        hard: false,
        min_rate: None,
        needs: Vec::new(),
        iterations: None,
    };
    edit(&mut source);
    reflect_rule(&source).unwrap()
}

fn instance(counter: u64, rule: &ReflectedRule) -> RuleInstance<'_> {
    RuleInstance {
        id: ui_node_path(0, counter),
        rule,
        undriven: HashSet::new(),
        filter: ParticleFilter::default(),
    }
}

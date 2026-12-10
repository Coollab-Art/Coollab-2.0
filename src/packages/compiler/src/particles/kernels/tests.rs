use super::*;
use crate::gpu_helpers::BakeReader;
use crate::particles::ParticleShape;
use crate::particles::step::binding_of;
use crate::particles::system_plan::source_hash;
use crate::particles::{Derived, ui_node_path};
use crate::particles::{
    ParticleFilter, ParticleRuleSource, PlacedRule, Population, RADIUS_INPUT, TableSpawner,
    TestRule, plan_particle_system, test_rule_source,
};
use slots::{ColorSpace, ColorSpaceId, Compose};
use std::collections::HashSet;
use std::num::NonZeroU32;

const GRAVITY: TestRule = TestRule {
    wgsl: r"
fn force() -> Vector { var down = Vector(); down.y = -strength(); return down; }
",
    declaration: r#"{"outputs": [{"role": "force"}]}"#,
};
const DRAG: TestRule = TestRule {
    wgsl: r"
fn force(velocity: Vector) -> Vector { return -amount() * velocity; }
",
    declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "velocity"}]}}]}"#,
};
const FADE: TestRule = TestRule {
    wgsl: r"
fn evolve(opacity: f32) -> f32 { return 0.99; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "opacity"}}}]}"#,
};
const INIT_VELOCITY: TestRule = TestRule {
    wgsl: r"
fn init() -> Vector { var sideways = Vector(); sideways.x = speed(); return sideways; }
",
    declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "velocity"}}}]}"#,
};
/// Halves the opacity and keeps the position in a box.
const BOX: TestRule = TestRule {
    wgsl: r"
struct ConstraintOut { opacity: f32, position: Vector }
fn constraint(opacity: f32, position: Vector) -> ConstraintOut {
    return ConstraintOut(0.5 * opacity, clamp(position, Vector(-size()), Vector(size())));
}
",
    declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "opacity"}, {"role": "position"}], "returns": {"members": [{"role": "opacity"}, {"role": "position"}]}}}]}"#,
};

/// Each attribute is seeded by a kernel of its own, binding its buffer and the population's
/// columns; only the Init rules reach it, and only they have parameters in it.
#[test]
fn a_seeding_kernel_stores_one_attribute_from_the_columns_and_the_init_rules() {
    let gravity = rule(GRAVITY, "strength");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![gravity.instance(1), init_velocity.instance(2)],
        populations: vec![Population {
            id: ui_node_path(0, 9),
            seeded: vec![AttributeKey::Role(ElementRole::Position)],
        }],
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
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
        (kernel.bound_inputs.iter()).all(|parameter| parameter.owner.rule == ui_node_path(0, 2)),
        "{:?}",
        kernel.bound_inputs
    );
    assert!(
        update_kernel(&source, &plan, UpdatePart::Whole)
            .unwrap()
            .bound_inputs
            .iter()
            .all(|parameter| parameter.owner.rule == ui_node_path(0, 1))
    );
}

#[test]
fn the_update_kernel_composes_forces_integration_and_evolve() {
    let gravity = rule(GRAVITY, "strength");
    let drag = rule(DRAG, "amount");
    let fade = rule(FADE, "unused");
    let kernel = update_kernel_of(vec![
        gravity.instance(1),
        drag.instance(2),
        fade.instance(3),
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
        TestRule {
            wgsl: r"
fn evolve(opacity: f32) -> f32 { return amount(); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "opacity"}}}]}"#,
        },
        "amount",
        |source| source.compose("opacity", Compose::Multiply),
    );
    let glow = rule_with(
        TestRule {
            wgsl: r"
fn evolve() -> f32 { return amount(); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#,
        },
        "amount",
        |source| source.compose("opacity", Compose::Add),
    );
    let size_by_opacity = rule(
        TestRule {
            wgsl: r"
fn evolve(opacity: f32) -> Vector { return Vector(opacity * amount()); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "scale"}}}]}"#,
        },
        "amount",
    );
    let kernel = update_kernel_of(vec![
        glow.instance(1),
        flicker.instance(2),
        fade.instance(3),
        size_by_opacity.instance(4),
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
        TestRule {
            wgsl: r"
fn evolve(size: Vector) -> f32 { return size.x * amount(); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "size"}], "returns": {"role": "opacity"}}}]}"#,
        },
        "amount",
    );
    let shrink = rule(
        TestRule {
            wgsl: r"
fn evolve(normalized_age: f32) -> Vector { return Vector(amount() * normalized_age); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "normalized_age"}], "returns": {"role": "scale"}}}]}"#,
        },
        "amount",
    );
    let kernel = update_kernel_of(vec![reader.instance(1), shrink.instance(2)]);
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
                takes_argument(&module.functions[*function], "size")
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

/// `size` equal to `base_size` while `scale` folds is bound by no kernel; and a stage taking the
/// particles' shape is passed it as a literal, which binds nothing.
#[test]
fn a_kernel_binds_and_declares_only_what_its_rules_need() {
    let grow = rule(
        TestRule {
            wgsl: r"
fn evolve() -> Vector { return Vector(amount()); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "base_size"}}}]}"#,
        },
        "amount",
    );
    let kernel = update_kernel_of(vec![grow.instance(1)]);
    assert!(binding_of(&kernel, &AttributeKey::Derived(Derived::Size)).is_err());
    let boxed = rule(
        TestRule {
            wgsl: r"
fn evolve(shape: u32) -> f32 { return select(amount(), 1.0, shape == 1u); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"id": "shape", "role": "particle_shape"}], "returns": {"role": "opacity"}}}]}"#,
        },
        "amount",
    );
    update_kernel_of(vec![boxed.instance(1)]);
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

/// Whether `function` takes an argument named `name`, after the prefix of the part it was composed
/// from.
fn takes_argument(function: &naga::Function, name: &str) -> bool {
    (function.arguments.iter()).any(|argument| {
        (argument.name.as_deref()).is_some_and(|written| written.ends_with(&format!("_{name}")))
    })
}

/// The second constraint reads what the first wrote, each write assigned as it returns.
#[test]
fn two_constraints_compose_in_sequence() {
    let soft = rule(BOX, "size");
    let hard = rule_with(BOX, "size", |source| {
        source.constraint_options_mut().hard = true
    });
    let kernel = update_kernel_of(vec![hard.instance(1), soft.instance(2)]);
    // Each also puts back the position the step starts from, before the integration.
    assert_eq!(writes_of(&kernel, "position").len(), 4, "{}", kernel.wgsl);
    // Its other writes only once, after it.
    assert_eq!(writes_of(&kernel, "opacity").len(), 2, "{}", kernel.wgsl);
}

/// A constraint moving the position gives the particle the velocity of that move, even with no
/// force to integrate.
#[test]
fn a_constraint_moving_the_position_stores_the_velocity_it_derives() {
    let kernel = update_kernel_of(vec![rule(BOX, "size").instance(1)]);
    let velocity = AttributeKey::Role(ElementRole::Velocity);
    assert!(
        (kernel.attribute_bindings.iter()).any(|(key, _)| *key == velocity),
        "{}",
        kernel.wgsl
    );
}

/// A constraint's role whose `drive_<role>` toggle is off keeps the value it had.
#[test]
fn an_undriven_role_of_a_constraint_is_not_assigned() {
    let bounds = rule(BOX, "size");
    let mut constraint = bounds.instance(1);
    constraint.undriven = HashSet::from([ElementRole::Opacity]);
    let kernel = update_kernel_of(vec![constraint]);
    assert!(writes_of(&kernel, "opacity").is_empty(), "{}", kernel.wgsl);
    // Once on the position the step starts from, once on the integrated one.
    assert_eq!(writes_of(&kernel, "position").len(), 2, "{}", kernel.wgsl);
}

/// A custom attribute named like a stage's result still has a local of its own.
#[test]
fn a_custom_attribute_named_like_a_stage_result_does_not_clash_with_it() {
    let phase = rule_with(
        TestRule {
            wgsl: r"
fn evolve(evolve_out: f32) -> f32 { return evolve_out + amount(); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"attribute": "evolve_out"}], "returns": {"attribute": "evolve_out"}}}]}"#,
        },
        "amount",
        |_| {},
    );
    update_kernel_of(vec![phase.instance(1)]);
}

const SPRAY: TestRule = TestRule {
    wgsl: r"
fn emit_count() -> u32 { return 3u; }
fn ended() -> bool { return speed() < 0.0; }
fn spawn(element_id: u32) -> Vector { var up = Vector(); up.y = speed() * f32(element_id % 3u); return up; }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "ended"}, {"role": "spawn", "type": {"parameters": [{"role": "element_id"}], "returns": {"role": "velocity"}}}]}"#,
};
const AGE: TestRule = TestRule {
    wgsl: r"
fn evolve(age: f32, dt: f32) -> f32 { return age + dt; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "age"}, {"id": "dt", "role": "frame_delta"}], "returns": {"role": "age"}}}]}"#,
};
const KILL_OLD: TestRule = TestRule {
    wgsl: r"
fn kill(age: f32) -> bool { return age > lifetime(); }
",
    declaration: r#"{"outputs": [{"role": "kill", "type": {"parameters": [{"role": "age"}]}}]}"#,
};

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
            spray.instance(1),
            spray.instance(2),
            gravity.instance(3),
            age.instance(4),
            kill.instance(5),
        ],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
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
    verify_valid_wgsl(&push_slots_wgsl());
    // An Init rule reaching every spawner is in each spawning kernel, the spawner's own
    // velocity turned off.
    let mut sprayed = spray.instance(1);
    sprayed.undriven = HashSet::from([ElementRole::Velocity]);
    let source = SystemSource {
        rules: vec![sprayed, init_velocity.instance(2)],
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
    let number = slots::Encoding::Number;
    let spray = rule(SPRAY, "speed");
    let init_velocity = rule(INIT_VELOCITY, "speed");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..spray.instance(1)
            },
            init_velocity.instance(2),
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
        functions: Vec::new(),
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

const JITTER: TestRule = TestRule {
    wgsl: r"
import test::random::random_direction;
fn force(rng: ptr<function, u32>) -> Vector { return amount() * random_direction(rng); }
",
    declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "rng"}]}}]}"#,
};
const INIT_RANDOM_VELOCITY: TestRule = TestRule {
    wgsl: r"
import test::random::random_in_ball;
fn init(rng: ptr<function, u32>) -> Vector { return speed() * random_in_ball(rng); }
",
    declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "velocity"}}}]}"#,
};
const RANDOM_SPRAY: TestRule = TestRule {
    wgsl: r"
import test::random::{random, random_direction};
fn emit_count(rng: ptr<function, u32>) -> u32 { return u32(speed() * random(rng)); }
fn spawn(rng: ptr<function, u32>) -> Vector { return random_direction(rng); }
",
    declaration: r#"{"outputs": [{"role": "emit_count", "type": {"parameters": [{"role": "rng"}]}}, {"role": "spawn", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "velocity"}}}]}"#,
};

/// A kernel calling a rule drawing random numbers in a step takes the step index, which
/// seeds them anew each step - the emit kernel too, which runs for no particle; one whose
/// rules draw none takes none, nor does a seeding kernel, which runs outside any step.
#[test]
fn a_kernel_takes_the_step_index_when_it_draws_random_numbers_in_a_step() {
    let takes_step = |kernel: &Kernel| {
        verify_valid(kernel);
        (HirAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE, &[])
            .unwrap()
            .input_pins()
            .iter())
        .any(|pin| pin.name() == STEP)
    };
    let jitter = rule(JITTER, "amount");
    let gravity = rule(GRAVITY, "strength");
    assert!(takes_step(&update_kernel_of(vec![jitter.instance(1)])));
    assert!(!takes_step(&update_kernel_of(vec![gravity.instance(1)])));

    let velocity = AttributeKey::Role(ElementRole::Velocity);
    for dimension in [Dimension::Two, Dimension::Three] {
        let init_velocity = rule_in(INIT_RANDOM_VELOCITY, "speed", dimension, |_| {});
        let jitter = rule_in(JITTER, "amount", dimension, |_| {});
        let source = SystemSource {
            dimension,
            shape: ParticleShape::Disk,
            rules: vec![init_velocity.instance(1), jitter.instance(2)],
            populations: vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![AttributeKey::Role(ElementRole::Position)],
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
            functions: Vec::new(),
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
        rules: vec![spray.instance(1)],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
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
        (HirAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE, &[])
            .unwrap()
            .input_pins()
            .iter())
        .map(|pin| pin.name().to_owned())
        .collect()
    };
    let born_moving = PlacedRule::new(
        test_rule_source(
            TestRule {
                wgsl: r"
        import test::random::random_direction;
        fn init(rng: ptr<function, u32>) -> Vector { return speed() * random_direction(rng); }
        fn evolve() -> f32 { return fade(); }
        ",
                declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "velocity"}}}, {"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#,
            },
            &[
                r#"{"id": "speed", "type": {"value_type": "Number"}, "default": 1.0}"#,
                r#"{"id": "fade", "type": {"value_type": "Number"}, "default": 0.5}"#,
            ],
        ),
        Dimension::Two,
    );
    let update = update_kernel_of(vec![born_moving.instance(1)]);
    let taken = names(&update);
    assert!(!taken.iter().any(|name| name == STEP || name == PLACEMENT));
    assert_eq!(update.bound_inputs.len(), 1, "{:?}", update.bound_inputs);
    assert_eq!(update.bound_inputs[0].owner.slot.as_str(), "fade");

    let spray = rule(RANDOM_SPRAY, "speed");
    let reads_speed_in_emit_only = rule(
        TestRule {
            wgsl: r"
fn emit_count() -> u32 { return u32(speed()); }
fn spawn() -> Vector { return Vector(); }
",
            declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"returns": {"role": "velocity"}}}]}"#,
        },
        "speed",
    );
    for spawner in [&spray, &reads_speed_in_emit_only] {
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![spawner.instance(1)],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
            functions: Vec::new(),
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
        TestRule {
            wgsl: r"
fn evolve(normalized_age: f32) -> f32 { return amount() * normalized_age; }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "normalized_age"}], "returns": {"role": "opacity"}}}]}"#,
        },
        "amount",
    );
    let fixed = update_kernel_of(vec![over_life.instance(1)]);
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
        rules: vec![spray.instance(1), over_life.instance(2), kill.instance(3)],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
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
const JOSTLE: TestRule = TestRule {
    wgsl: r"
import test::random::random_direction;
struct Jostle { push: Vector, count: f32 }
fn interact(rng: ptr<function, u32>, position: Vector, opacity: f32, other_position: Vector, other_opacity: f32) -> Jostle {
    return Jostle((position - other_position) * other_opacity + random_direction(rng), 1.0);
}
fn force(velocity: Vector, neighbors: Jostle) -> Vector { return neighbors.push - velocity; }
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "rng"}, {"role": "position"}, {"role": "opacity"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_opacity", "role": "opacity", "of": "other"}]}}, {"role": "force", "type": {"parameters": [{"role": "velocity"}, {"id": "neighbors", "role": "interact"}]}}]}"#,
};

/// The update traversing the grid validates in both dimensions - the 27 cells around a
/// particle in 3D, which no system runs yet - reading its radius, and the grid's copy of the
/// neighbours' `position`, their `opacity` folded.
#[test]
fn the_update_traverses_the_grid_in_both_dimensions() {
    for dimension in [Dimension::Two, Dimension::Three] {
        let jostle = {
            let mut source = test_rule_source(JOSTLE, &[RADIUS_INPUT]);
            source.read_neighbors_within_radius();
            PlacedRule::new(source, dimension)
        };
        let source = SystemSource {
            dimension,
            shape: ParticleShape::Disk,
            rules: vec![jostle.instance(1)],
            populations: vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![AttributeKey::Role(ElementRole::Position)],
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
            functions: Vec::new(),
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

/// A system whose constraint reads its neighbours is cut after the integration, in both modes
/// and both dimensions: the prediction integrates and traverses no grid; each pass of the
/// constraints before the last copies the positions it moves for the next; the last evolves, and
/// a pool's kills.
#[test]
fn a_neighbor_constraint_cuts_the_update_into_valid_kernels() {
    let position = AttributeKey::Role(ElementRole::Position);
    for dimension in [Dimension::Two, Dimension::Three] {
        let collide = rule_in(COLLIDE, "unused", dimension, |source| {
            source.read_touching_neighbors();
            source.constraint_options_mut().iterations = NonZeroU32::new(3);
        });
        let gravity = rule_in(GRAVITY, "strength", dimension, |_| {});
        let spray = rule_in(SPRAY, "speed", dimension, |_| {});
        // Pre-stabilized in the prediction, which reads no neighbour.
        let bounds = rule_in(BOX, "size", dimension, |source| {
            source.constraint_options_mut().hard = true
        });
        let system = |rules, populations| SystemSource {
            dimension,
            shape: ParticleShape::Square,
            rules,
            populations,
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
            functions: Vec::new(),
        };
        let fixed = system(
            vec![
                gravity.instance(1),
                collide.instance(2),
                bounds.instance(4),
            ],
            vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![position.clone()],
            }],
        );
        let pool = system(
            vec![
                gravity.instance(1),
                collide.instance(2),
                spray.instance(3),
                bounds.instance(4),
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
    let tint = |space: ColorSpaceId, compose: Compose| {
        let color = format!(
            r#"{{"role": "color", "space": "{}", "alpha": "Straight"}}"#,
            space.option_id()
        );
        let declaration = format!(
            r#"{{"outputs": [{{"role": "evolve", "type": {{"parameters": [{color}], "returns": {color}}}}}]}}"#
        );
        rule_with(
            TestRule {
                wgsl: "fn evolve(color: vec4<f32>) -> vec4<f32> { return color * amount(); }",
                declaration: &declaration,
            },
            "amount",
            |source| source.compose("color", compose),
        )
    };
    let calls = |rule: &PlacedRule| -> (bool, bool) {
        let kernel = update_kernel_of(vec![rule.instance(1)]);
        let (module, _) =
            crate::parse_wgsl::parse_validated_wgsl(&kernel.wgsl, "the kernel").unwrap();
        let has = |name: &str| {
            (module.functions.iter()).any(|(_, function)| function.name.as_deref() == Some(name))
        };
        (has("texel_decoded_from_srgb"), has("texel_encoded_to_srgb"))
    };
    assert_eq!(calls(&tint(ColorSpaceId::Srgb, Compose::Set)), (true, true));
    assert_eq!(
        calls(&tint(ColorSpaceId::Srgb, Compose::Multiply)),
        (true, true)
    );
    assert_eq!(
        calls(&tint(ColorSpaceId::LinearSrgb, Compose::Set)),
        (false, false)
    );
    let set_in_srgb = rule(
        TestRule {
            wgsl: r"
fn evolve() -> vec4<f32> { return vec4<f32>(amount()); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "color", "space": "srgb", "alpha": "Straight"}}}]}"#,
        },
        "amount",
    );
    // Set, never read: decoded into the storage alone.
    assert_eq!(calls(&set_in_srgb), (true, false));
}

/// A rule writing one colour imports `builtin::mix`, written for the encoding it writes it in.
#[test]
fn a_rule_writing_one_encoding_mixes_in_it() {
    let tint = rule(
        TestRule {
            wgsl: r"
import builtin::mix::mix_values;

fn evolve(color: vec4<f32>) -> vec4<f32> { return mix_values(color, vec4<f32>(1.0), amount()); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "color", "space": "oklab", "alpha": "Premultiplied"}], "returns": {"role": "color", "space": "oklab", "alpha": "Premultiplied"}}}]}"#,
        },
        "amount",
    );
    update_kernel_of(vec![tint.instance(1)]);
}

/// A Multiply in sRGB multiplies the sRGB colour: the stored one encoded, multiplied, decoded
/// back - never the linear one by what the rule wrote.
#[test]
fn a_multiply_in_srgb_combines_in_srgb() {
    let stored = ElementRole::Color.stored_encoding(Dimension::Two);
    let srgb = Encoding::Color {
        space: ColorSpace::Srgb {
            range: slots::ColorRange::Overshoot,
        },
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
/// Each call of an output taking a random state seeds one of its own, which a helper it passes it
/// to draws on from: one state per call, never one per helper.
#[test]
fn a_helper_drawing_through_the_rng_it_is_passed_continues_the_output_s_sequence() {
    let jitter = rule(
        TestRule {
            wgsl: r"
import test::random::{random, random_direction};
fn jitter(rng: ptr<function, u32>) -> f32 { return random(rng) * amount(); }
fn evolve(rng: ptr<function, u32>) -> f32 { return random(rng) + jitter(rng); }
fn force(rng: ptr<function, u32>) -> Vector { return random_direction(rng); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "opacity"}}}, {"role": "force", "type": {"parameters": [{"role": "rng"}]}}]}"#,
        },
        "amount",
    );
    let kernel = update_kernel_of(vec![jitter.instance(1)]);
    // Each state its call's: one seeded per output, the helper drawing from the one passed.
    assert_eq!(
        kernel.wgsl.matches("var rng0_").count(),
        2,
        "{}",
        kernel.wgsl
    );
    // The output's own state, its parameter: naga names it apart from the helper's.
    assert!(
        kernel.wgsl.contains("= p0_jitter(p0_rng_1_)"),
        "{}",
        kernel.wgsl
    );
}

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
        functions: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&kernel);
    kernel
}

/// The lines of `kernel` writing a stage's result to `attribute`'s local, as naga writes the
/// kernel back: `opacity = _e24.opacity;`, `opacity = (_e26 * _e21);`, where `_e24` and `_e21`
/// are what a rule's functions returned.
fn writes_of(kernel: &Kernel, attribute: &str) -> Vec<usize> {
    let returned: Vec<&str> = (kernel.wgsl.lines())
        .filter_map(|line| {
            let (bound, called) = line.trim_start().strip_prefix("let ")?.split_once(" = ")?;
            let called_a_part = called.starts_with('p')
                && called[1..].starts_with(|character: char| character.is_ascii_digit())
                && called.contains("_");
            called_a_part.then_some(bound)
        })
        .collect();
    let names_returned = |line: &str| {
        returned.iter().any(|bound| {
            line.split(|character: char| !(character.is_alphanumeric() || character == '_'))
                .any(|word| word == *bound)
        })
    };
    (kernel.wgsl.lines().enumerate())
        .filter(|(_, line)| {
            line.trim_start().starts_with(&format!("{attribute} = ")) && names_returned(line)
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

fn rule(rule: TestRule, input: &str) -> PlacedRule {
    rule_with(rule, input, |_| {})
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
    fn filtered<'a>(
        counter: u64,
        rule: &'a PlacedRule,
        sources: Vec<UiNodePath>,
        condition: &str,
    ) -> RuleInstance<'a> {
        RuleInstance {
            filter: ParticleFilter {
                sources,
                condition: Some(condition.to_owned()),
            },
            ..rule.instance(counter)
        }
    }
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..spray.instance(1)
            },
            RuleInstance {
                undriven: HashSet::from([ElementRole::Velocity]),
                ..spray.instance(2)
            },
            filtered(3, &gravity, vec![ui_node_path(0, 2)], "position.y > 0.0"),
            filtered(4, &init_velocity, Vec::new(), "age < 1.0"),
            filtered(5, &kill, Vec::new(), "velocity.y < 0.0"),
        ],
        populations: Vec::new(),
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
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
                ..spray.instance(*counter)
            })
            .collect();
        rules.push(RuleInstance {
            filter: ParticleFilter {
                sources: vec![ui_node_path(0, 3)],
                condition: None,
            },
            ..gravity.instance(10)
        });
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules,
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
            functions: Vec::new(),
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
    let phased = PlacedRule::new(
        test_rule_source(
            TestRule {
                wgsl: r"
        struct EvolveOut { phase2: f32, color: vec4<f32> }
        fn evolve(position: Vector, phase2: f32) -> EvolveOut {
        return EvolveOut(phase2 + scale2(), texture2(position));
        }
        ",
                declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "position"}, {"attribute": "phase2"}], "returns": {"members": [{"attribute": "phase2"}, {"role": "color", "space": "linear_srgb", "alpha": "Straight"}]}}}]}"#,
            },
            &[
                r#"{"id": "scale2", "type": {"value_type": "Number"}, "default": 1.0}"#,
                r#"{"id": "texture2", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}}"#,
            ],
        ),
        Dimension::Two,
    );
    let texture = constant_function_into(&phased.instance(1), "texture2");
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules: vec![phased.instance(1)],
        populations: Vec::new(),
        table_spawners: vec![TableSpawner {
            id: ui_node_path(0, 5),
            given: vec![AttributeKey::Role(ElementRole::Position)],
            copied_columns: vec![(SlotId::new("weight2").unwrap(), slots::Encoding::Number)],
        }],
        external_reads: Vec::new(),
        functions: vec![texture],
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

/// A constant function - transparent - wired into the function input `slot` of `rule`.
fn constant_function_into(rule: &RuleInstance, slot: &str) -> RuleFunction {
    use crate::gpu_helpers::{FunctionShader, ImageFilter};
    use crate::ir::{HirConstant, IrGraph};
    use crate::pin::InputPin;
    use slots::prelude::ColorValue;
    let input = (rule.reflected.inputs().iter())
        .find(|input| input.contract.id.as_str() == slot)
        .unwrap();
    let read = crate::particles::generated::called_type(
        input,
        crate::particles::generated::declared_form(input).unwrap(),
    )
    .unwrap();
    let mut graph = IrGraph::new();
    let mut pin = InputPin::new_typed(slot, read.pin_type());
    pin.connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)))
        .unwrap();
    RuleFunction {
        rule: rule.id.clone(),
        slot: input.contract.id.clone(),
        shader: FunctionShader::of(
            &mut graph,
            &pin,
            &read,
            ImageFilter::default(),
            &BakeReader::without_grid(),
        )
        .unwrap(),
        read,
        read_as: FunctionRead::Called,
    }
}

/// The rule `rule` reading the Number input `input`, its source edited by `edit` first.
fn rule_with(
    rule: TestRule,
    input: &str,
    edit: impl FnOnce(&mut ParticleRuleSource),
) -> PlacedRule {
    rule_in(rule, input, Dimension::Two, edit)
}

/// [`rule_with`], reflected in `dimension`.
fn rule_in(
    rule: TestRule,
    input: &str,
    dimension: Dimension,
    edit: impl FnOnce(&mut ParticleRuleSource),
) -> PlacedRule {
    let declared =
        format!(r#"{{"id": "{input}", "type": {{"value_type": "Number"}}, "default": 1.0}}"#);
    let mut source = test_rule_source(rule, &[&declared]);
    edit(&mut source);
    PlacedRule::new(source, dimension)
}

/// A stage's parameter playing `frame_delta` is passed the `dt` the system writes for each step it
/// runs - a substep's when it substeps, as the integration reads it - and one playing
/// `particle_shape` the system's shape, a literal.
#[test]
fn a_stage_is_passed_the_step_s_duration_and_the_system_s_shape() {
    let aging = rule(
        TestRule {
            wgsl: r"
fn evolve(age: f32, dt: f32, shape: u32) -> f32 { return age + dt * f32(shape) * amount(); }
",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "age"}, {"id": "dt", "role": "frame_delta"}, {"id": "shape", "role": "particle_shape"}], "returns": {"role": "age"}}}]}"#,
        },
        "amount",
    );
    let source = SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Square,
        rules: vec![aging.instance(1)],
        populations: vec![Population {
            id: ui_node_path(0, 99),
            seeded: Vec::new(),
        }],
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
    };
    let plan = plan_particle_system(&source).unwrap();
    let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
    verify_valid(&kernel);
    let module = naga::front::wgsl::parse_str(&kernel.wgsl).unwrap();
    let entry = &module.entry_points[0].function;
    let arguments = (entry.body.iter())
        .find_map(|statement| match statement {
            naga::Statement::Call {
                function,
                arguments,
                ..
            } if takes_argument(&module.functions[*function], "shape") => Some(arguments),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the stage is never called in\n{}", kernel.wgsl));
    let [_, dt, shape] = arguments.as_slice() else {
        panic!("{arguments:?}");
    };
    assert!(
        matches!(
            entry.expressions[*shape],
            naga::Expression::Literal(naga::Literal::U32(1))
        ),
        "{}",
        kernel.wgsl
    );
    // The uniform's `dt`, which the integration multiplies the velocity by too.
    let naga::Expression::Load { pointer } = entry.expressions[*dt] else {
        panic!("{}", kernel.wgsl);
    };
    let naga::Expression::AccessIndex { base, .. } = entry.expressions[pointer] else {
        panic!("{}", kernel.wgsl);
    };
    let naga::Expression::GlobalVariable(global) = entry.expressions[base] else {
        panic!("{}", kernel.wgsl);
    };
    assert_eq!(
        module.global_variables[global].space,
        naga::AddressSpace::Uniform
    );
}

use super::*;
use crate::particles::{
    Derived, ParticleFilter, ParticleRuleSource, PlacedRule, SizePart, TestRule, radius_inputs,
    test_rule_source, ui_node_path,
};
use slots::Compose;
use std::num::NonZeroU32;

const SPRAY: TestRule = TestRule {
    wgsl: r"
struct SpawnOut { position: Vector, velocity: Vector }
fn emit_count() -> u32 { return 10u; }
fn spawn() -> SpawnOut { return SpawnOut(Vector(), Vector(1.0)); }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"returns": {"members": [{"role": "position"}, {"role": "velocity"}]}}}]}"#,
};
const SPAWN_ON_CLICK: TestRule = TestRule {
    wgsl: r"
fn emit_count() -> u32 { return 1u; }
fn spawn() -> Vector { return Vector(0.5); }
",
    declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"returns": {"role": "position"}}}]}"#,
};
const INIT_POSITION: TestRule = TestRule {
    wgsl: r"
fn init() -> Vector { return Vector(0.25); }
",
    declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "position"}}}]}"#,
};
const GRAVITY: TestRule = TestRule {
    wgsl: r"
fn force() -> Vector { return Vector(-1.0); }
",
    declaration: r#"{"outputs": [{"role": "force"}]}"#,
};
const FADE: TestRule = TestRule {
    wgsl: r"
fn evolve(age: f32) -> f32 { return 1.0 - age; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "age"}], "returns": {"role": "opacity"}}}]}"#,
};
const KILL_OLD: TestRule = TestRule {
    wgsl: r"
fn kill(age: f32) -> bool { return age > 1.0; }
",
    declaration: r#"{"outputs": [{"role": "kill", "type": {"parameters": [{"role": "age"}]}}]}"#,
};

#[test]
fn a_population_makes_the_system_fixed_and_conflicts_with_spawners_kills_and_another() {
    let fade = rule(FADE);
    let fixed = system(vec![instance(1, &fade)], vec![population(9)]);
    assert_eq!(plan_particle_system(&fixed).unwrap().mode, Mode::Fixed);
    let spray = rule(SPRAY);
    let pool = system(vec![instance(1, &spray)], vec![]);
    assert_eq!(plan_particle_system(&pool).unwrap().mode, Mode::Pool);
    // Nothing would ever live in it.
    let lifeless = system(vec![instance(1, &fade)], vec![]);
    assert!(plan_particle_system(&lifeless).is_err());

    let kill = rule(KILL_OLD);
    for other in [&spray, &kill] {
        let with = system(vec![instance(1, other)], vec![population(9)]);
        assert_eq!(find_conflicts(&with.declared()).len(), 1);
        assert!(plan_particle_system(&with).is_err());
    }
    let two = system(vec![], vec![population(8), population(9)]);
    assert!(matches!(
        find_conflicts(&two.declared()).as_slice(),
        [Conflict::TwoPopulations(_)]
    ));
}

/// A Table spawner is a spawner: alone, it makes a pool; beside a population, it conflicts with
/// it, which keeps row k of its Table as particle k.
#[test]
fn a_table_spawner_makes_a_pool_and_conflicts_with_a_population() {
    let fade = rule(FADE);
    let pool = SystemSource {
        table_spawners: vec![table_spawner(5, Vec::new())],
        ..system(vec![instance(1, &fade)], vec![])
    };
    let plan = plan_particle_system(&pool).unwrap();
    assert_eq!(plan.mode, Mode::Pool);
    assert!(
        (plan.births.iter()).any(|birth| birth.source == SpawnSource::TableSpawner(id(5))),
        "{:?}",
        plan.births
    );
    let beside = SystemSource {
        table_spawners: vec![table_spawner(5, Vec::new())],
        ..system(vec![], vec![population(9)])
    };
    assert!(matches!(
        find_conflicts(&beside.declared()).as_slice(),
        [Conflict::WithPopulation { ui_node, .. }] if *ui_node == id(5)
    ));
}

/// A Table spawner's column is the starting value of its role: an Init rule setting it writes
/// over it, with no conflict.
#[test]
fn an_init_rule_writes_over_a_table_spawner_s_column() {
    let init = rule(INIT_POSITION);
    let source = SystemSource {
        table_spawners: vec![table_spawner(5, Vec::new())],
        ..system(vec![instance(1, &init)], vec![])
    };
    assert!(find_conflicts(&source.declared()).is_empty());
    let plan = plan_particle_system(&source).unwrap();
    let birth = (plan.births.iter())
        .find(|birth| birth.source == SpawnSource::TableSpawner(id(5)))
        .unwrap();
    let position = &birth.compositions[&AttributeKey::Role(ElementRole::Position)];
    assert_eq!(
        position.set,
        Some(Writer::Rule(id(1), SimulationRole::Init))
    );
}

/// Each role-less column a Table spawner copies is an attribute its particles copy at birth,
/// never written after; two spawners copying a column of one name share its attribute.
#[test]
fn each_copied_column_is_an_attribute_written_at_birth() {
    let number = Encoding::Number;
    let vector = Encoding::Vector2;
    let source = SystemSource {
        table_spawners: vec![
            table_spawner(5, vec![(slot("weight"), number), (slot("heading"), vector)]),
            table_spawner(6, vec![(slot("weight"), number)]),
        ],
        ..system(vec![], vec![])
    };
    let plan = plan_particle_system(&source).unwrap();
    assert_eq!(
        plan.copied_columns(),
        [(slot("heading"), vector), (slot("weight"), number)]
    );
    let storages: Vec<Storage> = (plan.attributes.iter())
        .filter(|attribute| matches!(attribute.key, AttributeKey::Column(_)))
        .map(|attribute| attribute.storage)
        .collect();
    assert_eq!(storages, [Storage::ReadOnly, Storage::ReadOnly]);
}

#[test]
fn spawners_setting_one_attribute_for_their_own_births_do_not_conflict() {
    let (spray, click) = (rule(SPRAY), rule(SPAWN_ON_CLICK));
    let both = system(vec![instance(1, &spray), instance(2, &click)], vec![]);
    assert!(find_conflicts(&both.declared()).is_empty());
}

#[test]
fn an_init_reaching_spawners_conflicts_with_each_it_reaches() {
    let (spray, click, init) = (rule(SPRAY), rule(SPAWN_ON_CLICK), rule(INIT_POSITION));
    let everywhere = system(
        vec![instance(1, &spray), instance(2, &click), instance(3, &init)],
        vec![],
    );
    assert_eq!(find_conflicts(&everywhere.declared()).len(), 2);

    let mut only_spray = instance(3, &init);
    only_spray.filter.sources = vec![id(1)];
    let one = system(
        vec![instance(1, &spray), instance(2, &click), only_spray],
        vec![],
    );
    assert!(matches!(
        find_conflicts(&one.declared()).as_slice(),
        [Conflict::TwoSets { at: ConflictAt::Birth(SpawnSource::SpawnerRule(spawner)), .. }] if *spawner == id(1)
    ));
}

/// A source filter on a force tests each particle's source, stored at birth in a pool - and only
/// then: an unfiltered system, or a source filter on an Init rule, which picks the births it
/// joins, stores none. A fixed population's one source is folded.
#[test]
fn a_source_filter_off_init_stores_each_particle_s_source() {
    let (spray, click, gravity) = (rule(SPRAY), rule(SPAWN_ON_CLICK), rule(GRAVITY));
    let init = rule(TestRule {
        wgsl: r"
fn init() -> f32 { return 0.5; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "opacity"}}}]}"#,
    });
    let spawner_storage = |rules: Vec<RuleInstance>, populations| {
        let plan = plan_particle_system(&system(rules, populations)).unwrap();
        (plan.attributes.iter())
            .find(|attribute| attribute.key == AttributeKey::Source)
            .map(|attribute| attribute.storage)
    };
    let filtered = |counter, rule| RuleInstance {
        filter: ParticleFilter {
            sources: vec![id(1)],
            condition: None,
        },
        ..instance(counter, rule)
    };
    let spawners = || vec![instance(1, &spray), instance(2, &click)];
    assert_eq!(spawner_storage(spawners(), vec![]), None);
    let mut init_filtered = spawners();
    init_filtered.push(filtered(3, &init));
    assert_eq!(spawner_storage(init_filtered, vec![]), None);
    let mut force_filtered = spawners();
    force_filtered.push(filtered(3, &gravity));
    assert_eq!(
        spawner_storage(force_filtered, vec![]),
        Some(Storage::ReadOnly)
    );
    assert_eq!(
        spawner_storage(vec![filtered(3, &gravity)], vec![population(9)]),
        Some(Storage::Folded)
    );
}

/// What a filter's condition reads is kept, though no rule reads it otherwise.
#[test]
fn a_condition_reading_an_attribute_stores_it() {
    let gravity = rule(GRAVITY);
    let lifetime_stored = |condition: Option<&str>| {
        let rules = vec![RuleInstance {
            filter: ParticleFilter {
                sources: Vec::new(),
                condition: condition.map(str::to_owned),
            },
            ..instance(1, &gravity)
        }];
        let plan = plan_particle_system(&system(rules, vec![population(9)])).unwrap();
        (plan.attributes.iter())
            .any(|attribute| attribute.key == AttributeKey::Role(ElementRole::Lifetime))
    };
    assert!(!lifetime_stored(None));
    assert!(lifetime_stored(Some("lifetime > 2.0")));
}

#[test]
fn two_evolve_sets_conflict_and_two_multiplies_do_not() {
    let fade = rule(FADE);
    let two_sets = system(vec![instance(1, &fade), instance(2, &fade)], vec![]);
    assert_eq!(find_conflicts(&two_sets.declared()).len(), 1);

    let multiplied = rule_with(FADE, |source| source.compose("opacity", Compose::Multiply));
    let two_multiplies = system(
        vec![instance(1, &multiplied), instance(2, &multiplied)],
        vec![],
    );
    assert!(find_conflicts(&two_multiplies.declared()).is_empty());
}

#[test]
fn writes_compose_as_set_then_multiply_then_add() {
    let set = rule(FADE);
    let multiply = rule_with(FADE, |source| source.compose("opacity", Compose::Multiply));
    let add = rule_with(FADE, |source| source.compose("opacity", Compose::Add));
    let plan = plan_particle_system(&system(
        vec![instance(3, &add), instance(2, &multiply), instance(1, &set)],
        vec![unseeded()],
    ))
    .unwrap();
    assert_eq!(
        plan.evolve_compositions[&AttributeKey::Role(ElementRole::Opacity)],
        Composition {
            set: Some(Writer::Rule(id(1), SimulationRole::Evolve)),
            multiply: vec![id(2)],
            add: vec![id(3)],
        }
    );
}

#[test]
fn attributes_are_folded_read_only_or_read_write_by_who_writes_them() {
    let (spray, fade) = (rule(SPRAY), rule(FADE));
    let plan = plan_particle_system(&system(
        vec![instance(1, &spray), instance(2, &fade)],
        vec![],
    ))
    .unwrap();
    let storage = |role: ElementRole| {
        (plan.attributes.iter())
            .find(|attribute| attribute.key == AttributeKey::Role(role))
            .map(|attribute| attribute.storage)
    };
    // Read by the built-in death, written by no one.
    assert_eq!(storage(ElementRole::Lifetime), Some(Storage::Folded));
    // Advanced by the built-in aging.
    assert_eq!(storage(ElementRole::Age), Some(Storage::ReadWrite));
    assert_eq!(storage(ElementRole::Id), Some(Storage::ReadOnly));
    assert_eq!(storage(ElementRole::Opacity), Some(Storage::ReadWrite));
    // Spray writes `velocity`, so the integration runs and moves `position`.
    assert!(plan.integrate);
    assert_eq!(storage(ElementRole::Position), Some(Storage::ReadWrite));
    assert_eq!(storage(ElementRole::Velocity), Some(Storage::ReadOnly));
    assert_eq!(storage(ElementRole::Color), None);
}

const SIZE_OVER_LIFE: TestRule = TestRule {
    wgsl: r"
fn evolve(normalized_age: f32) -> Vector { return Vector(1.0 - normalized_age); }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "normalized_age"}], "returns": {"role": "scale"}}}]}"#,
};

const READS_SIZE: TestRule = TestRule {
    wgsl: r"
fn evolve(size: Vector) -> f32 { return size.x; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "size"}], "returns": {"role": "opacity"}}}]}"#,
};

/// Reading `size` stores its two parts, which it is computed from, and a system storing one of
/// them stores `size`, its particle Table's column; one neither reading nor writing them stores
/// none of the three.
#[test]
fn size_is_stored_with_its_parts() {
    let storage_in = |plan: &ParticleSystemPlan, key: AttributeKey| {
        (plan.attributes.iter())
            .find(|attribute| attribute.key == key)
            .map(|attribute| attribute.storage)
    };
    let size = AttributeKey::Derived(Derived::Size);
    let (base_size, scale) = (
        AttributeKey::SizePart(SizePart::BaseSize),
        AttributeKey::SizePart(SizePart::Scale),
    );
    let reads_size = rule(READS_SIZE);
    let reading =
        plan_particle_system(&system(vec![instance(1, &reads_size)], vec![unseeded()])).unwrap();
    assert_eq!(
        storage_in(&reading, base_size.clone()),
        Some(Storage::Folded)
    );
    assert_eq!(storage_in(&reading, scale.clone()), Some(Storage::Folded));
    let shrink = rule(SIZE_OVER_LIFE);
    let shrinking =
        plan_particle_system(&system(vec![instance(1, &shrink)], vec![unseeded()])).unwrap();
    assert_eq!(
        storage_in(&shrinking, scale.clone()),
        Some(Storage::ReadWrite)
    );
    assert_eq!(
        storage_in(&shrinking, size.clone()),
        Some(Storage::ReadWrite)
    );
    let fade = rule(FADE);
    let fading = plan_particle_system(&system(vec![instance(1, &fade)], vec![unseeded()])).unwrap();
    for key in [size, base_size, scale] {
        assert_eq!(storage_in(&fading, key), None);
    }
}

/// While `scale` folds at its default of 1, `size` is `base_size`: the particle Table's `size`
/// column is `base_size`'s buffer, `size` never stored apart.
#[test]
fn size_is_the_base_size_while_scale_folds() {
    let mut population = unseeded();
    population
        .seeded
        .push(AttributeKey::given_by_column(ElementRole::Size));
    let fade = rule(FADE);
    let plan = plan_particle_system(&system(vec![instance(1, &fade)], vec![population])).unwrap();
    assert!(
        plan.stored(&AttributeKey::Derived(Derived::Size)).is_none(),
        "{plan:?}"
    );
    assert_eq!(
        plan.table_column(ElementRole::Size)
            .map(|attribute| &attribute.key),
        Some(&AttributeKey::SizePart(SizePart::BaseSize))
    );
}

/// A Table's `size` column is the size its particles are born with, their `base_size`, which a
/// rule's Set writes over: their `size` is computed.
#[test]
fn a_size_column_gives_the_base_size() {
    const INIT_SIZE: TestRule = TestRule {
        wgsl: r"
fn init() -> Vector { return Vector(0.1); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "base_size"}}}]}"#,
    };
    let init = rule(INIT_SIZE);
    let mut spawner = table_spawner(5, Vec::new());
    spawner
        .given
        .push(AttributeKey::given_by_column(ElementRole::Size));
    let source = SystemSource {
        table_spawners: vec![spawner],
        ..system(vec![], vec![])
    };
    let plan = plan_particle_system(&source).unwrap();
    let birth = &plan.births[0];
    assert_eq!(
        birth.compositions[&AttributeKey::SizePart(SizePart::BaseSize)].set,
        Some(Writer::Column(id(5)))
    );
    assert!(
        !(birth.compositions).contains_key(&AttributeKey::Derived(Derived::Size)),
        "{birth:?}"
    );
    let source = SystemSource {
        rules: vec![instance(1, &init)],
        ..source
    };
    let plan = plan_particle_system(&source).unwrap();
    assert_eq!(
        plan.births[0].compositions[&AttributeKey::SizePart(SizePart::BaseSize)].set,
        Some(Writer::Rule(id(1), SimulationRole::Init))
    );
}

/// A rule's writes of `base_size` and `scale` are driven by its `drive_size` toggle.
#[test]
fn the_size_toggle_drives_its_parts() {
    let shrink = rule(SIZE_OVER_LIFE);
    let mut undriven = instance(1, &shrink);
    undriven.undriven = HashSet::from([ElementRole::Size]);
    let plan = plan_particle_system(&system(vec![undriven], vec![unseeded()])).unwrap();
    assert!(plan.evolve_compositions.is_empty(), "{plan:?}");
}

/// A rule reading `size`, through its stage's input or its filter, runs after the rules writing
/// one of its parts in that stage, though its instance id is the smaller: it reads the `size` of
/// this step, never the last one's.
#[test]
fn a_reader_of_size_runs_after_the_writers_of_its_parts() {
    let (reads_size, shrink, fade) = (rule(READS_SIZE), rule(SIZE_OVER_LIFE), rule(FADE));
    let evolve_order = |reader: RuleInstance| {
        let plan = plan_particle_system(&system(
            vec![reader, instance(2, &shrink)],
            vec![unseeded()],
        ))
        .unwrap();
        plan.evolve_order
    };
    assert_eq!(evolve_order(instance(1, &reads_size)), vec![id(2), id(1)]);
    let filtered = RuleInstance {
        filter: ParticleFilter {
            sources: Vec::new(),
            condition: Some("size.x > 0.01".to_owned()),
        },
        ..instance(1, &fade)
    };
    assert_eq!(evolve_order(filtered), vec![id(2), id(1)]);
}

#[test]
fn integration_runs_only_with_a_force_or_velocity_writer() {
    let (fade, gravity) = (rule(FADE), rule(GRAVITY));
    let still = plan_particle_system(&system(vec![instance(1, &fade)], vec![unseeded()])).unwrap();
    assert!(!still.integrate);
    let falling =
        plan_particle_system(&system(vec![instance(1, &gravity)], vec![unseeded()])).unwrap();
    assert!(falling.integrate);
    assert_eq!(falling.forces, vec![id(1)]);
}

/// A constraint moving the position gives the particle the velocity of that move, so the system
/// stores and integrates it with no force.
#[test]
fn a_constraint_moving_the_position_derives_the_velocity() {
    const CONSTRAIN: TestRule = TestRule {
        wgsl: r"
fn constraint(position: Vector) -> Vector { return position; }
",
        declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "position"}], "returns": {"role": "position"}}}]}"#,
    };
    let constrain = rule(CONSTRAIN);
    let plan =
        plan_particle_system(&system(vec![instance(1, &constrain)], vec![unseeded()])).unwrap();
    assert!(plan.derive_velocity);
    assert!(plan.integrate);
    let velocity = (plan.attributes.iter())
        .find(|attribute| attribute.key == AttributeKey::Role(ElementRole::Velocity))
        .map(|attribute| attribute.storage);
    assert_eq!(velocity, Some(Storage::ReadWrite));
    let fade = rule(FADE);
    let still = plan_particle_system(&system(vec![instance(1, &fade)], vec![unseeded()])).unwrap();
    assert!(!still.derive_velocity);
}

#[test]
fn an_undriven_role_is_no_write() {
    let spray = rule(SPRAY);
    let mut undriven = instance(1, &spray);
    undriven.undriven = HashSet::from([ElementRole::Velocity]);
    let plan = plan_particle_system(&system(vec![undriven], vec![])).unwrap();
    assert!(!plan.integrate);
}

#[test]
fn custom_attributes_are_per_instance_and_pruned_when_private_and_unread() {
    const WANDER: TestRule = TestRule {
        wgsl: r"
fn init() -> f32 { return 0.0; }
fn force(phase: f32) -> Vector { return Vector(cos(phase)); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"attribute": "phase"}}}, {"role": "force", "type": {"parameters": [{"attribute": "phase"}]}}]}"#,
    };
    let wander = rule(WANDER);
    let plan = plan_particle_system(&system(
        vec![instance(1, &wander), instance(2, &wander)],
        vec![unseeded()],
    ))
    .unwrap();
    let customs = (plan.attributes.iter())
        .filter(|attribute| matches!(attribute.key, AttributeKey::Custom(..)))
        .count();
    assert_eq!(customs, 2);

    const STAMP: TestRule = TestRule {
        wgsl: r"
fn init() -> f32 { return 1.0; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"attribute": "stamp"}}}]}"#,
    };
    let stamp = rule(STAMP);
    let plan = plan_particle_system(&system(vec![instance(1, &stamp)], vec![unseeded()])).unwrap();
    assert!(
        !(plan.attributes.iter())
            .any(|attribute| matches!(attribute.key, AttributeKey::Custom(..)))
    );
    let public = rule_with(STAMP, |source| source.attributes[0].public = true);
    let plan = plan_particle_system(&system(vec![instance(1, &public)], vec![unseeded()])).unwrap();
    assert!(
        (plan.attributes.iter()).any(|attribute| matches!(attribute.key, AttributeKey::Custom(..)))
    );
}

#[test]
fn a_reader_runs_after_the_writers_of_what_it_reads() {
    const SET_AGE: TestRule = TestRule {
        wgsl: r"
fn evolve() -> f32 { return 0.5; }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "age"}}}]}"#,
    };
    let (set_age, fade) = (rule(SET_AGE), rule(FADE));
    // The reader has the smaller id: only the reads and writes put it second.
    let plan = plan_particle_system(&system(
        vec![instance(1, &fade), instance(2, &set_age)],
        vec![unseeded()],
    ))
    .unwrap();
    assert_eq!(plan.evolve_order, vec![id(2), id(1)]);
}

#[test]
fn a_cycle_is_refused() {
    const A: TestRule = TestRule {
        wgsl: r"
fn evolve(age: f32) -> f32 { return age; }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "age"}], "returns": {"role": "opacity"}}}]}"#,
    };
    const B: TestRule = TestRule {
        wgsl: r"
fn evolve(opacity: f32) -> f32 { return opacity; }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "age"}}}]}"#,
    };
    let (a, b) = (rule(A), rule(B));
    assert!(
        plan_particle_system(&system(
            vec![instance(1, &a), instance(2, &b)],
            vec![unseeded()]
        ))
        .is_err()
    );
}

#[test]
fn soft_constraints_run_before_hard_ones() {
    const CONSTRAIN: TestRule = TestRule {
        wgsl: r"
fn constraint(position: Vector) -> Vector { return position; }
",
        declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "position"}], "returns": {"role": "position"}}}]}"#,
    };
    let soft = rule(CONSTRAIN);
    let hard = rule_with(CONSTRAIN, |source| {
        source.constraint_options_mut().hard = true
    });
    let plan = plan_particle_system(&system(
        vec![instance(1, &hard), instance(2, &soft)],
        vec![unseeded()],
    ))
    .unwrap();
    assert_eq!(plan.constraints, vec![id(2), id(1)]);
}

/// Particles pushed apart, then kept in bounds: a boundary has the last word, whichever UiNode
/// was placed first.
#[test]
fn hard_constraints_on_neighbors_run_before_the_other_hard_ones() {
    const BOUND: TestRule = TestRule {
        wgsl: r"
fn constraint(position: Vector) -> Vector { return clamp(position, Vector(-1.0), Vector(1.0)); }
",
        declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "position"}], "returns": {"role": "position"}}}]}"#,
    };
    let bound = rule_with(BOUND, |source| source.constraint_options_mut().hard = true);
    let collision = rule_with(COLLISION, |source| {
        source.read_touching_neighbors();
        source.constraint_options_mut().hard = true;
    });
    let sized = Population {
        id: id(9),
        seeded: vec![AttributeKey::Role(ElementRole::Position)],
    };
    let plan = plan_particle_system(&system(
        vec![instance(1, &bound), instance(2, &collision)],
        vec![sized],
    ))
    .unwrap();
    assert_eq!(plan.constraints, vec![id(2), id(1)]);
    // Only the bound runs on the start positions: a collision would need a grid built on them.
    assert_eq!(plan.pre_stabilizing, vec![id(1)]);
}

#[test]
fn constraints_on_one_attribute_compose_in_sequence() {
    const CONSTRAIN: TestRule = TestRule {
        wgsl: r"
fn constraint(position: Vector) -> Vector { return position; }
",
        declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "position"}], "returns": {"role": "position"}}}]}"#,
    };
    let soft = rule(CONSTRAIN);
    let plan = plan_particle_system(&system(
        vec![instance(2, &soft), instance(1, &soft)],
        vec![unseeded()],
    ))
    .unwrap();
    assert_eq!(plan.constraints, vec![id(1), id(2)]);
}

#[test]
fn rules_multiplying_what_they_read_compose_rather_than_wait() {
    const SHRINK: TestRule = TestRule {
        wgsl: r"
fn evolve(scale: Vector) -> Vector { return Vector(0.99); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "scale"}], "returns": {"role": "scale"}}}]}"#,
    };
    let shrink = rule_with(SHRINK, |source| source.compose("scale", Compose::Multiply));
    assert!(
        plan_particle_system(&system(
            vec![instance(1, &shrink), instance(2, &shrink)],
            vec![unseeded()]
        ))
        .is_ok()
    );
}

#[test]
fn init_order_follows_reads_and_writes_then_instance_ids() {
    const SET_VELOCITY: TestRule = TestRule {
        wgsl: r"
fn init() -> Vector { return Vector(1.0); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "velocity"}}}]}"#,
    };
    const AWAY: TestRule = TestRule {
        wgsl: r"
fn init(velocity: Vector) -> f32 { return length(velocity); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "velocity"}], "returns": {"role": "opacity"}}}]}"#,
    };
    const COLOR: TestRule = TestRule {
        wgsl: r"
fn init() -> vec4<f32> { return vec4<f32>(1.0); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "color", "space": "linear_srgb", "alpha": "Straight"}}}]}"#,
    };
    let (spray, set_velocity, away, color) = (
        rule(SPAWN_ON_CLICK),
        rule(SET_VELOCITY),
        rule(AWAY),
        rule(COLOR),
    );
    let plan = plan_particle_system(&system(
        vec![
            instance(5, &color),
            instance(3, &away),
            instance(4, &set_velocity),
            instance(1, &spray),
        ],
        vec![],
    ))
    .unwrap();
    assert_eq!(plan.births[0].init_order, vec![id(4), id(3), id(5)]);
}

/// A column of the population's Table is the attribute's starting value, not a writer: an Init
/// rule setting the attribute writes over it, no conflict.
#[test]
fn an_init_setting_what_the_population_seeds_overrides_its_column() {
    let init = rule(INIT_POSITION);
    let seeded = system(vec![instance(1, &init)], vec![population(9)]);
    assert_eq!(find_conflicts(&seeded.declared()), []);
    let plan = plan_particle_system(&seeded).unwrap();
    let position = &plan.births[0].compositions[&AttributeKey::Role(ElementRole::Position)];
    assert_eq!(
        position.set,
        Some(Writer::Rule(id(1), SimulationRole::Init))
    );
}

/// Two Init rules setting what the population seeds still conflict with each other.
#[test]
fn two_inits_setting_what_the_population_seeds_conflict_with_each_other_alone() {
    let init = rule(INIT_POSITION);
    let seeded = system(
        vec![instance(1, &init), instance(2, &init)],
        vec![population(9)],
    );
    let conflicts = find_conflicts(&seeded.declared());
    let [Conflict::TwoSets { writers, .. }] = conflicts.as_slice() else {
        panic!("one conflict: {conflicts:?}");
    };
    assert_eq!(
        *writers,
        [
            Writer::Rule(id(1), SimulationRole::Init),
            Writer::Rule(id(2), SimulationRole::Init)
        ]
    );
}

/// A rule multiplying what the population seeds composes on its column, which stays the Set.
#[test]
fn a_multiply_composes_on_the_population_s_column() {
    let scale = rule_with(INIT_POSITION, |source| {
        source.compose("position", Compose::Multiply);
    });
    let plan =
        plan_particle_system(&system(vec![instance(1, &scale)], vec![population(9)])).unwrap();
    let position = &plan.births[0].compositions[&AttributeKey::Role(ElementRole::Position)];
    assert_eq!(position.set, Some(Writer::Column(id(9))));
    assert_eq!(position.multiply, [id(1)]);
}

#[test]
fn a_spawner_counting_only_gives_its_births_to_init_rules() {
    const SPAWN_AT_RATE: TestRule = TestRule {
        wgsl: "fn emit_count() -> u32 { return 3u; }",
        declaration: r#"{"outputs": [{"role": "emit_count"}]}"#,
    };
    let (rate, init) = (rule(SPAWN_AT_RATE), rule(INIT_POSITION));
    let plan = plan_particle_system(&system(
        vec![instance(1, &rate), instance(2, &init)],
        vec![],
    ))
    .unwrap();
    assert_eq!(plan.births.len(), 1);
    assert_eq!(plan.births[0].init_order, vec![id(2)]);
    let with_population = system(vec![instance(1, &rate)], vec![population(9)]);
    assert!(!find_conflicts(&with_population.declared()).is_empty());
}

#[test]
fn an_attribute_a_force_stage_advances_is_read_write() {
    const WANDER: TestRule = TestRule {
        wgsl: r"
fn init() -> f32 { return 0.0; }
struct ForceOut { force: Vector, phase: f32 }
fn force(phase: f32) -> ForceOut { return ForceOut(Vector(cos(phase)), phase + 0.1); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"attribute": "phase"}}}, {"role": "force", "type": {"parameters": [{"attribute": "phase"}], "returns": {"members": [{"role": "force"}, {"attribute": "phase"}]}}}]}"#,
    };
    let wander = rule(WANDER);
    let plan = plan_particle_system(&system(vec![instance(1, &wander)], vec![unseeded()])).unwrap();
    let phase = (plan.attributes.iter())
        .find(|attribute| matches!(attribute.key, AttributeKey::Custom(..)))
        .unwrap();
    assert_eq!(phase.storage, Storage::ReadWrite);
}

#[test]
fn an_undriven_role_written_nowhere_else_is_folded() {
    const SET_AND_READ: TestRule = TestRule {
        wgsl: r"
fn evolve(opacity: f32) -> f32 { return opacity * 0.5; }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "opacity"}}}]}"#,
    };
    let fade = rule(SET_AND_READ);
    let mut undriven = instance(1, &fade);
    undriven.undriven = HashSet::from([ElementRole::Opacity]);
    let plan = plan_particle_system(&system(vec![undriven], vec![unseeded()])).unwrap();
    let opacity = (plan.attributes.iter())
        .find(|attribute| attribute.key == AttributeKey::Role(ElementRole::Opacity))
        .unwrap();
    assert_eq!(opacity.storage, Storage::Folded);
}

const COLOR_OVER_LIFE: TestRule = TestRule {
    wgsl: r"
fn evolve(normalized_age: f32) -> f32 { return 1.0 - normalized_age; }
",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "normalized_age"}], "returns": {"role": "opacity"}}}]}"#,
};

/// Age is built in: it advances whenever something reads it - a rule, through `normalized_age`
/// too, or a pool's built-in death - and is not kept otherwise.
#[test]
fn age_advances_only_when_read() {
    let age = AttributeKey::Role(ElementRole::Age);
    let storage_of = |plan: &ParticleSystemPlan, key: &AttributeKey| {
        (plan.attributes.iter())
            .find(|attribute| attribute.key == *key)
            .map(|attribute| attribute.storage)
    };
    let gravity = rule(GRAVITY);
    let unaging =
        plan_particle_system(&system(vec![instance(1, &gravity)], vec![population(9)])).unwrap();
    assert!(!unaging.advance_age);
    assert_eq!(storage_of(&unaging, &age), None);

    for reader in [rule(FADE), rule(COLOR_OVER_LIFE)] {
        let aging =
            plan_particle_system(&system(vec![instance(1, &reader)], vec![population(9)])).unwrap();
        assert!(aging.advance_age);
        assert_eq!(storage_of(&aging, &age), Some(Storage::ReadWrite));
    }
    let over_life = rule(COLOR_OVER_LIFE);
    let plan =
        plan_particle_system(&system(vec![instance(1, &over_life)], vec![population(9)])).unwrap();
    assert_eq!(
        storage_of(&plan, &AttributeKey::Role(ElementRole::Lifetime)),
        Some(Storage::Folded)
    );
}

/// A pool's particles die of age, built in: it advances their age and reads their lifetime,
/// even with no rule reading either; a fixed population's never die.
#[test]
fn particles_die_of_age_in_a_pool_only() {
    let spray = rule(SPRAY);
    let pool = plan_particle_system(&system(vec![instance(1, &spray)], vec![])).unwrap();
    assert!(pool.dies_of_age && pool.advance_age);
    let keys: Vec<&AttributeKey> = (pool.attributes.iter())
        .map(|attribute| &attribute.key)
        .collect();
    assert!(keys.contains(&&AttributeKey::Role(ElementRole::Lifetime)));

    let fade = rule(FADE);
    let fixed =
        plan_particle_system(&system(vec![instance(1, &fade)], vec![population(9)])).unwrap();
    assert!(!fixed.dies_of_age);
}

/// Separation: each particle pushed from its neighbours, reading their `opacity` too.
const SEPARATION: TestRule = TestRule {
    wgsl: r"
struct Push { away: Vector }
fn interact(position: Vector, opacity: f32, other_position: Vector, other_opacity: f32) -> Push {
    return Push((position - other_position) * other_opacity);
}
fn force(velocity: Vector, neighbors: Push) -> Vector { return neighbors.away - velocity; }
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"role": "opacity"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_opacity", "role": "opacity", "of": "other"}]}}, {"role": "force", "type": {"parameters": [{"role": "velocity"}, {"id": "neighbors", "role": "interact"}]}}]}"#,
};

/// What a neighbour's `interact` reads and `position` are copied by the grid - `position`,
/// integrated, and `opacity`, faded, both written in place - never what each particle reads of
/// itself alone, `velocity` and `age`. A system without a neighbour rule copies nothing.
#[test]
fn the_grid_copies_what_the_traversal_reads_of_a_neighbor() {
    let separation = rule_with(SEPARATION, |source| {
        source.declared_inputs = radius_inputs();
        source.read_neighbors_within_radius();
    });
    let fade = rule(FADE);
    let plan = plan_particle_system(&system(
        vec![instance(1, &separation), instance(2, &fade)],
        vec![population(9)],
    ))
    .unwrap();
    let grid = plan.grids.force.as_ref().unwrap();
    assert_eq!(grid.rules, [ui_node_path(0, 1)]);
    let neighbor_reads: HashSet<&AttributeKey> = grid.reads.iter().collect();
    assert_eq!(
        neighbor_reads,
        HashSet::from([
            &AttributeKey::Role(ElementRole::Position),
            &AttributeKey::Role(ElementRole::Opacity)
        ])
    );
    assert!(
        (plan.attributes.iter()).all(|attribute| attribute.storage != Storage::Folded
            || !neighbor_reads.contains(&attribute.key))
    );

    let gravity = rule(GRAVITY);
    let plan =
        plan_particle_system(&system(vec![instance(1, &gravity)], vec![population(9)])).unwrap();
    assert_eq!(plan.grids, PerGrid::default());
}

/// Collision: each particle pushed out of the neighbours it touches, read where the integration
/// put them.
const COLLISION: TestRule = TestRule {
    wgsl: r"
struct Push { away: Vector, count: f32 }
fn interact(position: Vector, size: Vector, other_position: Vector, other_size: Vector) -> Push {
    return Push(position - other_position, 1.0);
}
fn constraint(position: Vector, neighbors: Push) -> Vector {
    return position + neighbors.away / max(neighbors.count, 1.0);
}
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"role": "size"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_size", "role": "size", "of": "other"}]}}, {"role": "constraint", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}], "returns": {"role": "position"}}}]}"#,
};

/// A neighbour force reads the state the step starts from, through a grid built after the births;
/// a neighbour constraint the positions the integration predicted, through a grid built on them,
/// which cuts the update after the integration. A system with both builds two grids a step. A
/// touching rule's grid copies its neighbours' size, which says how far they reach.
#[test]
fn a_neighbor_constraint_cuts_the_update_after_the_integration() {
    let separation = rule_with(SEPARATION, |source| {
        source.declared_inputs = radius_inputs();
        source.read_neighbors_within_radius();
    });
    let collision = rule_with(COLLISION, |source| {
        source.read_touching_neighbors();
    });
    let gravity = rule(GRAVITY);
    let sized = || Population {
        id: id(9),
        seeded: vec![
            AttributeKey::Role(ElementRole::Position),
            AttributeKey::SizePart(SizePart::BaseSize),
        ],
    };
    let grids = |rules: Vec<RuleInstance>| {
        let plan = plan_particle_system(&system(rules, vec![sized()])).unwrap();
        (plan.grids.force, plan.grids.constraint)
    };

    let (force, constraint) = grids(vec![instance(1, &separation)]);
    let force = force.unwrap();
    assert_eq!(force.rules, [id(1)]);
    assert!(!force.touching);
    assert!(constraint.is_none());

    let (force, constraint) = grids(vec![instance(1, &gravity), instance(2, &collision)]);
    assert!(force.is_none());
    let constraint = constraint.unwrap();
    assert_eq!(constraint.rules, [id(2)]);
    assert!(constraint.touching);
    let reads: HashSet<&AttributeKey> = constraint.reads.iter().collect();
    assert!(reads.contains(&AttributeKey::Role(ElementRole::Position)));
    assert!(reads.contains(&AttributeKey::SizePart(SizePart::BaseSize)));

    let (force, constraint) = grids(vec![instance(1, &separation), instance(2, &collision)]);
    assert_eq!(force.unwrap().rules, [id(1)]);
    assert_eq!(constraint.unwrap().rules, [id(2)]);
}

/// A system runs its constraints as many times a step as the most any of its rules asks, once
/// when none asks.
#[test]
fn a_system_iterates_its_constraints_as_much_as_its_rules_ask() {
    let iterated = |iterations| {
        rule_with(COLLISION, |source| {
            source.read_touching_neighbors();
            source.constraint_options_mut().iterations = NonZeroU32::new(iterations);
        })
    };
    let (twice, four_times) = (iterated(2), iterated(4));
    let gravity = rule(GRAVITY);
    let iterations = |rules: Vec<RuleInstance>| {
        let plan = plan_particle_system(&system(rules, vec![population(9)])).unwrap();
        plan.iterations.get()
    };
    assert_eq!(iterations(vec![instance(1, &gravity)]), 1);
    assert_eq!(
        iterations(vec![instance(1, &twice), instance(2, &four_times)]),
        4
    );
}

fn rule(rule: TestRule) -> PlacedRule {
    rule_with(rule, |_| {})
}

fn rule_with(rule: TestRule, edit: impl FnOnce(&mut ParticleRuleSource)) -> PlacedRule {
    let mut source = test_rule_source(rule, &[]);
    edit(&mut source);
    PlacedRule::new(source, Dimension::Two)
}

fn instance(counter: u64, rule: &PlacedRule) -> RuleInstance<'_> {
    RuleInstance {
        id: id(counter),
        ..rule.instance(counter)
    }
}

fn population(counter: u64) -> Population {
    Population {
        id: id(counter),
        seeded: vec![AttributeKey::Role(ElementRole::Position)],
    }
}

/// A Table spawner whose Table's column plays the position, copying its role-less columns
/// `copied_columns`.
fn table_spawner(counter: u64, copied_columns: Vec<(SlotId, Encoding)>) -> TableSpawner {
    TableSpawner {
        id: id(counter),
        given: vec![AttributeKey::Role(ElementRole::Position)],
        copied_columns,
    }
}

/// A population seeding no attribute: a fixed population for a test of what its rules do.
fn unseeded() -> Population {
    Population {
        id: id(99),
        seeded: Vec::new(),
    }
}

fn system<'a>(rules: Vec<RuleInstance<'a>>, populations: Vec<Population>) -> SystemSource<'a> {
    SystemSource {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
        rules,
        populations,
        table_spawners: Vec::new(),
        external_reads: Vec::new(),
        functions: Vec::new(),
    }
}

fn id(counter: u64) -> UiNodePath {
    ui_node_path(0, counter)
}

fn slot(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

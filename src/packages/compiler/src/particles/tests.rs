use super::*;
use crate::wgsl_composer::{ModulePath, ModuleResolver, ResolvedModule};
use slots::prelude::FrequencyValue;
use slots::{Compose, Condition, ElementRole, SimulationRole};
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::Arc;
use utils::Result;

/// A force reads the particle by role: each parameter named after its role, of its role's type.
#[test]
fn a_force_binds_position_and_velocity_by_role() {
    let rule = reflect(
        TestRule {
        wgsl: "fn force(position: Vector, velocity: Vector) -> Vector { return -position * strength() - velocity; }",
        declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "position"}, {"role": "velocity"}]}}]}"#,
    },
        &[r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 0.5}"#],
    )
    .unwrap();
    let force = rule.stage(SimulationRole::Force).unwrap();
    assert_eq!(
        force.own_fields().cloned().collect::<Vec<_>>(),
        vec![
            Field::Role(ElementRole::Position),
            Field::Role(ElementRole::Velocity)
        ]
    );
    assert_eq!(force.written_fields().collect::<Vec<_>>(), [&Field::Force]);
    assert_eq!(
        force.reads,
        HashSet::from([SlotId::new("strength").unwrap()])
    );

    let misnamed = TestRule {
        wgsl: "fn force(p: Vector) -> Vector { return -p; }",
        declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "position"}]}}]}"#,
    };
    let error = reflect(misnamed, &[]).unwrap_err().to_string();
    assert!(error.contains("(p)"), "{error}");
}

/// An `init` writing several members returns a struct of them, each composing as it declares.
#[test]
fn an_init_returns_a_bundle_composed_by_member() {
    let rule = reflect(
        TestRule {
        wgsl: r"
struct Born { position: Vector, velocity: Vector }
fn init() -> Born { return Born(Vector(), Vector(1.0)); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "position"}, {"role": "velocity", "compose": "add"}]}}}]}"#,
    },
        &[],
    )
    .unwrap();
    let output = rule
        .stage(SimulationRole::Init)
        .unwrap()
        .output
        .as_ref()
        .unwrap();
    assert_eq!(output.struct_name.as_deref(), Some("Born"));
    let modes: Vec<(&Field, Compose)> = (output.members.iter())
        .map(|member| (&member.field, member.compose))
        .collect();
    assert_eq!(
        modes,
        [
            (&Field::Role(ElementRole::Position), Compose::Set),
            (&Field::Role(ElementRole::Velocity), Compose::Add)
        ]
    );

    let missing_member = TestRule {
        wgsl: r"
struct Born { position: Vector }
fn init() -> Born { return Born(Vector()); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "position"}, {"role": "velocity"}]}}}]}"#,
    };
    assert!(reflect(missing_member, &[]).is_err());
}

#[test]
fn a_custom_attribute_is_read_and_written_by_its_id() {
    let rule = reflect(
        TestRule {
        wgsl: r"
struct InitOut { color: vec4<f32>, phase: f32 }
fn init() -> InitOut { return InitOut(vec4<f32>(1.0), 0.0); }
fn force(velocity: Vector, phase: f32) -> Vector { return velocity * -strength() * sin(phase); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "color", "space": "LinearSrgb", "alpha": "Straight"}, {"attribute": "phase"}]}}}, {"role": "force", "type": {"parameters": [{"role": "velocity"}, {"attribute": "phase"}]}}]}"#,
    },
        &[r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 0.5}"#],
    )
    .unwrap();
    let init = rule.stage(SimulationRole::Init).unwrap();
    assert!(init.parameters.is_empty());
    assert_eq!(
        init.written_fields().cloned().collect::<Vec<_>>(),
        vec![Field::Role(ElementRole::Color), custom("phase")]
    );
    let force = rule.stage(SimulationRole::Force).unwrap();
    assert_eq!(
        force.own_fields().cloned().collect::<Vec<_>>(),
        vec![Field::Role(ElementRole::Velocity), custom("phase")]
    );
}

/// A rule is reflected in the dimension asked, its code naming the families composed in it: one
/// compiling in 3D only errs in 2D, which a holder reflects it in first.
#[test]
fn a_rule_reflects_in_the_dimension_asked() {
    let declaration =
        r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "velocity"}}}]}"#;
    let both = TestRule {
        wgsl: "fn evolve() -> Vector { return Vector() + Vector(); }",
        declaration,
    };
    let source = test_rule_source(both, &[]);
    let rule = ParticleRule::new(source).unwrap();
    assert!(rule.reflected_in(Dimension::Two).is_ok());
    assert!(rule.reflected_in(Dimension::Three).is_ok());
    let only_3d = TestRule {
        wgsl: "fn evolve() -> Vector { return cross(Vector(), Vector()); }",
        declaration,
    };
    // Kept, though no 2D system can place it.
    let only_3d = ParticleRule::new(test_rule_source(only_3d, &[])).unwrap();
    assert!(only_3d.reflected_in(Dimension::Three).is_ok());
    assert!(only_3d.reflected_in(Dimension::Two).is_err());
}

/// An attribute no declaration names is refused, the error naming it.
#[test]
fn an_undeclared_attribute_is_refused() {
    let rule = TestRule {
        wgsl: "fn evolve() -> Vector { return Vector(); }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"attribute": "velocty"}}}]}"#,
    };
    let mut source = test_rule_source(rule, &[]);
    source.attributes.clear();
    let message = reflect_rule(&source, Dimension::Two)
        .unwrap_err()
        .to_string();
    assert!(message.contains("velocty"), "{message}");
}

#[test]
fn a_role_of_the_wrong_type_is_refused_at_its_line() {
    let rule = TestRule {
        wgsl: r"
fn evolve() -> vec2<f32> { return vec2<f32>(); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#,
    };
    let message = reflect(rule, &[]).unwrap_err().to_string();
    assert!(message.contains("line 2"), "{message}");
}

#[test]
fn force_is_returned_by_a_force_only() {
    let rule = TestRule {
        wgsl: "fn evolve() -> Vector { return Vector(); }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "force"}}}]}"#,
    };
    assert!(reflect(rule, &[]).is_err());
}

#[test]
fn a_rule_writing_element_id_is_refused() {
    let rule = TestRule {
        wgsl: "fn init() -> u32 { return 0u; }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "element_id"}}}]}"#,
    };
    assert!(reflect(rule, &[]).is_err());
}

/// `size` is computed from `base_size` and `scale`: a stage reads it, never writes it.
#[test]
fn a_rule_reads_size_but_writes_its_parts() {
    let reading = TestRule {
        wgsl: "fn evolve(size: Vector) -> f32 { return size.x; }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "size"}], "returns": {"role": "opacity"}}}]}"#,
    };
    assert!(reflect(reading, &[]).is_ok());
    let writing = TestRule {
        wgsl: "fn init() -> Vector { return Vector(0.1); }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "size"}}}]}"#,
    };
    assert!(reflect(writing, &[]).is_err());
    let writing_its_parts = TestRule {
        wgsl: r"
struct Out { base_size: Vector, scale: Vector }
fn init() -> Out { return Out(Vector(0.1), Vector(2.0)); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "base_size"}, {"role": "scale"}]}}}]}"#,
    };
    assert!(reflect(writing_its_parts, &[]).is_ok());
}

/// Rules branch on the system's shape through a parameter playing `particle_shape`, a `u32` the
/// shipped module `coollab::particle_shape` names the values of.
#[test]
fn a_rule_reads_the_particles_shape() {
    let reading = TestRule {
        wgsl: "import coollab::particle_shape::BOX;\nfn init(shape: u32) -> f32 { return select(1.0, 0.5, shape == BOX); }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"id": "shape", "role": "particle_shape"}], "returns": {"role": "opacity"}}}]}"#,
    };
    let rule = reflect(reading, &[]).unwrap();
    let init = rule.stage(SimulationRole::Init).unwrap();
    assert_eq!(init.parameters, [StageParameter::ParticleShape]);
    let not_an_index = TestRule {
        wgsl: "fn init(shape: f32) -> f32 { return shape; }",
        ..reading
    };
    assert!(reflect(not_an_index, &[]).is_err());
}

#[test]
fn an_attribute_read_in_another_type_than_declared_is_refused() {
    let rule = TestRule {
        wgsl: r"
fn init() -> f32 { return 0.0; }
fn evolve(phase: u32) -> f32 { return f32(phase); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"attribute": "phase"}}}, {"role": "evolve", "type": {"parameters": [{"attribute": "phase"}], "returns": {"role": "opacity"}}}]}"#,
    };
    assert!(reflect(rule, &[]).is_err());
}

#[test]
fn a_custom_attribute_named_like_a_role_is_refused() {
    let rule = TestRule {
        wgsl: "fn init() -> f32 { return 0.0; }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"attribute": "color"}}}]}"#,
    };
    assert!(reflect(rule, &[]).is_err());
}

#[test]
fn an_input_named_like_a_toggle_or_a_word_of_wgsl_is_refused() {
    let toggle = r#"{"id": "drive_opacity", "type": {"value_type": "Bool"}}"#;
    assert!(reflect(OPACITY_INIT, &[toggle]).is_err());
    let builtin = r#"{"id": "length", "type": {"value_type": "Number"}}"#;
    assert!(reflect(OPACITY_INIT, &[builtin]).is_err());
}

#[test]
fn an_output_of_the_wrong_signature_is_refused_at_its_line() {
    let kill = r#"{"outputs": [{"role": "kill"}]}"#;
    let rule = TestRule {
        wgsl: r"
fn kill() -> u32 { return 1u; }
",
        declaration: kill,
    };
    let message = reflect(rule, &[]).unwrap_err().to_string();
    assert!(message.contains("line 2"), "{message}");
    let emit_count = r#"{"outputs": [{"role": "emit_count"}]}"#;
    assert!(
        reflect(
            TestRule {
                wgsl: "fn emit_count() -> f32 { return 1.0; }",
                declaration: emit_count,
            },
            &[]
        )
        .is_err()
    );
    let missing = TestRule {
        wgsl: "fn killed() -> bool { return true; }",
        declaration: kill,
    };
    let message = reflect(missing, &[]).unwrap_err().to_string();
    assert!(message.contains("fn kill"), "{message}");
}

/// A spawner ends through its optional `ended`, a verdict taking nothing;
/// a rule creating no particle has nothing to end.
#[test]
fn a_spawner_may_end() {
    let spawner = "fn emit_count() -> u32 { return 1u; }\n";
    let outputs = r#"{"outputs": [{"role": "emit_count"}, {"role": "ended"}]}"#;
    let ending = format!("{spawner}fn ended() -> bool {{ return true; }}");
    let rule = reflect(
        TestRule {
            wgsl: &ending,
            declaration: outputs,
        },
        &[],
    )
    .unwrap();
    assert!(rule.stage(SimulationRole::Ended).is_some());
    let counting = format!("{spawner}fn ended() -> u32 {{ return 1u; }}");
    assert!(
        reflect(
            TestRule {
                wgsl: &counting,
                declaration: outputs,
            },
            &[]
        )
        .is_err()
    );
    let alone = TestRule {
        wgsl: "fn ended() -> bool { return true; }",
        declaration: r#"{"outputs": [{"role": "ended"}]}"#,
    };
    assert!(reflect(alone, &[]).is_err());
}

/// A rule reads the step's duration through a parameter playing `frame_delta`, an `f32`.
#[test]
fn a_rule_reads_the_step_duration_through_a_parameter() {
    let aging = TestRule {
        wgsl: "fn evolve(age: f32, dt: f32) -> f32 { return age + dt; }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "age"}, {"id": "dt", "role": "frame_delta"}], "returns": {"role": "age"}}}]}"#,
    };
    let rule = reflect(aging, &[]).unwrap();
    let evolve = rule.stage(SimulationRole::Evolve).unwrap();
    assert!(evolve.parameters.contains(&StageParameter::StepDuration));
    let not_a_duration = TestRule {
        wgsl: "fn evolve(age: f32, dt: u32) -> f32 { return age + f32(dt); }",
        ..aging
    };
    assert!(reflect(not_a_duration, &[]).is_err());
}

/// The draws of `coollab::random` work in both dimensions, an output drawing through a helper it
/// passes its random state to; an output taking none draws nothing.
#[test]
fn an_output_draws_through_the_random_state_it_takes() {
    let drawing = TestRule {
        wgsl: r"import coollab::random::{random, random_direction, random_in_ball, random_in_box, random_in_cone};
import coollab::dimension::perpendicular;
struct InitOut { position: Position, velocity: Displacement }
fn init(rng: ptr<function, u32>) -> InitOut {
    return InitOut(random_in_ball(rng) + perpendicular(random_in_box(rng)), random_in_cone(rng, random_direction(rng), 0.5));
}

fn jitter(rng: ptr<function, u32>) -> Vector { return Vector(random(rng)); }
fn force(rng: ptr<function, u32>) -> Vector { return jitter(rng); }

fn evolve(age: f32) -> f32 { return age + 0.5; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "rng"}], "returns": {"members": [{"role": "position"}, {"role": "velocity"}]}}}, {"role": "force", "type": {"parameters": [{"role": "rng"}]}}, {"role": "evolve", "type": {"parameters": [{"role": "age"}], "returns": {"role": "age"}}}]}"#,
    };
    let rule = ParticleRule::new(test_rule_source(drawing, &[])).unwrap();
    for dimension in [Dimension::Two, Dimension::Three] {
        let rule = rule.reflected_in(dimension).unwrap();
        let draws = |kind| rule.stage(kind).unwrap().takes_rng();
        assert!(draws(SimulationRole::Init) && draws(SimulationRole::Force));
        assert!(!draws(SimulationRole::Evolve));
    }
}

/// An output whose function takes a random state its declaration does not is refused, the fix
/// saying how to declare it.
#[test]
fn an_output_drawing_without_an_rng_parameter_is_refused_with_its_fix() {
    let undeclared = TestRule {
        wgsl: "import coollab::random::random;
fn init(rng: ptr<function, u32>) -> f32 { return random(rng); }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "opacity"}}}]}"#,
    };
    let error = reflect(undeclared, &[]).unwrap_err();
    assert!(
        error.fixes().iter().any(|fix| fix.contains("`rng`")),
        "{error:?}"
    );
    let not_a_state = TestRule {
        wgsl: "fn init(rng: u32) -> f32 { return f32(rng); }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "opacity"}}}]}"#,
    };
    assert!(reflect(not_a_state, &[]).is_err());
}

/// A rule is compiled with the built-ins a kernel declares, helpers included: one naming a
/// function or a global of its own like one of them is refused when read, where it wrote it, not
/// once a kernel composes it - and so is an input named like a helper.
#[test]
fn a_rule_naming_something_like_a_built_in_helper_is_refused() {
    let evolve = "fn evolve() -> f32 { return 0.5; }\n";
    let outputs = r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#;
    for own in [
        "fn random_mix(value: u32) -> u32 { return value; }",
        "fn luminance(rgb: vec3<f32>) -> f32 { return rgb.x; }",
    ] {
        let wgsl = format!("{evolve}{own}");
        assert!(
            reflect(
                TestRule {
                    wgsl: &wgsl,
                    declaration: outputs,
                },
                &[]
            )
            .is_err(),
            "{own}"
        );
    }
    let named_helper = r#"{"id": "random_mix", "type": {"value_type": "Number"}, "default": 0.5}"#;
    assert!(
        reflect(
            TestRule {
                wgsl: evolve,
                declaration: outputs,
            },
            &[named_helper]
        )
        .is_err()
    );
}

/// A rule imports a module its holder resolves - one naming no dimension, which every dimension
/// reads alike.
#[test]
fn a_rule_importing_a_dimension_free_module_compiles() {
    let mut source = test_rule_source(
        TestRule {
            wgsl: "import user::numbers::half;\nfn evolve(opacity: f32) -> f32 { return half(opacity); }",
            declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "opacity"}], "returns": {"role": "opacity"}}}]}"#,
        },
        &[],
    );
    assert!(reflect_rule(&source, Dimension::Two).is_err());
    source.modules = SharedModuleResolver::new(OneModule {
        path: "user::numbers",
        wgsl: "fn half(value: f32) -> f32 { return 0.5 * value; }",
    });
    let rule = ParticleRule::new(source).unwrap();
    assert!(rule.reflected_in(Dimension::Three).is_ok());
}

/// Resolves `path` alone, to `wgsl`.
struct OneModule {
    path: &'static str,
    wgsl: &'static str,
}

impl ModuleResolver for OneModule {
    fn resolve(
        &self,
        path: &ModulePath,
        _: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        Ok((path.to_string() == self.path).then(|| ResolvedModule {
            wgsl: Arc::from(self.wgsl),
            imports: Box::new(self),
        }))
    }
}

/// A stage reads the inputs its helpers read; a stage of the same rule reading none reads none.
#[test]
fn a_stage_reads_the_inputs_it_calls_through_its_helpers() {
    let rule = reflect(
        TestRule {
        wgsl: r"
fn launch() -> f32 { return speed(); }
fn init() -> Vector { return Vector(launch()); }
fn evolve(age: f32) -> f32 { return age + 0.5; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "velocity"}}}, {"role": "evolve", "type": {"parameters": [{"role": "age"}], "returns": {"role": "age"}}}]}"#,
    },
        &[r#"{"id": "speed", "type": {"value_type": "Number"}, "default": 1}"#],
    )
    .unwrap();
    let reads = |kind| rule.stage(kind).unwrap().reads.clone();
    assert_eq!(
        reads(SimulationRole::Init),
        HashSet::from([SlotId::new("speed").unwrap()])
    );
    assert!(reads(SimulationRole::Evolve).is_empty());
}

#[test]
fn a_toggle_is_generated_per_role_written() {
    let rule = TestRule {
        wgsl: r"
struct InitOut { color: vec4<f32>, phase: f32 }
fn init() -> InitOut { return InitOut(vec4<f32>(1.0), 0.0); }
fn evolve() -> vec4<f32> { return vec4<f32>(0.5); }
fn force() -> Vector { return Vector(); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "color", "space": "LinearSrgb", "alpha": "Straight"}, {"attribute": "phase"}]}}}, {"role": "evolve", "type": {"returns": {"role": "color", "space": "LinearSrgb", "alpha": "Straight"}}}, {"role": "force"}]}"#,
    };
    let rule = reflect(rule, &[]).unwrap();
    let toggles: Vec<&str> = (rule.inputs().iter())
        .filter(|input| input.contract.compile_time)
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(toggles, vec!["drive_color"]);
}

const GAIN: &str = r#"{"id": "gain", "type": {"value_type": "Number"}, "default": 1.0}"#;

/// What an `evolve` returning a colour and an opacity declares.
const COLOR_AND_OPACITY: &str = r#"{"outputs": [{"role": "evolve", "type": {"returns": {"members": [{"role": "color", "space": "LinearSrgb", "alpha": "Straight"}, {"role": "opacity"}]}}}]}"#;

#[test]
fn a_slot_reaching_a_role_is_used_when_that_role_is_driven() {
    let through_arithmetic = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(vec4<f32>(gain() * 0.5), 1.0); }
";
    assert_eq!(
        gain_used_when(through_arithmetic),
        Some(toggle("drive_color"))
    );
    let through_a_local = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out {
    var brightness = 0.5;
    brightness *= gain();
    var out: Out;
    out.color = vec4<f32>(brightness);
    out.opacity = 1.0;
    return out;
}
";
    assert_eq!(gain_used_when(through_a_local), Some(toggle("drive_color")));
    let through_a_helper = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn brightened(color: vec4<f32>, amount: f32) -> vec4<f32> { return color * amount; }
fn evolve() -> Out { return Out(brightened(vec4<f32>(1.0), gain()), 1.0); }
";
    assert_eq!(
        gain_used_when(through_a_helper),
        Some(toggle("drive_color"))
    );
}

#[test]
fn a_slot_reaching_two_roles_is_used_when_either_is_driven() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(vec4<f32>(gain()), gain()); }
";
    let either = Condition::AnyOf(vec![toggle("drive_color"), toggle("drive_opacity")]);
    assert_eq!(gain_used_when(wgsl), Some(either));
}

/// A member returned as the output's value is the whole result: what reaches it reaches its role.
#[test]
fn a_slot_reaching_a_value_returned_alone_is_used_when_its_role_is_driven() {
    let rule = TestRule {
        wgsl: "fn evolve() -> f32 { return gain(); }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#,
    };
    assert_eq!(used_when(rule, &[GAIN]), Some(toggle("drive_opacity")));
}

#[test]
fn a_slot_in_a_condition_reaches_every_field_of_its_stage() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out {
    if gain() > 0.5 { return Out(vec4<f32>(1.0), 1.0); }
    return Out(vec4<f32>(0.0), 0.0);
}
";
    let either = Condition::AnyOf(vec![toggle("drive_color"), toggle("drive_opacity")]);
    assert_eq!(gain_used_when(wgsl), Some(either));
}

#[test]
fn a_slot_no_toggle_turns_off_is_always_used() {
    let into_kill = TestRule {
        wgsl: "fn kill(age: f32) -> bool { return age > gain(); }",
        declaration: r#"{"outputs": [{"role": "kill", "type": {"parameters": [{"role": "age"}]}}]}"#,
    };
    assert_eq!(used_when(into_kill, &[GAIN]), None);
    let into_emit_count = TestRule {
        wgsl: "fn emit_count() -> u32 { return u32(gain()); }",
        declaration: r#"{"outputs": [{"role": "emit_count"}]}"#,
    };
    assert_eq!(used_when(into_emit_count, &[GAIN]), None);
    let into_an_attribute = TestRule {
        wgsl: r"
struct Out { phase: f32, opacity: f32 }
fn init() -> Out { return Out(gain(), 1.0); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"attribute": "phase"}, {"role": "opacity"}]}}}]}"#,
    };
    assert_eq!(used_when(into_an_attribute, &[GAIN]), None);
    assert_eq!(used_when(OPACITY_INIT, &[GAIN]), None);
}

const IMAGE: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;

/// An image is read through `sample_image` and `uv_in_image`, a stage calling either reading it.
#[test]
fn a_stage_sampling_an_image_reads_it() {
    let rule = reflect(
        TestRule {
        wgsl: "fn init(position: Vector) -> vec4<f32> { return sample_image(uv_in_image(position.xy)); }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"parameters": [{"role": "position"}], "returns": {"role": "color", "space": "LinearSrgb", "alpha": "Straight"}}}]}"#,
    },
        &[IMAGE],
    )
    .unwrap();
    assert_eq!(
        rule.stage(SimulationRole::Init).unwrap().reads,
        HashSet::from([id("image")])
    );
}

/// What a sample reaches depends on the image and on where it is sampled: a slot giving the uv
/// reaches what the sample reaches.
#[test]
fn a_slot_giving_where_an_image_is_sampled_reaches_what_the_sample_reaches() {
    let rule = TestRule {
        wgsl: r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(sample_image(vec2<f32>(gain())), 1.0); }
",
        declaration: COLOR_AND_OPACITY,
    };
    assert_eq!(used_when(rule, &[GAIN, IMAGE]), Some(toggle("drive_color")));
    assert_eq!(used_when(rule, &[IMAGE, GAIN]), Some(toggle("drive_color")));
}

/// An image's generated functions may not clash with another input's.
#[test]
fn an_input_named_like_an_image_function_is_refused() {
    let clashing = r#"{"id": "sample_image", "type": {"value_type": "Number"}, "default": 1.0}"#;
    assert!(reflect(OPACITY_INIT, &[IMAGE, clashing]).is_err());
}

/// An image's id names no function, so it may be a built-in's.
#[test]
fn an_image_may_be_named_like_a_built_in() {
    let named_like_a_built_in = r#"{"id": "dt", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;
    assert!(reflect(OPACITY_INIT, &[named_like_a_built_in]).is_ok());
}

const OPACITY_INIT: TestRule = TestRule {
    wgsl: "fn init() -> f32 { return 1.0; }",
    declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "opacity"}}}]}"#,
};

const GAIN_AND_STRENGTH: [&str; 2] = [
    GAIN,
    r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 1.0}"#,
];

#[test]
fn a_slot_through_a_pointer_reaches_what_the_pointee_reaches() {
    let read_by_a_helper = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn doubled(p: ptr<function, f32>) -> f32 { return *p * 2.0; }
fn evolve() -> Out { var g = gain(); return Out(vec4<f32>(doubled(&g)), strength()); }
";
    assert_eq!(
        used_when(
            TestRule {
                wgsl: read_by_a_helper,
                declaration: COLOR_AND_OPACITY,
            },
            &GAIN_AND_STRENGTH
        ),
        Some(toggle("drive_color"))
    );
    let written_by_a_helper = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn set_to_gain(p: ptr<function, f32>) { *p = gain(); }
fn evolve() -> Out { var b = 0.0; set_to_gain(&b); return Out(vec4<f32>(b), strength()); }
";
    assert_eq!(
        used_when(
            TestRule {
                wgsl: written_by_a_helper,
                declaration: COLOR_AND_OPACITY,
            },
            &GAIN_AND_STRENGTH
        ),
        Some(toggle("drive_color"))
    );
}

#[test]
fn a_slot_deciding_a_helper_s_write_reaches_what_it_writes() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn set_bright(p: ptr<function, f32>) { if gain() > 0.5 { *p = 1.0; } }
fn evolve() -> Out { var b = 0.0; set_bright(&b); return Out(vec4<f32>(b), strength()); }
";
    assert_eq!(
        used_when(
            TestRule {
                wgsl,
                declaration: COLOR_AND_OPACITY,
            },
            &GAIN_AND_STRENGTH
        ),
        Some(toggle("drive_color"))
    );
}

#[test]
fn a_slot_stored_in_a_global_is_always_used() {
    let wgsl = r"
var<private> boost: f32;
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { boost = gain(); return Out(vec4<f32>(boost), strength()); }
";
    assert_eq!(
        used_when(
            TestRule {
                wgsl,
                declaration: COLOR_AND_OPACITY,
            },
            &GAIN_AND_STRENGTH
        ),
        None
    );
}

#[test]
fn a_struct_literal_stored_in_a_local_keeps_its_fields_apart() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { var out = Out(vec4<f32>(gain()), 1.0); return out; }
";
    assert_eq!(gain_used_when(wgsl), Some(toggle("drive_color")));
}

#[test]
fn a_hand_written_condition_is_anded_with_the_derived_one() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(vec4<f32>(gain()), 1.0); }
";
    let gain = r#"{"id": "gain", "type": {"value_type": "Number"}, "used_when": {"IsTrue": "drive_opacity"}}"#;
    let rule = reflect(
        TestRule {
            wgsl,
            declaration: COLOR_AND_OPACITY,
        },
        &[gain],
    )
    .unwrap();
    assert_eq!(
        rule.inputs()[0].contract.used_when,
        Some(Condition::AllOf(vec![
            toggle("drive_opacity"),
            toggle("drive_color")
        ]))
    );

    let reaching_kill = TestRule {
        wgsl: r"
fn evolve() -> f32 { return 1.0; }
fn kill(age: f32) -> bool { return age > gain(); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}, {"role": "kill", "type": {"parameters": [{"role": "age"}]}}]}"#,
    };
    let rule = reflect(reaching_kill, &[gain]).unwrap();
    assert_eq!(
        rule.inputs()[0].contract.used_when,
        Some(toggle("drive_opacity")),
        "a slot always used keeps its hand-written condition alone"
    );
}

/// The `gain` input's derived condition in an `evolve` of `wgsl` returning a colour and an
/// opacity.
fn gain_used_when(wgsl: &str) -> Option<Condition> {
    used_when(
        TestRule {
            wgsl,
            declaration: COLOR_AND_OPACITY,
        },
        &[GAIN],
    )
}

/// The first input's derived condition.
fn used_when(rule: TestRule, inputs: &[&str]) -> Option<Condition> {
    let rule = reflect(rule, inputs).unwrap();
    rule.inputs()[0].contract.used_when.clone()
}

fn toggle(id: &str) -> Condition {
    Condition::IsTrue(SlotId::new(id).unwrap())
}

/// A member composes as it declares; a force always adds up, and a member of a role written
/// twice is refused.
#[test]
fn members_compose_as_they_declare_and_never_a_force() {
    let rule = TestRule {
        wgsl: r"
struct Out { scale: Vector, age: f32 }
fn evolve() -> Out { return Out(Vector(0.99), 0.1); }
fn force() -> Vector { return Vector(); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"members": [{"role": "scale", "compose": "multiply"}, {"role": "age", "compose": "add"}]}}}, {"role": "force"}]}"#,
    };
    let rule = reflect(rule, &[]).unwrap();
    let output = rule
        .stage(SimulationRole::Evolve)
        .unwrap()
        .output
        .as_ref()
        .unwrap();
    let mode = |field| output.member(&field).unwrap().compose;
    assert_eq!(mode(Field::SizePart(SizePart::Scale)), Compose::Multiply);
    assert_eq!(mode(Field::Role(ElementRole::Age)), Compose::Add);

    let mut composed_force = test_rule_source(
        TestRule {
            wgsl: "fn force() -> Vector { return Vector(); }",
            declaration: r#"{"outputs": [{"role": "force", "type": {"returns": {"role": "force"}}}]}"#,
        },
        &[],
    );
    assert!(reflect_rule(&composed_force, Dimension::Two).is_ok());
    composed_force.compose("force", Compose::Multiply);
    assert!(reflect_rule(&composed_force, Dimension::Two).is_err());
}

#[test]
fn hard_is_a_constraint_s_option() {
    let mut wrap = test_rule_source(
        TestRule {
            wgsl: "fn constraint(position: Vector) -> Vector { return fract(position); }",
            declaration: r#"{"outputs": [{"role": "constraint", "type": {"parameters": [{"role": "position"}], "returns": {"role": "position"}}}]}"#,
        },
        &[],
    );
    wrap.constraint_options_mut().hard = true;
    assert!(ParticleRule::new(wrap).unwrap().constraint.hard);
}

#[test]
fn a_minimum_rate_is_a_positive_frequency() {
    let mut rule = test_rule_source(
        TestRule {
            wgsl: "fn force() -> Vector { return Vector(); }",
            declaration: r#"{"outputs": [{"role": "force"}]}"#,
        },
        &[],
    );
    let mut with_rate = |rate| {
        rule.set_min_rate(SimulationRole::Force, FrequencyValue(rate));
        ParticleRule::new(rule.clone())
    };
    for refused in [0.0, -60.0, f64::INFINITY, f64::NAN] {
        assert!(with_rate(refused).is_err(), "{refused}");
    }
    assert_eq!(
        with_rate(60.0).unwrap().min_rate,
        Some(FrequencyValue(60.0))
    );
}

fn reflect(rule: TestRule, inputs: &[&str]) -> Result<ReflectedRule> {
    reflect_rule(&test_rule_source(rule, inputs), Dimension::Two)
}

fn id(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

/// A Boids-like neighbour rule: `interact` reads both particles' positions, its sum taken by
/// `force`.
const NEIGHBORLY: TestRule = TestRule {
    wgsl: r"
struct Neighborhood { offset: Vector, count: f32 }
fn interact(position: Vector, other_position: Vector) -> Neighborhood {
    return Neighborhood(other_position - position, 1.0);
}
fn force(velocity: Vector, neighbors: Neighborhood) -> Vector {
    return neighbors.offset / max(neighbors.count, 1.0) - velocity;
}
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"id": "other_position", "role": "position", "of": "other"}]}}, {"role": "force", "type": {"parameters": [{"role": "velocity"}, {"id": "neighbors", "role": "interact"}]}}]}"#,
};

fn neighbor_rule(rule: TestRule) -> Result<ReflectedRule> {
    let mut source = test_rule_source(rule, &[RADIUS_INPUT]);
    source.read_neighbors_within_radius();
    reflect_rule(&source, Dimension::Two)
}

/// `interact` reads the particle's and the other's fields by role, its sum by name and fields
/// taken by `force`; the radius it needs is used whatever its stages do with it.
#[test]
fn interact_s_sum_is_read_by_a_force() {
    let rule = neighbor_rule(NEIGHBORLY).unwrap();
    let interact = rule.stage(SimulationRole::Interact).unwrap();
    assert_eq!(
        interact.own_fields().collect::<Vec<_>>(),
        [&Field::Role(ElementRole::Position)]
    );
    assert_eq!(
        interact.other_fields().collect::<Vec<_>>(),
        [&Field::Role(ElementRole::Position)]
    );
    assert!(interact.output.is_none());
    let force = rule.stage(SimulationRole::Force).unwrap();
    assert!(force.parameters.contains(&StageParameter::NeighborSum));
    let neighbors = rule.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, SimulationRole::Force);
    assert_eq!(neighbors.sum.fields, ["offset", "count"]);
    let radius = &rule.inputs()[0];
    assert_eq!(radius.contract.used_when, None);
}

/// Every way `interact`'s options, its code and the outputs taking its sum can disagree is the
/// author's error: `interact` reading no neighbours, a radius naming no input, a sum no output
/// takes, two outputs taking it, one taking something else, a sum whose field does not add up.
#[test]
fn neighbor_rules_that_disagree_with_themselves_are_refused() {
    assert!(neighbor_rule(NEIGHBORLY).is_ok());
    let mut elsewhere = test_rule_source(NEIGHBORLY, &[RADIUS_INPUT]);
    elsewhere.output_mut(SimulationRole::Interact).options =
        RoleOptions::Interact(NeighborReach::Radius(id("speed")));
    assert!(reflect_rule(&elsewhere, Dimension::Two).is_err());
    let untaken_wgsl = NEIGHBORLY
        .wgsl
        .replace("neighbors: Neighborhood)", ")")
        .replace("neighbors.offset / max(neighbors.count, 1.0) - ", "");
    let untaken = NEIGHBORLY
        .declaration
        .replace(r#", {"id": "neighbors", "role": "interact"}"#, "");
    assert!(
        neighbor_rule(TestRule {
            wgsl: &untaken_wgsl,
            declaration: &untaken,
        })
        .is_err()
    );
    let twice = format!(
        "{}
fn constraint(neighbors: Neighborhood) -> f32 {{ return neighbors.count; }}
",
        NEIGHBORLY.wgsl
    );
    let outputs = NEIGHBORLY.declaration.strip_suffix("]}").unwrap();
    let twice_declared = format!(
        r#"{outputs}, {{"role": "constraint", "type": {{"parameters": [{{"id": "neighbors", "role": "interact"}}], "returns": {{"role": "opacity"}}}}}}]}}"#
    );
    assert!(
        neighbor_rule(TestRule {
            wgsl: &twice,
            declaration: &twice_declared,
        })
        .is_err()
    );
    let something_else = NEIGHBORLY
        .wgsl
        .replace("neighbors: Neighborhood)", "neighbors: Vector)");
    assert!(
        neighbor_rule(TestRule {
            wgsl: &something_else,
            declaration: NEIGHBORLY.declaration,
        })
        .is_err()
    );
    let unsummable = NEIGHBORLY
        .wgsl
        .replace("count: f32 }", "count: f32, near: bool }")
        .replace("position, 1.0)", "position, 1.0, true)");
    assert!(
        neighbor_rule(TestRule {
            wgsl: &unsummable,
            declaration: NEIGHBORLY.declaration,
        })
        .is_err()
    );
}

/// A collision-like neighbour rule: `interact` reads both particles' positions and sizes, its sum
/// taken by `constraint`.
const PUSHED_APART: TestRule = TestRule {
    wgsl: r"
struct Push { push: Vector, count: f32 }
fn interact(position: Vector, size: Vector, other_position: Vector, other_size: Vector) -> Push {
    return Push(position - other_position, 1.0);
}
fn constraint(position: Vector, neighbors: Push) -> Vector {
    return position + neighbors.push / max(neighbors.count, 1.0);
}
",
    declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"role": "size"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_size", "role": "size", "of": "other"}]}}, {"role": "constraint", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}], "returns": {"role": "position"}}}]}"#,
};

/// A constraint takes the sum of `interact` as a force does, over the neighbours within a radius
/// or those the particle may touch.
#[test]
fn a_constraint_takes_the_sum_over_the_neighbors_within_a_radius_or_touching() {
    let touching = reflect(PUSHED_APART, &[]).unwrap();
    let neighbors = touching.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, SimulationRole::Constraint);
    assert_eq!(neighbors.reach, NeighborReach::Touching);

    let mut within_radius = test_rule_source(PUSHED_APART, &[RADIUS_INPUT]);
    within_radius.read_neighbors_within_radius();
    let within_radius = reflect_rule(&within_radius, Dimension::Two).unwrap();
    let neighbors = within_radius.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, SimulationRole::Constraint);
    assert_eq!(neighbors.reach, NeighborReach::Radius(id("radius")));
}

/// A constraint asks for its constraints to be iterated, at most `MAX_ITERATIONS` times.
#[test]
fn a_constraint_is_iterated_as_it_asks() {
    let mut iterated = test_rule_source(PUSHED_APART, &[]);
    iterated.constraint_options_mut().iterations = NonZeroU32::new(4);
    assert_eq!(
        ParticleRule::new(iterated.clone())
            .unwrap()
            .constraint
            .iterations,
        NonZeroU32::new(4)
    );
    iterated.constraint_options_mut().iterations = NonZeroU32::new(MAX_ITERATIONS + 1);
    assert!(reflect_rule(&iterated, Dimension::Two).is_err());
}

fn custom(id: &str) -> Field {
    Field::Custom(SlotId::new(id).unwrap())
}

/// `normalized_age` is read, never written - derived from the age and the lifetime.
#[test]
fn a_stage_reads_its_normalized_age_and_never_writes_it() {
    let fade = TestRule {
        wgsl: "fn evolve(normalized_age: f32) -> f32 { return 1.0 - normalized_age; }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "normalized_age"}], "returns": {"role": "opacity"}}}]}"#,
    };
    let rule = reflect(fade, &[]).unwrap();
    assert_eq!(
        (rule.stage(SimulationRole::Evolve).unwrap().own_fields()).collect::<Vec<_>>(),
        [&Field::Derived(Derived::NormalizedAge)]
    );
    let writes = TestRule {
        wgsl: "fn evolve() -> f32 { return 0.5; }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "normalized_age"}}}]}"#,
    };
    assert!(reflect(writes, &[]).is_err());
}

/// A stage returning a literal writes a number known at compile time; one computing it does not.
#[test]
fn a_literal_write_is_known_at_compile_time() {
    let constant = TestRule {
        wgsl: r"
struct InitOut { lifetime: f32, opacity: f32 }
fn init() -> InitOut { return InitOut(3.4028235e38, 0.5 * gain()); }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"members": [{"role": "lifetime"}, {"role": "opacity"}]}}}]}"#,
    };
    let rule = reflect(constant, &[GAIN]).unwrap();
    assert_eq!(
        rule.stage(SimulationRole::Init).unwrap().constant_writes,
        vec![(Field::Role(ElementRole::Lifetime), f64::from(f32::MAX))]
    );
    let alone = TestRule {
        wgsl: "fn init() -> f32 { return 3.4028235e38; }",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "lifetime"}}}]}"#,
    };
    assert_eq!(
        reflect(alone, &[])
            .unwrap()
            .stage(SimulationRole::Init)
            .unwrap()
            .constant_writes,
        vec![(Field::Role(ElementRole::Lifetime), f64::from(f32::MAX))]
    );
}

const FADE_TO_ONE: TestRule = TestRule {
    wgsl: "fn evolve() -> f32 { return 1.0; }",
    declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity"}}}]}"#,
};

/// A colour has a space and an alpha its WGSL type does not say: a member of role `color`
/// declares them, or is refused, the error naming the role.
#[test]
fn a_colour_declaring_no_encoding_is_refused() {
    let undeclared = TestRule {
        wgsl: "fn evolve() -> vec4<f32> { return vec4<f32>(1.0); }",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "color"}}}]}"#,
    };
    let error = reflect(undeclared, &[]).unwrap_err().to_string();
    assert!(error.contains("`color`"), "{error}");
}

/// An opacity is a number in a shader: declaring a unit of it is refused.
#[test]
fn a_role_without_an_encoding_choice_declares_none() {
    let declared = TestRule {
        wgsl: FADE_TO_ONE.wgsl,
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"returns": {"role": "opacity", "unit": "Degrees"}}}]}"#,
    };
    assert!(reflect(declared, &[]).is_err());
}

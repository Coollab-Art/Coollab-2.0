use super::*;
use slots::prelude::FrequencyValue;
use slots::{Condition, DeclaredInput, ElementRole, declared_input_slots};
use std::collections::HashSet;
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::Result;

#[test]
fn reads_and_writes_are_the_fields_of_each_stage() {
    let rule = reflect(
        r"
struct InitOut { color: vec4<f32>, phase: f32 }
fn init() -> InitOut { return InitOut(vec4<f32>(1.0), 0.0); }

struct ForceIn { velocity: Vec, phase: f32 }
struct ForceOut { force: Vec }
fn force(p: ForceIn) -> ForceOut { return ForceOut(p.velocity * -strength() * sin(p.phase)); }
",
        &[r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 0.5}"#],
        &["phase"],
    )
    .unwrap();

    let init = rule.stage(StageKind::Init).unwrap();
    assert!(init.input.is_none());
    assert_eq!(init.output.as_ref().unwrap().name, "InitOut");
    assert_eq!(
        init.output.as_ref().unwrap().fields,
        vec![Field::Role(ElementRole::Color), custom("phase")]
    );
    let force = rule.stage(StageKind::Force).unwrap();
    assert_eq!(
        force.input.as_ref().unwrap().fields,
        vec![Field::Role(ElementRole::Velocity), custom("phase")]
    );
    assert_eq!(force.output.as_ref().unwrap().fields, vec![Field::Force]);
    assert_eq!(rule.attributes[0].encodings.len(), 2);
}

#[test]
fn a_rule_supports_each_dimension_its_wgsl_compiles_in() {
    let both = r"
struct Out { velocity: Vec }
fn evolve() -> Out { return Out(Vec() + Vec()); }
";
    let all: Vec<Dimension> = Dimension::iter().collect();
    let dimensions = |wgsl| {
        reflect(wgsl, &[], &[])
            .unwrap()
            .dimensions()
            .collect::<Vec<_>>()
    };
    assert_eq!(dimensions(both), all);
    let only_3d = r"
struct Out { velocity: Vec }
fn evolve() -> Out { return Out(cross(Vec(), Vec())); }
";
    assert_eq!(dimensions(only_3d), vec![Dimension::Three]);
}

#[test]
fn a_misspelt_field_is_refused_at_its_line() {
    let wgsl = r"

struct Out { velocty: Vec }
fn evolve() -> Out { return Out(Vec()); }
";
    let message = reflect(wgsl, &[], &[]).unwrap_err().to_string();
    assert!(message.contains("line 3"), "{message}");
}

#[test]
fn a_role_field_of_the_wrong_type_is_refused() {
    let wgsl = r"
struct Out { opacity: vec2<f32> }
fn evolve() -> Out { return Out(vec2<f32>()); }
";
    assert!(reflect(wgsl, &[], &[]).is_err());
}

#[test]
fn force_is_named_by_the_force_stage_only() {
    let wgsl = r"
struct Out { force: Vec }
fn evolve() -> Out { return Out(Vec()); }
";
    assert!(reflect(wgsl, &[], &[]).is_err());
}

#[test]
fn a_rule_writing_element_id_is_refused() {
    let wgsl = r"
struct Out { element_id: u32 }
fn init() -> Out { return Out(0u); }
";
    assert!(reflect(wgsl, &[], &[]).is_err());
}

/// `size` is computed from `base_size` and `scale`: a stage reads it, never writes it.
#[test]
fn a_rule_reads_size_but_writes_its_parts() {
    let reading = r"
struct In { size: Vec }
struct Out { opacity: f32 }
fn evolve(p: In) -> Out { return Out(p.size.x); }
";
    assert!(reflect(reading, &[], &[]).is_ok());
    let writing = r"
struct Out { size: Vec }
fn init() -> Out { return Out(Vec(0.1)); }
";
    assert!(reflect(writing, &[], &[]).is_err());
    let writing_its_parts = r"
struct Out { base_size: Vec, scale: Vec }
fn init() -> Out { return Out(Vec(0.1), Vec(2.0)); }
";
    assert!(reflect(writing_its_parts, &[], &[]).is_ok());
}

/// Rules branch on the system's shape, whatever it is: the constant is declared to them, and a
/// rule naming it says so, so that only the kernels composing it declare it.
#[test]
fn a_rule_reads_the_particles_shape() {
    let naming = r"
struct Out { opacity: f32 }
fn init() -> Out { return Out(select(1.0, 0.5, PARTICLE_SHAPE_IS_BOX)); }
";
    assert!(reflect(naming, &[], &[]).unwrap().names_shape);
    let not_naming = r"
struct Out { opacity: f32 }
fn init() -> Out { return Out(0.5); }
";
    assert!(!reflect(not_naming, &[], &[]).unwrap().names_shape);
}

#[test]
fn a_custom_attribute_of_two_types_is_refused() {
    let wgsl = r"
struct InitOut { phase: f32 }
fn init() -> InitOut { return InitOut(0.0); }
struct EvolveIn { phase: u32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(f32(p.phase)); }
";
    assert!(reflect(wgsl, &[], &["phase"]).is_err());
}

#[test]
fn a_custom_attribute_named_like_a_role_is_refused() {
    let wgsl = r"
struct Out { color: vec4<f32> }
fn init() -> Out { return Out(vec4<f32>()); }
";
    assert!(reflect(wgsl, &[], &["color"]).is_err());
}

#[test]
fn an_input_named_like_a_toggle_or_a_word_of_wgsl_is_refused() {
    let wgsl = r"
struct Out { color: vec4<f32> }
fn init() -> Out { return Out(vec4<f32>()); }
";
    let toggle = r#"{"id": "drive_color", "type": {"value_type": "Bool"}}"#;
    assert!(reflect(wgsl, &[toggle], &[]).is_err());
    let builtin = r#"{"id": "length", "type": {"value_type": "Number"}}"#;
    assert!(reflect(wgsl, &[builtin], &[]).is_err());
}

#[test]
fn a_stage_with_the_wrong_signature_is_refused_at_its_line() {
    let wgsl = r"

fn kill() -> bool { return true; }
";
    let message = reflect(wgsl, &[], &[]).unwrap_err().to_string();
    assert!(message.contains("line 3"), "{message}");
    assert!(reflect("fn emit_count() -> f32 { return 1.0; }", &[], &[]).is_err());
}

/// A spawner ends through its optional `ended`, a verdict taking nothing;
/// a rule creating no particle has nothing to end.
#[test]
fn a_spawner_may_end() {
    let spawner = "fn emit_count() -> u32 { return 1u; }\n";
    let rule = reflect(
        &format!("{spawner}fn ended() -> bool {{ return true; }}"),
        &[],
        &[],
    );
    assert!(rule.unwrap().stage(StageKind::Ended).is_some());
    assert!(
        reflect(
            &format!("{spawner}fn ended() -> u32 {{ return 1u; }}"),
            &[],
            &[]
        )
        .is_err()
    );
    assert!(reflect("fn ended() -> bool { return true; }", &[], &[]).is_err());
}

/// A rule reads the step's duration through `dt()`, which no input may be
/// named like.
#[test]
fn a_rule_reads_the_step_duration_through_dt() {
    let aging = r"
struct EvolveIn { age: f32 }
struct EvolveOut { age: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.age + dt()); }
";
    assert!(reflect(aging, &[], &[]).is_ok());
    let named_dt = r#"{"id": "dt", "type": {"value_type": "Number"}, "default": 0.5}"#;
    assert!(reflect(aging, &[named_dt], &[]).is_err());
}

/// The random built-ins work in both dimensions, and a stage drawing through a helper draws as
/// one calling them itself; a stage calling none draws nothing.
#[test]
fn a_stage_drawing_random_numbers_is_found_through_its_helpers() {
    let rule = reflect(
        r"
struct InitOut { position: Vec, velocity: Vec }
fn init() -> InitOut {
    return InitOut(random_in_ball() + perpendicular(random_in_box()), random_in_cone(random_direction(), 0.5));
}

fn jitter() -> Vec { return Vec(random()); }
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(jitter()); }

struct EvolveIn { age: f32 }
struct EvolveOut { age: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.age + dt()); }
",
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(rule.dimensions().count(), 2);
    let draws = |kind| rule.stage(kind).unwrap().draws_random;
    assert!(draws(StageKind::Init) && draws(StageKind::Force));
    assert!(!draws(StageKind::Evolve));
    let fade = r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(0.5); }
";
    assert!(reflect(fade, &[], &[]).is_ok());
    let named_random = r#"{"id": "random", "type": {"value_type": "Number"}, "default": 0.5}"#;
    assert!(reflect(fade, &[named_random], &[]).is_err());
}

/// A rule is compiled with the built-ins a kernel declares, helpers included: one naming a
/// function or a global of its own like one of them is refused when read, where it wrote it, not
/// once a kernel composes it - and so is an input named like a helper.
#[test]
fn a_rule_naming_something_like_a_built_in_helper_is_refused() {
    let evolve = r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(0.5); }
";
    for own in [
        "fn random_mix(value: u32) -> u32 { return value; }",
        "var<private> random_state: f32;",
        "fn count_at_rate() -> u32 { return 1u; }",
    ] {
        assert!(
            reflect(&format!("{evolve}{own}"), &[], &[]).is_err(),
            "{own}"
        );
    }
    let named_helper = r#"{"id": "random_mix", "type": {"value_type": "Number"}, "default": 0.5}"#;
    assert!(reflect(evolve, &[named_helper], &[]).is_err());
}

/// A stage reads the inputs its helpers read; a stage of the same rule reading none reads none.
#[test]
fn a_stage_reads_the_inputs_it_calls_through_its_helpers() {
    let rule = reflect(
        r"
fn launch() -> f32 { return speed(); }
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(Vec(launch())); }
struct EvolveIn { age: f32 }
struct EvolveOut { age: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.age + dt()); }
",
        &[r#"{"id": "speed", "type": {"value_type": "Number"}, "default": 1}"#],
        &[],
    )
    .unwrap();
    let reads = |kind| rule.stage(kind).unwrap().reads.clone();
    assert_eq!(
        reads(StageKind::Init),
        HashSet::from([SlotId::new("speed").unwrap()])
    );
    assert!(reads(StageKind::Evolve).is_empty());
}

#[test]
fn a_toggle_is_generated_per_role_written() {
    let wgsl = r"
struct InitOut { color: vec4<f32>, phase: f32 }
fn init() -> InitOut { return InitOut(vec4<f32>(1.0), 0.0); }
struct EvolveOut { color: vec4<f32> }
fn evolve() -> EvolveOut { return EvolveOut(vec4<f32>(0.5)); }
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(Vec()); }
";
    let rule = reflect(wgsl, &[], &["phase"]).unwrap();
    let toggles: Vec<&str> = (rule.inputs(Dimension::Two).unwrap().iter())
        .filter(|input| input.contract.compile_time)
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(toggles, vec!["drive_color"]);
}

const GAIN: &str = r#"{"id": "gain", "type": {"value_type": "Number"}, "default": 1.0}"#;

#[test]
fn a_slot_reaching_a_role_is_used_when_that_role_is_driven() {
    let through_arithmetic = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(vec4<f32>(gain() * 0.5), 1.0); }
";
    assert_eq!(
        gain_used_when(through_arithmetic, &[]),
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
    assert_eq!(
        gain_used_when(through_a_local, &[]),
        Some(toggle("drive_color"))
    );
    let through_a_helper = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn brightened(color: vec4<f32>, amount: f32) -> vec4<f32> { return color * amount; }
fn evolve() -> Out { return Out(brightened(vec4<f32>(1.0), gain()), 1.0); }
";
    assert_eq!(
        gain_used_when(through_a_helper, &[]),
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
    assert_eq!(gain_used_when(wgsl, &[]), Some(either));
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
    assert_eq!(gain_used_when(wgsl, &[]), Some(either));
}

#[test]
fn a_slot_no_toggle_turns_off_is_always_used() {
    let into_kill = r"
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > gain(); }
";
    assert_eq!(gain_used_when(into_kill, &[]), None);
    let into_emit_count = "fn emit_count() -> u32 { return u32(gain()); }";
    assert_eq!(gain_used_when(into_emit_count, &[]), None);
    let into_an_attribute = r"
struct Out { phase: f32, opacity: f32 }
fn init() -> Out { return Out(gain(), 1.0); }
";
    assert_eq!(gain_used_when(into_an_attribute, &["phase"]), None);
    let unread = r"
struct Out { opacity: f32 }
fn init() -> Out { return Out(1.0); }
";
    assert_eq!(gain_used_when(unread, &[]), None);
}

const IMAGE: &str = r#"{"id": "image", "type": {"value_type": "Color", "parameters": [{"id": "position", "type": "Position2D"}], "with_alpha": true}, "space": "LinearSrgb", "alpha": "Straight"}"#;

/// An image is read through `sample_image` and `uv_in_image`, a stage calling either reading it.
#[test]
fn a_stage_sampling_an_image_reads_it() {
    let rule = reflect(
        r"
struct InitIn { position: Vec }
struct InitOut { color: vec4<f32> }
fn init(p: InitIn) -> InitOut { return InitOut(sample_image(uv_in_image(p.position.xy))); }
",
        &[IMAGE],
        &[],
    )
    .unwrap();
    assert_eq!(
        rule.stage(StageKind::Init).unwrap().reads,
        HashSet::from([id("image")])
    );
}

/// What a sample reaches depends on the image and on where it is sampled: a slot giving the uv
/// reaches what the sample reaches.
#[test]
fn a_slot_giving_where_an_image_is_sampled_reaches_what_the_sample_reaches() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(sample_image(vec2<f32>(gain())), 1.0); }
";
    assert_eq!(
        used_when(wgsl, &[GAIN, IMAGE], &[]),
        Some(toggle("drive_color"))
    );
    assert_eq!(
        used_when(wgsl, &[IMAGE, GAIN], &[]),
        Some(toggle("drive_color"))
    );
}

/// An image's generated functions may not clash with another input's.
#[test]
fn an_input_named_like_an_image_function_is_refused() {
    let clashing = r#"{"id": "sample_image", "type": {"value_type": "Number"}, "default": 1.0}"#;
    assert!(reflect(OPACITY_INIT, &[IMAGE, clashing], &[]).is_err());
}

/// An image's id names no function, so it may be a built-in's.
#[test]
fn an_image_may_be_named_like_a_built_in() {
    let named_like_a_built_in = r#"{"id": "dt", "type": {"value_type": "Color", "parameters": [{"id": "position", "type": "Position2D"}], "with_alpha": true}, "space": "LinearSrgb", "alpha": "Straight"}"#;
    assert!(reflect(OPACITY_INIT, &[named_like_a_built_in], &[]).is_ok());
}

const OPACITY_INIT: &str = r"
struct Out { opacity: f32 }
fn init() -> Out { return Out(1.0); }
";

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
        used_when(read_by_a_helper, &GAIN_AND_STRENGTH, &[]),
        Some(toggle("drive_color"))
    );
    let written_by_a_helper = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn set_to_gain(p: ptr<function, f32>) { *p = gain(); }
fn evolve() -> Out { var b = 0.0; set_to_gain(&b); return Out(vec4<f32>(b), strength()); }
";
    assert_eq!(
        used_when(written_by_a_helper, &GAIN_AND_STRENGTH, &[]),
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
        used_when(wgsl, &GAIN_AND_STRENGTH, &[]),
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
    assert_eq!(used_when(wgsl, &GAIN_AND_STRENGTH, &[]), None);
}

#[test]
fn a_struct_literal_stored_in_a_local_keeps_its_fields_apart() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { var out = Out(vec4<f32>(gain()), 1.0); return out; }
";
    assert_eq!(gain_used_when(wgsl, &[]), Some(toggle("drive_color")));
}

#[test]
fn a_hand_written_condition_is_anded_with_the_derived_one() {
    let wgsl = r"
struct Out { color: vec4<f32>, opacity: f32 }
fn evolve() -> Out { return Out(vec4<f32>(gain()), 1.0); }
";
    let gain = r#"{"id": "gain", "type": {"value_type": "Number"}, "used_when": {"IsTrue": "drive_opacity"}}"#;
    let rule = reflect(wgsl, &[gain], &[]).unwrap();
    assert_eq!(
        rule.inputs(Dimension::Two).unwrap()[0].contract.used_when,
        Some(Condition::AllOf(vec![
            toggle("drive_opacity"),
            toggle("drive_color")
        ]))
    );

    let reaching_kill = r"
struct Out { opacity: f32 }
fn evolve() -> Out { return Out(1.0); }
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > gain(); }
";
    let rule = reflect(reaching_kill, &[gain], &[]).unwrap();
    assert_eq!(
        rule.inputs(Dimension::Two).unwrap()[0].contract.used_when,
        Some(toggle("drive_opacity")),
        "a slot always used keeps its hand-written condition alone"
    );
}

fn gain_used_when(wgsl: &str, attributes: &[&str]) -> Option<Condition> {
    used_when(wgsl, &[GAIN], attributes)
}

/// The first input's derived condition.
fn used_when(wgsl: &str, inputs: &[&str], attributes: &[&str]) -> Option<Condition> {
    let rule = reflect(wgsl, inputs, attributes).unwrap();
    rule.inputs(Dimension::Two).unwrap()[0]
        .contract
        .used_when
        .clone()
}

fn toggle(id: &str) -> Condition {
    Condition::IsTrue(SlotId::new(id).unwrap())
}

#[test]
fn write_modes_name_attributes_the_rule_writes_and_never_force() {
    let wgsl = r"
struct Out { scale: Vec, age: f32 }
fn evolve() -> Out { return Out(Vec(0.99), 0.1); }
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(Vec()); }
";
    let mut good = source(wgsl, &[], &[]);
    good.multiply = vec![id("scale")];
    good.add = vec![id("age")];
    let rule = reflect_rule(&good).unwrap();
    assert_eq!(
        rule.write_mode(&Field::SizePart(SizePart::Scale)),
        WriteMode::Multiply
    );
    assert_eq!(
        rule.write_mode(&Field::Role(ElementRole::Age)),
        WriteMode::Add
    );

    for (multiply, add) in [
        (vec![id("force")], vec![]),
        (vec![id("scale")], vec![id("scale")]),
        (vec![id("opacity")], vec![]),
    ] {
        let mut bad = source(wgsl, &[], &[]);
        bad.multiply = multiply;
        bad.add = add;
        assert!(reflect_rule(&bad).is_err());
    }
}

#[test]
fn hard_is_for_a_rule_defining_constrain() {
    let mut not_a_constraint = source(
        r"
struct Out { opacity: f32 }
fn evolve() -> Out { return Out(1.0); }
",
        &[],
        &[],
    );
    not_a_constraint.hard = true;
    assert!(reflect_rule(&not_a_constraint).is_err());
    let mut wrap = source(
        r"
struct In { position: Vec }
struct Out { position: Vec }
fn constrain(p: In) -> Out { return Out(fract(p.position)); }
",
        &[],
        &[],
    );
    wrap.hard = true;
    assert!(reflect_rule(&wrap).unwrap().hard);
}

#[test]
fn a_minimum_rate_is_a_positive_frequency() {
    let mut rule = source(
        r"
struct Out { opacity: f32 }
fn evolve() -> Out { return Out(1.0); }
",
        &[],
        &[],
    );
    for refused in [0.0, -60.0, f64::INFINITY, f64::NAN] {
        rule.min_rate = Some(FrequencyValue(refused));
        assert!(reflect_rule(&rule).is_err(), "{refused}");
    }
    rule.min_rate = Some(FrequencyValue(60.0));
    assert_eq!(
        reflect_rule(&rule).unwrap().min_rate,
        Some(FrequencyValue(60.0))
    );
}

fn reflect(wgsl: &str, inputs: &[&str], attributes: &[&str]) -> Result<ReflectedRule> {
    reflect_rule(&source(wgsl, inputs, attributes))
}

fn source(wgsl: &str, inputs: &[&str], attributes: &[&str]) -> ParticleRuleSource {
    let declared: Vec<DeclaredInput> =
        serde_json::from_str(&format!("[{}]", inputs.join(","))).unwrap();
    ParticleRuleSource {
        wgsl: wgsl.to_owned(),
        inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
        attributes: attributes
            .iter()
            .map(|attribute| DeclaredAttribute::custom(id(attribute), false))
            .chain(crate::particles::declared_roles_of(wgsl))
            .collect(),
        multiply: Vec::new(),
        add: Vec::new(),
        hard: false,
        min_rate: None,
        needs: Vec::new(),
        iterations: None,
    }
}

fn id(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

/// A Boids-like neighbour rule: `interact` reads both particles' positions, its sum taken by
/// `force`.
const NEIGHBORLY: &str = r"
struct InteractIn { position: Vec, velocity: Vec }
struct Neighborhood { offset: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Neighborhood {
    return Neighborhood(other.position - p.position, 1.0);
}
struct ForceIn { velocity: Vec }
struct ForceOut { force: Vec }
fn force(p: ForceIn, neighbors: Neighborhood) -> ForceOut {
    return ForceOut(neighbors.offset / max(neighbors.count, 1.0) - p.velocity);
}
";

fn neighbor_rule(wgsl: &str, needs: &[&str]) -> Result<ReflectedRule> {
    let mut source = source(wgsl, &[RADIUS_INPUT], &[]);
    source.needs = (needs.iter())
        .map(|radius| Need::Neighbors {
            reach: NeighborReach::Radius(id(radius)),
        })
        .collect();
    reflect_rule(&source)
}

/// `interact` is reflected like a stage - it reads its input struct's fields - its sum by name
/// and fields, taken by `force`; the radius it needs is used whatever its stages do with it.
#[test]
fn interact_reads_its_input_and_force_takes_its_sum() {
    let rule = neighbor_rule(NEIGHBORLY, &["radius"]).unwrap();
    let interact = rule.stage(StageKind::Interact).unwrap();
    assert_eq!(
        interact.input.as_ref().unwrap().fields,
        vec![
            Field::Role(ElementRole::Position),
            Field::Role(ElementRole::Velocity)
        ]
    );
    assert!(interact.output.is_none());
    let neighbors = rule.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, StageKind::Force);
    assert_eq!(neighbors.sum.fields, ["offset", "count"]);
    let radius = &rule.inputs(Dimension::Two).unwrap()[0];
    assert_eq!(radius.contract.used_when, None);
}

/// Every way `needs`, `interact` and the stages taking its sum can disagree is the author's
/// error: `interact` without `needs`, `needs` without `interact`, a radius naming no input,
/// neighbours needed twice, a sum no stage takes, two stages taking it, one taking something
/// else, a sum whose field does not add up.
#[test]
fn neighbor_rules_that_disagree_with_themselves_are_refused() {
    assert!(neighbor_rule(NEIGHBORLY, &["radius"]).is_ok());
    assert!(neighbor_rule(NEIGHBORLY, &[]).is_err());
    let untaken = NEIGHBORLY
        .replace(
            "fn force(p: ForceIn, neighbors: Neighborhood)",
            "fn force(p: ForceIn)",
        )
        .replace("neighbors.offset / max(neighbors.count, 1.0) - ", "");
    assert!(neighbor_rule(&untaken, &["radius"]).is_err());
    let no_interact = untaken.replace("fn interact(", "fn helper(");
    assert!(neighbor_rule(&no_interact, &["radius"]).is_err());
    assert!(neighbor_rule(NEIGHBORLY, &["speed"]).is_err());
    assert!(neighbor_rule(NEIGHBORLY, &["radius", "radius"]).is_err());
    let twice = format!(
        "{NEIGHBORLY}
struct ConstrainOut {{ opacity: f32 }}
fn constrain(p: ForceIn, neighbors: Neighborhood) -> ConstrainOut {{ return ConstrainOut(neighbors.count); }}
"
    );
    assert!(neighbor_rule(&twice, &["radius"]).is_err());
    let something_else = NEIGHBORLY
        .replace("neighbors: Neighborhood)", "neighbors: ForceIn)")
        .replace(
            "neighbors.offset / max(neighbors.count, 1.0) - p.velocity",
            "neighbors.velocity",
        );
    assert!(neighbor_rule(&something_else, &["radius"]).is_err());
    let unsummable = NEIGHBORLY
        .replace("count: f32 }", "count: f32, near: bool }")
        .replace("p.position, 1.0)", "p.position, 1.0, true)");
    assert!(neighbor_rule(&unsummable, &["radius"]).is_err());
}

/// A collision-like neighbour rule: `interact` reads both particles' positions and sizes, its sum
/// taken by `constrain`.
const PUSHED_APART: &str = r"
struct InteractIn { position: Vec, size: Vec }
struct Push { push: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Push {
    return Push(p.position - other.position, 1.0);
}
struct ConstrainIn { position: Vec }
struct ConstrainOut { position: Vec }
fn constrain(p: ConstrainIn, neighbors: Push) -> ConstrainOut {
    return ConstrainOut(p.position + neighbors.push / max(neighbors.count, 1.0));
}
";

/// `constrain` takes the sum of `interact` as `force` does, over the neighbours within a radius
/// or those the particle may touch.
#[test]
fn constrain_takes_the_sum_over_the_neighbors_within_a_radius_or_touching() {
    let within_radius = neighbor_rule(PUSHED_APART, &["radius"]).unwrap();
    let neighbors = within_radius.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, StageKind::Constrain);
    assert_eq!(neighbors.reach, NeighborReach::Radius(id("radius")));

    let mut touching = source(PUSHED_APART, &[], &[]);
    touching.needs = vec![touching_neighbors()];
    let touching = reflect_rule(&touching).unwrap();
    let neighbors = touching.neighbors.as_ref().unwrap();
    assert_eq!(neighbors.sum_taker, StageKind::Constrain);
    assert_eq!(neighbors.reach, NeighborReach::Touching);

    let mut twice = source(PUSHED_APART, &[RADIUS_INPUT], &[]);
    twice.needs = vec![touching_neighbors(), neighbors_within_radius().remove(0)];
    assert!(reflect_rule(&twice).is_err());
}

/// A rule asks for its constraints to be iterated only if it constrains, at least once.
#[test]
fn iterations_are_for_a_rule_defining_constrain() {
    let mut iterated = source(PUSHED_APART, &[RADIUS_INPUT], &[]);
    iterated.needs = neighbors_within_radius();
    iterated.iterations = NonZeroU32::new(4);
    assert_eq!(
        reflect_rule(&iterated).unwrap().iterations,
        NonZeroU32::new(4)
    );
    iterated.iterations = NonZeroU32::new(MAX_ITERATIONS + 1);
    assert!(reflect_rule(&iterated).is_err());

    let mut not_a_constraint = source(
        r"
struct Out { opacity: f32 }
fn evolve() -> Out { return Out(1.0); }
",
        &[],
        &[],
    );
    not_a_constraint.iterations = NonZeroU32::new(4);
    assert!(reflect_rule(&not_a_constraint).is_err());
}

fn custom(id: &str) -> Field {
    Field::Custom(SlotId::new(id).unwrap())
}

/// `normalized_age` is read, never written - derived from the age and the lifetime.
#[test]
fn a_stage_reads_its_normalized_age_and_never_writes_it() {
    let fade = r"
struct EvolveIn { normalized_age: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(1.0 - p.normalized_age); }
";
    let rule = reflect(fade, &[], &[]).unwrap();
    let input = rule
        .stage(StageKind::Evolve)
        .unwrap()
        .input
        .as_ref()
        .unwrap();
    assert_eq!(input.fields, vec![Field::Derived(Derived::NormalizedAge)]);
    let writes = r"
struct EvolveOut { normalized_age: f32 }
fn evolve() -> EvolveOut { return EvolveOut(0.5); }
";
    assert!(reflect(writes, &[], &[]).is_err());
    assert!(reflect(fade, &[], &["normalized_age"]).is_err());
}

/// A stage returning a literal writes a number known at compile time; one computing it does not.
#[test]
fn a_literal_write_is_known_at_compile_time() {
    let constant = r"
struct InitOut { lifetime: f32, opacity: f32 }
fn init() -> InitOut { return InitOut(3.4028235e38, 0.5 * dt()); }
";
    let rule = reflect(constant, &[], &[]).unwrap();
    assert_eq!(
        rule.stage(StageKind::Init).unwrap().constant_writes,
        vec![(Field::Role(ElementRole::Lifetime), f64::from(f32::MAX))]
    );
}

const TINT: &str = r"
struct EvolveOut { color: vec4<f32> }
fn evolve() -> EvolveOut { return EvolveOut(vec4<f32>(1.0)); }
";

const FADE_TO_ONE: &str = r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(1.0); }
";

/// A colour has a space and an alpha its WGSL type does not say: a rule naming `color` declares
/// them, or is refused, the error naming the field.
#[test]
fn a_rule_naming_a_colour_it_declares_no_encoding_of_is_refused() {
    let mut undeclared = source(TINT, &[], &[]);
    undeclared.attributes.clear();
    let error = reflect_rule(&undeclared).unwrap_err().to_string();
    assert!(error.contains("`color`"), "{error}");
    assert!(reflect_rule(&source(TINT, &[], &[])).is_ok());
}

#[test]
fn a_declared_role_no_stage_names_or_a_public_one_is_refused() {
    let mut unread = source(FADE_TO_ONE, &[], &[]);
    unread.attributes = declared_roles_of("color: ");
    assert!(reflect_rule(&unread).is_err());
    let mut public = source(TINT, &[], &[]);
    public.attributes[0].public = true;
    assert!(reflect_rule(&public).is_err());
}

/// An opacity is a number in a shader: declaring a unit of it is refused.
#[test]
fn a_role_without_an_encoding_choice_declares_none() {
    let mut declared = source(FADE_TO_ONE, &[], &[]);
    declared.attributes = vec![DeclaredAttribute {
        unit: Some(slots::AngleUnit::Degrees),
        ..DeclaredAttribute::custom(ElementRole::Opacity.slot_id(), false)
    }];
    assert!(reflect_rule(&declared).is_err());
}

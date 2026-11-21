use super::*;
use slots::{DeclaredInput, ElementRole, declared_input_slots};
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
        &[r#"{"id": "strength", "type": {"kind": "Number"}, "default": 0.5}"#],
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
    assert_eq!(reflect(both, &[], &[]).unwrap().dimensions, all);
    let only_3d = r"
struct Out { velocity: Vec }
fn evolve() -> Out { return Out(cross(Vec(), Vec())); }
";
    assert_eq!(
        reflect(only_3d, &[], &[]).unwrap().dimensions,
        vec![Dimension::Three]
    );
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
    let toggle = r#"{"id": "drive_color", "type": {"kind": "Bool"}}"#;
    assert!(reflect(wgsl, &[toggle], &[]).is_err());
    let builtin = r#"{"id": "length", "type": {"kind": "Number"}}"#;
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
    let toggles: Vec<&str> = (rule.inputs.iter())
        .filter(|input| input.contract.compile_time)
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(toggles, vec!["drive_color"]);
}

fn reflect(wgsl: &str, inputs: &[&str], attributes: &[&str]) -> Result<ReflectedRule> {
    let declared: Vec<DeclaredInput> =
        serde_json::from_str(&format!("[{}]", inputs.join(","))).unwrap();
    reflect_rule(&ParticleRuleSource {
        wgsl: wgsl.to_owned(),
        inputs: declared_input_slots(&declared).unwrap(),
        attributes: attributes
            .iter()
            .map(|id| DeclaredAttribute {
                id: SlotId::new(*id).unwrap(),
                public: false,
            })
            .collect(),
    })
}

fn custom(id: &str) -> Field {
    Field::Custom(SlotId::new(id).unwrap())
}

use super::*;
use crate::data_graph::DataNode;
use crate::gpu_helpers::DtnAllInOneComputePass;
use crate::ir::*;
use crate::shader_interface::TextureReads;
use crate::test_utils::codegen_blocking;
use slots::prelude::IntegerValue;
use slots::{Accepts, Encoding, FloatWidth};

const PRELUDE: &str = r"
struct Settings { gravity: f32 }
@group(0) @binding(0) var<storage, read> heights: array<f32>;
@group(0) @binding(1) var<storage, read_write> speeds: array<f32>;
fn scaled(value: vec2f, factor: f32) -> vec2f { return value * factor; }
";

const GRAVITY: &str = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out {
    let settings = Settings(9.81);
    return Out(scaled(vec2f(0., -1.), settings.gravity));
}
";

const WIND: &str = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(vec2f(p.position.y, 0.)); }
";

/// Calls `force` of each part, in order, on every particle.
fn entry_calling(forces: &[&PartNames]) -> String {
    let calls: String = forces
        .iter()
        .map(|names| {
            let force = names.of("force").unwrap();
            let input = names.of("In").unwrap();
            format!("speeds[id.x] += {force}({input}(vec2f(0., heights[id.x]))).velocity.y;\n")
        })
        .collect();
    format!(
        "@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3u) {{\n{calls}}}\n"
    )
}

fn compose(parts: &[&str]) -> Result<String> {
    let mut composer = WgslComposer::new(PRELUDE)?;
    let names = parts
        .iter()
        .map(|part| composer.add_part(part))
        .collect::<Result<Vec<_>>>()?;
    composer.finish(&entry_calling(&names.iter().collect::<Vec<_>>()))
}

fn count(text: &str, pattern: &str) -> usize {
    text.matches(pattern).count()
}

#[test]
fn two_parts_declaring_the_same_names_compose() {
    let wgsl = compose(&[GRAVITY, WIND]).unwrap();
    assert!(naga::front::wgsl::parse_str(&wgsl).is_ok(), "{wgsl}");
    assert!(
        wgsl.contains("p0_force") && wgsl.contains("p1_force"),
        "{wgsl}"
    );
}

#[test]
fn the_composed_shader_codegens_through_a_compute_pass() {
    let wgsl = compose(&[GRAVITY, WIND]).unwrap();
    let mut graph = IrGraph::new();
    let mut pass = DtnAllInOneComputePass::new(
        &wgsl,
        TextureReads::All(Accepts::only(Encoding::SRGB_U8_STRAIGHT)),
    )
    .unwrap();
    pass.invocation_count_x
        .connect(graph.add_node(DtnConstant::new(IntegerValue(64))));
    for name in ["heights", "speeds"] {
        let buffer = {
            let mut buffer = DtnZeroedBuffer::new(Encoding::Number(FloatWidth::F32)).unwrap();
            buffer
                .length
                .connect(graph.add_node(DtnConstant::new(IntegerValue(256))));
            graph.add_node(buffer)
        };
        pass.input_pin(name).unwrap().connect(buffer).unwrap();
    }
    let pass = graph.add_node(pass).unwrap();
    graph.set_output(pass.output_pin_named("speeds").unwrap());
    assert!(codegen_blocking(&graph).is_ok());
}

#[test]
fn the_prelude_is_declared_once() {
    let wgsl = compose(&[GRAVITY, GRAVITY]).unwrap();
    assert_eq!(count(&wgsl, "fn scaled("), 1, "{wgsl}");
    assert_eq!(count(&wgsl, "struct Settings "), 1, "{wgsl}");
}

#[test]
fn a_part_redefining_a_prelude_name_is_refused() {
    let part = "fn scaled(value: vec2f, factor: f32) -> vec2f { return value; }";
    assert!(WgslComposer::new(PRELUDE).unwrap().add_part(part).is_err());
}

#[test]
fn a_part_with_a_binding_is_refused() {
    let part = "@group(1) @binding(0) var<uniform> gain: f32;\nfn force() -> f32 { return gain; }";
    assert!(WgslComposer::new(PRELUDE).unwrap().add_part(part).is_err());
}

#[test]
fn a_part_with_an_entry_point_is_refused() {
    let part = "@compute @workgroup_size(1) fn main() {}";
    assert!(WgslComposer::new(PRELUDE).unwrap().add_part(part).is_err());
}

#[test]
fn a_parse_error_names_the_part_s_own_line() {
    let part = "fn force() -> f32 {\n    return 1.;\n}\nfn broken( {}\n";
    let message = WgslComposer::new(PRELUDE)
        .unwrap()
        .add_part(part)
        .err()
        .unwrap()
        .to_string();
    assert!(message.contains("wgsl:4:"), "{message}");
}

#[test]
fn helpers_ending_with_a_digit_and_calling_each_other_compose() {
    let part = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn noise2(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(12.9898, 78.233))) * 43758.5453); }
fn swirl(p: vec2f) -> vec2f { return vec2f(noise2(p), noise2(p.yx)); }
fn force(p: In) -> Out { return Out(swirl(p.position)); }
";
    let wgsl = compose(&[part]).unwrap();
    assert!(naga::front::wgsl::parse_str(&wgsl).is_ok(), "{wgsl}");
}

#[test]
fn a_part_function_nothing_calls_is_compacted_away() {
    let part = format!("{GRAVITY}\nfn init(p: In) -> Out {{ return Out(vec2f(1.)); }}");
    let wgsl = compose(&[&part]).unwrap();
    assert!(!wgsl.contains("p0_init"), "{wgsl}");
}

#[test]
fn a_part_composes_in_two_composers() {
    for _ in 0..2 {
        assert!(compose(&[GRAVITY]).is_ok());
    }
}

#[test]
fn part_names_refuse_an_unknown_name_and_one_the_writer_would_alter() {
    let part = format!("{GRAVITY}\nfn noise2(p: vec2f) -> f32 {{ return p.x; }}");
    let names = WgslComposer::new(PRELUDE).unwrap().add_part(&part).unwrap();
    assert!(names.of("force").is_ok());
    assert!(names.of("missing").is_err());
    assert!(names.of("noise2").is_err());
    assert!(names.of("scaled").is_err());
}

#[test]
fn a_prelude_name_the_writer_would_alter_is_refused() {
    assert!(WgslComposer::new("fn helper2() -> f32 { return 1.; }").is_err());
}

#[test]
fn a_part_using_a_predeclared_type_composes() {
    let part = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { let split = modf(p.position); return Out(split.fract); }
";
    let wgsl = compose(&[part, part]).unwrap();
    assert!(naga::front::wgsl::parse_str(&wgsl).is_ok(), "{wgsl}");
}

#[test]
fn a_part_constant_and_global_are_renamed_apart() {
    let part = r"
const STRENGTH: f32 = 2.;
var<private> seed: f32;
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { seed += 1.; return Out(p.position * STRENGTH * seed); }
";
    let wgsl = compose(&[part, part]).unwrap();
    assert!(naga::front::wgsl::parse_str(&wgsl).is_ok(), "{wgsl}");
}

use super::*;
use crate::gpu_helpers::HirAllInOneComputePass;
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

#[test]
fn two_parts_declaring_the_same_names_compose() {
    assert!(compose(&[GRAVITY, WIND]).is_ok());
}

#[test]
fn the_composed_shader_codegens_through_a_compute_pass() {
    let wgsl = compose(&[GRAVITY, WIND]).unwrap();
    let mut graph = IrGraph::new();
    let mut pass = HirAllInOneComputePass::new(
        &wgsl,
        TextureReads::All(Accepts::only(Encoding::SRGB_U8_STRAIGHT)),
    )
    .unwrap();
    pass.invocation_count_x
        .connect(graph.add_node(HirConstant::new(IntegerValue(64))));
    for name in ["heights", "speeds"] {
        let buffer = {
            let buffer = HirZeroedBuffer::new(
                Encoding::Number(FloatWidth::F32),
                BufferLengthSlot::count(graph.add_node(HirConstant::new(IntegerValue(256)))),
            )
            .unwrap();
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
    assert_eq!(wgsl.matches("fn scaled(").count(), 1, "{wgsl}");
    assert_eq!(wgsl.matches("struct Settings ").count(), 1, "{wgsl}");
}

#[test]
fn a_part_redefining_a_prelude_name_is_refused() {
    let part = "fn scaled(value: vec2f, factor: f32) -> vec2f { return value; }";
    assert!(
        WgslComposer::new(PRELUDE)
            .unwrap()
            .add_part(part, &[])
            .is_err()
    );
}

#[test]
fn a_part_declaring_shader_interface_is_refused() {
    for part in [
        "@group(1) @binding(0) var<uniform> gain: f32;\nfn force() -> f32 { return gain; }",
        "@compute @workgroup_size(1) fn main() {}",
        "override gain: f32 = 1.;\nfn force() -> f32 { return gain; }",
    ] {
        assert!(
            WgslComposer::new(PRELUDE)
                .unwrap()
                .add_part(part, &[])
                .is_err(),
            "{part}"
        );
    }
}

#[test]
fn a_prelude_a_part_could_not_come_before_is_refused() {
    assert!(WgslComposer::new("enable f16;\nfn helper() -> f16 { return 1h; }").is_err());
}

#[test]
fn a_parse_error_names_the_line_in_the_part() {
    let part = "fn force() -> f32 {\n    return 1.;\n}\nfn broken( {}\n";
    let message = WgslComposer::new(PRELUDE)
        .unwrap()
        .add_part(part, &[])
        .err()
        .unwrap()
        .to_string();
    assert!(message.contains("wgsl:4:"), "{message}");
}

#[test]
fn names_the_writer_alters_are_given_as_written() {
    let part = r"
struct In { position: vec2f }
struct Out { velocity2: vec2f }
fn noise2(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(12.9898, 78.233))) * 43758.5453); }
fn swirl(p: vec2f) -> vec2f { return vec2f(noise2(p), noise2(p.yx)); }
fn force_(p: In) -> Out { return Out(swirl(p.position)); }
";
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let names = composer.add_part(part, &[]).unwrap();
    let wgsl = composer.finish(|written| {
        Ok(format!(
            "@compute @workgroup_size(1)\nfn main() {{ {speeds}[0] = {force}({input}(vec2f({noise}(vec2f(0.))))).{velocity}.y; }}",
            speeds = written.prelude_item("speeds")?,
            force = written.part_item(&names, "force_")?,
            input = written.part_item(&names, "In")?,
            noise = written.part_item(&names, "noise2")?,
            velocity = written.part_member(&names, "Out", "velocity2")?,
        ))
    });
    assert!(wgsl.is_ok(), "{:?}", wgsl.err());
}

#[test]
fn a_part_argument_named_like_a_binding_leaves_the_binding_its_name() {
    let part = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(heights: In) -> Out { var speeds = heights.position; return Out(speeds); }
";
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let names = composer.add_part(part, &[]).unwrap();
    let composed = composer
        .finish(|written| entry_calling(written, &[names]))
        .unwrap();
    assert_eq!(composed.binding("speeds").unwrap(), "speeds");
}

/// A pass dispatching the shader names its pins by what the shader binds: the names naga's writer
/// gives, a trailing digit included.
#[test]
fn a_binding_and_a_member_the_writer_renames_are_given_by_their_written_names() {
    let prelude = r"
struct Parameters { scale2: f32 }
@group(0) @binding(0) var<uniform> parameters: Parameters;
@group(0) @binding(1) var<storage, read_write> phase2: array<f32>;
";
    let composer = WgslComposer::new(prelude).unwrap();
    let composed = composer
        .finish(|written| {
            Ok(format!(
                "@compute @workgroup_size(1)\nfn main() {{ {phase}[0] = parameters.{scale}; }}\n",
                phase = written.prelude_item("phase2")?,
                scale = written.prelude_member("Parameters", "scale2")?,
            ))
        })
        .unwrap();
    let mut pass = HirAllInOneComputePass::new(&composed.wgsl, TextureReads::NONE).unwrap();
    assert!(pass.input_pin(composed.binding("phase2").unwrap()).is_ok());
    assert!(
        pass.input_pin(composed.member("Parameters", "scale2").unwrap())
            .is_ok()
    );
}

#[test]
fn a_part_function_nothing_calls_is_compacted_away() {
    let part = format!("{GRAVITY}\nfn init(p: In) -> Out {{ return Out(vec2f(1.)); }}");
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let names = composer.add_part(&part, &[]).unwrap();
    let mut init = String::new();
    let wgsl = composer
        .finish(|written| {
            init = written.part_item(&names, "init")?.to_owned();
            entry_calling(written, &[names])
        })
        .unwrap()
        .wgsl;
    assert!(!wgsl.contains(&format!("fn {init}(")), "{wgsl}");
}

#[test]
fn an_item_the_part_does_not_declare_has_no_name() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let names = composer.add_part(GRAVITY, &[]).unwrap();
    let result = composer.finish(|written| {
        assert!(written.part_item(&names, "missing").is_err());
        assert!(written.part_item(&names, "scaled").is_err());
        assert!(written.part_member(&names, "Out", "missing").is_err());
        entry_calling(written, &[names])
    });
    assert!(result.is_ok());
}

#[test]
fn a_part_using_a_predeclared_type_composes() {
    let part = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { let split = modf(p.position); return Out(split.fract); }
";
    assert!(compose(&[part, part]).is_ok());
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
    assert!(compose(&[part, part]).is_ok());
}

const DISK: &str = "fn distance(p: vec2f) -> f32 { return length(p) - 1.; }";

const SQUARE: &str = "fn distance(p: vec2f) -> f32 { let q = abs(p); return max(q.x, q.y) - 1.; }";

/// Calls the function bound to `shape`, which it does not declare.
const OUTLINE: &str = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(vec2f(abs(shape(p.position)), 0.)); }
";

#[test]
fn a_part_calls_the_function_bound_to_a_name() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let disk = composer.add_part(DISK, &[]).unwrap();
    let outline = composer
        .add_part(OUTLINE, &[("shape", disk.function("distance").unwrap())])
        .unwrap();
    let mut distance = String::new();
    let wgsl = composer
        .finish(|written| {
            distance = written.part_item(&disk, "distance")?.to_owned();
            entry_calling(written, &[outline])
        })
        .unwrap()
        .wgsl;
    assert!(wgsl.contains(&format!("{distance}(")), "{wgsl}");
    assert!(!wgsl.contains("shape"), "{wgsl}");
}

#[test]
fn a_part_with_the_same_bindings_is_shared_and_with_others_copied() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let disk = composer.add_part(DISK, &[]).unwrap();
    let square = composer.add_part(SQUARE, &[]).unwrap();
    let mut outline = |shape: &PartNames| {
        composer
            .add_part(OUTLINE, &[("shape", shape.function("distance").unwrap())])
            .unwrap()
    };
    let (of_disk, of_disk_again, of_square) = (outline(&disk), outline(&disk), outline(&square));
    let result = composer.finish(|written| {
        let force = |part| written.part_item(part, "force").unwrap().to_owned();
        assert_eq!(force(&of_disk), force(&of_disk_again));
        assert_ne!(force(&of_disk), force(&of_square));
        entry_calling(written, &[of_disk.clone(), of_square.clone()])
    });
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn a_call_of_the_wrong_type_is_refused() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let disk = composer.add_part(DISK, &[]).unwrap();
    let part = "fn force() -> f32 { return shape(1.); }";
    assert!(
        composer
            .add_part(part, &[("shape", disk.function("distance").unwrap())])
            .is_err()
    );
}

#[test]
fn a_function_whose_signature_holds_a_part_s_own_struct_is_refused() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let gravity = composer.add_part(GRAVITY, &[]).unwrap();
    assert!(
        composer
            .add_part(OUTLINE, &[("shape", gravity.function("force").unwrap())])
            .is_err()
    );
}

fn compose(parts: &[&str]) -> Result<String> {
    let mut composer = WgslComposer::new(PRELUDE)?;
    let names = parts
        .iter()
        .map(|part| composer.add_part(part, &[]))
        .collect::<Result<Vec<_>>>()?;
    Ok(composer
        .finish(|written| entry_calling(written, &names))?
        .wgsl)
}

/// Adds each part's `force`, in order, to every speed.
fn entry_calling(written: &WrittenNames, parts: &[PartNames]) -> Result<String> {
    let mut calls = String::new();
    for part in parts {
        calls += &format!(
            "speeds[id.x] += {force}({input}(vec2f(0., heights[id.x]))).{velocity}.y;\n",
            force = written.part_item(part, "force")?,
            input = written.part_item(part, "In")?,
            velocity = written.part_member(part, "Out", "velocity")?,
        );
    }
    Ok(format!(
        "@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3u) {{\n{calls}}}\n"
    ))
}

use super::*;
use crate::gpu_helpers::HirAllInOneComputePass;
use crate::ir::*;
use crate::shader_interface::TextureReads;
use crate::test_utils::codegen_blocking;
use slots::prelude::IntegerValue;
use slots::{Accepts, Encoding, FloatWidth};
use std::sync::Arc;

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
            .add_part(part, &[], &CodeEnvironment::none())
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
                .add_part(part, &[], &CodeEnvironment::none())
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
        .add_part(part, &[], &CodeEnvironment::none())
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
    let names = composer
        .add_part(part, &[], &CodeEnvironment::none())
        .unwrap();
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
    let names = composer
        .add_part(part, &[], &CodeEnvironment::none())
        .unwrap();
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
    let names = composer
        .add_part(&part, &[], &CodeEnvironment::none())
        .unwrap();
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
    let names = composer
        .add_part(GRAVITY, &[], &CodeEnvironment::none())
        .unwrap();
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
    let disk = composer
        .add_part(DISK, &[], &CodeEnvironment::none())
        .unwrap();
    let outline = composer
        .add_part(
            OUTLINE,
            &[("shape", disk.function("distance").unwrap())],
            &CodeEnvironment::none(),
        )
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
    let disk = composer
        .add_part(DISK, &[], &CodeEnvironment::none())
        .unwrap();
    let square = composer
        .add_part(SQUARE, &[], &CodeEnvironment::none())
        .unwrap();
    let mut outline = |shape: &PartNames| {
        composer
            .add_part(
                OUTLINE,
                &[("shape", shape.function("distance").unwrap())],
                &CodeEnvironment::none(),
            )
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
    let disk = composer
        .add_part(DISK, &[], &CodeEnvironment::none())
        .unwrap();
    let part = "fn force() -> f32 { return shape(1.); }";
    assert!(
        composer
            .add_part(
                part,
                &[("shape", disk.function("distance").unwrap())],
                &CodeEnvironment::none()
            )
            .is_err()
    );
}

/// The caller cannot name the struct, but uses it.
#[test]
fn a_part_calls_a_function_returning_another_part_s_struct() {
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let hit = "struct Hit { distance: f32 }\nfn hit(p: vec2f) -> Hit { return Hit(length(p)); }";
    let hit = composer
        .add_part(hit, &[], &CodeEnvironment::none())
        .unwrap();
    let part = r"
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(vec2f(shape(p.position).distance, 0.)); }
";
    let outline = composer
        .add_part(
            part,
            &[("shape", hit.function("hit").unwrap())],
            &CodeEnvironment::none(),
        )
        .unwrap();
    let composed = composer.finish(|written| entry_calling(written, &[outline]));
    assert!(composed.is_ok(), "{:?}", composed.err());
}

fn compose(parts: &[&str]) -> Result<String> {
    let modules: &dyn ModuleResolver = &NoModules;
    compose_importing(
        &parts
            .iter()
            .map(|part| (*part, modules))
            .collect::<Vec<_>>(),
    )
}

/// Composes each part, importing through its resolver, and validates the composed shader.
fn compose_importing(parts: &[(&str, &dyn ModuleResolver)]) -> Result<String> {
    let mut composer = WgslComposer::new(PRELUDE)?;
    let names = parts
        .iter()
        .map(|(part, modules)| composer.add_part(part, &[], &CodeEnvironment::new(*modules, None)))
        .collect::<Result<Vec<_>>>()?;
    let wgsl = composer
        .finish(|written| entry_calling(written, &names))?
        .wgsl;
    parse_validated_wgsl(&wgsl, "the composed shader")?;
    Ok(wgsl)
}

/// Modules by path, each importing through the same ones.
struct TestModules(HashMap<&'static str, &'static str>);

impl TestModules {
    fn new(modules: &[(&'static str, &'static str)]) -> Self {
        Self(modules.iter().copied().collect())
    }
}

impl ModuleResolver for TestModules {
    fn resolve(
        &self,
        path: &ModulePath,
        _: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        Ok(self
            .0
            .get(path.to_string().as_str())
            .map(|wgsl| ResolvedModule {
                wgsl: Arc::from(*wgsl),
                imports: Box::new(self),
            }))
    }
}

/// The functions the composed shader declares whose name holds `name`.
fn functions_named(wgsl: &str, name: &str) -> usize {
    (wgsl.lines())
        .filter(|line| {
            line.starts_with("fn ")
                && line
                    .split('(')
                    .next()
                    .is_some_and(|start| start.contains(name))
        })
        .count()
}

const SHAPES: &str = r"
fn circle(p: vec2f) -> f32 { return length(p) - radius(); }
fn square(p: vec2f) -> f32 { let q = abs(p); return max(q.x, q.y) - radius(); }
fn radius() -> f32 { return 0.5; }
";

/// Calls `circle` from `user::shapes`, a line below its imports.
const CIRCLE_FORCE: &str = r"import user::shapes::circle;
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(vec2f(circle(p.position), 0.)); }
";

const RING_FORCE: &str = r"import user::shapes::{circle as round};
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(vec2f(abs(round(p.position)), 1.)); }
";

#[test]
fn a_module_imported_by_two_parts_is_present_once() {
    let modules = TestModules::new(&[("user::shapes", SHAPES)]);
    let wgsl = compose_importing(&[(CIRCLE_FORCE, &modules), (RING_FORCE, &modules)]).unwrap();
    assert_eq!(functions_named(&wgsl, "circle"), 1, "{wgsl}");
    assert_eq!(functions_named(&wgsl, "radius"), 1, "{wgsl}");
}

#[test]
fn two_versions_of_a_module_coexist() {
    let first = TestModules::new(&[("user::shapes", SHAPES)]);
    let second = TestModules::new(&[(
        "user::shapes",
        "fn circle(p: vec2f) -> f32 { return length(p) - 2.; }",
    )]);
    let wgsl = compose_importing(&[(CIRCLE_FORCE, &first), (CIRCLE_FORCE, &second)]).unwrap();
    assert_eq!(functions_named(&wgsl, "circle"), 2, "{wgsl}");
}

#[test]
fn an_unreached_item_is_compacted_away() {
    let modules = TestModules::new(&[("user::shapes", SHAPES)]);
    let wgsl = compose_importing(&[(CIRCLE_FORCE, &modules)]).unwrap();
    assert_eq!(functions_named(&wgsl, "square"), 0, "{wgsl}");
}

#[test]
fn a_module_imports_another() {
    let modules = TestModules::new(&[
        (
            "user::shapes",
            "import user::numbers::half;\nfn circle(p: vec2f) -> f32 { return length(p) - half(); }",
        ),
        ("user::numbers", "fn half() -> f32 { return 0.5; }"),
    ]);
    assert!(compose_importing(&[(CIRCLE_FORCE, &modules), (RING_FORCE, &modules)]).is_ok());
}

#[test]
fn an_import_cycle_is_refused_naming_it() {
    let modules = TestModules::new(&[
        (
            "user::shapes",
            "import user::numbers::half;\nfn circle(p: vec2f) -> f32 { return length(p) - half(); }",
        ),
        (
            "user::numbers",
            "import user::shapes::circle;\nfn half() -> f32 { return circle(vec2f(0.5)); }",
        ),
    ]);
    let error = compose_importing(&[(CIRCLE_FORCE, &modules)]).unwrap_err();
    let message = error.to_string();
    assert!(
        message.contains("`user::shapes` -> `user::numbers` -> `user::shapes`"),
        "{message}"
    );
    assert!(!error.fixes().is_empty());
}

#[test]
fn a_part_keeps_its_line_numbers_below_its_imports() {
    let modules = TestModules::new(&[("user::shapes", SHAPES)]);
    let part =
        "import user::shapes::{\n    circle,\n};\n\nfn force() -> f32 { return circle(1.); }\n";
    let message = WgslComposer::new(PRELUDE)
        .unwrap()
        .add_part(part, &[], &CodeEnvironment::new(&modules, None))
        .unwrap_err()
        .to_string();
    assert!(message.contains("wgsl:5:"), "{message}");
}

#[test]
fn a_module_s_items_are_reachable_only_by_the_parts_importing_them() {
    let modules = TestModules::new(&[("user::shapes", SHAPES)]);
    let part = "import user::shapes::circle;\nfn force() -> f32 { return square(vec2f(1.)); }";
    assert!(compose_importing(&[(CIRCLE_FORCE, &modules), (part, &modules)]).is_err());
}

#[test]
fn a_module_s_names_never_collide_with_a_part_s_or_the_prelude_s() {
    let modules = TestModules::new(&[(
        "user::forces",
        "struct In { position: vec2f }\nfn scaled(v: vec2f, factor: f32) -> vec2f { return v + factor; }\nfn force(p: vec2f) -> vec2f { return scaled(p, 1.); }",
    )]);
    let part = r"import user::forces::{force as push, scaled as added};
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out { return Out(added(push(p.position), 2.)); }
";
    let wgsl = compose_importing(&[(part, &modules)]);
    assert!(wgsl.is_ok(), "{:?}", wgsl.err());
}

#[test]
fn a_struct_a_constant_an_alias_and_a_variable_are_imported() {
    let modules = TestModules::new(&[(
        "user::hits",
        r"
struct Hit { distance: f32, normal: Inner }
struct Inner { direction: vec2f }
const COUNT: u32 = 3u;
const TAU: f32 = 6.2831855;
alias Number = f32;
const ORIGIN: vec2f = vec2f(0.25, -1.);
var<private> hits: u32;
fn hit(p: vec2f) -> Hit { hits += 1u; return Hit(length(p - ORIGIN), Inner(normalize(p))); }
",
    )]);
    // An array sized by `COUNT` indexed at 2: refused unless the stub holds its value.
    let part = r"import user::hits::{Hit, COUNT, TAU, ORIGIN, Number, hits, hit};
struct In { position: vec2f }
struct Out { velocity: vec2f }
fn force(p: In) -> Out {
    var values: array<f32, COUNT>;
    let found: Hit = hit(p.position + ORIGIN);
    let scale: Number = TAU;
    values[2] = found.distance * scale + f32(hits);
    return Out(found.normal.direction * values[2]);
}
";
    let wgsl = compose_importing(&[(part, &modules)]);
    assert!(wgsl.is_ok(), "{:?}", wgsl.err());
}

/// naga folds it where it is used, and keeps no constant to import.
#[test]
fn an_untyped_constant_is_refused_with_a_fix() {
    let modules = TestModules::new(&[("user::numbers", "const TAU = 6.283185307179586;")]);
    let part = "import user::numbers::TAU;\nfn f() -> f32 { return TAU; }";
    let error = WgslComposer::new(PRELUDE)
        .unwrap()
        .add_part(part, &[], &CodeEnvironment::new(&modules, None))
        .unwrap_err();
    assert!(
        error.fixes().iter().any(|fix| fix.contains("type")),
        "{error}"
    );
}

#[test]
fn an_import_the_shader_already_declares_is_refused() {
    let modules = TestModules::new(&[(
        "user::m",
        "fn scaled() -> f32 { return 1.; }\nfn shape() -> f32 { return 1.; }",
    )]);
    let mut composer = WgslComposer::new(PRELUDE).unwrap();
    let disk = composer
        .add_part(DISK, &[], &CodeEnvironment::none())
        .unwrap();
    let bound = [("shape", disk.function("distance").unwrap())];
    for part in [
        "import user::m::scaled;\nfn f() -> f32 { return scaled(); }",
        "import user::m::shape;\nfn f() -> f32 { return shape(vec2f(1.)); }",
        "import user::m::{scaled as a, shape as a};\nfn f() -> f32 { return a(); }",
    ] {
        let error = composer
            .add_part(part, &bound, &CodeEnvironment::new(&modules, None))
            .unwrap_err();
        assert!(error.to_string().contains("line "), "{error}");
        assert!(!error.fixes().is_empty(), "{part}");
    }
}

#[test]
fn an_import_resolving_to_nothing_is_refused_on_its_line() {
    let modules = TestModules::new(&[("user::shapes", SHAPES), ("user::shapes::round", SHAPES)]);
    for part in [
        "\nimport user::missing::circle;",
        "\nimport user::shapes::missing;",
        "\nimport user::shapes::round;",
    ] {
        let error = WgslComposer::new(PRELUDE)
            .unwrap()
            .add_part(part, &[], &CodeEnvironment::new(&modules, None))
            .unwrap_err();
        assert!(error.to_string().contains("line 2:"), "{error}");
        assert!(!error.fixes().is_empty(), "{part}");
    }
}

#[test]
fn a_module_declaring_shader_interface_is_refused() {
    let modules = TestModules::new(&[(
        "user::shapes",
        "@group(0) @binding(3) var<uniform> radius: f32;\nfn circle(p: vec2f) -> f32 { return length(p) - radius; }",
    )]);
    assert!(compose_importing(&[(CIRCLE_FORCE, &modules)]).is_err());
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

/// `user::turn`, of a file per dimension, as a library resolves it for the importing code's.
struct DimensionModules;

impl ModuleResolver for DimensionModules {
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let wgsl = match (path.to_string().as_str(), dimension) {
            ("user::turn", Some(Dimension::Two)) => {
                "fn perpendicular(v: Vector) -> Vector { return Vector(-v.y, v.x); }"
            }
            ("user::turn", Some(Dimension::Three)) => {
                "fn perpendicular(v: Vector) -> Vector { return Vector(-v.y, v.x, 0.0); }"
            }
            _ => return Ok(None),
        };
        Ok(Some(ResolvedModule {
            wgsl: Arc::from(wgsl),
            imports: Box::new(self),
        }))
    }
}

/// One part placed in 2D and in 3D composes twice, each copy naming the families as its
/// dimension does and importing the module's file of its dimension - added once per dimension.
#[test]
fn a_part_placed_in_two_dimensions_composes_once_in_each() {
    let part = "import user::turn::perpendicular;\nfn turned(v: Position) -> Displacement { return perpendicular(v); }";
    let mut composer = WgslComposer::new("").unwrap();
    let parts = [Dimension::Two, Dimension::Three, Dimension::Two].map(|dimension| {
        composer.add_part(
            part,
            &[],
            &CodeEnvironment::new(&DimensionModules, Some(dimension)),
        )
    });
    let [two, three, two_again] = parts.map(Result::unwrap);
    let wgsl = composer
        .finish(|written| {
            let turned = |part: &PartNames| written.part_item(part, "turned").map(str::to_owned);
            assert_eq!(turned(&two)?, turned(&two_again)?);
            Ok(format!(
                r"@group(0) @binding(0) var<storage, read_write> out: vec4f;
@compute @workgroup_size(1)
fn main() {{
    out = vec4f({}(vec2f(1.0, 0.0)), {}(vec3f(1.0, 0.0, 0.0)).xy);
}}
",
                turned(&two)?,
                turned(&three)?
            ))
        })
        .unwrap()
        .wgsl;
    parse_validated_wgsl(&wgsl, "the composed shader").unwrap();
    assert_eq!(functions_named(&wgsl, "perpendicular"), 2, "{wgsl}");
    let of_no_dimension = "fn turned(v: Position) -> Position { return v; }";
    assert!(
        WgslComposer::new("")
            .unwrap()
            .add_part(of_no_dimension, &[], &CodeEnvironment::none())
            .is_err()
    );
}

/// Code reads the file of its dimension of a module written once per dimension, and refuses one of
/// no dimension, and a module of one file beside the files of one written per dimension.
#[test]
fn a_module_s_file_is_the_one_of_its_importer_s_dimension() {
    let path: ModulePath = "user::shapes".parse().unwrap();
    let per_dimension = [(Some(Dimension::Two), "2d"), (Some(Dimension::Three), "3d")];
    let read_by = |dimension| module_file_read_by(&path, per_dimension, dimension);
    assert_eq!(read_by(Some(Dimension::Three)).unwrap(), Some("3d"));
    assert!(read_by(None).is_err());
    assert_eq!(
        module_file_read_by(&path, [(None, "one")], Some(Dimension::Two)).unwrap(),
        Some("one")
    );
    let both = [(None, "one"), (Some(Dimension::Two), "2d")];
    assert!(module_file_read_by(&path, both, Some(Dimension::Two)).is_err());
}

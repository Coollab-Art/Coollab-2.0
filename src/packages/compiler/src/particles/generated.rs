//! The WGSL appended after a rule's own text, so its lines stay the file's: one argumentless
//! function per value input, two per image input (`slot_function_names`). The dimension's
//! aliases come after it too, apart, since a system's kernel declares them once for all its
//! rules, with the built-in functions.

use super::Dimension;
use super::ParticleShape;
use super::aliases_wgsl;
use super::shape::shape_declaration_wgsl;
use crate::image::uv_of_position_wgsl;
use crate::parse_wgsl::parse_wgsl_we_wrote;
use runtime::UiNodePath;
use runtime::gpu::bilinear_filter::bilinear_filter_wgsl;
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::gpu::texel_conversion::luminance_wgsl;
use slots::prelude::{AngleValue, FrequencyValue, Rotation2DValue, Value};
use slots::{BoolWidth, Encoding, FloatWidth, InputSlot, NormalizedWidth, SlotType};
use utils::{
    OptionExt, Result, ResultExt, internal_error, stable_hash, unsupported_error, user_error,
};

/// The built-in functions every rule may call besides its inputs', as a kernel's prelude declares
/// them in `dimension`, `dt_wgsl` being an expression of the step's duration - and as reflection
/// compiles a rule with them, `dt_wgsl` then `0.0`: a rule naming a function of its own like a
/// built-in or one of their helpers is refused where it wrote it.
/// - `dt()`: the duration of the step, in seconds.
/// - `random(rng)`: the next number of the random state `rng`, a `ptr<function, u32>`, in [0, 1):
///   integer arithmetic (a PCG) turned into a float by a product by a power of two, so it draws
///   alike on every GPU. A stage takes its state as a parameter of role `rng`, which the kernel
///   seeds before each call (`random_seed_wgsl`), and passes it on to the helpers drawing for it.
/// - Drawing from it: `random_in_ball(rng)`, a point uniformly inside the unit disk in 2D (a 2D
///   ball), the unit ball in 3D; `random_direction(rng)`, a point uniformly on its edge;
///   `random_in_box(rng)`, a point uniformly inside the square from -1 to 1 in 2D, the cube in
///   3D; `random_in_cone(rng, direction, spread)`, the unit vector `direction` scattered by about
///   `spread`, from 0 (along it) to 1 (over the whole half-circle facing it, the half-sphere in
///   3D); `count_at_rate(rng, rate)`, `rate` times the step's duration, rounded up or down at
///   random: `rate` per second on average, whatever the frame rate.
/// - `hashed_direction(a, b)`: a unit vector the two numbers alone pick, uniformly over the
///   circle (the sphere in 3D): the same wherever it is called with them, on every GPU, and
///   drawing from no stream.
/// - `perpendicular(v)`: `v` turned a quarter turn counterclockwise, around the z axis in 3D.
/// - `largest_side(v)`: the largest component of `v`: of a `size`, the diameter of the circle a
///   Disk collides as; `smallest_side(v)`, the smallest.
///
/// Besides them, a rule calls `luminance(rgb)`, the luminance of a linear colour, Rec. 709's, as
/// the runtime reads it: declared by whatever composes the rule (`luminance_wgsl`), a kernel or a
/// ValueFunction's shader, which declares it already.
///
/// A kernel whose stages call none of them keeps none: the composed shader is compacted. See
/// `280-Particle Random Draws.md`.
pub(super) fn built_in_functions_wgsl(dt_wgsl: &str, dimension: Dimension) -> String {
    let in_dimension = match dimension {
        Dimension::Two => {
            r"fn random_direction(rng: ptr<function, u32>) -> Vec {
    let angle = 6.2831855 * random(rng);
    return Vec(cos(angle), sin(angle));
}
fn random_in_ball(rng: ptr<function, u32>) -> Vec {
    let distance = sqrt(random(rng));
    return distance * random_direction(rng);
}
fn random_in_box(rng: ptr<function, u32>) -> Vec {
    let x = random(rng);
    let y = random(rng);
    return 2.0 * Vec(x, y) - 1.0;
}
fn hashed_direction(a: u32, b: u32) -> Vec {
    let angle = 6.2831855 * hashed_unit(a, b, 0u);
    return Vec(cos(angle), sin(angle));
}
fn perpendicular(v: Vec) -> Vec {
    return Vec(-v.y, v.x);
}
"
        }
        Dimension::Three => {
            r"fn random_direction(rng: ptr<function, u32>) -> Vec {
    let z = 1.0 - 2.0 * random(rng);
    let angle = 6.2831855 * random(rng);
    let radius = sqrt(max(0.0, 1.0 - z * z));
    return Vec(radius * cos(angle), radius * sin(angle), z);
}
fn random_in_ball(rng: ptr<function, u32>) -> Vec {
    let distance = pow(random(rng), 1.0 / 3.0);
    return distance * random_direction(rng);
}
fn random_in_box(rng: ptr<function, u32>) -> Vec {
    let x = random(rng);
    let y = random(rng);
    let z = random(rng);
    return 2.0 * Vec(x, y, z) - 1.0;
}
fn hashed_direction(a: u32, b: u32) -> Vec {
    let z = 1.0 - 2.0 * hashed_unit(a, b, 0u);
    let angle = 6.2831855 * hashed_unit(a, b, 1u);
    let radius = sqrt(max(0.0, 1.0 - z * z));
    return Vec(radius * cos(angle), radius * sin(angle), z);
}
fn perpendicular(v: Vec) -> Vec {
    return Vec(-v.y, v.x, 0.0);
}
"
        }
    };
    format!(
        r"fn dt() -> f32 {{ return {dt_wgsl}; }}
// pcg4d (Jarzynski and Olano, Hash Functions for GPU Rendering, 2020): every input moves every
// bit of the stream's first state.
fn random_mix(element_id: u32, stream: u32, step: u32, placement: u32) -> u32 {{
    var mixed = vec4<u32>(element_id, stream, step, placement) * 1664525u + 1013904223u;
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    mixed ^= mixed >> vec4<u32>(16u);
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    return mixed.x ^ mixed.y ^ mixed.z ^ mixed.w;
}}
// The `draw`th number in [0, 1) `a` and `b` pick, as `random` turns a word into one.
fn hashed_unit(a: u32, b: u32, draw: u32) -> f32 {{
    return f32(random_mix(a, b, draw, 0u) >> 8u) * (1.0 / 16777216.0);
}}
fn random(rng: ptr<function, u32>) -> f32 {{
    *rng = *rng * 747796405u + 2891336453u;
    let state = *rng;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) * (1.0 / 16777216.0);
}}
{in_dimension}{sides}fn random_in_cone(rng: ptr<function, u32>, direction: Vec, spread: f32) -> Vec {{
    let scattered = direction + spread * random_in_ball(rng);
    return select(direction, normalize(scattered), length(scattered) > 1e-6);
}}
fn count_at_rate(rng: ptr<function, u32>, rate: f32) -> u32 {{
    return u32(floor(max(rate, 0.0) * dt() + random(rng)));
}}
",
        sides = sides_wgsl(dimension),
    )
}

/// The WGSL of the built-ins `largest_side(v: Vec) -> f32` and `smallest_side(v: Vec) -> f32` in
/// `dimension` (`built_in_functions_wgsl`).
pub(super) fn sides_wgsl(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Two => {
            "fn largest_side(v: Vec) -> f32 { return max(v.x, v.y); }
fn smallest_side(v: Vec) -> f32 { return min(v.x, v.y); }
"
        }
        Dimension::Three => {
            "fn largest_side(v: Vec) -> f32 { return max(max(v.x, v.y), v.z); }
fn smallest_side(v: Vec) -> f32 { return min(min(v.x, v.y), v.z); }
"
        }
    }
}

/// What a rule's text is reflected with in `dimension`, after its inputs' functions: the built-in
/// functions, the dimension's aliases and, unless `shape` is `None`, `PARTICLE_SHAPE_IS_BOX` - of
/// any shape, since a rule only branches on it.
pub(super) fn rule_prelude_wgsl(dimension: Dimension, shape: Option<ParticleShape>) -> String {
    rule_built_ins_wgsl(dimension, shape) + &luminance_wgsl()
}

/// The WGSL declaring what a rule's code calls besides its inputs, in `dimension`, outside a
/// particle system: placed after a Brick's code, it lets an output playing a simulation role
/// compile as the function it is in a graph, where `dt()` is 0 and a particle a disk. The shader
/// it is placed in must declare `luminance`.
// TODO(Particles) Gone once the dimension is generic and the random draws are a module.
pub fn rule_built_ins_outside_a_system_wgsl(dimension: Dimension) -> String {
    rule_built_ins_wgsl(dimension, Some(ParticleShape::default()))
}

/// The built-in functions in `dimension`, `dt()` 0, its aliases and, unless `shape` is `None`,
/// `PARTICLE_SHAPE_IS_BOX`.
fn rule_built_ins_wgsl(dimension: Dimension, shape: Option<ParticleShape>) -> String {
    format!(
        "{}{}{}",
        built_in_functions_wgsl("0.0", dimension),
        aliases_wgsl(dimension),
        shape.map(shape_declaration_wgsl).unwrap_or_default()
    )
}

/// The names [`rule_prelude_wgsl`] declares in `dimension` - its functions, their helpers', its
/// globals and its constants - read off it: what no input of a rule may be named.
pub(super) fn built_in_names(dimension: Dimension) -> Result<Vec<String>> {
    let prelude = rule_prelude_wgsl(dimension, Some(ParticleShape::default()));
    let module = parse_wgsl_we_wrote(&prelude, "the built-in functions")?;
    let functions = (module.functions.iter()).filter_map(|(_, function)| function.name.clone());
    let globals = (module.global_variables.iter()).filter_map(|(_, global)| global.name.clone());
    let constants = (module.constants.iter()).filter_map(|(_, constant)| constant.name.clone());
    Ok(functions.chain(globals).chain(constants).collect())
}

/// The statement an entry point runs before it calls the output `output` of the rule placed by
/// `rule`, when it takes a random state: `variable` declared, the state seeded from `seed`'s
/// expressions, which the call is given a pointer to. See `316-Simulation Roles.md`.
pub(super) fn random_seed_wgsl(
    rule: &UiNodePath,
    output: &str,
    variable: &str,
    seed: &RandomSeed,
) -> String {
    format!(
        "    var {variable} = random_mix({}, {}u, {}, {});\n",
        seed.element_id,
        random_stream(rule, output),
        seed.step,
        seed.placement
    )
}

/// What seeds a stage's random stream besides its rule and the stage, each a WGSL expression: its
/// particle's `element_id`, the step index, and the placement of the particle scene (`placement`:
/// two placements of one scene compile into one function, which tells them apart by this value
/// only).
pub(super) struct RandomSeed {
    pub element_id: String,
    pub step: String,
    pub placement: String,
}

/// What tells the random stream of the output `output` of the rule placed by `rule` apart from
/// every other output's, so two instances of one rule, and two outputs of one, draw apart. Stable
/// across runs and versions: an export draws as the last one did. Two placements of one scene
/// inlined into one system are two sets of members, which draw apart too.
fn random_stream(rule: &UiNodePath, output: &str) -> u32 {
    let hash = stable_hash(&format!("{rule}/{output}"));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the high half is mixed into the low one first"
    )]
    let folded = (hash ^ (hash >> 32)) as u32;
    folded
}

/// What a rule's run-time input is, which says how its code reads it and how a kernel binds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleInputKind {
    /// A value with a default, read through a function named like it, a field of the kernel's
    /// `parameters` uniform.
    Value,
    /// An image with no default, which its code samples, bound as a texture.
    Image,
}

impl RuleInputKind {
    pub fn of(input: &InputSlot) -> Self {
        match input.contract.slot_type() {
            SlotType::Leaf(leaf) if leaf.is_image() => Self::Image,
            _ => Self::Value,
        }
    }
}

/// The functions rule code reads `input` through: a value's, named like it; an image's
/// `sample_<id>` and `uv_in_<id>`.
pub(super) fn slot_function_names(input: &InputSlot) -> Vec<String> {
    let id = &input.contract.id;
    match RuleInputKind::of(input) {
        RuleInputKind::Image => vec![format!("sample_{id}"), format!("uv_in_{id}")],
        RuleInputKind::Value => vec![id.to_string()],
    }
}

/// An image input's functions as reflection compiles them, and as a kernel calling no stage that
/// samples the image declares them: never called.
fn unbound_image_functions_wgsl(id: &str) -> String {
    format!(
        r"fn sample_{id}(uv: vec2<f32>) -> vec4<f32> {{ return vec4<f32>(uv, 0.0, 1.0); }}
fn uv_in_{id}(position: vec2<f32>) -> vec2<f32> {{ return 0.5 * position + 0.5; }}
"
    )
}

/// An image input's functions reading the texture `texture`: `sample_<id>(uv: vec2<f32>) ->
/// vec4<f32>`, its colour at `uv` - from (0, 0) at its bottom left to (1, 1) at its top right,
/// as ISF's normalized coordinates, y going up as in the 2D space - bilinearly filtered in
/// premultiplied light, clamped to its edges, and `uv_in_<id>(position: vec2<f32>) ->
/// vec2<f32>`, the uv of a 2D position over the image placed as `HirImagePixels` places its
/// pixels (`compiler::image::uv_of_position_wgsl`). Filtered by hand (`bilinear_filter_wgsl`)
/// rather than by a sampler, whose filtering differs from one GPU to the next: a particle reads
/// the same colour on every GPU (`284-Image Inputs and Image Pixels.md`).
fn image_functions_wgsl(id: &str, texture: &str) -> String {
    // Premultiplied, so a transparent texel's colour, which it does not show, bleeds into no
    // neighbour (`guidelines/runtime.md`).
    let filtered = bilinear_filter_wgsl(texture, "vec2<f32>(uv.x, 1.0 - uv.y)", "0", |texel| {
        format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
    });
    let uv = uv_of_position_wgsl("position", "size");
    format!(
        r"fn sample_{id}(uv: vec2<f32>) -> vec4<f32> {{
{filtered}    // Unpremultiplied: a fully transparent colour stays transparent black.
    return vec4<f32>(filtered.rgb / max(filtered.a, 1e-20), filtered.a);
}}
fn uv_in_{id}(position: vec2<f32>) -> vec2<f32> {{
    let size = vec2<f32>(textureDimensions({texture}));
    return {uv};
}}
"
    )
}

/// The functions of each input: a value's returning its default; an image's return a
/// placeholder and are never called: what reflection compiles a rule with. A kernel reads what
/// it binds instead (`slot_bound_functions_wgsl`).
pub(super) fn slot_functions_wgsl(inputs: &[InputSlot]) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        if RuleInputKind::of(input) == RuleInputKind::Image {
            wgsl += &unbound_image_functions_wgsl(id.as_str());
            continue;
        }
        let (ty, literal) = default_literal(input)?;
        wgsl += &format!("fn {id}() -> {ty} {{ return {literal}; }}\n");
    }
    Ok(wgsl)
}

/// The functions of each input, reading what the kernel binds of it, which `bound_name` names:
/// a value's field of the `parameters` uniform, an image's texture - or as reflection compiles
/// them, for an input no stage the kernel calls reads, which the kernel binds nothing of.
/// A Bool and an Event are stored as a `u32`, which a uniform can hold. An Event reads whether it
/// fired in this step: in a frame cut into substeps, the first only, which its call gives an
/// untriggered event in the others (`OpCall`).
pub(super) fn slot_bound_functions_wgsl(
    inputs: &[&InputSlot],
    bound_name: impl Fn(&InputSlot) -> Option<String>,
) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        if RuleInputKind::of(input) == RuleInputKind::Image {
            wgsl += &match bound_name(input) {
                Some(texture) => image_functions_wgsl(id.as_str(), &texture),
                None => unbound_image_functions_wgsl(id.as_str()),
            };
            continue;
        }
        let (ty, literal) = default_literal(input)?;
        let read = match (bound_name(input), ty) {
            (None, _) => literal,
            (Some(field), "bool") => format!("parameters.{field} != 0u"),
            (Some(field), _) => format!("parameters.{field}"),
        };
        wgsl += &format!("fn {id}() -> {ty} {{ return {read}; }}\n");
    }
    Ok(wgsl)
}

/// The WGSL type a uniform field holding `input` is declared as.
pub(super) fn parameter_wgsl_type(input: &InputSlot) -> Result<&'static str> {
    let (ty, _) = default_literal(input)?;
    Ok(match ty {
        "bool" => "u32",
        ty => ty,
    })
}

/// What a uniform field holding `input` stores, when its WGSL type alone does not say it: a
/// Bool's and an Event's `u32`, a Normalized's or a Frequency's `f32`; for a ValueType with an
/// encoding choice, the encoding the rule declares its code reads it in (a colour's space and
/// alpha, an angle's unit), which the uniform write converts a value into (`write_ubo_bytes`) -
/// each value's ValueType, which a pin typed by the WGSL type alone (a `u32`'s Integer, an `f32`'s
/// Number) would refuse.
// TODO(Particles) an Enum input's `u32`, once a uniform field declares a ValueType apart from
// its encoding's: its pin is an Integer's until then, which an Enum cannot plug.
pub(super) fn parameter_stored_as(input: &InputSlot) -> Result<Option<Encoding>> {
    let id = &input.contract.id;
    let default = (input.default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    Ok(match default {
        Value::Bool(_) => Some(Encoding::Bool(BoolWidth::U32)),
        Value::Event(_) => Some(Encoding::Event(BoolWidth::U32)),
        Value::Normalized(_) => Some(Encoding::Normalized(NormalizedWidth::F32)),
        Value::Frequency(_) => Some(Encoding::Frequency(FloatWidth::F32)),
        _ if default.value_type().has_encoding_choice() => Some(read_encoding(input)?),
        _ => None,
    })
}

/// The encoding `input`'s code reads it in: the one its declaration has it accept
/// (`slots::DeclaredEncoding`), which a value is converted into on its way, by the uniform write.
fn read_encoding(input: &InputSlot) -> Result<Encoding> {
    let id = &input.contract.id;
    let listed = (input.contract.leaf())
        .and_then(|leaf| leaf.accepts.listed(leaf.slot_type.value_type()))
        .unwrap_or_default();
    match listed[..] {
        [read_as] => Ok(read_as),
        _ => Err(internal_error!(
            "the input `{id}` accepts {listed:?}, not the one encoding its code reads it in"
        )),
    }
}

/// The WGSL type `input`'s code reads it as, and a literal of its default in the encoding it
/// reads it in.
fn default_literal(input: &InputSlot) -> Result<(&'static str, String)> {
    let id = &input.contract.id;
    let default = (input.default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    let read_as = if default.value_type().has_encoding_choice() {
        Some(read_encoding(input)?)
    } else {
        None
    };
    typed_literal(default, read_as).with_context(|| format!("in input `{id}`"))
}

/// `value` as a WGSL type and a literal of it, in `read_as` for a ValueType with an encoding
/// choice: a colour in its space and alpha, an angle in its unit, a duration in seconds.
fn typed_literal(value: &Value, read_as: Option<Encoding>) -> Result<(&'static str, String)> {
    let float = |value: f64| -> Result<String> {
        let narrowed = value as f32;
        if narrowed.is_finite() {
            Ok(format!("{narrowed:?}f"))
        } else {
            Err(user_error!(
                "its default {value} does not fit in a 32-bit float"
            ))
        }
    };
    let vector = |components: &[f64]| -> Result<String> {
        let components = (components.iter())
            .map(|component| float(*component))
            .collect::<Result<Vec<_>>>()?;
        Ok(format!(
            "vec{}<f32>({})",
            components.len(),
            components.join(", ")
        ))
    };
    // A value of a ValueType with an encoding choice, in the one its code reads it in.
    let read_in = |components: &[f64]| -> Result<[f64; 4]> {
        let value_type = value.value_type();
        let read_as =
            read_as.with_internal_context(|| format!("a {value_type:?} read in no encoding"))?;
        let held = Encoding::of_cpu_value(value_type)
            .with_internal_context(|| format!("no value holds a {value_type:?}"))?;
        EncodingConversion::between(&held, &read_as)?.applied_to(components)
    };
    Ok(match value {
        Value::Number(number) => ("f32", float(number.0)?),
        Value::Normalized(number) => ("f32", float(number.0)?),
        Value::Integer(integer) => {
            let narrowed = i32::try_from(integer.0)
                .with_context(|| format!("its default {} does not fit in 32 bits", integer.0))?;
            ("i32", format!("{narrowed}i"))
        }
        Value::Bool(boolean) => ("bool", boolean.0.to_string()),
        // Its default: untriggered.
        Value::Event(event) => ("bool", event.triggered().to_string()),
        // A position, a direction, a displacement: a vector a shader holds as it is.
        Value::Vector2(_)
        | Value::Position2D(_)
        | Value::Displacement2D(_)
        | Value::Direction2D(_)
        | Value::Vector3(_)
        | Value::Position3D(_)
        | Value::Direction3D(_)
        | Value::Vector4(_) => {
            let components = (value.float_components()).with_internal_context(|| {
                format!("a {:?} has no components", value.value_type())
            })?;
            let ty = match components.len() {
                2 => "vec2<f32>",
                3 => "vec3<f32>",
                _ => "vec4<f32>",
            };
            (ty, vector(components)?)
        }
        Value::Color(color) => (
            "vec4<f32>",
            vector(&read_in(&color.channels().map(f64::from))?)?,
        ),
        Value::Angle(AngleValue(radians)) | Value::Rotation2D(Rotation2DValue(radians)) => {
            ("f32", float(read_in(&[*radians])?[0])?)
        }
        Value::Duration(duration) => ("f32", float(duration.in_seconds_f64())?),
        Value::Frequency(FrequencyValue(hertz)) => ("f32", float(*hertz)?),
        Value::Enum(option) => {
            let index = (option.as_int())
                .and_then(|index| u32::try_from(index).ok())
                .with_internal_context(|| format!("the Enum value {option:?} has no index"))?;
            ("u32", format!("{index}u"))
        }
        value => {
            return Err(unsupported_error!(
                "a particle rule input of kind {:?}",
                value.value_type()
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::ui_node_path;
    use slots::AngleUnit;
    use slots::prelude::{IntegerValue, NumberValue, Vector2Value};

    #[test]
    fn two_instances_and_two_outputs_draw_from_streams_apart() {
        let (one, two) = (ui_node_path(0, 1), ui_node_path(0, 2));
        assert_ne!(random_stream(&one, "init"), random_stream(&two, "init"));
        assert_ne!(random_stream(&one, "init"), random_stream(&one, "evolve"));
    }

    /// Pinned: the same project must draw the same particles in every version.
    #[test]
    fn a_random_stream_is_stable() {
        assert_eq!(
            random_stream(&ui_node_path(0x1f, 3), "spawn"),
            3_907_671_384
        );
    }

    #[test]
    fn a_default_too_big_for_its_gpu_type_is_refused() {
        assert!(typed_literal(&Value::Number(NumberValue(1e40)), None).is_err());
        assert!(typed_literal(&Value::Integer(IntegerValue(i64::MAX)), None).is_err());
    }

    fn declared(json: &str) -> InputSlot {
        let declared: Vec<slots::DeclaredInput> =
            serde_json::from_str(&format!("[{json}]")).unwrap();
        slots::declared_input_slots(&declared, Dimension::Two)
            .unwrap()
            .remove(0)
    }

    fn first_float(literal: &str) -> f32 {
        let start = literal.find('(').map_or(0, |open| open + 1);
        let number: String = (literal[start..].chars())
            .take_while(|character| character.is_ascii_digit() || matches!(character, '.' | '-'))
            .collect();
        number.parse().unwrap()
    }

    /// A rule reads a colour in the space it declares: sRGB 0.5 reaches a linear one as about
    /// 0.214, in its uniform field as in its default.
    #[test]
    fn a_colour_input_reaches_its_code_in_its_declared_space() {
        let tint = declared(
            r#"{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "default": {"r": 0.5, "g": 0.5, "b": 0.5, "a": 1}, "space": "LinearSrgb", "alpha": "Straight"}"#,
        );
        let stored = parameter_stored_as(&tint).unwrap().unwrap();
        assert_eq!(stored.color_space(), Some(slots::ColorSpace::LinearSrgb));
        let (_, literal) = default_literal(&tint).unwrap();
        assert!((first_float(&literal) - 0.214).abs() < 1e-3, "{literal}");
    }

    /// An angle is held in radians; a rule declaring degrees reads it in degrees.
    #[test]
    fn an_angle_input_reaches_its_code_in_its_declared_unit() {
        let turn = declared(
            r#"{"id": "turn", "type": {"value_type": "Angle"}, "default": 3.141592653589793, "unit": "Degrees"}"#,
        );
        assert_eq!(
            parameter_stored_as(&turn).unwrap(),
            Some(Encoding::Angle {
                width: FloatWidth::F32,
                unit: AngleUnit::Degrees
            })
        );
        let (ty, literal) = default_literal(&turn).unwrap();
        assert_eq!(ty, "f32");
        assert!((first_float(&literal) - 180.).abs() < 1e-3, "{literal}");
    }

    #[test]
    fn a_vector_default_is_one_literal_per_component() {
        let (ty, literal) = typed_literal(
            &Value::Vector2(Vector2Value(glam::DVec2::new(0.5, -1.0))),
            None,
        )
        .unwrap();
        assert_eq!(ty, "vec2<f32>");
        assert!(naga::front::wgsl::parse_str(&format!("const c: {ty} = {literal};")).is_ok());
    }
}

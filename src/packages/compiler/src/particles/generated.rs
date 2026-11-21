//! The WGSL appended after a rule's own text, so its lines stay the file's: one argumentless
//! function per input slot. The dimension's aliases come after it too, apart, since a system's
//! kernel declares them once for all its rules, with the built-in functions.

use super::{Dimension, StageKind};
use runtime::NodeId;
use slots::prelude::{ColorValue, Value};
use slots::{BoolWidth, Encoding, InputSlot, NormalizedWidth};
use utils::{OptionExt, Result, ResultExt, stable_hash, unsupported_error, user_error};

/// The functions every rule may call besides its inputs': `dt()`, the duration of the step in
/// seconds, and the [`RANDOM_FUNCTIONS`].
pub(super) const BUILT_IN_FUNCTIONS: [&str; 6] = [
    "dt",
    "random",
    "random_in_disk",
    "random_in_ball",
    "random_direction",
    "random_in_box",
];

/// The built-in functions drawing from a stage's random stream, each call the stream's next
/// number: `random()`, in [0, 1); `random_in_disk()` and `random_in_ball()`, two names of one
/// point drawn uniformly inside the unit circle in 2D, the unit sphere in 3D, so a rule reads
/// right in the dimension its author thinks in; `random_direction()`, a point drawn uniformly on
/// it; `random_in_box()`, a point drawn uniformly inside the unit square in 2D, the unit cube in
/// 3D, centred on the origin. Each stage's stream is its own, seeded from its particle's
/// `element_id`, its rule instance, the stage and the step index (`random_seed_wgsl`).
pub(super) const RANDOM_FUNCTIONS: [&str; 5] = [
    "random",
    "random_in_disk",
    "random_in_ball",
    "random_direction",
    "random_in_box",
];

/// The built-in functions as reflection compiles a rule with them: a kernel declares them in its
/// prelude instead (`built_in_functions_wgsl`).
pub(super) const BUILT_IN_FUNCTIONS_WGSL: &str = r"fn dt() -> f32 { return 0.0; }
fn random() -> f32 { return 0.0; }
fn random_in_disk() -> Vec { return Vec(); }
fn random_in_ball() -> Vec { return Vec(); }
fn random_direction() -> Vec { return Vec(); }
fn random_in_box() -> Vec { return Vec(); }
";

/// The built-in functions as a kernel's prelude declares them in `dimension`: `dt()` reads
/// `dt_wgsl`, an expression of the step's duration; the random ones draw from `random_state`, a
/// per-invocation stream the entry point seeds before calling a stage drawing from it
/// (`random_seed_wgsl`) - integer arithmetic (a PCG) turned into a float by a product by a power
/// of two, so `random()` draws alike on every GPU. A kernel whose stages call none of them keeps
/// none: the composed shader is compacted.
pub(super) fn built_in_functions_wgsl(dt_wgsl: &str, dimension: Dimension) -> String {
    let points = match dimension {
        Dimension::Two => {
            r"fn random_direction() -> Vec {
    let angle = 6.2831855 * random();
    return Vec(cos(angle), sin(angle));
}
fn random_in_disk() -> Vec {
    let distance = sqrt(random());
    return distance * random_direction();
}
fn random_in_box() -> Vec {
    let x = random();
    let y = random();
    return Vec(x, y) - 0.5;
}
"
        }
        Dimension::Three => {
            r"fn random_direction() -> Vec {
    let z = 1.0 - 2.0 * random();
    let angle = 6.2831855 * random();
    let radius = sqrt(max(0.0, 1.0 - z * z));
    return Vec(radius * cos(angle), radius * sin(angle), z);
}
fn random_in_disk() -> Vec {
    let distance = pow(random(), 1.0 / 3.0);
    return distance * random_direction();
}
fn random_in_box() -> Vec {
    let x = random();
    let y = random();
    let z = random();
    return Vec(x, y, z) - 0.5;
}
"
        }
    };
    format!(
        r"fn dt() -> f32 {{ return {dt_wgsl}; }}
var<private> random_state: u32;
fn random_hash(value: u32) -> u32 {{
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}}
fn random_seed(element_id: u32, stream: u32, step: u32) -> u32 {{
    return random_hash(element_id ^ random_hash(stream ^ random_hash(step)));
}}
fn random() -> f32 {{
    random_state = random_state * 747796405u + 2891336453u;
    let state = random_state;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) * (1.0 / 16777216.0);
}}
{points}fn random_in_ball() -> Vec {{ return random_in_disk(); }}
"
    )
}

/// The statement an entry point runs before it calls the stage `stage` of the rule placed by
/// `rule`, when the stage draws from its random stream: the stream seeded from
/// `element_id_wgsl` and `step_wgsl`, expressions of the particle's `element_id` and of the step
/// index.
pub(super) fn random_seed_wgsl(
    rule: NodeId,
    stage: StageKind,
    element_id_wgsl: &str,
    step_wgsl: &str,
) -> String {
    format!(
        "    random_state = random_seed({element_id_wgsl}, {}u, {step_wgsl});\n",
        random_stream(rule, stage)
    )
}

/// What tells the random stream of the stage `stage` of the rule placed by `rule` apart from
/// every other stage's, so two instances of one rule, and two stages of one, draw apart. Stable
/// across runs and versions: an export draws as the last one did.
fn random_stream(rule: NodeId, stage: StageKind) -> u32 {
    let hash = stable_hash(&format!("{rule}/{}", stage.function_name()));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the high half is mixed into the low one first"
    )]
    let folded = (hash ^ (hash >> 32)) as u32;
    folded
}

/// One function per input returning its default: what reflection compiles a rule with. A kernel
/// reads its parameters instead (`slot_parameter_functions_wgsl`).
pub(super) fn slot_functions_wgsl(inputs: &[InputSlot]) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        let default = (input.default.as_ref())
            .with_internal_context(|| format!("the input `{id}` has no default"))?;
        let (ty, literal) = typed_literal(default).with_context(|| format!("in input `{id}`"))?;
        wgsl += &format!("fn {id}() -> {ty} {{ return {literal}; }}\n");
    }
    Ok(wgsl)
}

/// One function per value input, reading its field of a kernel's `parameters` uniform: the
/// field's name, and the input's WGSL type. A Bool is stored as a `u32`, which a uniform can hold.
pub(super) fn slot_parameter_functions_wgsl(
    inputs: &[&InputSlot],
    field_name: impl Fn(&InputSlot) -> String,
) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        let default = (input.default.as_ref())
            .with_internal_context(|| format!("the input `{id}` has no default"))?;
        let (ty, _) = typed_literal(default).with_context(|| format!("in input `{id}`"))?;
        let field = field_name(input);
        let read = match ty {
            "bool" => format!("parameters.{field} != 0u"),
            _ => format!("parameters.{field}"),
        };
        wgsl += &format!("fn {id}() -> {ty} {{ return {read}; }}\n");
    }
    Ok(wgsl)
}

/// The WGSL type a uniform field holding `input` is declared as.
pub(super) fn parameter_wgsl_type(input: &InputSlot) -> Result<&'static str> {
    let id = &input.contract.id;
    let default = (input.default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    let (ty, _) = typed_literal(default).with_context(|| format!("in input `{id}`"))?;
    Ok(match ty {
        "bool" => "u32",
        ty => ty,
    })
}

/// What a uniform field holding `input` stores, when its WGSL type alone does not say it: a
/// Bool's `u32`, a Normalized's `f32`, a Color's `vec4<f32>` - each value's kind, which a pin
/// typed by the WGSL type alone (a `u32`'s Integer, an `f32`'s Number) would refuse.
// TODO(Particles) an Enum input's `u32`, once a uniform field declares a value kind apart from
// its encoding's: its pin is an Integer's until then, which an Enum cannot plug.
pub(super) fn parameter_stored_as(input: &InputSlot) -> Result<Option<Encoding>> {
    let id = &input.contract.id;
    let default = (input.default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    Ok(match default {
        Value::Bool(_) => Some(Encoding::Bool(BoolWidth::U32)),
        Value::Normalized(_) => Some(Encoding::Normalized(NormalizedWidth::F32)),
        // Its channels as they are, as `typed_literal` writes them.
        Value::Color(_) => Some(ColorValue::ENCODING),
        _ => None,
    })
}

/// `value` as a WGSL type and a literal of it.
fn typed_literal(value: &Value) -> Result<(&'static str, String)> {
    let float = |value: f64| -> Result<String> {
        let narrowed = value as f32;
        match narrowed.is_finite() {
            true => Ok(format!("{narrowed:?}f")),
            false => Err(user_error!(
                "its default {value} does not fit in a 32-bit float"
            )),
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
    Ok(match value {
        Value::Number(number) => ("f32", float(number.0)?),
        Value::Normalized(number) => ("f32", float(number.0)?),
        Value::Integer(integer) => {
            let narrowed = i32::try_from(integer.0)
                .with_context(|| format!("its default {} does not fit in 32 bits", integer.0))?;
            ("i32", format!("{narrowed}i"))
        }
        Value::Bool(boolean) => ("bool", boolean.0.to_string()),
        // A position, a direction, a displacement: a vector a shader holds as it is.
        Value::Vector2(_)
        | Value::Position2D(_)
        | Value::Displacement2D(_)
        | Value::Direction2D(_)
        | Value::Vector3(_)
        | Value::Position3D(_)
        | Value::Direction3D(_)
        | Value::Vector4(_) => {
            let components = (value.float_components())
                .with_internal_context(|| format!("a {:?} has no components", value.kind()))?;
            let ty = match components.len() {
                2 => "vec2<f32>",
                3 => "vec3<f32>",
                _ => "vec4<f32>",
            };
            (ty, vector(components)?)
        }
        Value::Color(color) => ("vec4<f32>", vector(&color.channels().map(f64::from))?),
        Value::Enum(option) => {
            let index = (option.as_int())
                .and_then(|index| u32::try_from(index).ok())
                .with_internal_context(|| format!("the Enum value {option:?} has no index"))?;
            ("u32", format!("{index}u"))
        }
        value => {
            return Err(unsupported_error!(
                "a particle rule input of kind {:?}",
                value.kind()
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::prelude::{IntegerValue, NumberValue, Vector2Value};

    #[test]
    fn two_instances_and_two_stages_draw_from_streams_apart() {
        let (one, two) = (NodeId::new(0, 1), NodeId::new(0, 2));
        assert_ne!(
            random_stream(one, StageKind::Init),
            random_stream(two, StageKind::Init)
        );
        assert_ne!(
            random_stream(one, StageKind::Init),
            random_stream(one, StageKind::Evolve)
        );
    }

    /// Pinned: the same project must draw the same particles in every version.
    #[test]
    fn a_random_stream_is_stable() {
        assert_eq!(
            random_stream(NodeId::new(0x1f, 3), StageKind::Spawn),
            3_907_671_384
        );
    }

    #[test]
    fn a_default_too_big_for_its_gpu_type_is_refused() {
        assert!(typed_literal(&Value::Number(NumberValue(1e40))).is_err());
        assert!(typed_literal(&Value::Integer(IntegerValue(i64::MAX))).is_err());
    }

    #[test]
    fn a_vector_default_is_one_literal_per_component() {
        let (ty, literal) =
            typed_literal(&Value::Vector2(Vector2Value(glam::DVec2::new(0.5, -1.0)))).unwrap();
        assert_eq!(ty, "vec2<f32>");
        assert!(naga::front::wgsl::parse_str(&format!("const c: {ty} = {literal};")).is_ok());
    }
}

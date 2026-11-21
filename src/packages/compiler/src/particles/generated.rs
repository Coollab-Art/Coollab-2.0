//! The WGSL appended after a rule's own text, so its lines stay the file's: one argumentless
//! function per input slot. The dimension's aliases come after it too, apart, since a system's
//! kernel declares them once for all its rules.

use slots::prelude::Value;
use slots::{BoolWidth, Encoding, InputSlot};
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};

/// The functions every rule may call besides its inputs': `dt()`, the duration of the step in
/// seconds.
pub(super) const BUILT_IN_FUNCTIONS: [&str; 1] = ["dt"];

/// The built-in functions as reflection compiles a rule with them: a kernel declares them in its
/// prelude instead (`built_in_functions_wgsl`).
pub(super) const BUILT_IN_FUNCTIONS_WGSL: &str = "fn dt() -> f32 { return 0.0; }\n";

/// The built-in functions as a kernel's prelude declares them: `dt()` reads `dt_wgsl`, an
/// expression of the step's duration.
pub(super) fn built_in_functions_wgsl(dt_wgsl: &str) -> String {
    format!("fn dt() -> f32 {{ return {dt_wgsl}; }}\n")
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
/// Bool's `u32`.
// TODO(Particles) an Enum input's `u32`, once a uniform field declares a value kind apart from
// its encoding's: its pin is an Integer's until then, which an Enum cannot plug.
pub(super) fn parameter_stored_as(input: &InputSlot) -> Result<Option<Encoding>> {
    let id = &input.contract.id;
    let default = (input.default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    Ok(match default {
        Value::Bool(_) => Some(Encoding::Bool(BoolWidth::U32)),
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

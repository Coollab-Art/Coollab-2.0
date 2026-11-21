//! The WGSL appended after a rule's own text (so its lines stay the file's): the dimension's
//! aliases, and one argumentless function per input slot.

use super::Dimension;
use slots::InputSlot;
use slots::prelude::Value;
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};

pub(super) fn generated_wgsl(dimension: Dimension, inputs: &[InputSlot]) -> Result<String> {
    let mut wgsl = dimension.aliases_wgsl().to_owned();
    for input in inputs {
        let default = (input.default.as_ref()).with_internal_context(|| {
            format!("the input `{}` has no default", input.contract.id)
        })?;
        let (ty, literal) =
            typed_literal(default).with_context(|| format!("in input `{}`", input.contract.id))?;
        // TODO(Particles) read the kernel's parameters instead of the default, once a kernel
        // has them.
        wgsl += &format!(
            "fn {}() -> {ty} {{ return {literal}; }}\n",
            input.contract.id
        );
    }
    Ok(wgsl)
}

/// `value` as a WGSL type and a literal of it.
fn typed_literal(value: &Value) -> Result<(&'static str, String)> {
    let float = |value: f64| -> Result<String> {
        let value = value as f32;
        match value.is_finite() {
            true => Ok(format!("{value:?}f")),
            false => Err(user_error!("its default {value} is not a finite number")),
        }
    };
    Ok(match value {
        Value::Number(number) => ("f32", float(number.0)?),
        Value::Normalized(number) => ("f32", float(number.0)?),
        Value::Integer(integer) => {
            let integer = i32::try_from(integer.0)
                .ok()
                .with_context(|| format!("its default {} does not fit in 32 bits", integer.0))?;
            ("i32", format!("{integer}i"))
        }
        Value::Bool(boolean) => ("bool", boolean.0.to_string()),
        Value::Vector2(vector) => (
            "vec2<f32>",
            format!("vec2<f32>({}, {})", float(vector.0.x)?, float(vector.0.y)?),
        ),
        Value::Vector3(vector) => (
            "vec3<f32>",
            format!(
                "vec3<f32>({}, {}, {})",
                float(vector.0.x)?,
                float(vector.0.y)?,
                float(vector.0.z)?
            ),
        ),
        Value::Vector4(vector) => (
            "vec4<f32>",
            format!(
                "vec4<f32>({}, {}, {}, {})",
                float(vector.0.x)?,
                float(vector.0.y)?,
                float(vector.0.z)?,
                float(vector.0.w)?
            ),
        ),
        Value::Color(color) => {
            let [r, g, b, a] = color.channels().map(f64::from);
            (
                "vec4<f32>",
                format!(
                    "vec4<f32>({}, {}, {}, {})",
                    float(r)?,
                    float(g)?,
                    float(b)?,
                    float(a)?
                ),
            )
        }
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

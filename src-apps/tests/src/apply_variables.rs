use std::collections::HashMap;
use variables::prelude::*;

/// Override variable values on the blackboard from a JSON config.
/// The variables must already exist on the blackboard (set by compile_isf's callback).
/// JSON values are converted to match the existing variable's type.
pub fn apply_variable_overrides(
    blackboard: &mut Blackboard,
    overrides: &HashMap<String, serde_json::Value>,
) -> utils::Result<()> {
    for (name, json_value) in overrides {
        let variable = blackboard
            .get_mut(name)
            .ok_or_else(|| format!("Variable '{name}' not found on blackboard. Available variables must be declared as INPUTS in the ISF file."))?;

        apply_json_value_to_variable(variable, json_value)
            .map_err(|e| format!("Failed to apply override for variable '{name}': {e}"))?;

        blackboard.bump_version(name);
    }
    Ok(())
}

fn apply_json_value_to_variable(
    variable: &mut Variable,
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    let content = variable.content.as_any_mut();

    if let Some(float_var) = content.downcast_mut::<Float>() {
        let value = json_value
            .as_f64()
            .ok_or_else(|| format!("Expected a number for Float variable, got {json_value}"))?;
        float_var.data.0 = value as f32;
    } else if let Some(bool_var) = content.downcast_mut::<Bool>() {
        let value = json_value
            .as_bool()
            .ok_or_else(|| format!("Expected a bool for Bool variable, got {json_value}"))?;
        bool_var.data.0 = value as u32;
    } else if let Some(color_var) = content.downcast_mut::<Color>() {
        let arr = json_value
            .as_array()
            .ok_or_else(|| format!("Expected an array for Color variable, got {json_value}"))?;
        if arr.len() != 4 {
            return Err(format!("Color variable expects [r, g, b, a] array, got {} elements", arr.len()).into());
        }
        for (i, component) in [&mut color_var.data.r, &mut color_var.data.g, &mut color_var.data.b, &mut color_var.data.a].iter_mut().enumerate() {
            **component = arr[i]
                .as_f64()
                .ok_or_else(|| format!("Color component {i} is not a number"))? as f32;
        }
    } else if let Some(vec2_var) = content.downcast_mut::<Vec2>() {
        let arr = json_value
            .as_array()
            .ok_or_else(|| format!("Expected an array for Vec2 variable, got {json_value}"))?;
        if arr.len() != 2 {
            return Err(format!("Vec2 variable expects [x, y] array, got {} elements", arr.len()).into());
        }
        let x = arr[0]
            .as_f64()
            .ok_or("Vec2 x component is not a number")? as f32;
        let y = arr[1]
            .as_f64()
            .ok_or("Vec2 y component is not a number")? as f32;
        vec2_var.data.0 = glam::Vec2::new(x, y);
    } else if let Some(vec4_var) = content.downcast_mut::<Vec4>() {
        let arr = json_value
            .as_array()
            .ok_or_else(|| format!("Expected an array for Vec4 variable, got {json_value}"))?;
        if arr.len() != 4 {
            return Err(format!("Vec4 variable expects [x, y, z, w] array, got {} elements", arr.len()).into());
        }
        let x = arr[0].as_f64().ok_or("Vec4 x component is not a number")? as f32;
        let y = arr[1].as_f64().ok_or("Vec4 y component is not a number")? as f32;
        let z = arr[2].as_f64().ok_or("Vec4 z component is not a number")? as f32;
        let w = arr[3].as_f64().ok_or("Vec4 w component is not a number")? as f32;
        vec4_var.data = Vec4Data::new(x, y, z, w);
    } else if let Some(enum_var) = content.downcast_mut::<Enum>() {
        let value = json_value
            .as_u64()
            .ok_or_else(|| format!("Expected a non-negative integer (index) for Enum variable, got {json_value}"))?;
        enum_var.data.0 = value as usize;
    } else {
        return Err("Unsupported variable type for override".into());
    }

    Ok(())
}

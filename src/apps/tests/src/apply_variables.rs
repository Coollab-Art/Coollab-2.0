use std::collections::HashMap;
use variables::prelude::*;

/// Override variable values on the blackboard from a JSON config.
/// The variables must already exist on the blackboard (registered from the RuntimeGraphDesc).
/// Keys in `overrides` can be exact variable IDs (e.g. `/Exposed/date`) or
/// the display name (i.e. the LABEL, or the NAME if there is no LABEL).
pub fn apply_variable_overrides(
    blackboard: &mut Blackboard,
    overrides: &HashMap<VariableId, serde_json::Value>,
) -> utils::Result<()> {
    for (key, json_value) in overrides {
        let resolved_id = find_variable_id(blackboard, key)
            .ok_or_else(|| format!("Variable '{key}' not found on blackboard. Available variables must be declared as INPUTS in the ISF file."))?;

        let variable = blackboard.get_mut(&resolved_id).unwrap(); // Safe: find_variable_id just confirmed this ID exists
        apply_json_value_to_variable(variable, json_value)
            .map_err(|e| format!("Failed to apply override for variable '{key}': {e}"))?;
    }
    Ok(())
}

fn find_variable_id(blackboard: &Blackboard, key: &VariableId) -> Option<VariableId> {
    // Exact match by ID
    if blackboard.get(key).is_some() {
        return Some(key.clone());
    }
    // Match by display name
    blackboard
        .iter()
        .find(|(_, var)| var.name == key.as_str())
        .map(|(id, _)| id.clone())
}

fn apply_json_value_to_variable(
    variable: &mut Variable,
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    match &mut variable.data {
        VariableData::Float(d) => {
            d.0 = json_value
                .as_f64()
                .ok_or_else(|| format!("Expected a number for Float variable, got {json_value}"))?
                as f32;
        }
        VariableData::Int(d) => {
            d.0 = json_value
                .as_i64()
                .ok_or_else(|| format!("Expected an integer for Int variable, got {json_value}"))?
                as i32;
        }
        VariableData::Enum(d) => {
            let index = json_value.as_u64().ok_or_else(|| {
                format!(
                    "Expected a non-negative integer (index) for Enum variable, got {json_value}"
                )
            })?;
            d.set_index(index as usize);
        }
        VariableData::Bool(d) => {
            d.0 = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Bool variable, got {json_value}"))?;
        }
        VariableData::Event(d) => {
            let value = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Event variable, got {json_value}"))?;
            if value {
                d.trigger_on_next_frame();
            }
        }
        VariableData::Vec2(d) => {
            let arr = json_value
                .as_array()
                .ok_or_else(|| format!("Expected an array for Vec2 variable, got {json_value}"))?;
            if arr.len() != 2 {
                return Err(format!(
                    "Vec2 variable expects [x, y] array, got {} elements",
                    arr.len()
                )
                .into());
            }
            let x = arr[0].as_f64().ok_or("Vec2 x component is not a number")? as f32;
            let y = arr[1].as_f64().ok_or("Vec2 y component is not a number")? as f32;
            d.0 = glam::Vec2::new(x, y);
        }
        VariableData::Vec4(d) => {
            let arr = json_value
                .as_array()
                .ok_or_else(|| format!("Expected an array for Vec4 variable, got {json_value}"))?;
            if arr.len() != 4 {
                return Err(format!(
                    "Vec4 variable expects [x, y, z, w] array, got {} elements",
                    arr.len()
                )
                .into());
            }
            let x = arr[0].as_f64().ok_or("Vec4 x component is not a number")? as f32;
            let y = arr[1].as_f64().ok_or("Vec4 y component is not a number")? as f32;
            let z = arr[2].as_f64().ok_or("Vec4 z component is not a number")? as f32;
            let w = arr[3].as_f64().ok_or("Vec4 w component is not a number")? as f32;
            *d = Vec4Data::new(x, y, z, w);
        }
        VariableData::Color(d) => {
            let arr = json_value
                .as_array()
                .ok_or_else(|| format!("Expected an array for Color variable, got {json_value}"))?;
            if arr.len() != 4 {
                return Err(format!(
                    "Color variable expects [r, g, b, a] array, got {} elements",
                    arr.len()
                )
                .into());
            }
            d.r = arr[0]
                .as_f64()
                .ok_or_else(|| format!("Color component 0 is not a number"))?
                as f32;
            d.g = arr[1]
                .as_f64()
                .ok_or_else(|| format!("Color component 1 is not a number"))?
                as f32;
            d.b = arr[2]
                .as_f64()
                .ok_or_else(|| format!("Color component 2 is not a number"))?
                as f32;
            d.a = arr[3]
                .as_f64()
                .ok_or_else(|| format!("Color component 3 is not a number"))?
                as f32;
        }
    }

    Ok(())
}

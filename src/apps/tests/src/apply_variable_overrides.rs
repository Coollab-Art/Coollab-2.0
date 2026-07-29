use std::collections::HashMap;
use values::prelude::*;
use variables::prelude::*;

/// Keys in `overrides` can be exact variable IDs (e.g. `/Exposed/date`) or the
/// display name (i.e. the LABEL, or the NAME if there is no LABEL). An unmatched
/// key is a hard error (a typo'd override key would otherwise silently do
/// nothing): the message lists the registered variables to guide the author.
pub fn apply_variable_overrides(
    blackboard: &mut Blackboard,
    overrides: &HashMap<VariableId, serde_json::Value>,
) -> utils::Result<()> {
    for (key, json_value) in overrides {
        let Some(resolved_id) = find_variable_id(blackboard, key) else {
            return Err(format!(
                "Variable override '{key}' does not match any registered variable. Available: {}",
                available_variables(blackboard)
            )
            .into());
        };
        let named_var = blackboard.get_mut(&resolved_id).unwrap(); // Safe: find_variable_id just confirmed this ID exists
        apply_json_to_value(&mut named_var.value, json_value)
            .map_err(|e| format!("Failed to apply override for variable '{key}': {e}"))?;
    }
    Ok(())
}

fn available_variables(blackboard: &Blackboard) -> String {
    let mut names: Vec<String> = blackboard
        .iter()
        .map(|(id, named_var)| {
            if named_var.name == id.as_str() {
                named_var.name.clone()
            } else {
                format!("{} (id {id})", named_var.name)
            }
        })
        .collect();
    names.sort();
    names.join(", ")
}

fn find_variable_id(blackboard: &Blackboard, key: &VariableId) -> Option<VariableId> {
    // Exact match by ID
    if blackboard.get(key).is_some() {
        return Some(key.clone());
    }
    // Match by display name
    blackboard
        .iter()
        .find(|(_, named_var)| named_var.name == key.as_str())
        .map(|(id, _)| id.clone())
}

fn apply_json_to_value(
    value: &mut ValueWithMetadata,
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    match value {
        ValueWithMetadata::Float(value, _meta) => {
            value.0 = json_value
                .as_f64()
                .ok_or_else(|| format!("Expected a number for Float variable, got {json_value}"))?
                as f32;
        }
        ValueWithMetadata::Int(value, _meta) => {
            value.0 = json_value
                .as_i64()
                .ok_or_else(|| format!("Expected an integer for Int variable, got {json_value}"))?
                as i32;
        }
        ValueWithMetadata::Enum(value, meta) => {
            // A number selects by value (`as_int` - what the shader reads); a
            // string selects by label. An off-list int is kept (the ISF spec allows it and
            // sends it to the shader anyways), but an off-list label is a
            // typo and gives a hard error.
            if let Some(as_int) = json_value.as_i64() {
                *value = EnumValue::from_int(as_int as i32, &meta.options);
            } else if let Some(label) = json_value.as_str() {
                let resolved = EnumValue::from_label(label, &meta.options)
                    .map_err(|error| format!("Enum variable {error}"))?;
                if resolved.as_int().is_none() {
                    return Err(format!("Enum variable has no option labeled '{label}'").into());
                }
                *value = resolved;
            } else {
                return Err(format!(
                    "Expected an integer value or a label string for Enum variable, got {json_value}"
                )
                .into());
            }
        }
        ValueWithMetadata::Bool(value, _meta) => {
            value.0 = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Bool variable, got {json_value}"))?;
        }
        ValueWithMetadata::Event(value, _meta) => {
            let should_trigger = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Event variable, got {json_value}"))?;
            if should_trigger {
                value.trigger_on_next_frame();
            }
        }
        ValueWithMetadata::Vec2(value, _meta) => {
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
            value.0 = glam::Vec2::new(x, y);
        }
        ValueWithMetadata::Vec4(value, _meta) => {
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
            *value = Vec4Value::new(x, y, z, w);
        }
        ValueWithMetadata::Color(value, _meta) => {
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
            value.r = arr[0].as_f64().ok_or("Color component 0 is not a number")? as f32;
            value.g = arr[1].as_f64().ok_or("Color component 1 is not a number")? as f32;
            value.b = arr[2].as_f64().ok_or("Color component 2 is not a number")? as f32;
            value.a = arr[3].as_f64().ok_or("Color component 3 is not a number")? as f32;
        }
        ValueWithMetadata::Date(value, _meta) => {
            let arr = json_value
                .as_array()
                .ok_or_else(|| format!("Expected an array for Date variable, got {json_value}"))?;
            if arr.len() != 4 {
                return Err(format!(
                    "Date variable expects [year, month, day, seconds] array, got {} elements",
                    arr.len()
                )
                .into());
            }
            let year = arr[0].as_f64().ok_or("Date year is not a number")? as f32;
            let month = arr[1].as_f64().ok_or("Date month is not a number")? as f32;
            let day = arr[2].as_f64().ok_or("Date day is not a number")? as f32;
            let seconds = arr[3].as_f64().ok_or("Date seconds is not a number")? as f32;
            value.0 = glam::Vec4::new(year, month, day, seconds);
        }
        ValueWithMetadata::Time(value, _meta) => {
            let seconds = json_value
                .as_f64()
                .ok_or_else(|| format!("Expected a number for Time variable, got {json_value}"))?
                as f32;
            value.set_time_in_nanoseconds_i64(seconds_to_nanoseconds(seconds));
        }
        ValueWithMetadata::FrameIndex(value, _meta) => {
            let frame_index = json_value.as_i64().ok_or_else(|| {
                format!("Expected an integer for FrameIndex variable, got {json_value}")
            })? as i32;
            value.set_frame_index(frame_index);
        }
        ValueWithMetadata::String(value, _meta) => {
            value.0 = json_value
                .as_str()
                .ok_or_else(|| format!("Expected a string for String variable, got {json_value}"))?
                .to_owned();
        }
        ValueWithMetadata::Path(value, _meta) => {
            let path = json_value
                .as_str()
                .ok_or_else(|| format!("Expected a string for Path variable, got {json_value}"))?;
            *value = PathValue::new(path);
        }
        ValueWithMetadata::ImageSize(value, _meta) => {
            let arr = json_value.as_array().ok_or_else(|| {
                format!("Expected an array for ImageSize variable, got {json_value}")
            })?;
            if arr.len() != 2 {
                return Err(format!(
                    "ImageSize variable expects [width, height] array, got {} elements",
                    arr.len()
                )
                .into());
            }
            let width = arr[0].as_u64().ok_or("ImageSize width is not an integer")? as u32;
            let height = arr[1].as_u64().ok_or("ImageSize height is not an integer")? as u32;
            value.0 = utils::ImageSize { width, height };
        }
        ValueWithMetadata::RichText(_, _) => {
            // Cannot be overridden by JSON yet
            return Err("RichText variables cannot be overridden via JSON".into());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enum_with_labels(labels: &[&str]) -> ValueWithMetadata {
        let options: Vec<EnumOption> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| EnumOption {
                as_int: i as i32,
                as_string: (*label).to_owned(),
            })
            .collect();
        let value = EnumValue::from_index(0, &options).unwrap();
        let metadata = EnumMetadata {
            default: value.clone(),
            identity: None,
            options,
        };
        ValueWithMetadata::Enum(value, metadata)
    }

    fn enum_index(value: &ValueWithMetadata) -> usize {
        // These test options use as_int == position, so reading the underlying
        // int back out recovers the selected index.
        match value {
            ValueWithMetadata::Enum(value, _) => {
                value.as_int().expect("test enum value has a resolved int") as usize
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn enum_override_by_label_resolves_int() {
        let mut value = enum_with_labels(&["red", "green", "blue"]);
        apply_json_to_value(&mut value, &serde_json::json!("blue")).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn enum_override_by_value_still_works() {
        let mut value = enum_with_labels(&["red", "green", "blue"]);
        apply_json_to_value(&mut value, &serde_json::json!(1)).unwrap();
        assert_eq!(enum_index(&value), 1);
    }

    #[test]
    fn enum_override_by_unknown_label_errors() {
        let mut value = enum_with_labels(&["red", "green"]);
        assert!(apply_json_to_value(&mut value, &serde_json::json!("purple")).is_err());
    }

    #[test]
    fn enum_override_by_ambiguous_label_errors_but_value_works() {
        // Two options share the label "green" (like ISF dropdowns can) - selecting
        // by label is ambiguous and must error; selecting by value still works.
        let mut value = enum_with_labels(&["red", "green", "green"]);
        assert!(apply_json_to_value(&mut value, &serde_json::json!("green")).is_err());
        apply_json_to_value(&mut value, &serde_json::json!(2)).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn string_override_round_trips() {
        let mut value =
            ValueWithMetadata::String(StringValue(String::new()), StringMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!("a/b/c.png")).unwrap();
        match value {
            ValueWithMetadata::String(value, _) => assert_eq!(value.0, "a/b/c.png"),
            _ => unreachable!(),
        }
    }

    #[test]
    fn unmatched_override_key_is_an_error() {
        let mut blackboard = Blackboard::default();
        blackboard.register(
            VariableId("source".to_owned()),
            NamedVariable {
                name: "source".to_owned(),
                value: ValueWithMetadata::Bool(BoolValue(false), BoolMetadata::default()),
            },
        );
        let mut overrides = HashMap::new();
        overrides.insert(VariableId("sorce".to_owned()), serde_json::json!(true)); // typo
        assert!(apply_variable_overrides(&mut blackboard, &overrides).is_err());
    }
}

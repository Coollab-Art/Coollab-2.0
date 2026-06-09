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
        ValueWithMetadata::Float(data, _meta) => {
            data.0 = json_value
                .as_f64()
                .ok_or_else(|| format!("Expected a number for Float variable, got {json_value}"))?
                as f32;
        }
        ValueWithMetadata::Int(data, _meta) => {
            data.0 = json_value
                .as_i64()
                .ok_or_else(|| format!("Expected an integer for Int variable, got {json_value}"))?
                as i32;
        }
        ValueWithMetadata::Enum(data, meta) => {
            // A number selects by index (the only unambiguous selector when an
            // ISF dropdown has duplicate labels/values, and the way to reach an
            // out-of-range index); a string selects by label.
            if let Some(index) = json_value.as_u64() {
                data.set_index(index as usize);
            } else if let Some(label) = json_value.as_str() {
                let matching: Vec<usize> = meta
                    .values
                    .iter()
                    .enumerate()
                    .filter(|(_, value)| value.as_string == label)
                    .map(|(index, _)| index)
                    .collect();
                match matching.as_slice() {
                    [index] => data.set_index(*index),
                    [] => {
                        let labels: Vec<&str> = meta
                            .values
                            .iter()
                            .map(|value| value.as_string.as_str())
                            .collect();
                        return Err(format!(
                            "Enum variable has no value labeled '{label}' (valid labels: {})",
                            labels.join(", ")
                        )
                        .into());
                    }
                    _ => {
                        return Err(format!(
                            "Enum label '{label}' is ambiguous - {} values share it; select it by integer index instead",
                            matching.len()
                        )
                        .into());
                    }
                }
            } else {
                return Err(format!(
                    "Expected an integer index or a label string for Enum variable, got {json_value}"
                )
                .into());
            }
        }
        ValueWithMetadata::Bool(data, _meta) => {
            data.0 = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Bool variable, got {json_value}"))?;
        }
        ValueWithMetadata::Event(data, _meta) => {
            let value = json_value
                .as_bool()
                .ok_or_else(|| format!("Expected a bool for Event variable, got {json_value}"))?;
            if value {
                data.trigger_on_next_frame();
            }
        }
        ValueWithMetadata::Vec2(data, _meta) => {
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
            data.0 = glam::Vec2::new(x, y);
        }
        ValueWithMetadata::Vec4(data, _meta) => {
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
            *data = Vec4Value::new(x, y, z, w);
        }
        ValueWithMetadata::Color(data, _meta) => {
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
            data.r = arr[0].as_f64().ok_or("Color component 0 is not a number")? as f32;
            data.g = arr[1].as_f64().ok_or("Color component 1 is not a number")? as f32;
            data.b = arr[2].as_f64().ok_or("Color component 2 is not a number")? as f32;
            data.a = arr[3].as_f64().ok_or("Color component 3 is not a number")? as f32;
        }
        ValueWithMetadata::Date(data, _meta) => {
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
            data.0 = glam::Vec4::new(year, month, day, seconds);
        }
        ValueWithMetadata::Time(data, _meta) => {
            let seconds = json_value
                .as_f64()
                .ok_or_else(|| format!("Expected a number for Time variable, got {json_value}"))?
                as f32;
            data.set_time_in_nanoseconds_i64(seconds_to_nanoseconds(seconds));
        }
        ValueWithMetadata::FrameIndex(data, _meta) => {
            let value = json_value.as_i64().ok_or_else(|| {
                format!("Expected an integer for FrameIndex variable, got {json_value}")
            })? as i32;
            data.set_frame_index(value);
        }
        ValueWithMetadata::String(data, _meta) => {
            data.0 = json_value
                .as_str()
                .ok_or_else(|| format!("Expected a string for String variable, got {json_value}"))?
                .to_owned();
        }
        ValueWithMetadata::Path(data, _meta) => {
            let path = json_value
                .as_str()
                .ok_or_else(|| format!("Expected a string for Path variable, got {json_value}"))?;
            *data = PathValue::new(path);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enum_with_labels(labels: &[&str]) -> ValueWithMetadata {
        ValueWithMetadata::Enum(
            EnumValue::new(0),
            EnumMetadata {
                default: 0,
                identity: None,
                values: labels
                    .iter()
                    .enumerate()
                    .map(|(i, label)| EnumOption {
                        as_int: i as i32,
                        as_string: (*label).to_owned(),
                    })
                    .collect(),
            },
        )
    }

    fn enum_index(value: &ValueWithMetadata) -> usize {
        // Re-resolve the selected index by reading the underlying int back out.
        match value {
            ValueWithMetadata::Enum(data, meta) => data.as_int(meta) as usize,
            _ => unreachable!(),
        }
    }

    #[test]
    fn enum_override_by_label_resolves_to_index() {
        let mut value = enum_with_labels(&["red", "green", "blue"]);
        apply_json_to_value(&mut value, &serde_json::json!("blue")).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn enum_override_by_index_still_works() {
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
    fn enum_override_by_ambiguous_label_errors_but_index_works() {
        // Two values share the label "green" (like ISF dropdowns can) - selecting
        // by label is ambiguous and must error; selecting by index still works.
        let mut value = enum_with_labels(&["red", "green", "green"]);
        assert!(apply_json_to_value(&mut value, &serde_json::json!("green")).is_err());
        apply_json_to_value(&mut value, &serde_json::json!(2)).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn string_override_round_trips() {
        let mut value = ValueWithMetadata::String(StringValue(String::new()), StringMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!("a/b/c.png")).unwrap();
        match value {
            ValueWithMetadata::String(data, _) => assert_eq!(data.0, "a/b/c.png"),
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

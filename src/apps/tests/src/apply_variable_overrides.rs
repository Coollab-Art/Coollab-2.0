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
        ValueWithMetadata::Uint(value, _meta) => {
            value.0 = json_value.as_u64().ok_or_else(|| {
                format!("Expected a non-negative integer for Uint variable, got {json_value}")
            })? as u32;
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
            value.0 = glam::Vec2::from_array(floats(json_value, "Vec2")?);
        }
        ValueWithMetadata::Vec3(value, _meta) => {
            value.0 = glam::Vec3::from_array(floats(json_value, "Vec3")?);
        }
        ValueWithMetadata::Vec4(value, _meta) => {
            value.0 = glam::Vec4::from_array(floats(json_value, "Vec4")?);
        }
        ValueWithMetadata::IVec2(value, _meta) => {
            value.0 = glam::IVec2::from_array(ints(json_value, "IVec2")?);
        }
        ValueWithMetadata::IVec3(value, _meta) => {
            value.0 = glam::IVec3::from_array(ints(json_value, "IVec3")?);
        }
        ValueWithMetadata::IVec4(value, _meta) => {
            value.0 = glam::IVec4::from_array(ints(json_value, "IVec4")?);
        }
        ValueWithMetadata::UVec2(value, _meta) => {
            value.0 = glam::UVec2::from_array(uints(json_value, "UVec2")?);
        }
        ValueWithMetadata::UVec3(value, _meta) => {
            value.0 = glam::UVec3::from_array(uints(json_value, "UVec3")?);
        }
        ValueWithMetadata::UVec4(value, _meta) => {
            value.0 = glam::UVec4::from_array(uints(json_value, "UVec4")?);
        }
        ValueWithMetadata::Mat3(value, _meta) => {
            value.0 = glam::Mat3::from_cols_array_2d(&matrix_columns(json_value, "Mat3")?);
        }
        ValueWithMetadata::Mat4(value, _meta) => {
            value.0 = glam::Mat4::from_cols_array_2d(&matrix_columns(json_value, "Mat4")?);
        }
        ValueWithMetadata::Color(value, _meta) => {
            let [r, g, b, a] = floats(json_value, "Color")?;
            (value.r, value.g, value.b, value.a) = (r, g, b, a);
        }
        ValueWithMetadata::Date(value, _meta) => {
            // [year, month, day, seconds].
            value.0 = glam::Vec4::from_array(floats(json_value, "Date")?);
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
            let [width, height] = uints(json_value, "ImageSize")?;
            value.0 = utils::ImageSize { width, height };
        }
    }

    Ok(())
}

/// Parse a JSON array of exactly `N` numbers, erroring with `type_name` in the message.
fn numeric_components<const N: usize, T>(
    json_value: &serde_json::Value,
    type_name: &str,
    parse: impl Fn(&serde_json::Value) -> Option<T>,
) -> utils::Result<[T; N]> {
    let elements = json_value
        .as_array()
        .ok_or_else(|| format!("Expected an array for {type_name} variable, got {json_value}"))?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            parse(item).ok_or_else(|| format!("{type_name} component {i} is not a number").into())
        })
        .collect::<utils::Result<Vec<T>>>()?;
    let element_count = elements.len();
    elements.try_into().map_err(|_| {
        format!("{type_name} variable expects {N} elements, got {element_count}").into()
    })
}

fn floats<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[f32; N]> {
    numeric_components(json_value, type_name, |item| {
        item.as_f64().map(|f| f as f32)
    })
}

fn ints<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[i32; N]> {
    numeric_components(json_value, type_name, |item| {
        item.as_i64().map(|i| i as i32)
    })
}

fn uints<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[u32; N]> {
    numeric_components(json_value, type_name, |item| {
        item.as_u64().map(|u| u as u32)
    })
}

/// Parse an `N`x`N` matrix written **row-major** (`[[m00, m01, ..], [m10, ..], ..]`
/// so it reads like the math), returning it as glam's column-major 2D storage
/// (`columns[c][r]`) for `Mat*::from_cols_array_2d`.
fn matrix_columns<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[[f32; N]; N]> {
    let rows = json_value.as_array().ok_or_else(|| {
        format!("Expected an array of rows for {type_name} variable, got {json_value}")
    })?;
    if rows.len() != N {
        return Err(format!("{type_name} variable expects {N} rows, got {}", rows.len()).into());
    }
    let mut columns = [[0.0f32; N]; N];
    for (r, row) in rows.iter().enumerate() {
        let row = floats::<N>(row, type_name)?;
        for (c, element) in row.into_iter().enumerate() {
            columns[c][r] = element;
        }
    }
    Ok(columns)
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
    fn uint_override_reads_a_non_negative_integer() {
        let mut value = ValueWithMetadata::Uint(UintValue(0), UintMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!(42)).unwrap();
        match value {
            ValueWithMetadata::Uint(value, _) => assert_eq!(value.0, 42),
            _ => unreachable!(),
        }
    }

    #[test]
    fn ivec3_override_reads_an_integer_array() {
        let mut value =
            ValueWithMetadata::IVec3(IVec3Value(glam::IVec3::ZERO), IVec3Metadata::default());
        apply_json_to_value(&mut value, &serde_json::json!([1, -2, 3])).unwrap();
        match value {
            ValueWithMetadata::IVec3(value, _) => assert_eq!(value.0, glam::IVec3::new(1, -2, 3)),
            _ => unreachable!(),
        }
    }

    /// A matrix is written row-major (natural math order); `transpose` reads
    /// its rows back out as the flat row-major array we fed in.
    #[test]
    fn mat3_override_reads_row_major_rows() {
        let mut value =
            ValueWithMetadata::Mat3(Mat3Value(glam::Mat3::ZERO), Mat3Metadata::default());
        apply_json_to_value(
            &mut value,
            &serde_json::json!([[0., 1., 2.], [3., 4., 5.], [6., 7., 8.]]),
        )
        .unwrap();
        match value {
            ValueWithMetadata::Mat3(value, _) => assert_eq!(
                value.0.transpose().to_cols_array(),
                [0., 1., 2., 3., 4., 5., 6., 7., 8.]
            ),
            _ => unreachable!(),
        }
    }

    #[test]
    fn vector_override_with_wrong_length_errors() {
        let mut value =
            ValueWithMetadata::IVec3(IVec3Value(glam::IVec3::ZERO), IVec3Metadata::default());
        assert!(apply_json_to_value(&mut value, &serde_json::json!([1, 2])).is_err());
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

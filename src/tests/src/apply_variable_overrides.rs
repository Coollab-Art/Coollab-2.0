// TODO(Variables) a test's overrides become the arguments of the function
// under test (step 7 of the slots plan): this goes, with the stored reads a
// test plugs its inputs with.
use compiler::ir::DtnStoredRead;
use runtime::operations::prelude::WithDataType;
use runtime::{NodeId, Origin, SceneId, Simulation, ValueKey, ValueStore};
use slots::prelude::*;
use slots::{SlotId, SlotPath};
use std::collections::HashMap;
use utils::{OptionExt, ResultExt, user_error};

/// What a test names the value of its graph's input `slot` by: as if the
/// graph were the one UiNode of a scene.
pub fn test_value_key(slot: &str) -> utils::Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: SceneId::from_raw(0),
        node: NodeId::new(0, 0),
        slot: SlotPath::of_slot(SlotId::new(slot)?),
    })
}

/// A read of the value `slot`, labelled `label`, at `value` until a variant
/// overrides it.
pub fn test_stored_read<T: WithDataType>(
    slot: &str,
    label: &str,
    value: ValueWithMetadata,
) -> DtnStoredRead<T> {
    let (default, editing_spec) = value.into_parts();
    let key = test_value_key(slot).expect("a test names its values as slot ids");
    DtnStoredRead::new(key, label.to_owned(), default, editing_spec)
}

/// Writes `overrides` into `simulation`'s values, for its next step. Each
/// override names the values it sets by their slot path (an ISF input's
/// NAME, normalized) or their label (its LABEL, or its NAME if it has none).
/// An unmatched key is a hard error (a typo'd override key would otherwise
/// silently do nothing): the message lists the values to guide the author.
pub fn apply_variable_overrides(
    simulation: &mut Simulation,
    overrides: &HashMap<String, serde_json::Value>,
) -> utils::Result<()> {
    for (key, value) in overrides_as_values(simulation.values(), overrides)? {
        simulation.values_mut().set(key, value, Origin::Test)?;
    }
    Ok(())
}

/// Each value `overrides` sets in `values`, and what to.
fn overrides_as_values(
    values: &ValueStore,
    overrides: &HashMap<String, serde_json::Value>,
) -> utils::Result<Vec<(ValueKey, Value)>> {
    let mut written = Vec::new();
    for (name, json_value) in overrides {
        let matching: Vec<&ValueKey> = values
            .keys()
            .filter(|key| is_named(values, key, name))
            .collect();
        if matching.is_empty() {
            return Err(user_error!(
                "Variable override '{name}' does not match any value the graph reads. Available: {}",
                available_values(values)
            ));
        }
        for key in matching {
            let declaration = values
                .declaration(key)
                .internal_context("a key the store lists has a declaration")?;
            let mut value = declaration.editing_spec.with_default_value();
            value.set_value(&declaration.default)?;
            apply_json_to_value(&mut value, json_value)
                .with_context(|| format!("Failed to apply override for variable '{name}'"))?;
            written.push((key.clone(), value.to_value()));
        }
    }
    Ok(written)
}

/// Whether `name` is `key`'s slot path or its label.
fn is_named(values: &ValueStore, key: &ValueKey, name: &str) -> bool {
    let is_its_slot = match key {
        ValueKey::UnwiredNodeInput { slot, .. } => slot.to_string() == name,
        ValueKey::Shared(_) | ValueKey::BuiltIn(_) => false,
    };
    is_its_slot
        || values
            .declaration(key)
            .is_some_and(|declaration| declaration.label == name)
}

fn available_values(values: &ValueStore) -> String {
    let mut names: Vec<String> = values
        .keys()
        .filter_map(|key| {
            let label = &values.declaration(key)?.label;
            Some(match key {
                ValueKey::UnwiredNodeInput { slot, .. } if slot.to_string() != *label => {
                    format!("{label} (slot {slot})")
                }
                _ => label.clone(),
            })
        })
        .collect();
    names.sort();
    names.join(", ")
}

/// `json_value` as a number, for a `kind` value.
fn number(json_value: &serde_json::Value, kind: &str) -> utils::Result<f64> {
    json_value
        .as_f64()
        .with_context(|| format!("Expected a number for {kind} variable, got {json_value}"))
}

fn apply_json_to_value(
    value: &mut ValueWithMetadata,
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    match value {
        ValueWithMetadata::Number(value, _meta) => {
            value.0 = json_value.as_f64().with_context(|| {
                format!("Expected a number for Float variable, got {json_value}")
            })?;
        }
        ValueWithMetadata::Integer(value, _meta) => {
            value.0 = json_value.as_i64().with_context(|| {
                format!("Expected an integer for Int variable, got {json_value}")
            })?;
        }
        ValueWithMetadata::Enum(value, meta) => {
            // A number selects by value (`as_int` - what the shader reads); a
            // string selects by label. An off-list int is kept (the ISF spec allows it and
            // sends it to the shader anyways), but an off-list label is a
            // typo and gives a hard error.
            if let Some(as_int) = json_value.as_i64() {
                *value = EnumValue::from_int(as_int, &meta.options);
            } else if let Some(label) = json_value.as_str() {
                let resolved = EnumValue::from_label(label, &meta.options)
                    .context("the enum variable's override")?;
                if resolved.as_int().is_none() {
                    return Err(user_error!("Enum variable has no option labeled '{label}'"));
                }
                *value = resolved;
            } else {
                return Err(user_error!(
                    "Expected an integer value or a label string for Enum variable, got {json_value}"
                ));
            }
        }
        ValueWithMetadata::Normalized(value, _meta) => {
            value.0 = number(json_value, "Normalized")?;
        }
        ValueWithMetadata::SignedNormalized(value, _meta) => {
            value.0 = number(json_value, "SignedNormalized")?;
        }
        ValueWithMetadata::Angle(value, _meta) => {
            value.0 = number(json_value, "Angle")?;
        }
        ValueWithMetadata::Phase(value, _meta) => {
            value.0 = number(json_value, "Phase")?;
        }
        ValueWithMetadata::Length(value, _meta) => {
            value.0 = number(json_value, "Length")?;
        }
        ValueWithMetadata::Rotation2D(value, _meta) => {
            value.0 = number(json_value, "Rotation2D")?;
        }
        ValueWithMetadata::Frequency(value, _meta) => {
            value.0 = number(json_value, "Frequency")?;
        }
        ValueWithMetadata::Depth(value, _meta) => {
            value.0 = number(json_value, "Depth")?;
        }
        ValueWithMetadata::RelativeDepth(value, _meta) => {
            value.0 = number(json_value, "RelativeDepth")?;
        }
        ValueWithMetadata::Position2D(value, _meta) => {
            value.0 = glam::DVec2::from_array(floats(json_value, "Position2D")?);
        }
        ValueWithMetadata::Displacement2D(value, _meta) => {
            value.0 = glam::DVec2::from_array(floats(json_value, "Displacement2D")?);
        }
        ValueWithMetadata::Direction2D(value, _meta) => {
            value.0 = glam::DVec2::from_array(floats(json_value, "Direction2D")?);
        }
        ValueWithMetadata::Size2D(value, _meta) => {
            value.0 = glam::DVec2::from_array(floats(json_value, "Size2D")?);
        }
        ValueWithMetadata::Position3D(value, _meta) => {
            value.0 = glam::DVec3::from_array(floats(json_value, "Position3D")?);
        }
        ValueWithMetadata::Direction3D(value, _meta) => {
            value.0 = glam::DVec3::from_array(floats(json_value, "Direction3D")?);
        }
        // A time is written in seconds.
        ValueWithMetadata::TimePoint(value, _) => {
            *value = TimePointValue::from_seconds_f64(number(json_value, "time")?);
        }
        ValueWithMetadata::Duration(value, _) => {
            *value = DurationValue::from_seconds_f64(number(json_value, "duration")?);
        }
        ValueWithMetadata::SdrColor(value, _meta) => {
            let [r, g, b, a] = floats(json_value, "SdrColor")?;
            value.0 = ColorValue::new(r as f32, g as f32, b as f32, a as f32);
        }
        ValueWithMetadata::Bool(value, _meta) => {
            value.0 = json_value
                .as_bool()
                .with_context(|| format!("Expected a bool for Bool variable, got {json_value}"))?;
        }
        ValueWithMetadata::Event(value, _meta) => {
            let should_trigger = json_value
                .as_bool()
                .with_context(|| format!("Expected a bool for Event variable, got {json_value}"))?;
            if should_trigger {
                value.trigger_on_next_frame();
            }
        }
        ValueWithMetadata::Vector2(value, _meta) => {
            value.0 = glam::DVec2::from_array(floats(json_value, "Vector2")?);
        }
        ValueWithMetadata::Vector3(value, _meta) => {
            value.0 = glam::DVec3::from_array(floats(json_value, "Vector3")?);
        }
        ValueWithMetadata::Vector4(value, _meta) => {
            value.0 = glam::DVec4::from_array(floats(json_value, "Vector4")?);
        }
        ValueWithMetadata::IntVector2(value, _meta) => {
            value.0 = glam::I64Vec2::from_array(ints(json_value, "IntVector2")?);
        }
        ValueWithMetadata::IntVector3(value, _meta) => {
            value.0 = glam::I64Vec3::from_array(ints(json_value, "IntVector3")?);
        }
        ValueWithMetadata::IntVector4(value, _meta) => {
            value.0 = glam::I64Vec4::from_array(ints(json_value, "IntVector4")?);
        }
        ValueWithMetadata::Matrix3(value, _meta) => {
            value.0 = glam::DMat3::from_rows_slice(
                matrix_rows::<3>(json_value, "Matrix3")?.as_flattened(),
            );
        }
        ValueWithMetadata::Matrix4(value, _meta) => {
            value.0 = glam::DMat4::from_rows_slice(
                matrix_rows::<4>(json_value, "Matrix4")?.as_flattened(),
            );
        }
        ValueWithMetadata::Color(value, _meta) => {
            let [r, g, b, a] = floats(json_value, "Color")?;
            (value.r, value.g, value.b, value.a) = (r as f32, g as f32, b as f32, a as f32);
        }
        ValueWithMetadata::Date(value, _meta) => {
            // [year, month, day, seconds].
            value.0 = glam::DVec4::from_array(floats(json_value, "Date")?);
        }
        ValueWithMetadata::Text(value, _meta) => {
            value.0 = json_value
                .as_str()
                .with_context(|| {
                    format!("Expected a string for String variable, got {json_value}")
                })?
                .to_owned();
        }
        ValueWithMetadata::Path(value, _meta) => {
            let path = json_value.as_str().with_context(|| {
                format!("Expected a string for Path variable, got {json_value}")
            })?;
            *value = PathValue::new(path);
        }
        ValueWithMetadata::ImageSize(value, _meta) => {
            let [width, height] = ints(json_value, "ImageSize")?;
            let dimension = |value: i64| {
                u32::try_from(value)
                    .map_err(|_| user_error!("{value} is not a valid image dimension"))
            };
            value.0 = utils::ImageSize::new(dimension(width)?, dimension(height)?)?;
        }
        ValueWithMetadata::RichText(_, _) => {
            // Cannot be overridden by JSON yet
            return Err(user_error!(
                "RichText variables cannot be overridden via JSON"
            ));
        }
        ValueWithMetadata::ImageEncoding(_, _) => {
            return Err(user_error!(
                "image encoding variables cannot be overridden via JSON"
            ));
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
        .with_context(|| format!("Expected an array for {type_name} variable, got {json_value}"))?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            parse(item).with_context(|| format!("{type_name} component {i} is not a number"))
        })
        .collect::<utils::Result<Vec<T>>>()?;
    let element_count = elements.len();
    elements
        .try_into()
        .map_err(|_| user_error!("{type_name} variable expects {N} elements, got {element_count}"))
}

fn floats<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[f64; N]> {
    numeric_components(json_value, type_name, serde_json::Value::as_f64)
}

fn ints<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[i64; N]> {
    numeric_components(json_value, type_name, serde_json::Value::as_i64)
}

/// Parse an `N`x`N` matrix written **row-major** (`[[m00, m01, ..], [m10, ..], ..]`
/// so it reads like the math).
fn matrix_rows<const N: usize>(
    json_value: &serde_json::Value,
    type_name: &str,
) -> utils::Result<[[f64; N]; N]> {
    let rows = json_value.as_array().with_context(|| {
        format!("Expected an array of rows for {type_name} variable, got {json_value}")
    })?;
    if rows.len() != N {
        return Err(user_error!(
            "{type_name} variable expects {N} rows, got {}",
            rows.len()
        ));
    }
    let mut matrix = [[0.0f64; N]; N];
    for (row, json_row) in matrix.iter_mut().zip(rows) {
        *row = floats::<N>(json_row, type_name)?;
    }
    Ok(matrix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enum_with_labels(labels: &[&str]) -> ValueWithMetadata {
        let options: Vec<EnumOption> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| EnumOption {
                as_int: i as i64,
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
        let mut value = ValueWithMetadata::Integer(IntegerValue(0), IntegerMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!(42)).unwrap();
        assert_eq!(
            value,
            ValueWithMetadata::Integer(IntegerValue(42), IntegerMetadata::default())
        );
    }

    #[test]
    fn ivec3_override_reads_an_integer_array() {
        let mut value = ValueWithMetadata::IntVector3(
            IntVector3Value(glam::I64Vec3::ZERO),
            IntVector3Metadata::default(),
        );
        apply_json_to_value(&mut value, &serde_json::json!([1, -2, 3])).unwrap();
        assert_eq!(
            value,
            ValueWithMetadata::IntVector3(
                IntVector3Value(glam::I64Vec3::new(1, -2, 3)),
                IntVector3Metadata::default()
            )
        );
    }

    /// A matrix is written row-major (natural math order); `transpose` reads
    /// its rows back out as the flat row-major array we fed in.
    #[test]
    fn mat3_override_reads_row_major_rows() {
        let mut value =
            ValueWithMetadata::Matrix3(Matrix3Value(glam::DMat3::ZERO), Matrix3Metadata::default());
        apply_json_to_value(
            &mut value,
            &serde_json::json!([[0., 1., 2.], [3., 4., 5.], [6., 7., 8.]]),
        )
        .unwrap();
        match value {
            ValueWithMetadata::Matrix3(value, _) => assert_eq!(
                value.0.to_rows_array(),
                [0., 1., 2., 3., 4., 5., 6., 7., 8.]
            ),
            _ => unreachable!(),
        }
    }

    #[test]
    fn vector_override_with_wrong_length_errors() {
        let mut value = ValueWithMetadata::IntVector3(
            IntVector3Value(glam::I64Vec3::ZERO),
            IntVector3Metadata::default(),
        );
        assert!(apply_json_to_value(&mut value, &serde_json::json!([1, 2])).is_err());
    }

    #[test]
    fn string_override_round_trips() {
        let mut value = ValueWithMetadata::Text(TextValue(String::new()), TextMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!("a/b/c.png")).unwrap();
        assert_eq!(
            value,
            ValueWithMetadata::Text(TextValue("a/b/c.png".to_owned()), TextMetadata::default())
        );
    }

    /// A store reading the Bool `source`.
    fn reading_source() -> ValueStore {
        let read = runtime::StoredRead {
            key: ValueKey::UnwiredNodeInput {
                scene: runtime::SceneId::from_raw(0),
                node: runtime::NodeId::new(0, 0),
                slot: slots::SlotPath::of_slot(slots::SlotId::new("source").unwrap()),
            },
            declaration: runtime::EntryDeclaration {
                data_type: runtime::operations::prelude::DataType::BOOL,
                label: "Source".to_owned(),
                default: Value::Bool(BoolValue(false)),
                editing_spec: ValueMetadata::Bool(BoolMetadata::default()),
            },
        };
        let entry = runtime::operations::prelude::Function {
            stored_reads: vec![read],
            ..Default::default()
        };
        let module = runtime::operations::ModuleBuilder::new()
            .finish(entry)
            .unwrap();
        ValueStore::seeded(&module).unwrap()
    }

    #[test]
    fn an_override_names_a_value_by_its_slot_or_its_label() {
        for name in ["source", "Source"] {
            let overrides = HashMap::from([(name.to_owned(), serde_json::json!(true))]);
            let written = overrides_as_values(&reading_source(), &overrides).unwrap();
            assert_eq!(written.len(), 1);
            assert_eq!(written[0].1, Value::Bool(BoolValue(true)));
        }
    }

    #[test]
    fn unmatched_override_key_is_an_error() {
        let overrides = HashMap::from([("sorce".to_owned(), serde_json::json!(true))]); // typo
        assert!(overrides_as_values(&reading_source(), &overrides).is_err());
    }
}

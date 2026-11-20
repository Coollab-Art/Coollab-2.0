//! What a test's driver gives its root, as the root's arguments: its own
//! inputs and the inherited roles it reads, each named by its slot id in a
//! variant's `inputs`. What a variant leaves unnamed, the driver fills: an
//! input at its default, a role from the driver's own fixed values and the
//! variant's `clock` (the test-side version of the slots plan's "Auto and
//! overrides").

use crate::test_definition::TestClock;
use compiler::data_graph::ErasedDataNode;
use runtime::operations::prelude::{DataType, Module};
use runtime::{Clock, EntryParameter};
use slots::prelude::*;
use slots::{Encoding, InheritedRole, Role, SlotType};
use std::collections::BTreeMap;
use utils::{ImageSize, OptionExt, ResultExt, internal_error, unsupported_error, user_error};

/// What a test's root takes: its own inputs, in the order its entry function
/// takes them, and the inherited roles it reads.
pub struct RootSignature {
    inputs: Vec<RootInput>,
    roles: Vec<InheritedRole>,
}

/// An input of a test's root playing no inherited role: the slot id a
/// variant names it by, and how it is edited, which gives its default and
/// how its JSON reads.
struct RootInput {
    id: String,
    editing_spec: ValueMetadata,
}

impl RootSignature {
    /// `root`'s own inputs, read off its pins before it compiles: each pin
    /// playing no inherited role, which its entry function takes at its
    /// index (`compile_root`). Each needs a default: no driver can make one
    /// up.
    pub fn of_root(root: &dyn ErasedDataNode) -> utils::Result<Self> {
        let mut inputs = Vec::new();
        for pin in root.input_pins() {
            if pin.is_inherited() || pin.from().is_some() {
                continue;
            }
            if matches!(pin.data_type(), DataType::Slot(SlotType::Bundle { .. })) {
                // Its parts would be as many parameters, shifting the indices
                // of the inputs after it.
                return Err(unsupported_error!(
                    "the Bundle input '{}' at the root of a test",
                    pin.name()
                ));
            }
            let editing_spec = pin.metadata().with_context(|| {
                format!("the test's root input '{}' has no default", pin.name())
            })?;
            inputs.push(RootInput {
                id: pin.name().to_owned(),
                editing_spec: editing_spec.clone(),
            });
        }
        Ok(Self {
            inputs,
            roles: Vec::new(),
        })
    }

    /// With the inherited roles `module`, the root compiled, reads.
    pub fn reading_roles_of(self, module: &Module) -> Self {
        let roles = module
            .entry_function()
            .parameters
            .values()
            .filter_map(|parameter| parameter.role.as_ref().and_then(Role::inherited))
            .cloned()
            .collect();
        Self { roles, ..self }
    }

    /// What a variant can name, for a message.
    fn names(&self) -> String {
        let inputs = self.inputs.iter().map(|input| input.id.clone());
        let roles = self.roles.iter().map(|role| role.slot_id().to_string());
        let names: Vec<String> = inputs.chain(roles).collect();
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    }
}

/// What the driver gives a test's root for the date when its variant names
/// none, so a render never depends on the machine's clock: 2026-01-15 at
/// noon.
const TEST_DATE: [f64; 4] = [2026.0, 1.0, 15.0, 12.0 * 3600.0];

/// What a test's driver gives a variant's simulation, frame after frame.
#[derive(Debug, Clone)]
pub struct TestInputs {
    /// `None` for a test outputting a value, which has none.
    pub render_size: Option<ImageSize>,
    /// The root's own inputs, by index.
    inputs: Vec<Value>,
    /// The roles the variant gives, instead of the driver's own values.
    roles: Vec<(InheritedRole, Value)>,
    clock: TestClock,
}

impl TestInputs {
    /// What `given` - a variant's `inputs` - names, read for `signature`'s
    /// root, on `clock`, at `render_size`. A name the root has no input or
    /// role of is an error: a typo would otherwise silently do nothing, and
    /// a test of several sources would render two variants alike while
    /// comparing them to two references (`158-Test Sources.md`).
    pub fn resolve(
        given: &BTreeMap<String, serde_json::Value>,
        signature: &RootSignature,
        render_size: Option<ImageSize>,
        clock: TestClock,
    ) -> utils::Result<Self> {
        let render_size_id = InheritedRole::render_size().slot_id();
        let mut inputs: Vec<ValueWithMetadata> = signature
            .inputs
            .iter()
            .map(|input| input.editing_spec.with_default_value())
            .collect();
        let mut roles = Vec::new();
        for (name, json_value) in given {
            let read = |value: &mut ValueWithMetadata| {
                apply_json_to_value(value, json_value)
                    .with_context(|| format!("reading the input '{name}'"))
            };
            if let Some(index) = signature.inputs.iter().position(|input| input.id == *name) {
                read(&mut inputs[index])?;
                continue;
            }
            let Some(role) = signature
                .roles
                .iter()
                .find(|role| role.slot_id().as_str() == name)
            else {
                return Err(user_error!(
                    "the input '{name}' is none the test's root takes; it takes: {}",
                    signature.names()
                ));
            };
            // The driver's size, which the variant's chose (`Variant::render_size`).
            if role.slot_id() == render_size_id {
                continue;
            }
            let mut value = DataType::Slot(role.slot_type())
                .default_metadata()
                .with_internal_context(|| format!("the {role} has no editing metadata"))?
                .with_default_value();
            read(&mut value)?;
            roles.push((role.clone(), value.to_value()));
        }
        Ok(Self {
            render_size,
            inputs: inputs.iter().map(ValueWithMetadata::to_value).collect(),
            roles,
            clock,
        })
    }

    /// The clock of the test's frame `frame`.
    pub fn clock_of(&self, frame: u32) -> utils::Result<Clock> {
        self.clock.of_frame(frame)
    }

    /// What the driver gives `parameter` of the root, on the frame of
    /// `clock`: what the variant names, else an input's default, else the
    /// driver's own value of a role.
    pub fn argument(&self, parameter: EntryParameter<'_>, clock: &Clock) -> utils::Result<Value> {
        let role = match parameter {
            EntryParameter::Input(index) => {
                return self
                    .inputs
                    .get(index)
                    .cloned()
                    .with_internal_context(|| format!("the test's root has no input {index}"));
            }
            EntryParameter::Role(role) => role,
        };
        if let Some((_, value)) = self.roles.iter().find(|(given, _)| given == role) {
            return Ok(value.clone());
        }
        match role {
            InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
            InheritedRole::RenderSize { .. } => self
                .render_size
                .map(|size| Value::ImageSize(ImageSizeValue(size)))
                .context("the scene reads the render size, but it outputs a value, so it has none")
                .fix("output an image, or read no render size"),
            InheritedRole::CurrentDate => {
                let [year, month, day, seconds] = TEST_DATE;
                Ok(Value::Date(DateValue(glam::DVec4::new(
                    year, month, day, seconds,
                ))))
            }
            InheritedRole::TickProgress => {
                Ok(Value::Normalized(Clock::FULLY_ADVANCED_TICK_PROGRESS))
            }
            // What a reference PNG holds.
            InheritedRole::OutputEncoding => Ok(Value::ImageEncoding(ImageEncodingValue(
                Encoding::SRGB_U8_STRAIGHT,
            ))),
        }
    }
}

/// `json_value` read as an image size, `[width, height]`: a variant's
/// `inputs.render_size`, which it reads before anything compiles.
pub fn read_image_size(json_value: &serde_json::Value) -> utils::Result<ImageSize> {
    let mut value = DataType::IMAGE_SIZE
        .default_metadata()
        .internal_context("an image size has editing metadata")?
        .with_default_value();
    apply_json_to_value(&mut value, json_value)?;
    match value.to_value() {
        Value::ImageSize(size) => Ok(size.0),
        value => Err(internal_error!("an image size read as {value:?}")),
    }
}

/// `json_value` as a number, for a `kind` value.
fn number(json_value: &serde_json::Value, kind: &str) -> utils::Result<f64> {
    json_value
        .as_f64()
        .with_context(|| format!("Expected a number for {kind} input, got {json_value}"))
}

fn apply_json_to_value(
    value: &mut ValueWithMetadata,
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    match value {
        ValueWithMetadata::Number(value, _meta) => {
            value.0 = json_value
                .as_f64()
                .with_context(|| format!("Expected a number for Float input, got {json_value}"))?;
        }
        ValueWithMetadata::Integer(value, _meta) => {
            value.0 = json_value
                .as_i64()
                .with_context(|| format!("Expected an integer for Int input, got {json_value}"))?;
        }
        ValueWithMetadata::Enum(value, meta) => {
            // A number selects by value (`as_int` - what the shader reads); a
            // string selects by label. An off-list int is kept (the ISF spec allows it and
            // sends it to the shader anyways), but an off-list label is a
            // typo and gives a hard error.
            if let Some(as_int) = json_value.as_i64() {
                *value = EnumValue::from_int(as_int, &meta.options);
            } else if let Some(label) = json_value.as_str() {
                let resolved =
                    EnumValue::from_label(label, &meta.options).context("the enum input")?;
                if resolved.as_int().is_none() {
                    return Err(user_error!("Enum input has no option labeled '{label}'"));
                }
                *value = resolved;
            } else {
                return Err(user_error!(
                    "Expected an integer value or a label string for Enum input, got {json_value}"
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
                .with_context(|| format!("Expected a bool for Bool input, got {json_value}"))?;
        }
        ValueWithMetadata::Event(value, _meta) => {
            let should_trigger = json_value
                .as_bool()
                .with_context(|| format!("Expected a bool for Event input, got {json_value}"))?;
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
                .with_context(|| format!("Expected a string for String input, got {json_value}"))?
                .to_owned();
        }
        ValueWithMetadata::Path(value, _meta) => {
            let path = json_value
                .as_str()
                .with_context(|| format!("Expected a string for Path input, got {json_value}"))?;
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
            // No JSON form yet.
            return Err(user_error!("a RichText input cannot be given in JSON"));
        }
        ValueWithMetadata::ImageEncoding(_, _) => {
            return Err(user_error!(
                "an image encoding input cannot be given in JSON"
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
        .with_context(|| format!("Expected an array for {type_name} input, got {json_value}"))?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            parse(item).with_context(|| format!("{type_name} component {i} is not a number"))
        })
        .collect::<utils::Result<Vec<T>>>()?;
    let element_count = elements.len();
    elements
        .try_into()
        .map_err(|_| user_error!("{type_name} input expects {N} elements, got {element_count}"))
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
        format!("Expected an array of rows for {type_name} input, got {json_value}")
    })?;
    if rows.len() != N {
        return Err(user_error!(
            "{type_name} input expects {N} rows, got {}",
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
    fn enum_input_by_label_resolves_int() {
        let mut value = enum_with_labels(&["red", "green", "blue"]);
        apply_json_to_value(&mut value, &serde_json::json!("blue")).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn enum_input_by_value_still_works() {
        let mut value = enum_with_labels(&["red", "green", "blue"]);
        apply_json_to_value(&mut value, &serde_json::json!(1)).unwrap();
        assert_eq!(enum_index(&value), 1);
    }

    #[test]
    fn enum_input_by_unknown_label_errors() {
        let mut value = enum_with_labels(&["red", "green"]);
        assert!(apply_json_to_value(&mut value, &serde_json::json!("purple")).is_err());
    }

    #[test]
    fn enum_input_by_ambiguous_label_errors_but_value_works() {
        // Two options share the label "green" (like ISF dropdowns can) - selecting
        // by label is ambiguous and must error; selecting by value still works.
        let mut value = enum_with_labels(&["red", "green", "green"]);
        assert!(apply_json_to_value(&mut value, &serde_json::json!("green")).is_err());
        apply_json_to_value(&mut value, &serde_json::json!(2)).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn uint_input_reads_a_non_negative_integer() {
        let mut value = ValueWithMetadata::Integer(IntegerValue(0), IntegerMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!(42)).unwrap();
        assert_eq!(
            value,
            ValueWithMetadata::Integer(IntegerValue(42), IntegerMetadata::default())
        );
    }

    #[test]
    fn ivec3_input_reads_an_integer_array() {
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
    fn mat3_input_reads_row_major_rows() {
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
    fn vector_input_with_wrong_length_errors() {
        let mut value = ValueWithMetadata::IntVector3(
            IntVector3Value(glam::I64Vec3::ZERO),
            IntVector3Metadata::default(),
        );
        assert!(apply_json_to_value(&mut value, &serde_json::json!([1, 2])).is_err());
    }

    #[test]
    fn string_input_round_trips() {
        let mut value = ValueWithMetadata::Text(TextValue(String::new()), TextMetadata::default());
        apply_json_to_value(&mut value, &serde_json::json!("a/b/c.png")).unwrap();
        assert_eq!(
            value,
            ValueWithMetadata::Text(TextValue("a/b/c.png".to_owned()), TextMetadata::default())
        );
    }

    /// A root taking `amount`, a number at 0.25, and reading the date.
    fn signature() -> RootSignature {
        RootSignature {
            inputs: vec![RootInput {
                id: "amount".to_owned(),
                editing_spec: ValueMetadata::Number(NumberMetadata {
                    default: 0.25,
                    ..NumberMetadata::default()
                }),
            }],
            roles: vec![InheritedRole::CurrentDate],
        }
    }

    fn resolve(given: serde_json::Value) -> utils::Result<TestInputs> {
        let given: BTreeMap<String, serde_json::Value> = serde_json::from_value(given).unwrap();
        TestInputs::resolve(&given, &signature(), None, TestClock::default())
    }

    fn argument(inputs: &TestInputs, parameter: EntryParameter<'_>) -> Value {
        inputs
            .argument(parameter, &Clock::starting_at(0, 60.0))
            .unwrap()
    }

    #[test]
    fn an_input_unnamed_is_given_its_default_and_a_named_one_its_value() {
        let unnamed = resolve(serde_json::json!({})).unwrap();
        assert_eq!(
            argument(&unnamed, EntryParameter::Input(0)),
            Value::Number(NumberValue(0.25))
        );
        let named = resolve(serde_json::json!({ "amount": 0.75 })).unwrap();
        assert_eq!(
            argument(&named, EntryParameter::Input(0)),
            Value::Number(NumberValue(0.75))
        );
    }

    /// A role the variant names is given its value; one it doesn't, the
    /// driver's own.
    #[test]
    fn a_named_role_overrides_the_driver_s() {
        let date = |inputs: &TestInputs| {
            argument(inputs, EntryParameter::Role(&InheritedRole::CurrentDate))
        };
        let named = resolve(serde_json::json!({ "current_date": [1997, 9, 15, 34320] })).unwrap();
        assert_eq!(
            date(&named),
            Value::Date(DateValue(glam::DVec4::new(1997.0, 9.0, 15.0, 34320.0)))
        );
        assert_ne!(date(&resolve(serde_json::json!({})).unwrap()), date(&named));
    }

    /// A typo, or a role the root doesn't read, would do nothing.
    #[test]
    fn a_name_the_root_has_no_input_or_role_of_is_an_error() {
        assert!(resolve(serde_json::json!({ "amonut": 0.5 })).is_err());
        assert!(resolve(serde_json::json!({ "current_time": 1.0 })).is_err());
    }
}

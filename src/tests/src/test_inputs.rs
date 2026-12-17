//! What a test's driver gives its root, as the root's arguments: its own
//! inputs and the inherited roles it reads, each named by its slot id in a
//! variant's `inputs`, an input changed on a frame in its `inputs_at`. What a
//! variant leaves unnamed, the driver fills: an input at its default, a role
//! from the driver's own fixed values and the variant's `clock`.

use crate::test_definition::{TestClock, Variant};
use compiler::hir_graph::ErasedHirNode;
use media::DecodedAudio;
use runtime::operations::prelude::{DataType, Executable};
use runtime::{Clock, Data, EntryParameter, audio_argument};
use slots::prelude::*;
use slots::{AngleUnit, EditingSpec, InheritedRole, Role, SlotType, Stored};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use utils::{ImageSize, OptionExt, ResultExt, internal_error, unsupported_error, user_error};

/// What a test's root takes: its own inputs, by name, and the inherited
/// roles it reads.
pub struct RootSignature {
    inputs: Vec<RootInput>,
    roles: Vec<InheritedRole>,
}

/// An input of a test's root playing no inherited role: the slot id a
/// variant names it by, its default, and how it is edited, which gives an
/// Enum's options its JSON reads.
struct RootInput {
    id: String,
    default: Value,
    editing_spec: EditingSpec,
}

impl RootSignature {
    /// `root`'s own inputs, read off its pins before it compiles: each pin
    /// playing no inherited role, which its entry function names its
    /// parameter after (`EntryParameter::Input`). Each needs a default: no
    /// driver can make one up.
    pub fn of_root(root: &dyn ErasedHirNode) -> utils::Result<Self> {
        let mut inputs = Vec::new();
        for pin in root.input_pins() {
            if pin.is_inherited() || pin.from().is_some() {
                continue;
            }
            if matches!(pin.pin_type().as_data_slot(), Some(SlotType::Bundle { .. })) {
                // Its parts would be as many parameters, named after none of
                // its input.
                return Err(unsupported_error!(
                    "the Bundle input '{}' at the root of a test",
                    pin.name()
                ));
            }
            let default = pin.default_value().with_context(|| {
                format!("the test's root input '{}' has no default", pin.name())
            })?;
            inputs.push(RootInput {
                id: pin.name().to_owned(),
                default: default.clone(),
                editing_spec: pin.editing_spec().clone(),
            });
        }
        Ok(Self {
            inputs,
            roles: Vec::new(),
        })
    }

    /// With the inherited roles `executable`, the root compiled, reads.
    pub fn with_roles_read_by(self, executable: &Executable) -> Self {
        let roles = executable
            .entry_function()
            .code
            .parameters
            .values()
            .filter_map(|parameter| parameter.role.as_ref().and_then(Role::inherited))
            .cloned()
            .collect();
        Self { roles, ..self }
    }

    /// Whether the root reads the render size, so that its driver gives it
    /// one: what renders an image, or reads an image's size. Known once the
    /// root compiled (`with_roles_read_by`).
    pub fn reads_render_size(&self) -> bool {
        (self.roles.iter()).any(|role| matches!(role, InheritedRole::RenderSize { .. }))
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

/// What a test's driver gives a variant's simulation, frame after frame: the
/// arguments of its root.
#[derive(Debug, Clone)]
pub struct TestArguments {
    /// `Some` exactly when the root reads the render size
    /// (`RootSignature::reads_render_size`).
    pub render_size: Option<ImageSize>,
    /// The root's own inputs, by name, before the first frame of
    /// `own_inputs_from`.
    own_inputs: BTreeMap<String, Value>,
    /// The root's own inputs from each frame a variant's `inputs_at` sets
    /// some on, all of them, by name.
    own_inputs_from: BTreeMap<u32, BTreeMap<String, Value>>,
    /// The roles the variant gives, instead of the driver's own values.
    roles: Vec<(InheritedRole, Value)>,
    clock: TestClock,
}

impl TestArguments {
    /// What `variant` names in its `inputs` and `inputs_at`, read for
    /// `signature`'s root, on its clock, at `render_size`. A name the root
    /// has no input or role of is an error: a typo would otherwise silently do
    /// nothing, and a test of several sources would render two variants alike
    /// while comparing them to two references (`158-Test Sources.md`). So is
    /// a role in `inputs_at`: the driver gives each role on every frame.
    pub fn resolve(
        variant: &Variant,
        signature: &RootSignature,
        render_size: Option<ImageSize>,
    ) -> utils::Result<Self> {
        let render_size_id = InheritedRole::render_size().slot_id();
        let mut own_inputs: BTreeMap<String, Value> = signature
            .inputs
            .iter()
            .map(|input| (input.id.clone(), input.default.clone()))
            .collect();
        let mut roles = Vec::new();
        for (name, json_value) in &variant.inputs {
            let read = |value: &mut Value, options: &[EnumOption]| {
                apply_json_to_value(value, options, json_value)
                    .with_context(|| format!("reading the input '{name}'"))
            };
            if let (Some(input), Some(value)) = (
                signature.inputs.iter().find(|input| input.id == *name),
                own_inputs.get_mut(name),
            ) {
                read(value, input.editing_spec.options())?;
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
            if let InheritedRole::Audio { .. } = role {
                return Err(user_error!(
                    "the input '{name}' is the audio, which a test cannot set"
                )
                .fix(format!("remove '{name}' from the variant's inputs")));
            }
            let mut value = DataType::Slot(role.slot_type())
                .default_value()
                .with_internal_context(|| format!("the {role} has no default"))?;
            read(&mut value, &[])?;
            roles.push((role.clone(), value));
        }
        let own_inputs_from = own_inputs_from(&variant.inputs_at, signature, &own_inputs)?;
        Ok(Self {
            render_size,
            own_inputs,
            own_inputs_from,
            roles,
            clock: variant.clock.clone(),
        })
    }

    /// The clock of the test's frame `frame`.
    pub fn clock_of(&self, frame: u32) -> utils::Result<Clock> {
        self.clock.of_frame(frame)
    }

    /// What the driver gives `parameter` of the root on the test's frame
    /// `frame`, of clock `clock`, part by part: what the variant names, else
    /// an input's default, else the driver's own value of a role.
    pub fn argument(
        &self,
        parameter: EntryParameter<'_>,
        frame: u32,
        clock: &Clock,
    ) -> utils::Result<Vec<Data>> {
        let role = match parameter {
            EntryParameter::Input(name) => {
                let own_inputs = (self.own_inputs_from.range(..=frame).next_back())
                    .map_or(&self.own_inputs, |(_, own_inputs)| own_inputs);
                let value = own_inputs
                    .get(name)
                    .cloned()
                    .with_internal_context(|| format!("the test's root has no input '{name}'"))?;
                return Ok(vec![Data::Value(value)]);
            }
            EntryParameter::Role(role) => role,
        };
        if let InheritedRole::Audio { history } = role {
            let window =
                test_audio()?.window_ending_at(clock.current_time_in_nanoseconds, *history);
            return Ok(audio_argument(
                window,
                f64::from(media::DECODED_SAMPLE_RATE_IN_HERTZ),
            ));
        }
        Ok(vec![Data::Value(self.role_value(role, clock)?)])
    }

    /// What the driver gives `role`, of a single value, on the frame of `clock`.
    fn role_value(&self, role: &InheritedRole, clock: &Clock) -> utils::Result<Value> {
        if let Some((_, value)) = self.roles.iter().find(|(given, _)| given == role) {
            return Ok(value.clone());
        }
        match role {
            InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
            InheritedRole::RenderSize { .. } => self
                .render_size
                .map(|size| Value::ImageSize(ImageSizeValue(size)))
                .internal_context(
                    "the root reads the render size, but its driver gave it none, finding no read of it",
                ),
            InheritedRole::CurrentDate => {
                let [year, month, day, seconds] = TEST_DATE;
                Ok(Value::Date(DateValue(glam::DVec4::new(
                    year, month, day, seconds,
                ))))
            }
            InheritedRole::TickProgress => {
                Ok(Value::Percentage(Clock::FULLY_ADVANCED_TICK_PROGRESS))
            }
            InheritedRole::Placement => Ok(Value::Integer(IntegerValue(runtime::ENTRY_PLACEMENT))),
            // The arguments from 0 to 1, and room for the values a wave of amplitude 1 and an
            // easing from 0 to 1 take.
            InheritedRole::ViewedArguments => {
                Ok(Value::Vector2(Vector2Value(glam::DVec2::new(0.0, 1.0))))
            }
            InheritedRole::ViewedValues => {
                Ok(Value::Vector2(Vector2Value(glam::DVec2::new(-1.2, 1.2))))
            }
            // What a reference PNG holds.
            InheritedRole::OutputStorage => Ok(Value::ImageStorage(ImageStorageValue(
                Stored::SRGB_U8_STRAIGHT,
            ))),
            InheritedRole::Audio { .. } => Err(internal_error!(
                "the audio is a Table, not a single value"
            )),
        }
    }
}

/// The root's own inputs from each frame of `inputs_at`, all of them: those
/// before it, `own_inputs` before the first, with the ones it sets read over.
fn own_inputs_from(
    inputs_at: &BTreeMap<u32, BTreeMap<String, serde_json::Value>>,
    signature: &RootSignature,
    own_inputs: &BTreeMap<String, Value>,
) -> utils::Result<BTreeMap<u32, BTreeMap<String, Value>>> {
    let mut from = BTreeMap::new();
    let mut current = own_inputs.clone();
    for (frame, given) in inputs_at {
        for (name, json_value) in given {
            let (Some(input), Some(value)) = (
                signature.inputs.iter().find(|input| input.id == *name),
                current.get_mut(name),
            ) else {
                let is_a_role =
                    (signature.roles.iter()).any(|role| role.slot_id().as_str() == name);
                return Err(if is_a_role {
                    user_error!(
                        "the input '{name}' set on frame {frame} is a role, which the driver gives on every frame"
                    )
                    .fix(format!("give '{name}' in the variant's `inputs`"))
                } else {
                    user_error!(
                        "the input '{name}' set on frame {frame} is none the test's root takes; it takes: {}",
                        signature.names()
                    )
                });
            };
            apply_json_to_value(value, input.editing_spec.options(), json_value)
                .with_context(|| format!("reading the input '{name}' set on frame {frame}"))?;
        }
        from.insert(*frame, current.clone());
    }
    Ok(from)
}

/// What the tests hear in place of a microphone, decoded once for them all
/// (`test-audio/README.md`).
fn test_audio() -> utils::Result<&'static DecodedAudio> {
    static TEST_AUDIO: OnceLock<utils::Result<DecodedAudio>> = OnceLock::new();
    TEST_AUDIO
        .get_or_init(|| DecodedAudio::decode(&media::test_audio_file()))
        .as_ref()
        .map_err(Clone::clone)
}

/// `json_value` read as an image size, `[width, height]`: a variant's
/// `inputs.render_size`, which it reads before anything compiles.
pub fn read_image_size(json_value: &serde_json::Value) -> utils::Result<ImageSize> {
    let mut value = DataType::IMAGE_SIZE
        .default_value()
        .internal_context("an image size has a default")?;
    apply_json_to_value(&mut value, &[], json_value)?;
    match value {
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

/// Reads `json_value` into `value`: an Enum's by one of `options`, its
/// label or its integer.
fn apply_json_to_value(
    value: &mut Value,
    options: &[EnumOption],
    json_value: &serde_json::Value,
) -> utils::Result<()> {
    let type_name = value.variant_name();
    // An angle is written in degrees, as a person reads one.
    if let Value::Angle(AngleValue(radians)) | Value::Rotation2D(Rotation2DValue(radians)) = value {
        *radians = AngleUnit::Degrees.converted(number(json_value, type_name)?, AngleUnit::Radians);
        return Ok(());
    }
    if let Some(components) = value.float_components_mut() {
        return read_components(components, json_value, type_name, serde_json::Value::as_f64);
    }
    if let Some(components) = value.integer_components_mut() {
        return read_components(components, json_value, type_name, serde_json::Value::as_i64);
    }
    match value {
        // Read above.
        Value::Number(_)
        | Value::Integer(_)
        | Value::Percentage(_)
        | Value::SignedPercentage(_)
        | Value::Opacity(_)
        | Value::Angle(_)
        | Value::Length(_)
        | Value::SignedDistance(_)
        | Value::Rotation2D(_)
        | Value::Frequency(_)
        | Value::Depth(_)
        | Value::RelativeDepth(_)
        | Value::Position2D(_)
        | Value::Displacement2D(_)
        | Value::Direction2D(_)
        | Value::Size2D(_)
        | Value::Position3D(_)
        | Value::Displacement3D(_)
        | Value::Direction3D(_)
        | Value::Vector2(_)
        | Value::Vector3(_)
        | Value::Vector4(_)
        | Value::IntVector2(_)
        | Value::IntVector3(_)
        | Value::IntVector4(_) => {}
        // A quaternion, normalized as it is read.
        Value::Rotation3D(rotation) => {
            let mut components = rotation.components();
            read_components(
                &mut components,
                json_value,
                type_name,
                serde_json::Value::as_f64,
            )?;
            *rotation = Rotation3DValue::try_from(components)?;
        }
        Value::Enum(value) => {
            // A number selects by value (`as_int` - what the shader reads); a
            // string selects by label. An off-list int is kept (the ISF spec allows it and
            // sends it to the shader anyways), but an off-list label is a
            // typo and gives a hard error.
            if let Some(as_int) = json_value.as_i64() {
                *value = EnumValue::from_int(as_int, options);
            } else if let Some(label) = json_value.as_str() {
                let resolved = EnumValue::from_label(label, options).context("the enum input")?;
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
        // A time is written in seconds.
        Value::TimePoint(value) => {
            *value = TimePointValue::from_seconds_f64(number(json_value, "time")?);
        }
        Value::Duration(value) => {
            *value = DurationValue::from_seconds_f64(number(json_value, "duration")?);
        }
        Value::Radiance(value) => {
            let [r, g, b, a] = floats(json_value, "Radiance")?;
            *value = RadianceValue::new(r as f32, g as f32, b as f32, a as f32);
        }
        Value::Bool(value) => {
            value.0 = json_value
                .as_bool()
                .with_context(|| format!("Expected a bool for Bool input, got {json_value}"))?;
        }
        Value::Event(value) => {
            let should_trigger = json_value
                .as_bool()
                .with_context(|| format!("Expected a bool for Event input, got {json_value}"))?;
            *value = EventValue::triggered_if(should_trigger);
        }
        Value::Matrix3(value) => {
            value.0 = glam::DMat3::from_rows_slice(
                matrix_rows::<3>(json_value, "Matrix3")?.as_flattened(),
            );
        }
        Value::Matrix4(value) => {
            value.0 = glam::DMat4::from_rows_slice(
                matrix_rows::<4>(json_value, "Matrix4")?.as_flattened(),
            );
        }
        Value::Color(value) => {
            let [r, g, b, a] = floats(json_value, "Color")?;
            (value.r, value.g, value.b, value.a) = (r as f32, g as f32, b as f32, a as f32);
        }
        Value::Date(value) => {
            // [year, month, day, seconds].
            value.0 = glam::DVec4::from_array(floats(json_value, "Date")?);
        }
        Value::Text(value) => {
            value.0 = json_value
                .as_str()
                .with_context(|| format!("Expected a string for Text input, got {json_value}"))?
                .to_owned();
        }
        Value::Path(value) => {
            let path = json_value
                .as_str()
                .with_context(|| format!("Expected a string for Path input, got {json_value}"))?;
            *value = PathValue::new(path);
        }
        Value::ImageSize(value) => {
            let [width, height] = ints(json_value, "ImageSize")?;
            #[expect(
                clippy::map_err_ignore,
                reason = "a TryFromIntError says only that the number did not fit, which ours says with it"
            )]
            let dimension = |value: i64| {
                u32::try_from(value)
                    .map_err(|_| user_error!("{value} is not a valid image dimension"))
            };
            value.0 = ImageSize::new(dimension(width)?, dimension(height)?)?;
        }
        Value::RichText(_) => {
            // No JSON form yet.
            return Err(user_error!("a RichText input cannot be given in JSON"));
        }
        Value::ImageStorage(_) => {
            return Err(user_error!(
                "an image storage input cannot be given in JSON"
            ));
        }
    }

    Ok(())
}

/// Reads into `components` one number for one, else an array of as many,
/// erroring with `type_name` in the message.
fn read_components<T: Copy>(
    components: &mut [T],
    json_value: &serde_json::Value,
    type_name: &str,
    parse: impl Fn(&serde_json::Value) -> Option<T>,
) -> utils::Result<()> {
    if let [single] = components {
        *single = parse(json_value).with_context(|| {
            format!("Expected a number for {type_name} input, got {json_value}")
        })?;
        return Ok(());
    }
    let elements = parsed_array(json_value, type_name, &parse)?;
    if elements.len() != components.len() {
        return Err(user_error!(
            "{type_name} input expects {} elements, got {}",
            components.len(),
            elements.len()
        ));
    }
    components.copy_from_slice(&elements);
    Ok(())
}

/// Parse a JSON array of exactly `N` numbers, erroring with `type_name` in the message.
#[expect(
    clippy::map_err_ignore,
    reason = "a failed conversion gives back the Vec, no error"
)]
fn numeric_components<const N: usize, T>(
    json_value: &serde_json::Value,
    type_name: &str,
    parse: impl Fn(&serde_json::Value) -> Option<T>,
) -> utils::Result<[T; N]> {
    let elements = parsed_array(json_value, type_name, &parse)?;
    let element_count = elements.len();
    elements
        .try_into()
        .map_err(|_| user_error!("{type_name} input expects {N} elements, got {element_count}"))
}

/// A JSON array of numbers, each read by `parse`.
fn parsed_array<T>(
    json_value: &serde_json::Value,
    type_name: &str,
    parse: &impl Fn(&serde_json::Value) -> Option<T>,
) -> utils::Result<Vec<T>> {
    json_value
        .as_array()
        .with_context(|| format!("Expected an array for {type_name} input, got {json_value}"))?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            parse(item).with_context(|| format!("{type_name} component {i} is not a number"))
        })
        .collect()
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

    fn options_labelled(labels: &[&str]) -> Vec<EnumOption> {
        labels
            .iter()
            .enumerate()
            .map(|(i, label)| EnumOption {
                as_int: i as i64,
                as_string: (*label).to_owned(),
                shown_as: None,
            })
            .collect()
    }

    /// The enum `json` selects among options labelled `labels`.
    fn enum_read(labels: &[&str], json: serde_json::Value) -> utils::Result<Value> {
        let options = options_labelled(labels);
        let mut value = Value::Enum(EnumValue::from_index(0, &options).unwrap());
        apply_json_to_value(&mut value, &options, &json)?;
        Ok(value)
    }

    fn enum_index(value: &Value) -> usize {
        // These test options use as_int == position, so reading the underlying
        // int back out recovers the selected index.
        match value {
            Value::Enum(value) => {
                value.as_int().expect("test enum value has a resolved int") as usize
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn enum_input_by_label_resolves_int() {
        let value = enum_read(&["red", "green", "blue"], serde_json::json!("blue")).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn enum_input_by_value_still_works() {
        let value = enum_read(&["red", "green", "blue"], serde_json::json!(1)).unwrap();
        assert_eq!(enum_index(&value), 1);
    }

    #[test]
    fn enum_input_by_unknown_label_errors() {
        assert!(enum_read(&["red", "green"], serde_json::json!("purple")).is_err());
    }

    #[test]
    fn enum_input_by_ambiguous_label_errors_but_value_works() {
        // Two options share the label "green" (like ISF dropdowns can) - selecting
        // by label is ambiguous and must error; selecting by value still works.
        let labels = ["red", "green", "green"];
        assert!(enum_read(&labels, serde_json::json!("green")).is_err());
        let value = enum_read(&labels, serde_json::json!(2)).unwrap();
        assert_eq!(enum_index(&value), 2);
    }

    #[test]
    fn uint_input_reads_a_non_negative_integer() {
        let mut value = Value::Integer(IntegerValue(0));
        apply_json_to_value(&mut value, &[], &serde_json::json!(42)).unwrap();
        assert_eq!(value, Value::Integer(IntegerValue(42)));
    }

    #[test]
    fn ivec3_input_reads_an_integer_array() {
        let mut value = Value::IntVector3(IntVector3Value(glam::I64Vec3::ZERO));
        apply_json_to_value(&mut value, &[], &serde_json::json!([1, -2, 3])).unwrap();
        assert_eq!(
            value,
            Value::IntVector3(IntVector3Value(glam::I64Vec3::new(1, -2, 3)))
        );
    }

    /// A matrix is written row-major (natural math order); `transpose` reads
    /// its rows back out as the flat row-major array we fed in.
    #[test]
    fn mat3_input_reads_row_major_rows() {
        let mut value = Value::Matrix3(Matrix3Value(glam::DMat3::ZERO));
        apply_json_to_value(
            &mut value,
            &[],
            &serde_json::json!([[0., 1., 2.], [3., 4., 5.], [6., 7., 8.]]),
        )
        .unwrap();
        match value {
            Value::Matrix3(value) => assert_eq!(
                value.0.to_rows_array(),
                [0., 1., 2., 3., 4., 5., 6., 7., 8.]
            ),
            _ => unreachable!(),
        }
    }

    #[test]
    fn vector_input_with_wrong_length_errors() {
        let mut value = Value::IntVector3(IntVector3Value(glam::I64Vec3::ZERO));
        assert!(apply_json_to_value(&mut value, &[], &serde_json::json!([1, 2])).is_err());
    }

    #[test]
    fn string_input_round_trips() {
        let mut value = Value::Text(TextValue(String::new()));
        apply_json_to_value(&mut value, &[], &serde_json::json!("a/b/c.png")).unwrap();
        assert_eq!(value, Value::Text(TextValue("a/b/c.png".to_owned())));
    }

    /// A root taking `amount`, a number at 0.25, and reading the date.
    fn signature() -> RootSignature {
        RootSignature {
            inputs: vec![RootInput {
                id: "amount".to_owned(),
                default: Value::Number(NumberValue(0.25)),
                editing_spec: EditingSpec::default(),
            }],
            roles: vec![InheritedRole::CurrentDate],
        }
    }

    fn resolve(given: serde_json::Value) -> utils::Result<TestArguments> {
        resolve_variant(&format!("{{ inputs: {given} }}"))
    }

    fn resolve_variant(json5: &str) -> utils::Result<TestArguments> {
        let variant: Variant = json5::from_str(json5).unwrap();
        TestArguments::resolve(&variant, &signature(), None)
    }

    fn argument(inputs: &TestArguments, parameter: EntryParameter<'_>) -> Value {
        argument_on(inputs, parameter, 0)
    }

    fn argument_on(inputs: &TestArguments, parameter: EntryParameter<'_>, frame: u32) -> Value {
        let [Data::Value(value)]: [Data; 1] = inputs
            .argument(parameter, frame, &inputs.clock_of(frame).unwrap())
            .unwrap()
            .try_into()
            .unwrap()
        else {
            panic!("a single value");
        };
        value
    }

    #[test]
    fn an_input_unnamed_is_given_its_default_and_a_named_one_its_value() {
        let unnamed = resolve(serde_json::json!({})).unwrap();
        assert_eq!(
            argument(&unnamed, EntryParameter::Input("amount")),
            Value::Number(NumberValue(0.25))
        );
        let named = resolve(serde_json::json!({ "amount": 0.75 })).unwrap();
        assert_eq!(
            argument(&named, EntryParameter::Input("amount")),
            Value::Number(NumberValue(0.75))
        );
    }

    /// A role the variant names is given its value; one it doesn't, the
    /// driver's own.
    #[test]
    fn a_named_role_overrides_the_driver_s() {
        let date = |inputs: &TestArguments| {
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

    /// An input set on a frame holds from it on, until a later frame sets it again.
    #[test]
    fn an_input_set_on_a_frame_holds_until_the_next_one_sets_it() {
        let inputs = resolve_variant(
            r#"{ inputs: { amount: 0.5 }, inputs_at: { "10": { amount: 1 }, "20": { amount: 2 } } }"#,
        )
        .unwrap();
        let amount = |frame| argument_on(&inputs, EntryParameter::Input("amount"), frame);
        for (frame, expected) in [
            (0, 0.5),
            (9, 0.5),
            (10, 1.0),
            (19, 1.0),
            (20, 2.0),
            (99, 2.0),
        ] {
            assert_eq!(
                amount(frame),
                Value::Number(NumberValue(expected)),
                "frame {frame}"
            );
        }
    }

    /// A role is given on every frame, and a typo would do nothing.
    #[test]
    fn a_role_or_an_unknown_name_set_on_a_frame_is_an_error() {
        assert!(
            resolve_variant(r#"{ inputs_at: { "5": { current_date: [1997, 9, 15, 0] } } }"#)
                .is_err()
        );
        assert!(resolve_variant(r#"{ inputs_at: { "5": { amonut: 1 } } }"#).is_err());
    }
}

use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::*;
use slots::{
    AngleUnit, CoordinateFrame, DirectionRemap, Encoding, LengthUnit, Narrowing, TimeEncodingUnit,
};

/// One field of a uniform buffer: where its value comes from and the byte
/// offset the backend computed for it. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Uniform {
    /// The field's name in the shader, which a warning names.
    pub name: String,
    pub offset_in_bytes: u32,
    pub value: UntypedInputPin,
    /// What the shader declared this field as - the encoding the resolved value
    /// is converted into, and the format it is narrowed into. Reflected off the
    /// shader, not inferred from the value.
    pub field: EncodedField,
    /// How an integer that does not fit the field narrows into it.
    pub narrowing: Narrowing,
}

/// Takes a buffer from the store's free list each time it runs - which is
/// when a uniform's value changed - rather than writing into the last one:
/// an output cached under a key has to stay what it was for whoever still
/// reads it under that key, and holding it is what keeps the buffer out of
/// reuse. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUniformBuffer {
    pub size_in_bytes: u32,
    #[input_pins]
    pub uniforms: Vec<Uniform>,
}

impl Execute for OpUniformBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut buffer_data = vec![0u8; self.size_in_bytes as usize];
        let mut scratch = Vec::<u8>::new();
        let mut altered = Vec::new();
        for (index, uniform) in self.uniforms.iter().enumerate() {
            if let Some(narrowed) = uniform.write_bytes(ctx, &mut scratch)? {
                altered.push((index, uniform, narrowed));
            }
            let start = uniform.offset_in_bytes as usize;
            let end = start + scratch.len();
            buffer_data
                .get_mut(start..end)
                .with_internal_context(|| {
                    format!(
                        "a uniform at bytes {start}..{end} overruns its {}-byte buffer",
                        self.size_in_bytes
                    )
                })?
                .copy_from_slice(&scratch);
        }
        // A counter wrapping every frame keeps one warning, until it fits.
        ctx.warn_while_it_holds(
            altered
                .into_iter()
                .map(|(index, uniform, narrowed)| (index, move || narrowed.warning(&uniform.name))),
        )?;
        let buffer = ctx.upload_buffer(wgpu::BufferUsages::UNIFORM, &buffer_data)?;
        Ok(ExecuteOutcome::Ready(vec![Data::UniformBuffer(
            UniformBufferData { buffer },
        )]))
    }
}

impl OpTraits for OpUniformBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl Uniform {
    /// Clears `out` first. Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    /// The first integer that did not fit as it is, if one did not.
    fn write_bytes(&self, ctx: &GpuContext, out: &mut Vec<u8>) -> Result<Option<Narrowed>> {
        out.clear();
        let value = ctx.resolve_value(self.value.from)?;
        write_encoded_bytes((&value).into(), &self.field, self.narrowing, out)
    }
}

/// An integer a uniform field could not hold as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Narrowed {
    value: i64,
    written: i64,
    format: Format,
    narrowing: Narrowing,
}

impl Narrowed {
    fn warning(&self, field_name: &str) -> Error {
        let Narrowed {
            value,
            written,
            format,
            narrowing,
        } = *self;
        let altered = match narrowing {
            Narrowing::Wrap => "wrapped",
            Narrowing::Fold => "folded",
            Narrowing::Clamp => "clamped",
        };
        let error = user_error!(
            "the shader's `{field_name}` cannot hold {value}: it is {altered} to {written}"
        );
        match format.integer_range() {
            Some((min, max)) => error.fix(format!("keep it between {min} and {max}")),
            None => error,
        }
    }
}

/// The one place a 64-bit value narrows to the format of its shader field: an
/// integer out of range narrows as `narrowing` says, a wrong ValueType is our bug.
/// Returns the first integer that did not fit, unless the user does not see
/// its narrowing (`is_seen`). Only narrows, and converts what its numbers mean
/// as a value's encoding conversion does (`EncodingConversion`): a value of another
/// ValueType than its field stores was converted before it (`convert_uniform_fields`, in the
/// compiler). See `162-Value Widths and Shader Types.md`,
/// `118-UBO Field Type Checking.md` and `254-Encodings as Contracts.md`.
pub(crate) fn write_encoded_bytes(
    value: ValueRef,
    encoded: &EncodedField,
    narrowing: Narrowing,
    buffer: &mut Vec<u8>,
) -> Result<Option<Narrowed>> {
    let field = &encoded.stored;
    let variant_name = value.variant_name();
    let mismatch = || -> Error {
        internal_error!(
            "a {variant_name} value reached a uniform field declared {field:?} - a conversion was skipped"
        )
    };
    let format = field.format();
    let floats =
        |buffer: &mut Vec<u8>, components: &[f64]| write_floats(buffer, components, &format);
    match (field.encoding(), value) {
        (Encoding::Number, ValueRef::Number(value)) => floats(buffer, &[value.0])?,
        (Encoding::Percentage, ValueRef::Percentage(value)) => floats(buffer, &[value.0])?,
        (Encoding::Opacity, ValueRef::Opacity(value)) => floats(buffer, &[value.0])?,
        (Encoding::Frequency, ValueRef::Frequency(value)) => floats(buffer, &[value.0])?,
        (
            Encoding::TimePoint {
                unit: TimeEncodingUnit::Seconds,
            },
            ValueRef::TimePoint(time),
        ) => floats(buffer, &[time.in_seconds_f64()])?,
        (
            Encoding::Duration {
                unit: TimeEncodingUnit::Seconds,
            },
            ValueRef::Duration(duration),
        ) => floats(buffer, &[duration.in_seconds_f64()])?,
        (Encoding::Angle { unit }, ValueRef::Angle(angle)) => {
            floats(buffer, &[AngleUnit::Radians.converted(angle.0, unit)])?;
        }
        (Encoding::Rotation2D { unit }, ValueRef::Rotation2D(rotation)) => {
            floats(buffer, &[AngleUnit::Radians.converted(rotation.0, unit)])?;
        }
        (Encoding::Direction2D, ValueRef::Direction2D(direction)) => {
            floats(buffer, &direction.0.to_array())?;
        }
        // A value set on an input is in the scene's frame
        // (`Encoding::of_cpu_value`).
        (
            Encoding::Direction3D {
                frame: CoordinateFrame::World,
                remap: DirectionRemap::None,
            },
            ValueRef::Direction3D(direction),
        ) => floats(buffer, &direction.0.to_array())?,
        // TODO(Slots) a 2D length or position in the unit its field declares, once the length
        // units are designed (`Length Unit.md`): both the value and the field are in
        // `LengthUnit::SceneUnits` until then, so only the format narrows.
        (
            Encoding::Length {
                unit: LengthUnit::SceneUnits,
            },
            ValueRef::Length(length),
        ) => floats(buffer, &[length.0])?,
        (
            Encoding::Position2D {
                unit: LengthUnit::SceneUnits,
            },
            ValueRef::Position2D(position),
        ) => floats(buffer, &position.0.to_array())?,
        (
            Encoding::Displacement2D {
                unit: LengthUnit::SceneUnits,
            },
            ValueRef::Displacement2D(displacement),
        ) => floats(buffer, &displacement.0.to_array())?,
        (
            Encoding::Displacement3D {
                unit: LengthUnit::SceneUnits,
            },
            ValueRef::Displacement3D(displacement),
        ) => floats(buffer, &displacement.0.to_array())?,
        (
            Encoding::Size2D {
                unit: LengthUnit::SceneUnits,
            },
            ValueRef::Size2D(size),
        ) => floats(buffer, &size.0.to_array())?,
        (
            Encoding::Position3D {
                frame: CoordinateFrame::World,
                ..
            },
            ValueRef::Position3D(position),
        ) => floats(buffer, &position.0.to_array())?,
        (Encoding::Integer, ValueRef::Integer(value)) => {
            return write_ints(buffer, [value.0], format, narrowing);
        }
        // In another transfer, alpha, range or unit: converted as an image's
        // texels are, so a value and an image read alike.
        (Encoding::Color { .. }, ValueRef::Color(color)) => {
            floats(buffer, &encoded.channels_in(color.channels())?)?;
        }
        (Encoding::Radiance { .. }, ValueRef::Radiance(light)) => {
            floats(buffer, &encoded.channels_in(light.channels())?)?;
        }
        // GLSL forbids `bool` in a uniform block: it is stored as a `uint`.
        (Encoding::Bool, ValueRef::Bool(value)) => {
            write_truth(buffer, value.0, &format)?;
        }
        (Encoding::Event, ValueRef::Event(value)) => {
            write_truth(buffer, value.triggered(), &format)?;
        }
        (Encoding::Vector2, ValueRef::Vector2(value)) => floats(buffer, &value.0.to_array())?,
        (Encoding::Vector3, ValueRef::Vector3(value)) => floats(buffer, &value.0.to_array())?,
        (Encoding::Vector4, ValueRef::Vector4(value)) => floats(buffer, &value.0.to_array())?,
        (Encoding::IntVector2, ValueRef::IntVector2(value)) => {
            return write_ints(buffer, value.0.to_array(), format, narrowing);
        }
        (Encoding::IntVector3, ValueRef::IntVector3(value)) => {
            return write_ints(buffer, value.0.to_array(), format, narrowing);
        }
        (Encoding::IntVector4, ValueRef::IntVector4(value)) => {
            return write_ints(buffer, value.0.to_array(), format, narrowing);
        }
        (Encoding::Matrix3, ValueRef::Matrix3(value)) => {
            // std140 mat3: 3 columns, each a vec3 padded to a 16-byte boundary.
            // (glam packs a Mat3 as 3 tight vec3s, which is *not* the std140
            // layout, so pad each column explicitly.)
            for column in value.0.to_cols_array_2d() {
                floats(buffer, &column)?;
                buffer.extend_from_slice(&[0u8; 4]);
            }
        }
        (Encoding::Matrix4, ValueRef::Matrix4(value)) => {
            floats(buffer, &value.0.to_cols_array())?;
        }
        _ => return Err(mismatch()),
    }
    Ok(None)
}

/// Writes a truth value as the `u32` a shader's field holds it in: our bug in any other format.
fn write_truth(buffer: &mut Vec<u8>, value: bool, format: &Format) -> Result<()> {
    if *format != Format::U32 {
        return Err(internal_error!(
            "a truth value written into a shader's field of {format}, which holds it as a `u32` only"
        ));
    }
    buffer.extend_from_slice(bytemuck::bytes_of(&u32::from(value)));
    Ok(())
}

/// A shader's field as a value is written into it: its stored description, and for a colour the
/// conversion of the colour value it arrives as into it, resolved once when built rather than on
/// each write. Compared and hashed by its description, which decides its conversion.
#[derive(Debug, Clone)]
pub struct EncodedField {
    stored: Stored,
    color_conversion: Option<EncodingConversion>,
}

impl EncodedField {
    pub fn new(stored: Stored) -> Result<Self> {
        let arrives_as = match stored.encoding() {
            Encoding::Color { .. } => Some(ColorValue::ENCODING),
            Encoding::Radiance { .. } => Some(RadianceValue::ENCODING),
            _ => None,
        };
        let color_conversion = arrives_as
            .map(|arrives_as| EncodingConversion::between(&arrives_as, &stored.encoding()))
            .transpose()?;
        Ok(Self {
            stored,
            color_conversion,
        })
    }

    pub fn stored(&self) -> Stored {
        self.stored
    }

    /// `channels`, of a colour value, as the field holds them.
    fn channels_in(&self, channels: [f32; 4]) -> Result<[f64; 4]> {
        let conversion = (self.color_conversion.as_ref()).with_internal_context(|| {
            format!("a colour written into a field of {:?}", self.stored)
        })?;
        conversion.applied_to(&channels.map(f64::from))
    }
}

impl PartialEq for EncodedField {
    fn eq(&self, other: &Self) -> bool {
        self.stored == other.stored
    }
}

impl Eq for EncodedField {}

impl std::hash::Hash for EncodedField {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.stored.hash(state);
    }
}

/// Writes each component as the float `format` holds: a value's 64 bits narrowed to a shader's
/// 32. Our bug on a format no shader field has.
fn write_floats(buffer: &mut Vec<u8>, components: &[f64], format: &Format) -> Result<()> {
    match *format {
        Format::F32 => {
            for component in components {
                buffer.extend_from_slice(bytemuck::bytes_of(&(*component as f32)));
            }
        }
        Format::F64 => {
            for component in components {
                buffer.extend_from_slice(bytemuck::bytes_of(component));
            }
        }
        format => {
            return Err(internal_error!(
                "a uniform field of floats stored as {format:?}"
            ));
        }
    }
    Ok(())
}

/// Writes each component as the `i32` or the `u32` the shader declared.
/// Returns the first one that did not fit, if the user sees its narrowing.
fn write_ints<const N: usize>(
    buffer: &mut Vec<u8>,
    components: [i64; N],
    format: Format,
    narrowing: Narrowing,
) -> Result<Option<Narrowed>> {
    let mut first_altered = None;
    for component in components {
        let written = match format {
            Format::I32 => {
                let written = narrowing.to_i32(component);
                buffer.extend_from_slice(bytemuck::bytes_of(&written));
                i64::from(written)
            }
            Format::U32 => {
                let written = narrowing.to_u32(component);
                buffer.extend_from_slice(bytemuck::bytes_of(&written));
                i64::from(written)
            }
            format => {
                return Err(internal_error!(
                    "a uniform field of integers stored as {format:?}"
                ));
            }
        };
        if written != component && first_altered.is_none() && is_seen(narrowing) {
            first_altered = Some(Narrowed {
                value: component,
                written,
                format,
                narrowing,
            });
        }
    }
    Ok(first_altered)
}

/// Whether the user sees what narrowing an integer that does not fit
/// changes: a clamped or a wrapped one is another number, while a folded
/// seed only has to stay distinct from the others, which it does.
fn is_seen(narrowing: Narrowing) -> bool {
    match narrowing {
        Narrowing::Wrap | Narrowing::Clamp => true,
        Narrowing::Fold => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(value: &Value, encoding: Encoding, format: Format) -> Result<Vec<u8>> {
        let mut buffer = Vec::new();
        let field = EncodedField::new(Stored::new(encoding, format)?)?;
        write_encoded_bytes(value.into(), &field, Narrowing::Clamp, &mut buffer)?;
        Ok(buffer)
    }

    fn floats_of(bytes: Vec<u8>) -> Vec<f32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect()
    }

    /// A 64-bit `Int` covers `u32` exactly.
    #[test]
    fn the_full_uint_range_reaches_an_unsigned_field() {
        let widest = Value::Integer(IntegerValue(u32::MAX.into()));
        assert_eq!(
            bytes_of(&widest, Encoding::Integer, Format::U32).unwrap(),
            u32::MAX.to_ne_bytes()
        );
    }

    /// A 64-bit number is narrowed to the 32-bit float its field's format holds, and written
    /// whole into a 64-bit one.
    #[test]
    fn a_number_is_narrowed_by_its_fields_format() {
        let third = Value::Number(NumberValue(1. / 3.));
        assert_eq!(
            bytes_of(&third, Encoding::Number, Format::F32).unwrap(),
            (1f32 / 3.).to_ne_bytes()
        );
        assert_eq!(
            bytes_of(&third, Encoding::Number, Format::F64).unwrap(),
            (1f64 / 3.).to_ne_bytes()
        );
    }

    /// An integer out of the field's range is clamped into it (unless its
    /// role says otherwise, `Narrowing::for_role`).
    #[test]
    fn an_out_of_range_int_is_clamped() {
        let bytes = |value: i64, format| {
            bytes_of(
                &Value::Integer(IntegerValue(value)),
                Encoding::Integer,
                format,
            )
            .unwrap()
        };
        assert_eq!(bytes(-1, Format::U32), 0u32.to_ne_bytes());
        assert_eq!(
            bytes(i64::from(u32::MAX) + 1, Format::U32),
            u32::MAX.to_ne_bytes()
        );
        assert_eq!(
            bytes(i64::from(i32::MAX) + 1, Format::I32),
            i32::MAX.to_ne_bytes()
        );
    }

    /// A clamped or wrapped integer is reported with the value it was, a
    /// folded seed is not: it stays distinct, all a seed asks.
    #[test]
    fn an_integer_that_does_not_fit_is_reported_unless_folded() {
        let narrowed = |value: i64, narrowing| {
            let mut buffer = Vec::new();
            write_encoded_bytes(
                (&Value::IntVector2(IntVector2Value(glam::I64Vec2::new(1, value)))).into(),
                &EncodedField::new(Stored::INT_VECTOR2_I32).unwrap(),
                narrowing,
                &mut buffer,
            )
            .unwrap()
        };
        let too_big = i64::from(i32::MAX) + 1;
        assert_eq!(narrowed(2, Narrowing::Clamp), None);
        assert_eq!(
            narrowed(too_big, Narrowing::Clamp).map(|narrowed| narrowed.value),
            Some(too_big)
        );
        assert!(narrowed(too_big, Narrowing::Wrap).is_some());
        assert_eq!(narrowed(too_big, Narrowing::Fold), None);
    }

    /// An angle value, held in radians, reaches its field in the unit the
    /// field declares; a rotation too.
    #[test]
    fn an_angle_is_written_in_its_fields_unit() {
        let float_of = |value: &Value, encoding| {
            let bytes = bytes_of(value, encoding, Format::F32).unwrap();
            f32::from_ne_bytes(bytes.try_into().unwrap())
        };
        let angle_in = |unit| Encoding::Angle { unit };
        let half_turn = Value::Angle(AngleValue(std::f64::consts::PI));
        assert_eq!(
            float_of(&half_turn, angle_in(AngleUnit::Radians)),
            std::f32::consts::PI
        );
        assert_eq!(float_of(&half_turn, angle_in(AngleUnit::Degrees)), 180.);
        assert_eq!(float_of(&half_turn, angle_in(AngleUnit::Turns)), 0.5);
        let rotation = Value::Rotation2D(Rotation2DValue(std::f64::consts::PI));
        let degrees = Encoding::Rotation2D {
            unit: AngleUnit::Degrees,
        };
        assert_eq!(float_of(&rotation, degrees), 180.);
    }

    /// A colour is written as the 4 floats it holds.
    #[test]
    fn a_colour_fills_a_vec4() {
        let color = Value::Color(ColorValue::new(0.25, 0.5, 0.75, 1.));
        let floats = floats_of(bytes_of(&color, ColorValue::ENCODING, Format::F32).unwrap());
        assert_eq!(floats, vec![0.25, 0.5, 0.75, 1.]);
    }

    /// A field in linear light holds an sRGB value decoded, premultiplied
    /// where it declares so.
    #[test]
    fn a_colour_is_written_in_its_fields_transfer_and_alpha() {
        let color = Value::Color(ColorValue::new(0.5, 1., 0., 0.5));
        let floats = |alpha| {
            floats_of(bytes_of(&color, Encoding::linear_color(alpha), Format::F32).unwrap())
        };
        let close = |actual: Vec<f32>, expected: [f32; 4]| {
            for (actual, expected) in actual.iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-3, "{actual} != {expected}");
            }
        };
        close(floats(AlphaEncoding::Straight), [0.214, 1., 0., 0.5]);
        close(floats(AlphaEncoding::Premultiplied), [0.107, 0.5, 0., 0.5]);
    }

    /// A field without alpha holds the colour as it shows over black, its
    /// light times its alpha, and 1 for its alpha.
    #[test]
    fn a_colour_without_alpha_is_written_composited_over_black() {
        let color = Value::Color(ColorValue::new(1., 0., 1., 0.5));
        let opaque = Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Opaque,
            range: ColorRange::Overshoot,
        };
        let floats = floats_of(bytes_of(&color, opaque, Format::F32).unwrap());
        let [red, green, blue, alpha] = floats[..] else {
            panic!("{floats:?}");
        };
        assert!((red - 0.735).abs() < 1e-3 && red == blue, "{floats:?}");
        assert_eq!([green, alpha], [0., 1.]);
    }

    /// std140 pads each `mat3` column (a vec3) to 16 bytes, which glam does not
    /// do - 48 tight bytes would silently misalign columns 1 and 2.
    #[test]
    fn mat3_columns_are_padded_to_sixteen_bytes() {
        let matrix = glam::DMat3::from_cols_array(&[1., 2., 3., 4., 5., 6., 7., 8., 9.]);
        let bytes = bytes_of(
            &Value::Matrix3(Matrix3Value(matrix)),
            Encoding::Matrix3,
            Format::F32,
        )
        .unwrap();
        assert_eq!(bytes.len(), 48);
        // Each column is 3 values then a zero pad.
        assert_eq!(
            floats_of(bytes),
            vec![1., 2., 3., 0., 4., 5., 6., 0., 7., 8., 9., 0.]
        );
    }

    /// A value of the wrong ValueType is a compiler bug (`connect_uniforms`' pin type check
    /// is what prevents it), so it must degrade to an internal error instead of
    /// encoding garbage into the buffer.
    #[test]
    fn a_wrong_kind_value_is_an_internal_error() {
        let error = bytes_of(
            &Value::Bool(BoolValue(true)),
            Encoding::Matrix3,
            Format::F32,
        )
        .unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
    }
}

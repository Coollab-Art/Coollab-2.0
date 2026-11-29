use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::*;
use slots::{
    AngleUnit, BoolWidth, CoordinateSpace, DirectionStorage, Encoding, FloatWidth, IntWidth,
    Narrowing, NormalizedWidth, TimeEncoding,
};
use utils::Clamped;

/// One field of a uniform buffer: where its value comes from and the byte
/// offset the backend computed for it. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Uniform {
    /// The field's name in the shader, which a warning names.
    pub name: String,
    pub offset_in_bytes: u32,
    pub value: UntypedInputPin,
    /// What the shader declared this field as - the encoding the resolved value
    /// is narrowed into. Reflected off the shader, not inferred from the value.
    pub encoding: Encoding,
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
        write_ubo_bytes((&value).into(), &self.encoding, self.narrowing, out)
    }
}

/// An integer a uniform field could not hold as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Narrowed {
    value: i64,
    written: i64,
    width: IntWidth,
    narrowing: Narrowing,
}

impl Narrowed {
    fn warning(&self, field_name: &str) -> Error {
        let Narrowed {
            value,
            written,
            width,
            narrowing,
        } = *self;
        let (min, max) = match width {
            IntWidth::I32 => (i64::from(i32::MIN), i64::from(i32::MAX)),
            IntWidth::U32 => (0, i64::from(u32::MAX)),
            IntWidth::I64 => (i64::MIN, i64::MAX),
        };
        let altered = match narrowing {
            Narrowing::Wrap => "wrapped",
            Narrowing::Fold => "folded",
            Narrowing::Clamp => "clamped",
        };
        user_error!("the shader's `{field_name}` cannot hold {value}: it is {altered} to {written}")
            .fix(format!("keep it between {min} and {max}"))
    }
}

/// The one place a 64-bit value narrows to its 32-bit shader encoding: an
/// integer out of range narrows as `narrowing` says, a wrong kind is our bug.
/// Returns the first integer that did not fit, unless the user does not see
/// its narrowing (`is_seen`). Only narrows: a value of another kind than its
/// field stores was converted before it (`convert_uniform_fields`, in the
/// compiler). See `162-Value Widths and Shader Types.md`,
/// `118-UBO Field Type Checking.md` and `254-Encodings as Contracts.md`.
fn write_ubo_bytes(
    value: ValueRef,
    encoding: &Encoding,
    narrowing: Narrowing,
    buffer: &mut Vec<u8>,
) -> Result<Option<Narrowed>> {
    use FloatWidth::F32;
    let variant_name = value.variant_name();
    let mismatch = || -> Error {
        internal_error!(
            "a {variant_name} value reached a uniform field declared {encoding:?} - a conversion was skipped"
        )
    };
    match (encoding, value) {
        (Encoding::Number(F32), ValueRef::Number(value)) => write_floats(buffer, [value.0]),
        (Encoding::Normalized(NormalizedWidth::F32), ValueRef::Normalized(value)) => {
            write_floats(buffer, [value.0]);
        }
        (Encoding::Frequency(F32), ValueRef::Frequency(value)) => write_floats(buffer, [value.0]),
        (Encoding::TimePoint(TimeEncoding::Seconds(F32)), ValueRef::TimePoint(time)) => {
            write_floats(buffer, [time.in_seconds_f64()]);
        }
        (Encoding::Duration(TimeEncoding::Seconds(F32)), ValueRef::Duration(duration)) => {
            write_floats(buffer, [duration.in_seconds_f64()]);
        }
        (Encoding::Angle { width: F32, unit }, ValueRef::Angle(angle)) => {
            write_floats(buffer, [AngleUnit::Radians.converted(angle.0, *unit)]);
        }
        (Encoding::Rotation2D { width: F32, unit }, ValueRef::Rotation2D(rotation)) => {
            write_floats(buffer, [AngleUnit::Radians.converted(rotation.0, *unit)]);
        }
        (Encoding::Direction2D(F32), ValueRef::Direction2D(direction)) => {
            write_floats(buffer, direction.0.to_array());
        }
        // A value set on an input is in the scene's frame
        // (`Encoding::held_by_value`).
        (
            Encoding::Direction3D {
                storage: DirectionStorage::Float(F32),
                space: CoordinateSpace::World,
            },
            ValueRef::Direction3D(direction),
        ) => write_floats(buffer, direction.0.to_array()),
        // TODO(Slots) a position in the unit its field declares, once the
        // length units are designed.
        (Encoding::Position2D { width: F32, .. }, ValueRef::Position2D(position)) => {
            write_floats(buffer, position.0.to_array());
        }
        (
            Encoding::Position3D {
                width: F32,
                space: CoordinateSpace::World,
                ..
            },
            ValueRef::Position3D(position),
        ) => write_floats(buffer, position.0.to_array()),
        (Encoding::Integer(width), ValueRef::Integer(value)) => {
            return write_ints(buffer, [value.0], *width, narrowing);
        }
        (
            Encoding::Color {
                storage: ColorStorage::Float { width: F32, range },
                ..
            },
            ValueRef::Color(color),
        ) => {
            let written =
                match channels_as_field_holds(color.channels(), encoding, &ColorValue::ENCODING) {
                    Some(written) => written,
                    // In another space or alpha: converted as an image's
                    // texels are, so a value and an image read alike.
                    None => TexelConversion::between(
                        &ColorValue::ENCODING,
                        encoding,
                        ColorLosses::default(),
                    )?
                    .applied_to(color.channels())?,
                };
            // Clamped into the range the field holds, as the compiler narrows
            // an image's overshoot (`ColorRange`).
            let written = match range {
                ColorRange::InRange => written.map(|channel| channel.clamped(0., 1.)),
                ColorRange::Overshoot => written,
            };
            write_floats(buffer, written.map(f64::from));
        }
        (
            Encoding::Radiance {
                width: F32, unit, ..
            },
            ValueRef::Radiance(light),
        ) => {
            let written =
                channels_as_field_holds(light.channels(), encoding, &RadianceValue::ENCODING)
                    .ok_or_else(mismatch)?;
            let [red, green, blue, alpha] = written;
            let scale = unit.reference_white();
            write_floats(
                buffer,
                [red * scale, green * scale, blue * scale, alpha].map(f64::from),
            );
        }
        // GLSL forbids `bool` in a uniform block: it is stored as a `uint`.
        (Encoding::Bool(BoolWidth::U32), ValueRef::Bool(value)) => {
            buffer.extend_from_slice(bytemuck::bytes_of(&u32::from(value.0)));
        }
        (Encoding::Event(BoolWidth::U32), ValueRef::Event(value)) => {
            buffer.extend_from_slice(bytemuck::bytes_of(&u32::from(value.triggered())));
        }
        (Encoding::Vector2(F32), ValueRef::Vector2(value)) => {
            write_floats(buffer, value.0.to_array())
        }
        (Encoding::Vector3(F32), ValueRef::Vector3(value)) => {
            write_floats(buffer, value.0.to_array())
        }
        (Encoding::Vector4(F32), ValueRef::Vector4(value)) => {
            write_floats(buffer, value.0.to_array())
        }
        (Encoding::IntVector2(width), ValueRef::IntVector2(value)) => {
            return write_ints(buffer, value.0.to_array(), *width, narrowing);
        }
        (Encoding::IntVector3(width), ValueRef::IntVector3(value)) => {
            return write_ints(buffer, value.0.to_array(), *width, narrowing);
        }
        (Encoding::IntVector4(width), ValueRef::IntVector4(value)) => {
            return write_ints(buffer, value.0.to_array(), *width, narrowing);
        }
        (Encoding::Matrix3(F32), ValueRef::Matrix3(value)) => {
            // std140 mat3: 3 columns, each a vec3 padded to a 16-byte boundary.
            // (glam packs a Mat3 as 3 tight vec3s, which is *not* the std140
            // layout, so pad each column explicitly.)
            for column in value.0.to_cols_array_2d() {
                write_floats(buffer, column);
                buffer.extend_from_slice(&[0u8; 4]);
            }
        }
        (Encoding::Matrix4(F32), ValueRef::Matrix4(value)) => {
            write_floats(buffer, value.0.to_cols_array())
        }
        _ => return Err(mismatch()),
    }
    Ok(None)
}

/// `None` when `field` is in another space or alpha than `held_in`, which
/// holds `straight`; a field without alpha gets them composited over black,
/// the one way a value loses its alpha (`leaf_conversion`, in the compiler).
fn channels_as_field_holds(
    straight: [f32; 4],
    field: &Encoding,
    held_in: &Encoding,
) -> Option<[f32; 4]> {
    let space = field
        .color_space()
        .filter(|space| Some(*space) == held_in.color_space())?;
    match field.alpha() {
        Some(AlphaEncoding::Opaque) => Some(AlphaRemoval::default().removed_from(straight, space)),
        _ if field.has_same_space_and_alpha(held_in) => Some(straight),
        _ => None,
    }
}

fn write_floats<const N: usize>(buffer: &mut Vec<u8>, components: [f64; N]) {
    for component in components {
        buffer.extend_from_slice(bytemuck::bytes_of(&(component as f32)));
    }
}

/// Writes each component as the `i32` or the `u32` the shader declared.
/// Returns the first one that did not fit, if the user sees its narrowing.
fn write_ints<const N: usize>(
    buffer: &mut Vec<u8>,
    components: [i64; N],
    width: IntWidth,
    narrowing: Narrowing,
) -> Result<Option<Narrowed>> {
    let mut first_altered = None;
    for component in components {
        let written = match width {
            IntWidth::I32 => {
                let written = narrowing.to_i32(component);
                buffer.extend_from_slice(bytemuck::bytes_of(&written));
                i64::from(written)
            }
            IntWidth::U32 => {
                let written = narrowing.to_u32(component);
                buffer.extend_from_slice(bytemuck::bytes_of(&written));
                i64::from(written)
            }
            IntWidth::I64 => {
                return Err(internal_error!("no uniform field holds a 64-bit integer"));
            }
        };
        if written != component && first_altered.is_none() && is_seen(narrowing) {
            first_altered = Some(Narrowed {
                value: component,
                written,
                width,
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

    fn bytes_of(value: &Value, encoding: Encoding) -> Result<Vec<u8>> {
        let mut buffer = Vec::new();
        write_ubo_bytes(value.into(), &encoding, Narrowing::Clamp, &mut buffer)?;
        Ok(buffer)
    }

    /// A 64-bit `Int` covers `u32` exactly.
    #[test]
    fn the_full_uint_range_reaches_an_unsigned_field() {
        let widest = Value::Integer(IntegerValue(u32::MAX.into()));
        assert_eq!(
            bytes_of(&widest, Encoding::Integer(IntWidth::U32)).unwrap(),
            u32::MAX.to_ne_bytes()
        );
    }

    /// An integer out of the field's range is clamped into it (unless its
    /// role says otherwise, `Narrowing::for_role`).
    #[test]
    fn an_out_of_range_int_is_clamped() {
        let bytes = |value: i64, width| {
            bytes_of(
                &Value::Integer(IntegerValue(value)),
                Encoding::Integer(width),
            )
            .unwrap()
        };
        assert_eq!(bytes(-1, IntWidth::U32), 0u32.to_ne_bytes());
        assert_eq!(
            bytes(i64::from(u32::MAX) + 1, IntWidth::U32),
            u32::MAX.to_ne_bytes()
        );
        assert_eq!(
            bytes(i64::from(i32::MAX) + 1, IntWidth::I32),
            i32::MAX.to_ne_bytes()
        );
    }

    /// A clamped or wrapped integer is reported with the value it was, a
    /// folded seed is not: it stays distinct, all a seed asks.
    #[test]
    fn an_integer_that_does_not_fit_is_reported_unless_folded() {
        let narrowed = |value: i64, narrowing| {
            let mut buffer = Vec::new();
            write_ubo_bytes(
                (&Value::IntVector2(IntVector2Value(glam::I64Vec2::new(1, value)))).into(),
                &Encoding::IntVector2(IntWidth::I32),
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
            let bytes = bytes_of(value, encoding).unwrap();
            f32::from_ne_bytes(bytes.try_into().unwrap())
        };
        let angle_in = |unit| Encoding::Angle {
            width: FloatWidth::F32,
            unit,
        };
        let half_turn = Value::Angle(AngleValue(std::f64::consts::PI));
        assert_eq!(
            float_of(&half_turn, angle_in(AngleUnit::Radians)),
            std::f32::consts::PI
        );
        assert_eq!(float_of(&half_turn, angle_in(AngleUnit::Degrees)), 180.);
        assert_eq!(float_of(&half_turn, angle_in(AngleUnit::Turns)), 0.5);
        let rotation = Value::Rotation2D(Rotation2DValue(std::f64::consts::PI));
        let degrees = Encoding::Rotation2D {
            width: FloatWidth::F32,
            unit: AngleUnit::Degrees,
        };
        assert_eq!(float_of(&rotation, degrees), 180.);
    }

    /// A colour is written as the 4 floats it holds.
    #[test]
    fn a_colour_fills_a_vec4() {
        let color = Value::Color(ColorValue::new(0.25, 0.5, 0.75, 1.));
        let floats: Vec<f32> = bytes_of(&color, ColorValue::ENCODING)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect();
        assert_eq!(floats, vec![0.25, 0.5, 0.75, 1.]);
    }

    /// A field in linear light holds an sRGB value decoded, premultiplied
    /// where it declares so.
    #[test]
    fn a_colour_is_written_in_its_fields_space_and_alpha() {
        let color = Value::Color(ColorValue::new(0.5, 1., 0., 0.5));
        let linear = |alpha| Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha,
        };
        let floats = |encoding| -> Vec<f32> {
            bytes_of(&color, encoding)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| f32::from_ne_bytes(*chunk))
                .collect()
        };
        let close = |actual: Vec<f32>, expected: [f32; 4]| {
            for (actual, expected) in actual.iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-3, "{actual} != {expected}");
            }
        };
        close(
            floats(linear(AlphaEncoding::Straight)),
            [0.214, 1., 0., 0.5],
        );
        close(
            floats(linear(AlphaEncoding::Premultiplied)),
            [0.107, 0.5, 0., 0.5],
        );
    }

    /// A field without alpha holds the colour as it shows over black, its
    /// light times its alpha, and 1 for its alpha.
    #[test]
    fn a_colour_without_alpha_is_written_composited_over_black() {
        let color = Value::Color(ColorValue::new(1., 0., 1., 0.5));
        let opaque = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
            space: ColorSpace::Srgb,
            alpha: AlphaEncoding::Opaque,
        };
        let floats: Vec<f32> = bytes_of(&color, opaque)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect();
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
            Encoding::Matrix3(FloatWidth::F32),
        )
        .unwrap();
        assert_eq!(bytes.len(), 48);
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect();
        // Each column is 3 values then a zero pad.
        assert_eq!(floats, vec![1., 2., 3., 0., 4., 5., 6., 0., 7., 8., 9., 0.]);
    }

    /// A wrong-kind value is a compiler bug (`connect_uniforms`' pin type check
    /// is what prevents it), so it must degrade to an internal error instead of
    /// encoding garbage into the buffer.
    #[test]
    fn a_wrong_kind_value_is_an_internal_error() {
        let error = bytes_of(
            &Value::Bool(BoolValue(true)),
            Encoding::Matrix3(FloatWidth::F32),
        )
        .unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
    }
}

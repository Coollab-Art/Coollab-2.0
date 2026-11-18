use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::*;
use slots::{BoolWidth, Encoding, FloatWidth, IntWidth, Narrowing, NormalizedWidth, TimeEncoding};

/// One field of a uniform buffer: where its value comes from and the byte
/// offset the backend computed for it. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Uniform {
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
    pub label: Option<String>,
    pub size_in_bytes: u32,
    #[input_pins]
    pub uniforms: Vec<Uniform>,
}

impl Execute for OpUniformBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut buffer_data = vec![0u8; self.size_in_bytes as usize];
        let mut scratch = Vec::<u8>::new();
        for uniform in &self.uniforms {
            uniform.write_bytes(ctx, &mut scratch)?;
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
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl Uniform {
    /// Clears `out` first. Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_bytes(&self, ctx: &GpuContext, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        let value = ctx.resolve_value(self.value.from)?;
        write_ubo_bytes((&value).into(), &self.encoding, self.narrowing, out)
    }
}

/// The one place a 64-bit value narrows to its 32-bit shader encoding: an
/// integer out of range narrows as `narrowing` says, a wrong kind is our bug.
/// See `162-Value Widths and Shader Types.md` and `118-UBO Field Type
/// Checking.md`.
fn write_ubo_bytes(
    value: ValueRef,
    encoding: &Encoding,
    narrowing: Narrowing,
    buffer: &mut Vec<u8>,
) -> Result<()> {
    use FloatWidth::F32;
    use IntWidth::{I32, U32};
    let variant_name = value.variant_name();
    let mismatch = || -> Error {
        internal_error!(
            "a {variant_name} value reached a uniform field declared {encoding:?} - a conversion was skipped"
        )
    };
    match (encoding, value) {
        (Encoding::Number(F32), ValueRef::Number(value)) => write_floats(buffer, [value.0]),
        (Encoding::Frequency(F32), ValueRef::Frequency(value)) => write_floats(buffer, [value.0]),
        (Encoding::TimePoint(TimeEncoding::Seconds(F32)), ValueRef::TimePoint(time)) => {
            write_floats(buffer, [time.in_seconds_f64()]);
        }
        (Encoding::Duration(TimeEncoding::Seconds(F32)), ValueRef::Duration(duration)) => {
            write_floats(buffer, [duration.in_seconds_f64()]);
        }
        (Encoding::Integer(I32), ValueRef::Integer(value)) => {
            write_ints(buffer, [value.0], |value| narrowing.to_i32(value));
        }
        (Encoding::Integer(U32), ValueRef::Integer(value)) => {
            write_ints(buffer, [value.0], |value| narrowing.to_u32(value));
        }
        (Encoding::Color { width: F32, .. }, ValueRef::Color(color))
        | (
            Encoding::SdrColor {
                width: NormalizedWidth::F32,
                ..
            },
            ValueRef::SdrColor(SdrColorValue(color)),
        ) => {
            if !same_colour(encoding, &ColorValue::ENCODING) {
                return Err(mismatch());
            }
            write_floats(buffer, [color.r, color.g, color.b, color.a].map(f64::from));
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
        (Encoding::IntVector2(I32), ValueRef::IntVector2(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_i32(value));
        }
        (Encoding::IntVector3(I32), ValueRef::IntVector3(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_i32(value));
        }
        (Encoding::IntVector4(I32), ValueRef::IntVector4(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_i32(value));
        }
        (Encoding::IntVector2(U32), ValueRef::IntVector2(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_u32(value));
        }
        (Encoding::IntVector3(U32), ValueRef::IntVector3(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_u32(value));
        }
        (Encoding::IntVector4(U32), ValueRef::IntVector4(value)) => {
            write_ints(buffer, value.0.to_array(), |value| narrowing.to_u32(value));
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
    Ok(())
}

fn write_floats<const N: usize>(buffer: &mut Vec<u8>, components: [f64; N]) {
    for component in components {
        buffer.extend_from_slice(bytemuck::bytes_of(&(component as f32)));
    }
}

/// `narrow` gives an `i32` or a `u32`: the signedness the shader declared.
fn write_ints<const N: usize, T: bytemuck::Pod>(
    buffer: &mut Vec<u8>,
    components: [i64; N],
    narrow: impl Fn(i64) -> T,
) {
    for component in components {
        buffer.extend_from_slice(bytemuck::bytes_of(&narrow(component)));
    }
}

/// Whether two colour encodings hold a colour the same way, whatever their
/// width.
fn same_colour(a: &Encoding, b: &Encoding) -> bool {
    let space = |encoding: &Encoding| match encoding {
        Encoding::SdrColor { space, .. } | Encoding::Color { space, .. } => Some(*space),
        _ => None,
    };
    a.alpha() == b.alpha() && space(a) == space(b)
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
            bytes_of(&Value::Integer(IntegerValue(value)), Encoding::Integer(width)).unwrap()
        };
        assert_eq!(bytes(-1, IntWidth::U32), 0u32.to_ne_bytes());
        assert_eq!(bytes(i64::from(u32::MAX) + 1, IntWidth::U32), u32::MAX.to_ne_bytes());
        assert_eq!(bytes(i64::from(i32::MAX) + 1, IntWidth::I32), i32::MAX.to_ne_bytes());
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

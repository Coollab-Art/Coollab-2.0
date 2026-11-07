use crate::prelude::*;
use std::hash::{DefaultHasher, Hasher};
use tracing::{debug, trace};
use values::prelude::*;
use wgpu::util::DeviceExt;

/// One field of a uniform buffer: where its value comes from (`from`) and the
/// byte offset the backend computed for it. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Byte offset inside the buffer.
    pub offset: u32,
    pub from: OutputPinRef,
    /// What the shader declared this field as - the encoding the resolved value
    /// is narrowed into. Reflected off the shader, not inferred from the value.
    pub shader_type: ShaderType,
}

/// Configuration only: `from` is an address (see `InputPin`'s `Hash`).
impl std::hash::Hash for UniformDesc {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.offset.hash(hasher);
        self.shader_type.hash(hasher);
    }
}

#[derive(Debug, Clone, Hash)]
pub struct OpUniformBufferDesc {
    pub label: Option<String>,
    pub size: u32,
    pub uniforms: Vec<UniformDesc>,
}

impl OpUniformBufferDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.uniforms.iter().map(|uniform| uniform.from).collect()
    }
}

/// Runtime materialization of `OpUniformBufferDesc`. Owns one `wgpu::Buffer`
/// and only re-uploads the byte ranges of uniforms whose input value changed
/// (to avoid uploading the whole buffer every frame). See
/// `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug)]
pub struct OpUniformBuffer {
    label: String,
    size: u32,
    uniforms: Vec<Uniform>,
    uniforms_versions_during_last_update: Vec<u64>,
    /// Cached buffer, we keep it and only update the parts of the buffer corresponding to the inputs that have changed
    cached_buffer: Option<wgpu::Buffer>,
}

impl OpUniformBuffer {
    pub fn new(desc: &OpUniformBufferDesc) -> Self {
        let uniforms = desc.uniforms.iter().map(Uniform::new).collect::<Vec<_>>();

        let default = "UniformBuffer";
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default.to_owned(),
            },
            size: desc.size,
            uniforms_versions_during_last_update: vec![0; uniforms.len()],
            uniforms,
            cached_buffer: None,
        }
    }
}

impl Operation for OpUniformBuffer {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let resolve = ResolveContext::from(ctx);
        let current_versions: Vec<u64> = self
            .uniforms
            .iter()
            .map(|uniform| uniform.version(&resolve))
            .collect::<Result<Vec<_>>>()?;

        if let Some(buffer) = &self.cached_buffer {
            // Partial update: write only the uniforms that changed
            let mut scratch = Vec::<u8>::new();
            for (i, uniform) in self.uniforms.iter().enumerate() {
                if self.uniforms_versions_during_last_update[i] != current_versions[i] {
                    trace!("Updating uniform {:?}", uniform);
                    uniform.write_bytes(ctx, &mut scratch)?;
                    // TODO(GPU) use a staging buffer? (https://sotrh.github.io/learn-wgpu/beginner/tutorial6-uniforms/#a-controller-for-our-camera)
                    // TODO(GPU) if 3 variables changed, we will call write_buffer 3 times, isn't it a perf problem? Can we batch that?
                    ctx.gpu
                        .queue
                        .write_buffer(buffer, uniform.offset as u64, &scratch);
                }
            }
        } else {
            // First time: create buffer with all data
            debug!("Creating the uniform buffer");
            let mut buffer_data = vec![0u8; self.size as usize];
            let mut scratch = Vec::<u8>::new();
            for uniform in &self.uniforms {
                uniform.write_bytes(ctx, &mut scratch)?;
                buffer_data[uniform.offset as usize..uniform.offset as usize + scratch.len()]
                    .copy_from_slice(&scratch);
            }
            self.cached_buffer = Some(ctx.gpu.device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some(&self.label),
                    contents: &buffer_data,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                },
            ));
        }

        self.uniforms_versions_during_last_update = current_versions;

        Ok(vec![Data::UniformBuffer(UniformBufferData {
            buffer: self
                .cached_buffer
                .clone()
                .internal_context("the uniform buffer was not created before being read")?,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        let inputs: Vec<OutputPinRef> = self.uniforms.iter().map(|uniform| uniform.from).collect();
        ctx.version_from_inputs(&inputs)
    }
}

#[derive(Debug)]
struct Uniform {
    offset: u32,
    from: OutputPinRef,
    shader_type: ShaderType,
}

impl Uniform {
    fn new(desc: &UniformDesc) -> Self {
        Self {
            offset: desc.offset,
            from: desc.from,
            shader_type: desc.shader_type,
        }
    }

    /// Clears `out` first. Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_bytes(&self, ctx: &GpuContext, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        let value = ctx.resolve_value(self.from)?;
        write_ubo_bytes((&value).into(), self.shader_type, out)
    }

    fn version(&self, ctx: &ResolveContext) -> Result<u64> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_input(self.from, &mut hasher)?;
        Ok(hasher.finish())
    }
}

/// Serializes a value into the std140 bytes of a field declared `shader_type`.
///
/// **The one place the 64-bit authoring types narrow to their 32-bit shader
/// encodings.** A value out of the target's range is a user error and returns
/// `Err` rather than truncating. A value of the wrong *kind* is a compiler bug -
/// `connect_uniforms` rejects a producer whose data type isn't the field's
/// `authoring_data_type`, and logical values (`Bool`, `Color`, `Time`, ...) are
/// bridged by a `Convert` node during graph build. See
/// `162-Value Widths and Shader Types.md` and `118-UBO Field Type Checking.md`.
fn write_ubo_bytes(value: ValueRef, shader_type: ShaderType, buffer: &mut Vec<u8>) -> Result<()> {
    let mismatch = || -> Error {
        internal_error!(
            "a {} value reached a uniform field declared '{shader_type}' - a conversion was skipped",
            value.variant_name()
        )
    };
    match shader_type {
        ShaderType::Float => {
            let ValueRef::Float(value) = value else {
                return Err(mismatch());
            };
            buffer.extend_from_slice(bytemuck::bytes_of(&(value.0 as f32)));
        }
        ShaderType::Int => {
            let ValueRef::Int(value) = value else {
                return Err(mismatch());
            };
            buffer.extend_from_slice(bytemuck::bytes_of(&as_shader_int(value.0)?));
        }
        ShaderType::Uint => {
            let ValueRef::Int(value) = value else {
                return Err(mismatch());
            };
            buffer.extend_from_slice(bytemuck::bytes_of(&as_shader_uint(value.0)?));
        }
        ShaderType::Vec2 => {
            let ValueRef::Vec2(value) = value else {
                return Err(mismatch());
            };
            write_floats(buffer, value.0.to_array());
        }
        ShaderType::Vec3 => {
            let ValueRef::Vec3(value) = value else {
                return Err(mismatch());
            };
            write_floats(buffer, value.0.to_array());
        }
        ShaderType::Vec4 => {
            let ValueRef::Vec4(value) = value else {
                return Err(mismatch());
            };
            write_floats(buffer, value.0.to_array());
        }
        ShaderType::IVec2 => {
            let ValueRef::IVec2(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_int)?;
        }
        ShaderType::IVec3 => {
            let ValueRef::IVec3(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_int)?;
        }
        ShaderType::IVec4 => {
            let ValueRef::IVec4(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_int)?;
        }
        ShaderType::UVec2 => {
            let ValueRef::IVec2(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_uint)?;
        }
        ShaderType::UVec3 => {
            let ValueRef::IVec3(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_uint)?;
        }
        ShaderType::UVec4 => {
            let ValueRef::IVec4(value) = value else {
                return Err(mismatch());
            };
            write_ints(buffer, value.0.to_array(), as_shader_uint)?;
        }
        ShaderType::Mat3 => {
            let ValueRef::Mat3(value) = value else {
                return Err(mismatch());
            };
            // std140 mat3: 3 columns, each a vec3 padded to a 16-byte boundary.
            // (glam packs a Mat3 as 3 tight vec3s, which is *not* the std140
            // layout, so pad each column explicitly.)
            for column in value.0.to_cols_array_2d() {
                for component in column {
                    buffer.extend_from_slice(bytemuck::bytes_of(&(component as f32)));
                }
                buffer.extend_from_slice(&[0u8; 4]);
            }
        }
        ShaderType::Mat4 => {
            let ValueRef::Mat4(value) = value else {
                return Err(mismatch());
            };
            for component in value.0.to_cols_array() {
                buffer.extend_from_slice(bytemuck::bytes_of(&(component as f32)));
            }
        }
    }
    Ok(())
}

fn write_floats<const N: usize>(buffer: &mut Vec<u8>, components: [f64; N]) {
    for component in components {
        buffer.extend_from_slice(bytemuck::bytes_of(&(component as f32)));
    }
}

/// `narrow` is [`as_shader_int`] or [`as_shader_uint`] - the signedness the
/// shader declared.
fn write_ints<const N: usize, T: bytemuck::Pod>(
    buffer: &mut Vec<u8>,
    components: [i64; N],
    narrow: impl Fn(i64) -> Result<T>,
) -> Result<()> {
    for component in components {
        buffer.extend_from_slice(bytemuck::bytes_of(&narrow(component)?));
    }
    Ok(())
}

/// Shaders have no 64-bit integers, so an authored `Int` narrows here. Out of
/// range is a user error (a variable can drive any value), not a bug.
fn as_shader_int(value: i64) -> Result<i32> {
    i32::try_from(value).map_err(|_| {
        user_error!(
            "{value} does not fit in a shader 'int' ({} to {})",
            i32::MIN,
            i32::MAX
        )
        .fix(format!(
            "keep the value driving it between {} and {}",
            i32::MIN,
            i32::MAX
        ))
    })
}

fn as_shader_uint(value: i64) -> Result<u32> {
    u32::try_from(value).map_err(|_| {
        user_error!(
            "{value} does not fit in a shader 'uint' (0 to {})",
            u32::MAX
        )
        .fix(format!(
            "keep the value driving it between 0 and {}",
            u32::MAX
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(value: &Value, shader_type: ShaderType) -> Result<Vec<u8>> {
        let mut buffer = Vec::new();
        write_ubo_bytes(value.into(), shader_type, &mut buffer)?;
        Ok(buffer)
    }

    /// The whole point of a signed 64-bit `Int`: it covers `u32` exactly, so
    /// collapsing the old `Uint` value into it lost no range.
    #[test]
    fn the_full_uint_range_reaches_an_unsigned_field() {
        let widest = Value::Int(IntValue(u32::MAX.into()));
        assert_eq!(
            bytes_of(&widest, ShaderType::Uint).unwrap(),
            u32::MAX.to_ne_bytes()
        );
    }

    /// Out of range is a user error, and must not wrap silently - that is what
    /// buys the 64-bit authoring types their safety.
    #[test]
    fn an_out_of_range_int_errors_rather_than_wrapping() {
        assert!(bytes_of(&Value::Int(IntValue(-1)), ShaderType::Uint).is_err());
        assert!(
            bytes_of(
                &Value::Int(IntValue(i64::from(u32::MAX) + 1)),
                ShaderType::Uint
            )
            .is_err()
        );
        assert!(
            bytes_of(
                &Value::Int(IntValue(i64::from(i32::MAX) + 1)),
                ShaderType::Int
            )
            .is_err()
        );
        assert!(bytes_of(&Value::Int(IntValue(i32::MAX.into())), ShaderType::Int).is_ok());
    }

    /// std140 pads each `mat3` column (a vec3) to 16 bytes, which glam does not
    /// do - 48 tight bytes would silently misalign columns 1 and 2.
    #[test]
    fn mat3_columns_are_padded_to_sixteen_bytes() {
        let matrix = glam::DMat3::from_cols_array(&[1., 2., 3., 4., 5., 6., 7., 8., 9.]);
        let bytes = bytes_of(&Value::Mat3(Mat3Value(matrix)), ShaderType::Mat3).unwrap();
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
        let error = bytes_of(&Value::Bool(BoolValue(true)), ShaderType::Mat3).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
    }
}

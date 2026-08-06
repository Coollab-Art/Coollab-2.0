use crate::prelude::*;
use std::hash::{DefaultHasher, Hasher};
use tracing::debug;
use values::prelude::*;
use wgpu::util::DeviceExt;

/// One field of a uniform buffer: where its value comes from (`from`) and the
/// byte offset the backend computed for it. See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Byte offset inside the buffer.
    pub offset: u32,
    pub from: OutputPinRef,
}

#[derive(Debug, Clone)]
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

    #[instrument(skip(ctx))]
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
                    debug!("Updating uniform {:?}", uniform);
                    uniform.write_bytes(ctx, &mut scratch)?;
                    // TODO(GPU) use a staging buffer? (https://sotrh.github.io/learn-wgpu/beginner/tutorial6-uniforms/#a-controller-for-our-camera)
                    // TODO(GPU) if 3 variables changed, we will call write_buffer 3 times, isn't it a perf problem? Can we batch that?
                    ctx.wgpu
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
            self.cached_buffer = Some(ctx.wgpu.device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some(&self.label),
                    contents: &buffer_data,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                },
            ));
        }

        self.uniforms_versions_during_last_update = current_versions;

        Ok(vec![Data::UniformBuffer(UniformBufferData {
            buffer: self.cached_buffer.as_ref().unwrap().clone(), // unwrap() is safe because we just constructed the cached buffer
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
}

impl Uniform {
    fn new(desc: &UniformDesc) -> Self {
        Self {
            offset: desc.offset,
            from: desc.from,
        }
    }

    /// Clears `out` first. Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_bytes(&self, ctx: &GpuContext, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        let value = ctx.resolve_value(self.from)?;
        write_ubo_bytes((&value).into(), out)
    }

    fn version(&self, ctx: &ResolveContext) -> Result<u64> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_input(self.from, &mut hasher)?;
        Ok(hasher.finish())
    }
}

/// Serializes a value into its std140 bytes. Only the GLSL-representation types
/// reach here: the UBO speaks the shader's declared types, and a logical value
/// (a `Bool`, `Color`, `Time`, ...) is bridged to its representation by an
/// inserted `Convert` node during graph build. A logical value reaching here
/// means a conversion was skipped - a compiler bug, surfaced as an error. See
/// `118-UBO Field Type Checking.md`.
fn write_ubo_bytes(value: ValueRef, buffer: &mut Vec<u8>) -> Result<()> {
    match value {
        ValueRef::Float(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Int(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Uint(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Vec2(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Vec3(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Vec4(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec2(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec3(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec4(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec2(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec3(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec4(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Mat3(value) => {
            // std140 mat3: 3 columns, each a vec3 padded to a 16-byte boundary.
            // (glam packs a Mat3 as 3 tight vec3s, which is *not* the std140
            // layout, so pad each column explicitly.)
            for column in value.0.to_cols_array_2d() {
                buffer.extend_from_slice(bytemuck::bytes_of(&column));
                buffer.extend_from_slice(&[0u8; 4]);
            }
        }
        ValueRef::Mat4(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        // Logical types never reach a UBO directly (see the doc comment): a
        // Convert node bridges them to a representation type at graph build.
        ValueRef::Enum(_)
        | ValueRef::Bool(_)
        | ValueRef::Event(_)
        | ValueRef::Color(_)
        | ValueRef::Date(_)
        | ValueRef::Time(_)
        | ValueRef::FrameIndex(_)
        | ValueRef::ImageSize(_)
        | ValueRef::String(_)
        | ValueRef::Path(_) => {
            let message = "a logical value reached a uniform buffer without being converted to its GLSL representation";
            debug_assert!(false, "{message}");
            return Err(message.into());
        }
    }
    Ok(())
}

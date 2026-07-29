use crate::prelude::*;
use std::hash::{DefaultHasher, Hasher};
use tracing::debug;
use values::prelude::*;
use wgpu::util::DeviceExt;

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
/// `6-Uniform Buffer as Operation.md`.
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
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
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

        Ok(Data::UniformBuffer(UniformBufferData {
            buffer: self.cached_buffer.as_ref().unwrap().clone(), // unwrap() is safe because we just constructed the cached buffer
        }))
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
        write_ubo_bytes((&value).into(), out);
        Ok(())
    }

    fn version(&self, ctx: &ResolveContext) -> Result<u64> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_input(self.from, &mut hasher)?;
        Ok(hasher.finish())
    }
}

fn write_ubo_bytes(value: ValueRef, buffer: &mut Vec<u8>) {
    match value {
        ValueRef::Float(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Int(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Enum(value) => {
            // The shader needs an int; an enum value normally has one. `None`
            // only for the off-list-label edge (already advised at set time) -
            // fall back to a sentinel driving the shader's `else` branch.
            // Chosen to miss common valid enum ints (0, -1), so it's unlikely to be confused for an actual valid value
            let as_int = value.as_int().unwrap_or(87435468);
            buffer.extend_from_slice(bytemuck::bytes_of(&as_int));
        }
        ValueRef::Bool(value) => {
            let as_uint: u32 = if value.0 { 1 } else { 0 };
            buffer.extend_from_slice(bytemuck::bytes_of(&as_uint));
        }
        ValueRef::Event(value) => {
            let as_uint: u32 = if value.triggered() { 1 } else { 0 };
            buffer.extend_from_slice(bytemuck::bytes_of(&as_uint));
        }
        ValueRef::Vec2(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::ImageSize(value) => {
            let as_ivec2 = [value.0.width as i32, value.0.height as i32];
            buffer.extend_from_slice(bytemuck::bytes_of(&as_ivec2));
        }
        ValueRef::Vec4(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Color(value) => buffer.extend_from_slice(bytemuck::bytes_of(value)),
        ValueRef::Date(value) => buffer.extend_from_slice(bytemuck::bytes_of(&value.0)),
        ValueRef::Time(value) => {
            let time = value.time_in_seconds_f64() as f32;
            buffer.extend_from_slice(bytemuck::bytes_of(&time));
        }
        ValueRef::FrameIndex(value) => {
            buffer.extend_from_slice(bytemuck::bytes_of(&value.frame_index()))
        }
        // String/Path are CPU-only (text, a file path); binding one to a shader
        // uniform is a compiler bug. Writing nothing keeps the buffer sane; the
        // debug_assert catches the misuse in tests.
        values::prelude::ValueRef::String(_)
        | values::prelude::ValueRef::Path(_)
        | values::prelude::ValueRef::RichText(_) => {
            debug_assert!(false, "String/Path variables cannot be written to a UBO");
        }
    }
}

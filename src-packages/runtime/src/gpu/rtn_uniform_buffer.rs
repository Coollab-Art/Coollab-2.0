use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use tracing::debug;
use wgpu::util::DeviceExt;

#[derive(Debug)]
pub struct RtnUniformBuffer {
    size: u32,
    uniform_descs: Vec<UniformDesc>,
    buffer: Option<wgpu::Buffer>,
    uniform_versions: Vec<u64>,
}

impl RtnUniformBuffer {
    pub fn new(desc: &RtnUniformBufferDesc) -> Self {
        Self {
            size: desc.size,
            uniform_descs: desc.uniforms.clone(),
            buffer: None,
            uniform_versions: vec![0; desc.uniforms.len()],
        }
    }

    fn uniform_source_version(source: &UniformSourceDesc, ctx: &ExecutionContext) -> u64 {
        match source {
            UniformSourceDesc::BlackboardVariable { id } => ctx.blackboard.version(id),
            UniformSourceDesc::RuntimeInternalVariable { id } => ctx.internal_variables.version(id),
            UniformSourceDesc::RenderSize => {
                // Hash render_size into a u64 for version comparison
                let mut hasher = DefaultHasher::new();
                ctx.render_size.hash(&mut hasher);
                hasher.finish()
            }
            UniformSourceDesc::RuntimeNode { id } => {
                let node_idx = ctx.id_to_index[id];
                ctx.node_outputs[&node_idx].version
            }
            UniformSourceDesc::PassIndex => {
                panic!("UniformSourceDesc::PassIndex not yet implemented")
            }
        }
    }

    /// Writes the bytes for a single uniform into `out` (clears it first).
    /// Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_uniform_bytes(
        source: &UniformSourceDesc,
        ctx: &ExecutionContext,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        out.clear();
        match source {
            UniformSourceDesc::BlackboardVariable { id } => {
                out.extend_from_slice(
                    ctx.blackboard
                        .get(id)
                        .ok_or(format!("Variable {id} not found"))?
                        .content
                        .as_bytes(),
                );
            }
            UniformSourceDesc::RuntimeInternalVariable { id } => {
                out.extend_from_slice(
                    ctx.internal_variables
                        .get(id)
                        .ok_or(format!("Internal Variable {id} not found"))?
                        .content
                        .as_bytes(),
                );
            }
            UniformSourceDesc::RenderSize => {
                let size_as_f32 = [ctx.render_size.width as f32, ctx.render_size.height as f32];
                out.extend_from_slice(bytemuck::cast_slice(&size_as_f32));
            }
            UniformSourceDesc::RuntimeNode { id: _ } => {
                panic!("UniformSourceDesc::RuntimeNode not yet implemented")
            }
            UniformSourceDesc::PassIndex => {
                panic!("UniformSourceDesc::PassIndex not yet implemented")
            }
        }
        Ok(())
    }

    fn build_full_buffer(&self, ctx: &ExecutionContext) -> Result<Vec<u8>> {
        let mut buffer_data = vec![0u8; self.size as usize];
        let mut scratch = Vec::<u8>::new();
        for uniform in &self.uniform_descs {
            Self::write_uniform_bytes(&uniform.source, ctx, &mut scratch)?;
            buffer_data[uniform.offset as usize..uniform.offset as usize + scratch.len()]
                .copy_from_slice(&scratch);
        }
        Ok(buffer_data)
    }
}

impl RuntimeNode for RtnUniformBuffer {
    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut ExecutionContext) -> RuntimeData {
        let current_versions: Vec<u64> = self
            .uniform_descs
            .iter()
            .map(|uniform| Self::uniform_source_version(&uniform.source, ctx))
            .collect();

        if let Some(buffer) = &self.buffer {
            // Partial update: write only the uniforms that changed
            let mut scratch = Vec::<u8>::new();
            for (i, uniform) in self.uniform_descs.iter().enumerate() {
                if self.uniform_versions[i] != current_versions[i] {
                    debug!("Updating uniform {:?}", uniform);
                    Self::write_uniform_bytes(&uniform.source, ctx, &mut scratch).unwrap();
                    // TODO use a staging buffer? (https://sotrh.github.io/learn-wgpu/beginner/tutorial6-uniforms/#a-controller-for-our-camera)
                    // TODO if 3 variables changed, we will call write_buffer 3 times, isn't it a perf problem? Can we batch that?
                    ctx.wgpu
                        .queue
                        .write_buffer(buffer, uniform.offset as u64, &scratch);
                }
            }
        } else {
            // First time: create buffer with all data
            debug!("Creating the uniform buffer");
            let buffer_data = self.build_full_buffer(ctx).unwrap();
            self.buffer = Some(
                ctx.wgpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Uniform Buffer"), // TODO all the Desc structs should have a label, that will be assigned to the GPU object, and will also help debugging on the CPU
                        contents: &buffer_data,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    }),
            );
        }

        self.uniform_versions = current_versions;

        RuntimeData::UniformBuffer(UniformBufferData {
            buffer: self.buffer.as_ref().unwrap().clone(),
        })
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, ctx: &VersionContext) -> NodeVersion {
        let mut hasher = DefaultHasher::new();
        for uniform in &self.uniform_descs {
            match &uniform.source {
                UniformSourceDesc::BlackboardVariable { id } => {
                    ctx.variable_version(id).hash(&mut hasher);
                }
                UniformSourceDesc::RuntimeInternalVariable { id } => {
                    ctx.internal_variable_version(id).hash(&mut hasher);
                }
                UniformSourceDesc::RuntimeNode { id } => {
                    ctx.node_version(id).hash(&mut hasher);
                }
                UniformSourceDesc::RenderSize => {
                    ctx.render_size.hash(&mut hasher);
                }
                UniformSourceDesc::PassIndex => {
                    todo!();
                }
            }
        }
        NodeVersion::DependsOn(hasher.finish())
    }
}

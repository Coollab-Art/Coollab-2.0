use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::prelude::*;
use chrono::{Datelike, Timelike};
use std::hash::{DefaultHasher, Hash, Hasher};
use tracing::debug;
use wgpu::util::DeviceExt;

#[derive(Debug)]
pub struct RtnUniformBuffer {
    label: String,
    size: u32,
    uniforms: Vec<Uniform>,
    uniforms_versions_during_last_update: Vec<u64>,
    /// Cached buffer, we keep it and only update the parts of the buffer corresponding to the variable.s that have changed
    cached_buffer: Option<wgpu::Buffer>,
}

impl RtnUniformBuffer {
    pub fn new(desc: &RtnUniformBufferDesc) -> Result<Self> {
        let uniforms = desc
            .uniforms
            .iter()
            .map(Uniform::new)
            .collect::<Result<Vec<_>>>()?;

        let default = "UniformBuffer";
        Ok(Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default.to_owned(),
            },
            size: desc.size,
            uniforms_versions_during_last_update: vec![0; uniforms.len()],
            uniforms,
            cached_buffer: None,
        })
    }
}

impl RuntimeNode for RtnUniformBuffer {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let current_versions: Vec<u64> = self
            .uniforms
            .iter()
            .map(|uniform| uniform.version(&VersionContext::from(ctx)))
            .collect();

        if let Some(buffer) = &self.cached_buffer {
            // Partial update: write only the uniforms that changed
            let mut scratch = Vec::<u8>::new();
            for (i, uniform) in self.uniforms.iter().enumerate() {
                if self.uniforms_versions_during_last_update[i] != current_versions[i] {
                    debug!("Updating uniform {:?}", uniform);
                    uniform.write_bytes(ctx, &mut scratch)?;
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

        Ok(RuntimeData::UniformBuffer(UniformBufferData {
            buffer: self.cached_buffer.as_ref().unwrap().clone(), // unwrap() is safe because we just constructed the cached buffer
        }))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        for uniform in &self.uniforms {
            uniform.version(ctx).hash(&mut hasher);
        }
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}

#[derive(Debug)]
struct Uniform {
    offset: u32,
    source: UniformSource,
}

#[derive(Debug)]
enum UniformSource {
    BlackboardVariable { id: String },
    RuntimeInternalVariable { id: String },
    RuntimeNode { id: RuntimeNodeId },
    RenderSize(RenderSizeEvaluator),
    Date,
}

impl Uniform {
    fn new(desc: &UniformDesc) -> Result<Self> {
        let source = match &desc.source {
            UniformSourceDesc::BlackboardVariable { id } => {
                UniformSource::BlackboardVariable { id: id.clone() }
            }
            UniformSourceDesc::RuntimeInternalVariable { id } => {
                UniformSource::RuntimeInternalVariable { id: id.clone() }
            }
            UniformSourceDesc::RuntimeNode { id } => UniformSource::RuntimeNode { id: id.clone() },
            UniformSourceDesc::RenderSize(render_size_desc) => {
                UniformSource::RenderSize(RenderSizeEvaluator::new(render_size_desc)?)
            }
            UniformSourceDesc::Date => UniformSource::Date,
        };
        Ok(Self {
            offset: desc.offset,
            source,
        })
    }

    /// Writes the bytes for this uniform into `out` (clears it first).
    /// Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_bytes(&self, ctx: &ExecutionContext, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        match &self.source {
            UniformSource::BlackboardVariable { id } => {
                out.extend_from_slice(
                    ctx.blackboard
                        .get(id)
                        .ok_or(format!("Variable {id} not found"))?
                        .content
                        .as_bytes(),
                );
            }
            UniformSource::RuntimeInternalVariable { id } => {
                out.extend_from_slice(
                    ctx.internal_variables
                        .get(id)
                        .ok_or(format!("Internal Variable {id} not found"))?
                        .content
                        .as_bytes(),
                );
            }
            UniformSource::RenderSize(evaluator) => {
                let size = evaluator.evaluate(ctx.render_size, ctx.blackboard)?;
                let size_as_f32 = [size.width as f32, size.height as f32];
                out.extend_from_slice(bytemuck::cast_slice(&size_as_f32));
            }
            UniformSource::RuntimeNode { id: _ } => {
                panic!("UniformSource::RuntimeNode not yet implemented")
            }
            UniformSource::Date => {
                let now = chrono::Local::now();
                let seconds_in_day = now.num_seconds_from_midnight() as f32
                    + now.nanosecond() as f32 / 1_000_000_000.0;
                let date: [f32; 4] = [
                    now.year() as f32,
                    now.month() as f32,
                    now.day() as f32,
                    seconds_in_day,
                ];
                out.extend_from_slice(bytemuck::cast_slice(&date));
            }
        }
        Ok(())
    }

    fn version(&self, ctx: &VersionContext) -> u64 {
        match &self.source {
            UniformSource::BlackboardVariable { id } => ctx.variable_version(id),
            UniformSource::RuntimeInternalVariable { id } => ctx.internal_variable_version(id),
            UniformSource::RuntimeNode { id } => ctx.node_version(id),
            UniformSource::RenderSize(evaluator) => {
                let mut hasher = DefaultHasher::new();
                if evaluator.depends_on_render_size() {
                    ctx.render_size.hash(&mut hasher);
                }
                for var in evaluator.variables() {
                    ctx.variable_version(&var.blackboard_id).hash(&mut hasher);
                }
                hasher.finish()
            }
            UniformSource::Date => {
                // Wall-clock time always changes, so return a unique version each frame
                // TODO maybe all version() functions should return the enum Always/Never/u64
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as u64
            }
        }
    }
}

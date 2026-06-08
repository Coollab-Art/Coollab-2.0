use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use tracing::debug;
use variables::prelude::*;
use wgpu::util::DeviceExt;

/// Runtime materialization of `RtnUniformBufferDesc`. Owns one `wgpu::Buffer`
/// and only re-uploads the byte ranges of uniforms whose source variable's
/// version changed (to avoid uploading the whole buffer every frame). See
/// `6-Uniform Buffer as RuntimeNode.md`.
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
    fn execute(
        &mut self,
        _inputs: &[&VersionedRuntimeData],
        ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData> {
        let current_versions: Vec<u64> = self
            .uniforms
            .iter()
            .map(|uniform| uniform.version(&VersionContext::from(ctx)))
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

        Ok(RuntimeData::UniformBuffer(UniformBufferData {
            buffer: self.cached_buffer.as_ref().unwrap().clone(), // unwrap() is safe because we just constructed the cached buffer
        }))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(
        &self,
        _inputs: &[&VersionedRuntimeData],
        ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        for uniform in &self.uniforms {
            uniform.version(ctx)?.hash(&mut hasher);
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
    BlackboardVariable {
        id: VariableId,
        field: Option<VariableField>,
    },
    RuntimeNode {
        index: RuntimeNodeIndex,
    },
    RenderSize(RenderSizeEvaluator),
}

impl Uniform {
    fn new(desc: &UniformDesc) -> Result<Self> {
        let source = match &desc.source {
            UniformSourceDesc::BlackboardVariable { id, field } => {
                UniformSource::BlackboardVariable {
                    id: id.clone(),
                    field: field.clone(),
                }
            }
            UniformSourceDesc::RuntimeNode { index } => {
                UniformSource::RuntimeNode { index: *index }
            }
            UniformSourceDesc::RenderSize(render_size_desc) => {
                UniformSource::RenderSize(RenderSizeEvaluator::new(render_size_desc)?)
            }
        };
        Ok(Self {
            offset: desc.offset,
            source,
        })
    }

    /// Clears `out` first. Reuse the same `out` Vec across calls to avoid per-uniform allocations.
    fn write_bytes(&self, ctx: &ExecutionContext, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        match &self.source {
            UniformSource::BlackboardVariable { id, field } => {
                let named_variable = ctx
                    .variables
                    .get(id)
                    .ok_or(format!("Variable {id} not found"))?;
                match field {
                    Some(VariableField::Time(time_field)) => {
                        if let Variable::Time(data, _) = &named_variable.variable {
                            let value = match time_field {
                                TimeField::Time => data.time_in_seconds_f64() as f32,
                                TimeField::DeltaTime => data.delta_time_in_seconds_f64() as f32,
                            };
                            out.extend_from_slice(bytemuck::bytes_of(&value));
                        } else {
                            debug_assert!(
                                false,
                                "VariableField::Time used on non-Time variable {id}"
                            );
                        }
                    }
                    None => {
                        write_ubo_bytes(&named_variable.variable, out);
                    }
                }
            }
            UniformSource::RenderSize(evaluator) => {
                let size = evaluator.evaluate(ctx.render_size, ctx.variables)?;
                let size_as_f32 = [size.width as f32, size.height as f32];
                out.extend_from_slice(bytemuck::cast_slice(&size_as_f32));
            }
            UniformSource::RuntimeNode { index: _ } => {
                unimplemented!("UniformSource::RuntimeNode not yet implemented")
            }
        }
        Ok(())
    }

    fn version(&self, ctx: &VersionContext) -> Result<u64> {
        match &self.source {
            UniformSource::BlackboardVariable { id, .. } => Ok(ctx.variable_hash(id)),
            UniformSource::RuntimeNode { index } => {
                // No compiler emits this variant; `write_bytes` is unimplemented too.
                // When it lands, route through the inputs slice like `RtnRenderPass`.
                Err(format!("UniformSource::RuntimeNode {index:?} not yet supported").into())
            }
            UniformSource::RenderSize(evaluator) => {
                let mut hasher = DefaultHasher::new();
                ctx.hash_render_size_dependencies(evaluator, &mut hasher);
                Ok(hasher.finish())
            }
        }
    }
}

fn write_ubo_bytes(variable: &Variable, buffer: &mut Vec<u8>) {
    match variable {
        Variable::Enum(data, meta) => {
            buffer.extend_from_slice(bytemuck::bytes_of(&data.as_int(meta)));
        }
        other => write_var_data_ubo_bytes(&other.data(), buffer),
    }
}

fn write_var_data_ubo_bytes(data: &VariableDataRef, buffer: &mut Vec<u8>) {
    match data {
        VariableDataRef::Float(data) => buffer.extend_from_slice(bytemuck::bytes_of(&data.0)),
        VariableDataRef::Int(data) => buffer.extend_from_slice(bytemuck::bytes_of(&data.0)),
        VariableDataRef::Enum(_) => {
            debug_assert!(
                false,
                "Use write_ubo_bytes() instead, which has access to metadata"
            );
        }
        VariableDataRef::Bool(data) => {
            let value: u32 = if data.0 { 1 } else { 0 };
            buffer.extend_from_slice(bytemuck::bytes_of(&value));
        }
        VariableDataRef::Event(data) => {
            let value: u32 = if data.triggered() { 1 } else { 0 };
            buffer.extend_from_slice(bytemuck::bytes_of(&value));
        }
        VariableDataRef::Vec2(data) => buffer.extend_from_slice(bytemuck::bytes_of(&data.0)),
        VariableDataRef::Vec4(data) => buffer.extend_from_slice(bytemuck::bytes_of(&data.0)),
        VariableDataRef::Color(data) => buffer.extend_from_slice(bytemuck::bytes_of(*data)),
        VariableDataRef::Date(data) => buffer.extend_from_slice(bytemuck::bytes_of(&data.0)),
        VariableDataRef::Time(data) => {
            let time = data.time_in_seconds_f64() as f32;
            buffer.extend_from_slice(bytemuck::bytes_of(&time));
        }
        VariableDataRef::FrameIndex(data) => {
            buffer.extend_from_slice(bytemuck::bytes_of(&data.frame_index()))
        }
        // String/Path are CPU-only (text, a file path); binding one to a shader
        // uniform is a compiler bug. Writing nothing keeps the buffer sane; the
        // debug_assert catches the misuse in tests.
        VariableDataRef::String(_) | VariableDataRef::Path(_) => {
            debug_assert!(false, "String/Path variables cannot be written to a UBO");
        }
    }
}

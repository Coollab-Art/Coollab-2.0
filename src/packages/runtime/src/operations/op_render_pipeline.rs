use crate::gpu::render_pipeline::link_render_pipeline;
use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct VertexBufferLayoutDesc {
    pub array_stride: wgpu::BufferAddress,
    pub step_mode: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

impl VertexBufferLayoutDesc {
    pub fn to_wgpu(&self) -> wgpu::VertexBufferLayout<'_> {
        wgpu::VertexBufferLayout {
            array_stride: self.array_stride,
            step_mode: self.step_mode,
            attributes: &self.attributes,
        }
    }
}

/// Links a vertex + fragment shader module into a `wgpu::RenderPipeline`,
/// against the bind-group layouts arriving through pins (position = group
/// index, a wgpu requirement; a `None` slot is an empty `@group(N)` that needs
/// no bind group at draw) - the same layout objects the bind groups are built
/// from, shared by identity. See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct OpRenderPipelineDesc {
    pub label: Option<String>,
    pub vertex_shader: InputPin<dtype::Shader>,
    pub fragment_shader: InputPin<dtype::Shader>,
    pub color_targets: Vec<wgpu::ColorTargetState>,
    pub depth_format: Option<wgpu::TextureFormat>,
    pub bind_group_layouts: Vec<Option<InputPin<dtype::BindGroupLayout>>>,
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
}

impl OpRenderPipelineDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.vertex_shader.from, self.fragment_shader.from];
        inputs.extend(self.bind_group_layouts.iter().flatten().map(|pin| pin.from));
        inputs
    }
}

/// Stateless: the op holds no runtime state beyond the descriptor (shaders and
/// layouts arrive through pins), so it *is* the desc. See `91-IrNode Unification.md`.
pub type OpRenderPipeline = OpRenderPipelineDesc;

impl Operation for OpRenderPipeline {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("RenderPipeline")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let bind_group_count = self.bind_group_layouts.len() as u32;
        let max_bind_groups = ctx.wgpu.device.limits().max_bind_groups;
        if bind_group_count > max_bind_groups {
            return Err(format!(
                "Shader requires {bind_group_count} bind groups but the GPU only supports {max_bind_groups}. This shader has too many textures/uniforms for your hardware."
            ).into());
        }
        let bind_group_layouts = self
            .bind_group_layouts
            .iter()
            .map(|pin| {
                pin.as_ref()
                    .map(|pin| ctx.resolve_bind_group_layout(pin.from))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let vertex = ctx.resolve_shader(self.vertex_shader.from)?;
        let fragment = ctx.resolve_shader(self.fragment_shader.from)?;
        let vertex_buffer_layouts: Vec<_> = self
            .vertex_buffer_layouts
            .iter()
            .map(|layout| layout.to_wgpu())
            .collect();
        let pipeline = link_render_pipeline(
            ctx.wgpu,
            &self.color_targets,
            self.depth_format,
            &vertex,
            &fragment,
            &bind_group_layouts,
            &vertex_buffer_layouts,
        )?;
        Ok(Data::RenderPipeline(Arc::new(RenderPipelineData {
            pipeline,
            color_targets: self.color_targets.clone(),
        })))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

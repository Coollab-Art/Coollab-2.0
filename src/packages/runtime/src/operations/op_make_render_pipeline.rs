use crate::gpu::render_pipeline::{link_render_pipeline, make_bind_group_layouts};
use crate::prelude::*;

/// Links a vertex + fragment shader module into a `wgpu::RenderPipeline`. Owns
/// the bind-group layouts the pipeline binds against (built once from the
/// descriptors); they flow out in `Data::RenderPipeline` so `OpRenderPass`
/// reuses the same layout objects to create its bind groups - one source of
/// truth, no drift. Links once for static shaders (pure over the shader pins);
/// relinks when a shader changes. See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct OpMakeRenderPipelineDesc {
    pub label: Option<String>,
    pub vertex_shader: InputPin<dtype::Shader>,
    pub fragment_shader: InputPin<dtype::Shader>,
    pub output_format: wgpu::TextureFormat,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>,
}

impl OpMakeRenderPipelineDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.vertex_shader.from, self.fragment_shader.from]
    }
}

#[derive(Debug)]
pub struct OpMakeRenderPipeline {
    desc: OpMakeRenderPipelineDesc,
    bind_group_layouts: Vec<wgpu::BindGroupLayout>,
}

impl OpMakeRenderPipeline {
    pub fn new(ctx: &WgpuContext, desc: &OpMakeRenderPipelineDesc) -> Result<Self> {
        let bind_group_layouts = make_bind_group_layouts(ctx, &desc.bind_group_layouts)?;
        Ok(Self {
            desc: desc.clone(),
            bind_group_layouts,
        })
    }
}

impl Operation for OpMakeRenderPipeline {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("MakeRenderPipeline")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let vertex = ctx.resolve_shader(self.desc.vertex_shader.from)?;
        let fragment = ctx.resolve_shader(self.desc.fragment_shader.from)?;
        let pipeline = link_render_pipeline(
            ctx.wgpu,
            &self.desc.output_format,
            &vertex,
            &fragment,
            &self.bind_group_layouts,
        )?;
        Ok(Data::RenderPipeline(Arc::new(RenderPipelineData {
            pipeline,
            bind_group_layouts: self.bind_group_layouts.clone(),
            output_format: self.desc.output_format,
        })))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}

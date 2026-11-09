use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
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
/// no bind group at draw). Its output carries the layouts, which the render
/// pass builds its bind groups on. See
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpRenderPipeline {
    pub label: Option<String>,
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    pub primitive: wgpu::PrimitiveState,
    pub color_targets: Vec<wgpu::ColorTargetState>,
    pub depth_stencil: Option<wgpu::DepthStencilState>,
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
}

impl OpRenderPipeline {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.vertex_shader.from, self.fragment_shader.from];
        inputs.extend(self.bind_group_layouts.iter().flatten().map(|pin| pin.from));
        inputs
    }
}

impl Execute for OpRenderPipeline {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("RenderPipeline")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let bind_group_count = self.bind_group_layouts.len() as u32;
        let max_bind_groups = ctx.shared.gpu.device.limits().max_bind_groups;
        if bind_group_count > max_bind_groups {
            return Err(user_error!(
                "the shader needs {bind_group_count} bind groups, but this GPU only supports {max_bind_groups}"
            )
            .fix("use fewer textures and uniforms in the shader"));
        }
        let bind_group_layouts = self
            .bind_group_layouts
            .iter()
            .map(|pin| {
                pin.as_ref()
                    .map(|pin| Ok(ctx.resolve(pin)?.layout))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let vertex = ctx.resolve(&self.vertex_shader)?;
        let fragment = ctx.resolve(&self.fragment_shader)?;
        let vertex_buffer_layouts: Vec<_> = self
            .vertex_buffer_layouts
            .iter()
            .map(|layout| Some(layout.to_wgpu()))
            .collect();
        let pipeline = self.link(
            ctx.shared.gpu,
            &vertex,
            &fragment,
            &bind_group_layouts,
            &vertex_buffer_layouts,
        )?;
        Ok(OpOutput::Ready(vec![Data::RenderPipeline(Arc::new(
            RenderPipelineData {
                pipeline,
                vertex_step_modes: self
                    .vertex_buffer_layouts
                    .iter()
                    .map(|layout| layout.step_mode)
                    .collect(),
                color_formats: self
                    .color_targets
                    .iter()
                    .map(|target| target.format)
                    .collect(),
                depth_format: self
                    .depth_stencil
                    .as_ref()
                    .map(|depth_stencil| depth_stencil.format),
                bind_group_layouts,
            },
        ))]))
    }
}

impl OpRenderPipeline {
    /// A `None` entry in `bind_group_layouts` is an empty `@group(N)` slot: it keeps
    /// the array index-aligned (slot N is `@group(N)`, a wgpu requirement) without
    /// demanding a bind group be set at draw - a `Some` slot demands one, even for
    /// an entry-less layout. Captures wgpu's async errors
    /// (see `27-Wgpu Error Handling.md`); see
    /// `121-Render Pass Bind Group Indices.md` for the `None`-hole model.
    fn link(
        &self,
        gpu: &GpuDevice,
        vertex: &CompiledShader,
        fragment: &CompiledShader,
        bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
        vertex_buffer_layouts: &[Option<wgpu::VertexBufferLayout>],
    ) -> Result<wgpu::RenderPipeline> {
        gpu.catch_errors("link render pipeline", || {
            let bind_group_layouts_refs = bind_group_layouts
                .iter()
                .map(|layout| layout.as_ref())
                .collect::<Vec<Option<&wgpu::BindGroupLayout>>>();

            let pipeline_layout =
                gpu.device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: self.label.as_deref(),
                        bind_group_layouts: &bind_group_layouts_refs,
                        immediate_size: 0,
                    });

            let targets: Vec<Option<wgpu::ColorTargetState>> = self
                .color_targets
                .iter()
                .map(|target| Some(target.clone()))
                .collect();

            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    // TODO(GPU) reuse the label for the shader stages, with a per-stage suffix
                    label: self.label.as_deref(),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &vertex.module,
                        entry_point: Some(&vertex.entry_point),
                        buffers: vertex_buffer_layouts,
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &fragment.module,
                        entry_point: Some(&fragment.entry_point),
                        targets: &targets,
                        compilation_options: Default::default(),
                    }),
                    primitive: self.primitive,
                    depth_stencil: self.depth_stencil.clone(),
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
        })
    }
}

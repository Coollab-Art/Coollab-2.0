use crate::prelude::*;

/// Links a compute shader module into a `wgpu::ComputePipeline`, against the
/// bind-group layouts arriving through pins (position = group index, a wgpu
/// requirement; a `None` slot is an empty `@group(N)` that needs no bind group
/// at dispatch) - the same layout objects the bind groups are built from, shared
/// by identity. The render twin is `OpRenderPipeline`.
#[derive(Debug, Clone)]
pub struct OpComputePipelineDesc {
    pub label: Option<String>,
    pub compute_shader: InputPin<DtyShader>,
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
}

impl OpComputePipelineDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.compute_shader.from];
        inputs.extend(self.bind_group_layouts.iter().flatten().map(|pin| pin.from));
        inputs
    }
}

pub type OpComputePipeline = OpComputePipelineDesc;

impl Operation for OpComputePipeline {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ComputePipeline")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let bind_group_count = self.bind_group_layouts.len() as u32;
        let max_bind_groups = ctx.wgpu.device.limits().max_bind_groups;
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
                    .map(|pin| ctx.resolve_bind_group_layout(pin.from))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let compute = ctx.resolve_shader(self.compute_shader.from)?;
        let pipeline = self.link(ctx.wgpu, &compute, &bind_group_layouts)?;
        Ok(vec![Data::ComputePipeline(Arc::new(ComputePipelineData {
            pipeline,
        }))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

impl OpComputePipeline {
    /// Captures wgpu's async errors (see `27-Wgpu Error Handling.md`).
    fn link(
        &self,
        ctx: &WgpuContext,
        compute: &CompiledShader,
        bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
    ) -> Result<wgpu::ComputePipeline> {
        ctx.catch_errors("link compute pipeline", || {
            let bind_group_layouts_refs = bind_group_layouts
                .iter()
                .map(|layout| layout.as_ref())
                .collect::<Vec<Option<&wgpu::BindGroupLayout>>>();

            let pipeline_layout =
                ctx.device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: None,
                        bind_group_layouts: &bind_group_layouts_refs,
                        immediate_size: 0,
                    });

            // TODO(Runtime) Built on the UI thread at the first render after each recompile; build it while instantiating, inside the compile task, like the shader modules.
            ctx.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: Some(&pipeline_layout),
                    module: &compute.module,
                    entry_point: Some(&compute.entry_point),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })
    }
}

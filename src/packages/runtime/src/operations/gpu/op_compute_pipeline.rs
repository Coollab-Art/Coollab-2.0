use crate::prelude::*;

/// Links a compute shader module into a `wgpu::ComputePipeline`, against the
/// bind-group layouts arriving through pins (position = group index, a wgpu
/// requirement; a `None` slot is an empty `@group(N)` that needs no bind group
/// at dispatch). Its output carries the layouts, which the compute pass builds
/// its bind groups on. The render twin is `OpRenderPipeline`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpComputePipeline {
    pub label: Option<String>,
    pub compute_shader: InputPin<DtyShader>,
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
}

impl Execute for OpComputePipeline {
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
        let compute = ctx.resolve(&self.compute_shader)?;
        let pipeline = self.link(ctx.shared.gpu, &compute, &bind_group_layouts)?;
        Ok(OpOutput::Ready(vec![Data::ComputePipeline(Arc::new(
            ComputePipelineData {
                pipeline,
                bind_group_layouts,
            },
        ))]))
    }
}

impl OpTraits for OpComputePipeline {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl OpComputePipeline {
    /// Captures wgpu's async errors (see `27-Wgpu Error Handling.md`).
    fn link(
        &self,
        gpu: &GpuDevice,
        compute: &CompiledShader,
        bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
    ) -> Result<wgpu::ComputePipeline> {
        gpu.catch_errors("link compute pipeline", || {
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

            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: self.label.as_deref(),
                    layout: Some(&pipeline_layout),
                    module: &compute.module,
                    entry_point: Some(&compute.entry_point),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })
    }
}

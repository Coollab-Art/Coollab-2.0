use crate::operations::gpu::{create_pipeline_layout, resolve_bind_group_layouts};
use crate::prelude::*;

/// Links a compute shader module into a `wgpu::ComputePipeline`, against the
/// bind-group layouts arriving through pins (position = group index, a wgpu
/// requirement; a `None` slot is an empty `@group(N)` that needs no bind group
/// at dispatch). Its output carries the layouts, which the compute pass builds
/// its bind groups on. The render twin is `OpRenderPipeline`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpComputePipeline {
    pub compute_shader: InputPin<DtyShader>,
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
}

impl Execute for OpComputePipeline {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let bind_group_layouts = resolve_bind_group_layouts(&self.bind_group_layouts, ctx)?;
        let compute = ctx.resolve(&self.compute_shader)?;
        let pipeline = self.link(
            ctx.shared.gpu,
            ctx.op_label()?,
            &compute,
            &bind_group_layouts,
        )?;
        Ok(ExecuteOutcome::Ready(vec![Data::ComputePipeline(
            Arc::new(ComputePipelineData {
                pipeline,
                bind_group_layouts,
            }),
        )]))
    }
}

impl OpTraits for OpComputePipeline {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyComputePipeline::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl OpComputePipeline {
    /// Captures wgpu's async errors (see `27-Wgpu Error Handling.md`).
    fn link(
        &self,
        gpu: &GpuDevice,
        label: &str,
        compute: &CompiledShader,
        bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
    ) -> Result<wgpu::ComputePipeline> {
        gpu.catch_errors("link compute pipeline", || {
            let pipeline_layout = create_pipeline_layout(gpu, Some(label), bind_group_layouts);
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    module: &compute.module,
                    entry_point: Some(&compute.entry_point),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })
    }
}

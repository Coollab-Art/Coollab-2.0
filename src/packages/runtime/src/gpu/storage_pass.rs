//! Compute pipelines over buffers alone, bound in order in group 0: the
//! passes a buffer runs on itself, and the kernels completing an indirect
//! dispatch's or draw's arguments.

use crate::gpu::indirect::Dispatch;
use crate::prelude::*;

/// How a pipeline of buffers binds one of them.
#[derive(Clone, Copy, Debug)]
pub(crate) enum BufferAccess {
    /// `var<storage, read>`.
    ReadOnly,
    /// `var<storage, read_write>`.
    ReadWrite,
    /// `var<uniform>`, at an offset each dispatch's `set_bind_group` gives.
    UniformAtDynamicOffset,
}

/// A compute pipeline running a shader's `main` over buffers bound in group
/// 0, in order, which records into a compute pass its caller begins.
pub(crate) struct BufferPipeline {
    label: &'static str,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl BufferPipeline {
    /// `wgsl`'s `main`, binding one buffer per entry of `bindings`, in order.
    pub(crate) fn new(
        gpu: &GpuDevice,
        label: &'static str,
        wgsl: String,
        bindings: &[BufferAccess],
    ) -> Result<Self> {
        gpu.catch_errors(&format!("create a {label}"), || {
            let device = &gpu.device;
            let entries: Vec<wgpu::BindGroupLayoutEntry> = bindings
                .iter()
                .zip(0..)
                .map(|(access, binding)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: match access {
                            BufferAccess::ReadOnly => {
                                wgpu::BufferBindingType::Storage { read_only: true }
                            }
                            BufferAccess::ReadWrite => {
                                wgpu::BufferBindingType::Storage { read_only: false }
                            }
                            BufferAccess::UniformAtDynamicOffset => {
                                wgpu::BufferBindingType::Uniform
                            }
                        },
                        has_dynamic_offset: matches!(access, BufferAccess::UniformAtDynamicOffset),
                        min_binding_size: None,
                    },
                    count: None,
                })
                .collect();
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
            Self {
                label,
                pipeline,
                layout,
            }
        })
    }

    /// The bind group of `buffers`, one per binding, in order. Not scoped:
    /// its caller wraps it, with the others it makes, in
    /// `GpuDevice::catch_errors`.
    pub(crate) fn bind_group(
        &self,
        device: &wgpu::Device,
        buffers: &[wgpu::BufferBinding<'_>],
    ) -> wgpu::BindGroup {
        let entries: Vec<wgpu::BindGroupEntry<'_>> = buffers
            .iter()
            .zip(0..)
            .map(|(buffer, binding)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Buffer(buffer.clone()),
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(self.label),
            layout: &self.layout,
            entries: &entries,
        })
    }

    /// Records `dispatch` into `pass`, on `bind_group`, its uniforms at
    /// `dynamic_offsets`.
    pub(crate) fn record(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        bind_group: &wgpu::BindGroup,
        dynamic_offsets: &[u32],
        dispatch: &Dispatch,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind_group, dynamic_offsets);
        dispatch.record(pass);
    }
}

/// A [`BufferPipeline`] running one invocation per element, in a compute
/// pass of its own: a shader of [`StoragePass::wgsl`], over storage buffers.
pub(crate) struct StoragePass(BufferPipeline);

impl StoragePass {
    const WORKGROUP_SIZE: u64 = 64;

    /// A shader for [`StoragePass::new`]: `bindings`, then a `main` running
    /// `body` once per element of the array `destination`, at its `index`.
    /// A dispatch spreads past one dimension's limit into a second, which
    /// is how `index` is computed.
    pub(crate) fn wgsl(bindings: &str, body: &str) -> String {
        format!(
            r"
{bindings}

@compute @workgroup_size({workgroup_size})
fn main(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(num_workgroups) workgroups: vec3u,
) {{
    let index = id.x + id.y * workgroups.x * {workgroup_size}u;
    if index >= arrayLength(&destination) {{
        return;
    }}
{body}
}}
",
            workgroup_size = Self::WORKGROUP_SIZE,
        )
    }

    /// `wgsl`'s `main`, binding one storage buffer per entry of `bindings`.
    pub(crate) fn new(
        gpu: &GpuDevice,
        label: &'static str,
        wgsl: String,
        bindings: &[BufferAccess],
    ) -> Result<Self> {
        BufferPipeline::new(gpu, label, wgsl, bindings).map(Self)
    }

    /// Records in the frame a dispatch of `invocations`, each buffer of
    /// `buffers` bound over its first bytes, as many as it says, in order.
    pub(crate) fn dispatch(
        &self,
        buffers: &[(&PooledBuffer, u64)],
        invocations: u64,
        ctx: &mut FrameContext<'_>,
    ) -> Result<()> {
        // An empty buffer has nothing to run on, and no range to bind.
        if invocations == 0 {
            return Ok(());
        }
        let workgroups = invocations.div_ceil(Self::WORKGROUP_SIZE);
        let max_per_dimension =
            u64::from(ctx.gpu.device.limits().max_compute_workgroups_per_dimension);
        let (x, y) = (
            workgroups.min(max_per_dimension),
            workgroups.div_ceil(max_per_dimension),
        );
        let bindings: Vec<wgpu::BufferBinding<'_>> = buffers
            .iter()
            .map(|(buffer, size_in_bytes)| wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(*size_in_bytes),
            })
            .collect();
        let pipeline = &self.0;
        let bind_group = ctx
            .gpu
            .catch_errors(&format!("bind a {}", pipeline.label), || {
                pipeline.bind_group(&ctx.gpu.device, &bindings)
            })?;
        let mut pass = ctx.frame.begin_compute_pass(Some(pipeline.label));
        pipeline.record(
            &mut pass,
            &bind_group,
            &[],
            &Dispatch::Direct([x as u32, y as u32, 1]),
        );
        Ok(())
    }
}

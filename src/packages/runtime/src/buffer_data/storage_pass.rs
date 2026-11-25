//! The compute passes a buffer runs on itself - a conversion, a gather, a
//! sort - over storage buffers alone.

use crate::operations::gpu::indirect::Dispatch;
use crate::prelude::*;

/// A compute pipeline over storage buffers bound in order, built once per
/// shader ([`StoragePass::wgsl`]).
pub(crate) struct StoragePass {
    label: &'static str,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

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

    /// `wgsl`'s `main`, binding one storage buffer per entry of `read_only`,
    /// read only or not, in group 0 in order.
    pub(crate) fn new(
        gpu: &GpuDevice,
        label: &'static str,
        wgsl: String,
        read_only: &[bool],
    ) -> Result<Self> {
        gpu.catch_errors(&format!("create a {label}"), || {
            let device = &gpu.device;
            let entries: Vec<wgpu::BindGroupLayoutEntry> = read_only
                .iter()
                .zip(0..)
                .map(|(&read_only, binding)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only },
                        has_dynamic_offset: false,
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
        self.run(buffers, &Dispatch::Direct([x as u32, y as u32, 1]), ctx)
    }

    /// Records `dispatch` in the frame, each buffer of `buffers` bound over
    /// its first bytes, as many as it says, in order: for a shader of
    /// workgroups of its own, not [`StoragePass::wgsl`]'s.
    pub(crate) fn run(
        &self,
        buffers: &[(&PooledBuffer, u64)],
        dispatch: &Dispatch,
        ctx: &mut FrameContext<'_>,
    ) -> Result<()> {
        let entries: Vec<wgpu::BindGroupEntry<'_>> = buffers
            .iter()
            .zip(0..)
            .map(|((buffer, size_in_bytes), binding)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(*size_in_bytes),
                }),
            })
            .collect();
        let bind_group = ctx
            .gpu
            .catch_errors(&format!("bind a {}", self.label), || {
                ctx.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(self.label),
                        layout: &self.layout,
                        entries: &entries,
                    })
            })?;
        let mut pass = ctx.frame.begin_compute_pass(Some(self.label));
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        match dispatch {
            Dispatch::Direct([x, y, z]) => pass.dispatch_workgroups(*x, *y, *z),
            Dispatch::Indirect(arguments) => pass.dispatch_workgroups_indirect(arguments, 0),
        }
        Ok(())
    }
}

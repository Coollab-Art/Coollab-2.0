use crate::gpu::texture_pool::{TextureSpec, max_mip_levels};
use crate::prelude::*;

/// One `texture_storage_2d` the pass writes through. The pass **allocates** it
/// rather than receiving it on a pin, which is why a compute pass cannot
/// accumulate into an existing image - see `154-Compute Storage Outputs.md`.
/// `format` is baked because the shader declares it; only the size varies.
#[derive(Debug, Clone)]
pub struct StorageOutputDesc {
    pub group_index: u32,
    pub binding: u32,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

/// Dispatches one compute shader. Read-only bindings (sampled textures,
/// samplers, uniform buffers) arrive as already-built bind groups, exactly like
/// `OpRenderPass`; the groups holding storage textures are built *here*, since
/// this op owns those textures. Codegen guarantees the two sets together cover
/// the pipeline's layout slots exactly once each.
#[derive(Debug, Clone)]
pub struct OpComputePassDesc {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Already-built bind groups, each paired with the `@group(N)` index it is
    /// set at. Order-independent, like `OpRenderPass::bind_groups`.
    pub bind_groups: Vec<(u32, InputPin<DtyBindGroup>)>,
    /// The layouts of the groups this op builds itself, one per group index that
    /// holds storage textures.
    pub storage_group_layouts: Vec<(u32, InputPin<DtyBindGroupLayout>)>,
    pub storage_outputs: Vec<StorageOutputDesc>,
    pub workgroup_count_x: InputPin<DtyUint>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub workgroup_count_y: Option<InputPin<DtyUint>>,
    pub workgroup_count_z: Option<InputPin<DtyUint>>,
}

impl OpComputePassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.pipeline.from];
        inputs.extend(self.bind_groups.iter().map(|(_, pin)| pin.from));
        inputs.extend(self.storage_group_layouts.iter().map(|(_, pin)| pin.from));
        inputs.extend(self.storage_outputs.iter().map(|slot| slot.size.from));
        inputs.push(self.workgroup_count_x.from);
        if let Some(pin) = &self.workgroup_count_y {
            inputs.push(pin.from);
        }
        if let Some(pin) = &self.workgroup_count_z {
            inputs.push(pin.from);
        }
        inputs
    }
}

/// Stateless: the op holds no runtime state beyond the descriptor (the pipeline
/// arrives through a pin each frame), so it *is* the desc. See
/// `91-IrNode Unification.md`.
pub type OpComputePass = OpComputePassDesc;

impl OpComputePassDesc {
    /// Dispatches and returns the written images, one per storage output in
    /// declaration order - the same order `output_pin_specs` uses on the compiler
    /// side, which cannot see this file.
    fn dispatch(&self, ctx: &mut GpuContext) -> Result<Vec<ImageData>> {
        if self.storage_outputs.is_empty() {
            return Err(
                "ComputePass writes nothing - it needs at least one storage texture output".into(),
            );
        }

        let pipeline_data = ctx.resolve_compute_pipeline(self.pipeline.from)?;

        let bind_groups: Vec<(u32, wgpu::BindGroup)> = self
            .bind_groups
            .iter()
            .map(|(group_index, pin)| Ok((*group_index, ctx.resolve_bind_group(pin.from)?)))
            .collect::<Result<_>>()?;

        // Fresh target per output, mipmappable and samplable so downstream passes
        // can use the result like any other image.
        let mut output_images = Vec::with_capacity(self.storage_outputs.len());
        let mut output_views = Vec::with_capacity(self.storage_outputs.len());
        for slot in &self.storage_outputs {
            let size = ctx.resolve_image_size(&slot.size, "storage-output size")?;
            let texture = ctx.texture_pool.acquire(
                &ctx.wgpu.device,
                &TextureSpec {
                    size,
                    format: slot.format,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        // Not for rendering into - `generate_mipmaps` renders the
                        // mip chain below mip 0.
                        | wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    mip_level_count: max_mip_levels(size),
                },
            );
            // Storage bindings address a single mip level.
            output_views.push(texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: 0,
                mip_level_count: Some(1),
                ..Default::default()
            }));
            output_images.push(ImageData::from_gpu(texture, ColorSpace::LinearRgb));
        }

        let storage_bind_groups = self.build_storage_bind_groups(ctx, &output_views)?;

        let workgroup_count_x = ctx.resolve_uint(&self.workgroup_count_x, "workgroup_count_x")?;
        let workgroup_count_y = ctx
            .resolve_optional_uint(&self.workgroup_count_y, "workgroup_count_y")?
            .unwrap_or(1);
        let workgroup_count_z = ctx
            .resolve_optional_uint(&self.workgroup_count_z, "workgroup_count_z")?
            .unwrap_or(1);

        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );
            let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: self.label.as_deref(),
                timestamp_writes: None,
            });
            compute_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in bind_groups.iter().chain(storage_bind_groups.iter()) {
                compute_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            compute_pass.dispatch_workgroups(
                workgroup_count_x,
                workgroup_count_y,
                workgroup_count_z,
            );
        }

        // Mipmaps so downstream passes that sample these images get proper filtering.
        for image in &output_images {
            let texture = image.as_gpu_texture(&mut ctx.texture_context())?;
            ctx.generate_mipmaps(&texture)?;
        }

        Ok(output_images)
    }

    /// One bind group per group index that holds storage textures, built over the
    /// views this op just allocated. Entries are grouped by `group_index` and
    /// bound at their baked binding numbers, exactly as `OpBindGroup` does.
    fn build_storage_bind_groups(
        &self,
        ctx: &mut GpuContext,
        output_views: &[wgpu::TextureView],
    ) -> Result<Vec<(u32, wgpu::BindGroup)>> {
        let mut bind_groups = Vec::with_capacity(self.storage_group_layouts.len());
        for (group_index, layout_pin) in &self.storage_group_layouts {
            let layout = ctx.resolve_bind_group_layout(layout_pin.from)?;
            let entries: Vec<wgpu::BindGroupEntry> = self
                .storage_outputs
                .iter()
                .zip(output_views)
                .filter(|(slot, _)| slot.group_index == *group_index)
                .map(|(slot, view)| wgpu::BindGroupEntry {
                    binding: slot.binding,
                    resource: wgpu::BindingResource::TextureView(view),
                })
                .collect();
            bind_groups.push((
                *group_index,
                ctx.wgpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        layout: &layout,
                        entries: &entries,
                        label: self.label.as_deref(),
                    }),
            ));
        }
        Ok(bind_groups)
    }
}

impl Operation for OpComputePass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ComputePass")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        Ok(self.dispatch(ctx)?.into_iter().map(Data::Image).collect())
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

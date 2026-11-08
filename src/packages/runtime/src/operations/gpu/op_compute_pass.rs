use crate::prelude::*;
use crate::operations::gpu::{BoundResource, create_bind_groups};

/// One `texture_storage_2d` the pass writes through. The pass **allocates** it
/// rather than receiving it on a pin, which is why a compute pass cannot
/// accumulate into an existing image - see `154-Compute Storage Outputs.md`.
/// `format` is baked because the shader declares it; only the size varies.
#[derive(Debug, Clone, Hash)]
pub struct StorageOutputDesc {
    pub group_index: u32,
    pub binding: u32,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// except the storage textures it writes, which it allocates; it builds its
/// bind groups when it runs, on the pipeline's layouts. Codegen guarantees the
/// two together cover each layout exactly.
#[derive(Debug, Clone, Hash)]
pub struct OpComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader reads, each at its `@group(N) @binding(M)`.
    /// Order-independent, like `OpRenderPass::bindings`.
    pub bindings: Vec<BindingDesc>,
    pub storage_outputs: Vec<StorageOutputDesc>,
    pub workgroup_count_x: InputPin<DtyInt>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub workgroup_count_y: Option<InputPin<DtyInt>>,
    pub workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl OpComputePass {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.pipeline.from];
        inputs.extend(self.bindings.iter().map(BindingDesc::input));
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

    /// Dispatches and returns the written images, one per storage output in
    /// declaration order - the same order `output_pin_specs` uses on the compiler
    /// side, which cannot see this file.
    fn dispatch(&self, ctx: &mut GpuContext) -> Result<Vec<ImageData>> {
        if self.storage_outputs.is_empty() {
            return Err(internal_error!(
                "ComputePass writes nothing - it needs at least one storage texture output"
            ));
        }

        let pipeline_data = ctx.resolve(&self.pipeline)?;

        // Fresh target per output, mipmappable and samplable so downstream passes
        // can use the result like any other image.
        let mut output_images = Vec::with_capacity(self.storage_outputs.len());
        let mut bound_resources = Vec::new();
        for slot in &self.storage_outputs {
            let size = ctx.resolve(&slot.size)?.0;
            let texture = ctx.acquire_texture(&TextureSpec {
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
            })?;
            bound_resources.push((
                slot.group_index,
                slot.binding,
                BoundResource::StorageTexture(texture.clone()),
            ));
            output_images.push(ImageData::from_gpu(
                ctx.output_key(output_images.len()),
                texture,
                ColorSpace::LinearRgb,
            ));
        }
        for binding in &self.bindings {
            bound_resources.push((binding.group_index, binding.binding, binding.resolve(ctx)?));
        }
        let bind_groups = create_bind_groups(
            ctx.shared.gpu,
            self.label.as_deref(),
            &pipeline_data.bind_group_layouts,
            &bound_resources,
        )?;

        let workgroup_count_x = ctx.resolve_count(&self.workgroup_count_x, "workgroup_count_x")?;
        let workgroup_count_y = ctx
            .resolve_optional_count(&self.workgroup_count_y, "workgroup_count_y")?
            .unwrap_or(1);
        let workgroup_count_z = ctx
            .resolve_optional_count(&self.workgroup_count_z, "workgroup_count_z")?
            .unwrap_or(1);

        {
            let encoder = ctx.shared.frame.encoder();
            let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: self.label.as_deref(),
                timestamp_writes: None,
            });
            compute_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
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
            ctx.generate_mipmaps(&texture);
        }

        Ok(output_images)
    }
}

impl Execute for OpComputePass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ComputePass")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        Ok(self.dispatch(ctx)?.into_iter().map(Data::Image).collect())
    }
}

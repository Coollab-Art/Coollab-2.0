use crate::gpu::texture_pool::{max_mip_levels, TextureSpec};
use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpRenderPassDesc {
    pub label: Option<String>,
    /// The linked pipeline to render with. Carries the output format. See
    /// `101-MakeShader and MakeRenderPipeline Nodes.md`.
    pub pipeline: InputPin<dtype::RenderPipeline>,
    /// The already-built bind groups, each paired with the `@group(N)` index it
    /// is set at. Order-independent. An empty group (a `None` pipeline-layout
    /// slot) simply has no entry. See `121-Render Pass Bind Group Indices.md`.
    pub bind_groups: Vec<(u32, InputPin<dtype::BindGroup>)>,
    pub render_size: InputPin<dtype::ImageSize>,
    pub vertex_count: u32,
}

impl OpRenderPassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        inputs.push(self.pipeline.from);
        inputs.extend(self.bind_groups.iter().map(|(_, pin)| pin.from));
        inputs.push(self.render_size.from);
        inputs
    }
}

/// Stateless: the op holds no runtime state beyond the descriptor (the pipeline
/// arrives through a pin each frame), so it *is* the desc. See `91-IrNode Unification.md`.
pub type OpRenderPass = OpRenderPassDesc;

impl OpRenderPassDesc {
    fn render(&self, ctx: &mut GpuContext) -> Result<PooledTexture> {
        // The pipeline carries the output format we allocate the target with.
        // Bind groups arrive already built, each tagged with the `@group(N)` it
        // is set at (lowering verified it matches the pipeline's layout there).
        let pipeline_data = ctx.resolve_render_pipeline(self.pipeline.from)?;
        let bind_groups: Vec<(u32, wgpu::BindGroup)> = self
            .bind_groups
            .iter()
            .map(|(group_index, pin)| Ok((*group_index, ctx.resolve_bind_group(pin.from)?)))
            .collect::<Result<_>>()?;

        let value = ctx.resolve_value(self.render_size.from)?;
        let Value::ImageSize(pass_size) = &value else {
            return Err(format!(
                "render-size pin fed by non-ImageSize value {value:?} (compiler bug)"
            )
            .into());
        };
        let pass_size = pass_size.0;
        let texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size: pass_size,
                format: pipeline_data.output_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: max_mip_levels(pass_size),
            },
        );

        // Render pass + mipmap generation
        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: self.label.as_deref(),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &texture.create_view(&wgpu::TextureViewDescriptor {
                        // Render attachment must target exactly one mip level
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    }),
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            // Important to clear, since the texture is coming from a pool and might contain unknown data
                            r: 0.,
                            g: 0.,
                            b: 0.,
                            a: 0.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
                render_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            render_pass.draw(0..self.vertex_count, 0..1);
        }
        // Generate mipmaps so downstream passes that sample this texture get proper filtering
        ctx.generate_mipmaps(&texture)?;

        Ok(texture)
    }
}

impl Operation for OpRenderPass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("RenderPass")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let texture = self.render(ctx)?;
        // TODO(GPU) color space should come from the descriptor, not be hardcoded, once we have per-node color space tracking (see `59-Surface Color Space Handling.md`)
        Ok(Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::Srgb,
            DataOwnership::WontChange,
        )))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

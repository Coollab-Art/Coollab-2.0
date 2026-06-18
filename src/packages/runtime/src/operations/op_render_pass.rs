use crate::gpu::texture_pool::{max_mip_levels, TextureSpec};
use crate::gpu::{bind_group::*, render_pipeline::*};
use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpRenderPassDesc {
    pub label: Option<String>,
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub render_size: InputPin<data_type::ImageSize>,
}

impl OpRenderPassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        for bind_group in &self.bind_groups {
            bind_group.collect_inputs(&mut |from| inputs.push(from));
        }
        inputs.push(self.render_size.from);
        inputs
    }
}

#[derive(Debug)]
pub struct OpRenderPass {
    label: String,
    pipeline: wgpu::RenderPipeline,
    bind_group_layouts: Vec<wgpu::BindGroupLayout>,
    vertex_count: u32,
    bind_groups_desc: Vec<BindGroupDesc>,
    output_target: OutputTargetDesc,
    output_format: wgpu::TextureFormat,
    /// Pin feeding the render size (resolved to an `ImageSize` each frame).
    render_size: InputPin<data_type::ImageSize>,
}

impl OpRenderPass {
    pub fn new(ctx: &WgpuContext, desc: &OpRenderPassDesc) -> Result<Self> {
        let default = "RenderPass";
        // The layout is derived from the bind groups, never authored separately.
        // See `96-Bind Group Layout Derivation.md`.
        let bind_group_layouts_desc: Vec<BindGroupLayoutDesc> =
            desc.bind_groups.iter().map(BindGroupDesc::layout).collect();
        let (pipeline, bind_group_layouts) = make_render_pipeline(
            ctx,
            &desc.output_format,
            &desc.pipeline,
            &bind_group_layouts_desc,
        )?;
        Ok(Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default.to_owned(),
            },
            pipeline,
            bind_group_layouts,
            vertex_count: desc.pipeline.vertex_count,
            bind_groups_desc: desc.bind_groups.clone(),
            output_target: desc.output_target.clone(),
            output_format: desc.output_format,
            render_size: desc.render_size,
        })
    }

    fn render(&self, ctx: &mut GpuContext) -> Result<PooledTexture> {
        // 1. Create all bind groups FIRST.
        // IMPORTANT: This must happen BEFORE acquiring the write texture for PingPongWrite targets.
        // Bind groups for PingPongRead call read_texture() which returns the pre-swap read side
        // (last frame's data). If we acquired the write texture first, the swap would have already
        // happened and read_texture() would return the wrong data.
        let bind_groups: Vec<wgpu::BindGroup> = self
            .bind_groups_desc
            .iter()
            .zip(self.bind_group_layouts.iter())
            .map(|(desc, layout)| make_bind_group(ctx, layout, desc))
            .collect::<Result<_>>()?;

        // 2. THEN acquire the render target (PingPongWrite swaps the ping-pong here)
        let pass_size = match ctx.resolve_value(self.render_size.from)? {
            Value::ImageSize(size) => size.0,
            value @ (Value::Float(_)
            | Value::Int(_)
            | Value::Enum(_)
            | Value::Bool(_)
            | Value::Event(_)
            | Value::Vec2(_)
            | Value::Vec4(_)
            | Value::Color(_)
            | Value::Date(_)
            | Value::Time(_)
            | Value::FrameIndex(_)
            | Value::String(_)
            | Value::Path(_)) => {
                return Err(format!(
                    "render-size pin fed by non-ImageSize value {value:?} (compiler bug)"
                )
                .into())
            }
        };
        let texture = match &self.output_target {
            OutputTargetDesc::TransientTexture => ctx.texture_pool.acquire(
                &ctx.wgpu.device,
                &TextureSpec {
                    size: pass_size,
                    format: self.output_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    mip_level_count: max_mip_levels(pass_size),
                },
            ),
            OutputTargetDesc::PingPongWrite { resource_index } => ctx
                .resource_store
                .ping_pong_mut(resource_index)?
                .acquire_for_write_and_swap_textures(&ctx.wgpu.device, ctx.texture_pool, pass_size),
        };

        // 3. Render pass + mipmap generation
        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&self.label),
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

            render_pass.set_pipeline(&self.pipeline);
            for (index, bind_group) in bind_groups.iter().enumerate() {
                render_pass.set_bind_group(index as u32, bind_group, &[]);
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
        &self.label
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let texture = self.render(ctx)?;
        let ownership = match &self.output_target {
            OutputTargetDesc::TransientTexture => DataOwnership::WontChange,
            OutputTargetDesc::PingPongWrite { .. } => DataOwnership::MightChange,
        };
        // TODO(GPU) color space should come from the descriptor, not be hardcoded, once we have per-node color space tracking (see `59-Surface Color Space Handling.md`)
        Ok(Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::Srgb,
            ownership,
        )))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        let mut inputs = Vec::new();
        for bind_group in &self.bind_groups_desc {
            bind_group.collect_inputs(&mut |from| inputs.push(from));
        }
        inputs.push(self.render_size.from);
        ctx.version_from_inputs(&inputs)
    }
}

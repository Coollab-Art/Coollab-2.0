use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::gpu::texture_pool::{max_mip_levels, TextureSpec};
use crate::gpu::{bind_group::*, render_pipeline::*};
use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Runtime materialization of `RtnRenderPassDesc`. Owns the `wgpu::RenderPipeline`,
/// bind-group layouts, and output target. The vast majority of ISF/layer nodes
/// compile to one of these.
#[derive(Debug)]
pub struct RtnRenderPass {
    label: String,
    pipeline: wgpu::RenderPipeline,
    bind_group_layouts: Vec<wgpu::BindGroupLayout>,
    vertex_count: u32,
    bind_groups_desc: Vec<BindGroupDesc>,
    output_target: OutputTargetDesc,
    output_format: wgpu::TextureFormat,
    output_size_evaluator: RenderSizeEvaluator,
}

impl RtnRenderPass {
    pub fn new(ctx: &WgpuContext, desc: &RtnRenderPassDesc) -> Result<Self> {
        let default = "RenderPass";
        let (pipeline, bind_group_layouts) =
            make_render_pipeline(ctx, &desc.output_format, &desc.pipeline)?;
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
            output_size_evaluator: RenderSizeEvaluator::new(&desc.output_size)?,
        })
    }

    fn render(&self, ctx: &mut ExecutionContext) -> Result<PooledTexture> {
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
        let pass_size = self
            .output_size_evaluator
            .evaluate(ctx.render_size, ctx.variables)?;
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

impl RuntimeNode for RtnRenderPass {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let texture = self.render(ctx)?;
        let ownership = match &self.output_target {
            OutputTargetDesc::TransientTexture => DataOwnership::WontChange,
            OutputTargetDesc::PingPongWrite { .. } => DataOwnership::MightChange,
        };
        // TODO(GPU) color space should come from the descriptor, not be hardcoded, once we have per-node color space tracking (see `59-Surface Color Space Handling.md`)
        Ok(RuntimeData::Image(ImageData::from_gpu(
            texture,
            ColorSpace::Srgb,
            ownership,
        )))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        // Hash the output texture size dependencies
        if self.output_size_evaluator.depends_on_render_size() {
            ctx.render_size.hash(&mut hasher);
        }
        for var in self.output_size_evaluator.variables() {
            ctx.variable_hash(&var.blackboard_id).hash(&mut hasher);
        }
        // Hash all input node versions (uniform buffer nodes, texture nodes)
        for bind_group in &self.bind_groups_desc {
            for entry in &bind_group.entries {
                match entry {
                    BindGroupEntryDesc::UniformBuffer { node_index } => {
                        ctx.node_version(node_index)?.hash(&mut hasher);
                    }
                    BindGroupEntryDesc::Texture2d(desc) => match &desc.source {
                        Texture2dSourceDesc::RuntimeNode { index } => {
                            ctx.node_version(index)?.hash(&mut hasher);
                        }
                        Texture2dSourceDesc::PingPongRead { resource_index } => {
                            ctx.resource_version(resource_index)?.hash(&mut hasher);
                        }
                        Texture2dSourceDesc::FlatColor { .. } => {
                            // Never changes - no contribution to the hash
                        }
                        Texture2dSourceDesc::InputPin { pin_index } => {
                            ctx.pin_version(*pin_index)?.hash(&mut hasher);
                        }
                    },
                }
            }
        }
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}

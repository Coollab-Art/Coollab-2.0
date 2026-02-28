use crate::gpu::texture_pool::TextureSpec;
use crate::gpu::{bind_group::*, fullscreen_pipeline::*};
use crate::prelude::*;
use runtime_desc::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug)]
pub struct RtnFullscreenShader {
    pipeline: wgpu::RenderPipeline,
    bind_groups_desc: Vec<BindGroupDesc>,
    // passes: Vec<RenderTargetId>,
    // internal_render_targets: Vec,
    // output_texture: Option<wgpu::Texture>, // TODO the caching of the RuntimeData should be handled outside of the nodes
}

impl RtnFullscreenShader {
    pub fn new(ctx: &WgpuContext, desc: &RtnFullscreenShaderDesc) -> Self {
        let pipeline = make_fullscreen_pipeline(
            ctx,
            &wgpu::TextureFormat::Rgba8Unorm, // TODO this choice of format is duplicated from the TextureSpec below, should refactor
            &desc.pipeline,
        ); // TODO should the swapchain_format be part of the ctx?

        Self {
            pipeline,
            bind_groups_desc: desc.bind_groups.clone(),
        }
    }

    fn render(&self, ctx: &mut ExecutionContext) -> Result<PooledTexture> {
        let texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size: ctx.render_size,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
            },
        );

        // Create all bind groups first, before accessing the encoder.
        // This avoids borrow conflicts: bind group creation reads from ctx fields,
        // while the render pass borrows the encoder mutably.
        let bind_groups: Vec<wgpu::BindGroup> = self
            .bind_groups_desc
            .iter()
            .map(|desc| make_bind_group(ctx, desc))
            .collect::<Result<_>>()?;

        // Now use the encoder for the render pass
        let encoder = ctx.encoder.as_mut().expect(
            "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
        );
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("IsfScene"), // TODO use the name of the RuntimeNode
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &texture.create_view(&Default::default()),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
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
        });

        render_pass.set_pipeline(&self.pipeline);
        for (index, bind_group) in bind_groups.iter().enumerate() {
            render_pass.set_bind_group(index as u32, bind_group, &[]);
        }
        render_pass.draw(0..3, 0..1);

        Ok(texture)
    }
}

impl RuntimeNode for RtnFullscreenShader {
    #[instrument(skip(ctx))]
    fn execute(&self, ctx: &mut ExecutionContext) -> RuntimeData {
        let texture = self.render(ctx).unwrap();
        RuntimeData::Image(ImageData::from_gpu(texture, DataOwnership::WontChange))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, ctx: &VersionContext) -> NodeVersion {
        let mut hasher = DefaultHasher::new();
        for bind_group in &self.bind_groups_desc {
            match bind_group {
                BindGroupDesc::UniformBuffer(desc) => {
                    for uniform in &desc.uniforms {
                        match &uniform.source {
                            UniformSourceDesc::BlackboardVariable { id } => {
                                ctx.variable_version(id).hash(&mut hasher);
                            }
                            UniformSourceDesc::RuntimeInternalVariable { id } => {
                                ctx.internal_variable_version(id).hash(&mut hasher);
                            }
                            UniformSourceDesc::RuntimeNode { id } => {
                                ctx.node_version(id).hash(&mut hasher);
                            }
                            UniformSourceDesc::RenderSize => {
                                ctx.render_size.hash(&mut hasher);
                            }
                            UniformSourceDesc::PassIndex => {
                                todo!();
                            }
                        }
                    }
                }
                BindGroupDesc::Texture2d(desc) => match &desc.source {
                    Texture2dSourceDesc::RuntimeNode { id } => {
                        ctx.node_version(id).hash(&mut hasher);
                    }
                },
            }
        }
        NodeVersion::DependsOn(hasher.finish())
    }
}

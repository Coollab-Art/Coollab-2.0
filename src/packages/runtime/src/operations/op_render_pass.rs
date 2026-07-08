use crate::gpu::bind_group::*;
use crate::gpu::texture_pool::{TextureSpec, max_mip_levels};
use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpRenderPassDesc {
    pub label: Option<String>,
    /// The linked pipeline to render with. Carries the bind-group layouts (reused
    /// to create the bind groups below) and the output format. See
    /// `101-MakeShader and MakeRenderPipeline Nodes.md`.
    pub pipeline: InputPin<dtype::RenderPipeline>,
    pub bind_groups: Vec<BindGroupDesc>,
    pub render_size: InputPin<dtype::ImageSize>,
    pub depth_texture: Option<InputPin<dtype::Image>>,
    pub vertex_buffers: Vec<InputPin<dtype::VertexBuffer>>,
    pub index_buffer: Option<InputPin<dtype::IndexBuffer>>,
}

impl OpRenderPassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        inputs.push(self.pipeline.from);
        for bind_group in &self.bind_groups {
            bind_group.collect_inputs(&mut |from| inputs.push(from));
        }
        inputs.push(self.render_size.from);
        if let Some(dt) = &self.depth_texture {
            inputs.push(dt.from);
        }
        for vb in &self.vertex_buffers {
            inputs.push(vb.from);
        }
        if let Some(ib) = &self.index_buffer {
            inputs.push(ib.from);
        }
        inputs
    }
}

/// Stateless: the op holds no runtime state beyond the descriptor (the pipeline
/// arrives through a pin each frame), so it *is* the desc. See `91-IrNode Unification.md`.
pub type OpRenderPass = OpRenderPassDesc;

impl OpRenderPassDesc {
    fn render(&self, ctx: &mut GpuContext) -> Result<PooledTexture> {
        // The pipeline carries the bind-group layouts we create bind groups
        // against and the output format we allocate the target with.
        let pipeline_data = ctx.resolve_render_pipeline(self.pipeline.from)?;

        let mut vertex_buffers_data = Vec::with_capacity(self.vertex_buffers.len());
        for vb in &self.vertex_buffers {
            match ctx.resolve_data(vb.from)? {
                Data::VertexBuffer(data) => vertex_buffers_data.push(data),
                other => {
                    return Err(format!("vertex_buffer pin fed by {other:?} (compiler bug)").into());
                }
            }
        }

        let index_buffer_data = match &self.index_buffer {
            Some(ib) => match ctx.resolve_data(ib.from)? {
                Data::IndexBuffer(data) => Some(data),
                other => {
                    return Err(format!("index_buffer pin fed by {other:?} (compiler bug)").into());
                }
            },
            None => None,
        };

        let bind_groups: Vec<wgpu::BindGroup> = self
            .bind_groups
            .iter()
            .zip(pipeline_data.bind_group_layouts.iter())
            .map(|(desc, layout)| make_bind_group(ctx, layout, desc))
            .collect::<Result<_>>()?;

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
                .into());
            }
        };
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

        let depth_texture_view = if let Some(dt) = &self.depth_texture {
            match ctx.resolve_data(dt.from)? {
                Data::Image(image_data) => {
                    let texture = image_data.as_gpu_texture(&mut ctx.texture_context())?;
                    Some(texture.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    }))
                }
                other => return Err(format!("depth_texture pin fed by {other:?} (compiler bug)").into()),
            }
        } else {
            None
        };

        // 3. Render pass + mipmap generation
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
                depth_stencil_attachment: depth_texture_view.as_ref().map(|view| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&pipeline_data.pipeline);
            for (index, bind_group) in bind_groups.iter().enumerate() {
                render_pass.set_bind_group(index as u32, bind_group, &[]);
            }
            for (index, vertex_buffer) in vertex_buffers_data.iter().enumerate() {
                render_pass.set_vertex_buffer(index as u32, vertex_buffer.buffer.slice(..));
            }
            if let Some(index_buffer) = index_buffer_data {
                render_pass
                    .set_index_buffer(index_buffer.buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..index_buffer.index_count, 0, 0..1);
            } else {
                let vertex_count = vertex_buffers_data
                    .first()
                    .map(|vb| vb.vertex_count)
                    .unwrap_or(3); // Default to 3 for screen-filling triangle if no vertex buffer
                render_pass.draw(0..vertex_count, 0..1);
            }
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

use crate::gpu::texture_pool::{TextureSpec, max_mip_levels};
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
    /// Number of vertices drawn when no vertex buffer is plugged (fullscreen
    /// triangle / ISF custom-vertex quad); with vertex buffers the count comes
    /// from the first buffer.
    pub vertex_count: u32,
    pub render_size: InputPin<dtype::ImageSize>,
    pub depth_texture: Option<InputPin<dtype::Image>>,
    pub color_attachments: Vec<InputPin<dtype::Image>>,
    pub vertex_buffers: Vec<InputPin<dtype::VertexBuffer>>,
    pub index_buffer: Option<InputPin<dtype::IndexBuffer>>,
    pub instance_end: Option<InputPin<dtype::Uint>>,
    pub instance_start: Option<InputPin<dtype::Uint>>,
}

impl OpRenderPassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        inputs.push(self.pipeline.from);
        inputs.extend(self.bind_groups.iter().map(|(_, pin)| pin.from));
        inputs.push(self.render_size.from);
        if let Some(dt) = &self.depth_texture {
            inputs.push(dt.from);
        }
        for ca in &self.color_attachments {
            inputs.push(ca.from);
        }
        for vb in &self.vertex_buffers {
            inputs.push(vb.from);
        }
        if let Some(ib) = &self.index_buffer {
            inputs.push(ib.from);
        }
        if let Some(ic) = &self.instance_end {
            inputs.push(ic.from);
        }
        if let Some(is) = &self.instance_start {
            inputs.push(is.from);
        }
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
                format: pipeline_data.color_targets.first().map(|t| t.format).unwrap_or(wgpu::TextureFormat::Rgba8Unorm),
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: max_mip_levels(pass_size),
            },
        );

        let mut extra_color_attachment_textures = Vec::new();
        let mut extra_color_attachment_views = Vec::new();
        for ca in &self.color_attachments {
            match ctx.resolve_data(ca.from)? {
                Data::Image(image_data) => {
                    let texture = image_data.as_gpu_texture(&mut ctx.texture_context())?;
                    let view = texture.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    });
                    extra_color_attachment_views.push(view);
                    extra_color_attachment_textures.push(texture);
                }
                other => {
                    return Err(format!("color_attachment pin fed by {other:?} (compiler bug)").into());
                }
            }
        }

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
                other => {
                    return Err(format!("depth_texture pin fed by {other:?} (compiler bug)").into());
                }
            }
        } else {
            None
        };

        let instance_end = if let Some(ic_pin) = &self.instance_end {
            match ctx.resolve_value(ic_pin.from)? {
                Value::Uint(v) => v.0,
                other => return Err(format!("instance_end pin fed by {other:?} (compiler bug)").into()),
            }
        } else {
            1
        };

        let instance_start = if let Some(is_pin) = &self.instance_start {
            match ctx.resolve_value(is_pin.from)? {
                Value::Uint(v) => v.0,
                other => return Err(format!("instance_start pin fed by {other:?} (compiler bug)").into()),
            }
        } else {
            0
        };

        // Render pass + mipmap generation
        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );
            let main_texture_view = texture.create_view(&wgpu::TextureViewDescriptor {
                // Render attachment must target exactly one mip level
                base_mip_level: 0,
                mip_level_count: Some(1),
                ..Default::default()
            });

            let mut wgpu_color_attachments = vec![Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &main_texture_view,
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
            })];

            for view in &extra_color_attachment_views {
                wgpu_color_attachments.push(Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                }));
            }

            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: self.label.as_deref(),
                color_attachments: &wgpu_color_attachments,
                depth_stencil_attachment: depth_texture_view.as_ref().map(|view| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
                render_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            for (index, vertex_buffer) in vertex_buffers_data.iter().enumerate() {
                render_pass.set_vertex_buffer(index as u32, vertex_buffer.buffer.slice(..));
            }
            if let Some(index_buffer) = index_buffer_data {
                render_pass
                    .set_index_buffer(index_buffer.buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..index_buffer.index_count, 0, instance_start..instance_end);
            } else {
                let vertex_count = vertex_buffers_data
                    .first()
                    .map(|vb| vb.vertex_count)
                    .unwrap_or(self.vertex_count);
                render_pass.draw(0..vertex_count, instance_start..instance_end);
            }
        }
        // Generate mipmaps so downstream passes that sample this texture get proper filtering
        ctx.generate_mipmaps(&texture)?;
        for extra_texture in &extra_color_attachment_textures {
            ctx.generate_mipmaps(extra_texture)?;
        }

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

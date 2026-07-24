use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpRenderPassDesc {
    pub label: Option<String>,
    /// The linked pipeline to render with. Carries the output format. See
    /// `101-MakeShader and MakeRenderPipeline Nodes.md`.
    pub pipeline: InputPin<DtyRenderPipeline>,
    /// The already-built bind groups, each paired with the `@group(N)` index it
    /// is set at. Order-independent. An empty group (a `None` pipeline-layout
    /// slot) simply has no entry. See `121-Render Pass Bind Group Indices.md`.
    pub bind_groups: Vec<(u32, InputPin<DtyBindGroup>)>,
    /// Number of vertices drawn when no vertex buffer is plugged (fullscreen
    /// triangle / ISF custom-vertex quad); with vertex buffers the count comes
    /// from the first buffer.
    pub vertex_count: u32,
    pub render_size: InputPin<DtyImageSize>,
    pub depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    pub color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub index_buffer: Option<InputPin<DtyIndexBuffer>>,
    pub instance_end: Option<InputPin<DtyUint>>,
    pub instance_start: Option<InputPin<DtyUint>>,
}

impl OpRenderPassDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        inputs.push(self.pipeline.from);
        inputs.extend(self.bind_groups.iter().map(|(_, pin)| pin.from));
        inputs.push(self.render_size.from);
        if let Some(dt) = &self.depth_stencil_attachment {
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
    /// Runs the pass and returns the written-to images: one per color attachment
    /// (in pin order), then the depth image if present. Each is a private deep
    /// copy of the image that arrived through the attachment pin - the pass
    /// renders into the copy, never into the producer's image, so shared /
    /// retained / cached producers stay intact (copy-on-consume; see
    /// `126-In-Place Attachment Mutation and Copy Insertion.md`).
    fn render(&self, ctx: &mut GpuContext) -> Result<Vec<ImageData>> {
        if self.color_attachments.is_empty() && self.depth_stencil_attachment.is_none() {
            return Err("RenderPass requires at least one attachment (color or depth)".into());
        }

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
        if !matches!(value, Value::ImageSize(_)) {
            return Err(format!(
                "render-size pin fed by non-ImageSize value {value:?} (compiler bug)"
            )
            .into());
        };
        let mut color_attachment_images = Vec::new();
        let mut color_attachment_views = Vec::new();
        let mut color_attachment_ops = Vec::new();
        for ca in &self.color_attachments {
            match ctx.resolve_data(ca.from)? {
                Data::ColorAttachment(attachment) => {
                    let (image, view) = consume_attachment(&attachment.image, ctx)?;
                    color_attachment_views.push(view);
                    color_attachment_ops.push(attachment.ops);
                    color_attachment_images.push(image);
                }
                other => {
                    return Err(
                        format!("color_attachment pin fed by {other:?} (compiler bug)").into(),
                    );
                }
            }
        }

        let (depth_image, depth_texture_view, depth_ops) =
            if let Some(dt) = &self.depth_stencil_attachment {
                match ctx.resolve_data(dt.from)? {
                    Data::DepthStencilAttachment(attachment) => {
                        let (image, view) = consume_attachment(&attachment.image, ctx)?;
                        (Some(image), Some(view), Some(attachment.depth_ops))
                    }
                    other => {
                        return Err(format!(
                            "depth_stencil_attachment pin fed by {other:?} (compiler bug)"
                        )
                        .into());
                    }
                }
            } else {
                (None, None, None)
            };

        let instance_end = if let Some(ic_pin) = &self.instance_end {
            match ctx.resolve_value(ic_pin.from)? {
                Value::Uint(v) => v.0,
                other => {
                    return Err(format!("instance_end pin fed by {other:?} (compiler bug)").into());
                }
            }
        } else {
            1
        };

        let instance_start = if let Some(is_pin) = &self.instance_start {
            match ctx.resolve_value(is_pin.from)? {
                Value::Uint(v) => v.0,
                other => {
                    return Err(
                        format!("instance_start pin fed by {other:?} (compiler bug)").into(),
                    );
                }
            }
        } else {
            0
        };

        // Render pass + mipmap generation
        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );

            let mut wgpu_color_attachments = Vec::new();
            for (view, ops) in color_attachment_views
                .iter()
                .zip(color_attachment_ops.iter())
            {
                wgpu_color_attachments.push(Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view,
                    resolve_target: None,
                    ops: *ops,
                }));
            }

            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: self.label.as_deref(),
                color_attachments: &wgpu_color_attachments,
                depth_stencil_attachment: depth_texture_view.as_ref().map(|view| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops,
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
                render_pass.draw_indexed(
                    0..index_buffer.index_count,
                    0,
                    instance_start..instance_end,
                );
            } else {
                let vertex_count = vertex_buffers_data
                    .first()
                    .map(|vb| vb.vertex_count)
                    .unwrap_or(self.vertex_count);
                render_pass.draw(0..vertex_count, instance_start..instance_end);
            }
        }

        // Generate mipmaps so downstream passes that sample this texture get proper filtering
        for image in &color_attachment_images {
            let texture = image.as_gpu_texture(&mut ctx.texture_context())?;
            ctx.generate_mipmaps(&texture)?;
        }

        Ok(color_attachment_images
            .into_iter()
            .chain(depth_image)
            .collect())
    }
}

/// Copy-on-consume: deep-copy the incoming attachment image (the pass renders
/// into the private copy, never into the producer's image - see
/// `126-In-Place Attachment Mutation and Copy Insertion.md`) and build the
/// mip-0 target view on the copy.
// TODO(GPU) when the attachment's LoadOp is Clear (always true for depth today),
// the copied content is provably dead - acquire a fresh texture of the same spec
// instead of copying. See [[Change-Group Caching]].
fn consume_attachment(
    image: &ImageData,
    ctx: &mut GpuContext,
) -> Result<(ImageData, wgpu::TextureView)> {
    let (mut texture_ctx, encoder) = ctx.texture_context_and_encoder()?;
    let copy = image.deep_copy(encoder, &mut texture_ctx)?;
    let texture = copy.as_gpu_texture(&mut texture_ctx)?;
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: 0,
        mip_level_count: Some(1),
        ..Default::default()
    });
    Ok((copy, view))
}

impl Operation for OpRenderPass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("RenderPass")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        Ok(self.render(ctx)?.into_iter().map(Data::Image).collect())
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;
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
    pub render_size: InputPin<DtyImageSize>,
    pub depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    pub color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub index_buffer: Option<InputPin<DtyIndexBuffer>>,
    pub vertex_start: Option<InputPin<DtyInt>>,
    /// The (exclusive) upper bound of the drawn range. Absent means "draw
    /// everything the buffers hold", which each buffer can answer for itself:
    /// the index count when indices are bound, else the count the per-vertex
    /// buffers agree on. Connect it to draw a sub-range or to animate one.
    pub vertex_end: Option<InputPin<DtyInt>>,
    pub instance_start: Option<InputPin<DtyInt>>,
    pub instance_end: Option<InputPin<DtyInt>>,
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
        if let Some(ve) = &self.vertex_end {
            inputs.push(ve.from);
        }
        if let Some(vs) = &self.vertex_start {
            inputs.push(vs.from);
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
        // is set at (codegen verified it matches the pipeline's layout there).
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

        // No pin = "everything the buffers hold", and each buffer knows how much
        // that is: an indexed draw counts indices, otherwise the per-vertex
        // buffers must agree. A connected pin always wins, so a sub-range or an
        // animated range stays expressible.
        let vertex_end = match ctx.resolve_optional_count(&self.vertex_end, "vertex_end")? {
            Some(count) => count,
            None => match &index_buffer_data {
                Some(indices) => indices.index_count,
                None => self.agreed_element_count(
                    &vertex_buffers_data,
                    &pipeline_data.vertex_step_modes,
                    wgpu::VertexStepMode::Vertex,
                    "vertex_end",
                )?,
            },
        };
        let vertex_start = ctx
            .resolve_optional_count(&self.vertex_start, "vertex_start")?
            .unwrap_or(0);
        let instance_start = ctx
            .resolve_optional_count(&self.instance_start, "instance_start")?
            .unwrap_or(0);
        // No pin and no per-instance buffer = the identity range: a single,
        // non-instanced draw. With such a buffer, its length is the count.
        let instance_end = match ctx.resolve_optional_count(&self.instance_end, "instance_end")? {
            Some(count) => count,
            None if pipeline_data
                .vertex_step_modes
                .contains(&wgpu::VertexStepMode::Instance) =>
            {
                self.agreed_element_count(
                    &vertex_buffers_data,
                    &pipeline_data.vertex_step_modes,
                    wgpu::VertexStepMode::Instance,
                    "instance_end",
                )?
            }
            None => 1,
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
            // An empty range draws nothing, so skip the binds too - which is also
            // what keeps a per-frame producer that wrote no geometry (text with no
            // visible glyph) from tripping `wgpu::Buffer::slice`'s panic on an
            // empty buffer. The pass itself still ran, so its attachments are
            // cleared either way.
            if vertex_end > vertex_start && instance_end > instance_start {
                for (index, vertex_buffer) in vertex_buffers_data.iter().enumerate() {
                    render_pass.set_vertex_buffer(index as u32, vertex_buffer.buffer.slice(..));
                }
                if let Some(index_buffer) = index_buffer_data {
                    render_pass
                        .set_index_buffer(index_buffer.buffer.slice(..), index_buffer.format);
                    render_pass.draw_indexed(
                        vertex_start..vertex_end,
                        0,
                        instance_start..instance_end,
                    );
                } else {
                    render_pass.draw(vertex_start..vertex_end, instance_start..instance_end);
                }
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

impl OpRenderPassDesc {
    /// How many elements the buffers of one step mode hold, for an absent
    /// `vertex_end` / `instance_end`. They must agree: two buffers advancing at
    /// the same rate but holding different counts cannot both be drawn in full,
    /// and guessing which one the author meant would silently draw the wrong
    /// geometry. Slot N's step mode comes from the pipeline, which is where the
    /// vertex layouts live.
    fn agreed_element_count(
        &self,
        buffers: &[VertexBufferData],
        step_modes: &[wgpu::VertexStepMode],
        wanted: wgpu::VertexStepMode,
        pin_name: &str,
    ) -> Result<u32> {
        let mut agreed: Option<u32> = None;
        for (index, buffer) in buffers.iter().enumerate() {
            if step_modes.get(index) != Some(&wanted) {
                continue;
            }
            match agreed {
                None => agreed = Some(buffer.element_count),
                Some(count) if count == buffer.element_count => {}
                Some(count) => {
                    return Err(format!(
                        "the {wanted:?}-step vertex buffers disagree on how many elements they hold ({count} and {}), so '{pin_name}' cannot be derived - connect it to say how much to draw",
                        buffer.element_count
                    )
                    .into());
                }
            }
        }
        agreed.ok_or_else(|| {
            format!(
                "'{pin_name}' is not connected and there is no {wanted:?}-step vertex buffer to derive it from - connect it to say how much to draw"
            )
            .into()
        })
    }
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

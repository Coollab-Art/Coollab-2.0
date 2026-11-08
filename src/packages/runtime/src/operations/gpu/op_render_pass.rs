use crate::image_data::warn_if_narrowing;
use crate::operations::gpu::create_bind_groups;
use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;

#[derive(Debug, Clone, Hash)]
pub struct OpRenderPass {
    pub label: Option<String>,
    /// The linked pipeline to render with. Carries the output format and the
    /// bind group layouts. See `101-MakeShader and MakeRenderPipeline Nodes.md`.
    pub pipeline: InputPin<DtyRenderPipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// Order-independent. The pass builds its bind groups from them when it
    /// runs, on the pipeline's layouts; codegen verified they cover each
    /// layout exactly. See `121-Render Pass Bind Group Indices.md`.
    pub bindings: Vec<BindingDesc>,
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

impl OpRenderPass {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        inputs.push(self.pipeline.from);
        inputs.extend(self.bindings.iter().map(BindingDesc::source));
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

    /// Runs the pass and returns the written-to images: one per color attachment
    /// (in pin order), then the depth image if present. Each is the image that
    /// arrived through the attachment pin, written in place when the pass
    /// holds it alone, and otherwise a copy of it (or, cleared, a fresh
    /// texture), so an image anything else holds stays intact (see
    /// `225-Ownership and In-Place Writes.md`).
    fn render(&self, ctx: &mut GpuContext) -> Result<Vec<ImageData>> {
        if self.color_attachments.is_empty() && self.depth_stencil_attachment.is_none() {
            return Err(internal_error!(
                "RenderPass requires at least one attachment (color or depth)"
            ));
        }

        let pipeline_data = ctx.resolve(&self.pipeline)?;

        let vertex_buffers_data = self
            .vertex_buffers
            .iter()
            .map(|pin| ctx.resolve(pin))
            .collect::<Result<Vec<_>>>()?;

        let index_buffer_data = self
            .index_buffer
            .as_ref()
            .map(|pin| ctx.resolve(pin))
            .transpose()?;

        let mut color_attachment_images = Vec::new();
        let mut color_attachment_views = Vec::new();
        let mut color_attachment_ops = Vec::new();
        for pin in &self.color_attachments {
            let attachment = ctx.take(pin)?;
            let output_index = color_attachment_images.len();
            let mode = write_mode(&attachment.ops.load);
            let format = pipeline_data
                .color_formats
                .get(output_index)
                .copied()
                .with_internal_context(|| {
                    format!(
                        "the render pass has a color attachment at @location({output_index}), but its pipeline has no color target there"
                    )
                })?;
            let (image, view) =
                writable_attachment(attachment.image, mode, format, output_index, ctx)?;
            color_attachment_views.push(view);
            color_attachment_ops.push(attachment.ops);
            color_attachment_images.push(image);
        }

        let (depth_image, depth_texture_view, depth_ops) =
            if let Some(pin) = &self.depth_stencil_attachment {
                let attachment = ctx.take(pin)?;
                // The depth image comes after the color ones in the outputs.
                let output_index = color_attachment_images.len();
                let mode = write_mode(&attachment.depth_ops.load);
                let format = pipeline_data.depth_format.with_internal_context(|| {
                    "the render pass has a depth attachment, but its pipeline has no depth state"
                        .to_owned()
                })?;
                let (image, view) =
                    writable_attachment(attachment.image, mode, format, output_index, ctx)?;
                (Some(image), Some(view), Some(attachment.depth_ops))
            } else {
                (None, None, None)
            };

        // Take before resolve (`guidelines/runtime.md`), so a texture both
        // bound and written is held twice and its write goes to a copy. Held
        // as pooled allocations until the pass is recorded.
        let bound_resources = self
            .bindings
            .iter()
            .map(|binding| Ok((binding.location, binding.resolve_read(ctx)?)))
            .collect::<Result<Vec<_>>>()?;
        let bind_groups = create_bind_groups(
            ctx.shared.gpu,
            self.label.as_deref(),
            &pipeline_data.bind_group_layouts,
            &bound_resources,
        )?;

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
            let encoder = ctx.shared.frame.encoder();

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

/// The incoming attachment image, made writable in the `format` the pipeline
/// renders (`ImageData::into_writable`), and the mip-0 target view on it: the
/// pass's output at `output_index`.
fn writable_attachment(
    image: ImageData,
    mode: WriteMode,
    format: wgpu::TextureFormat,
    output_index: usize,
    ctx: &mut GpuContext,
) -> Result<(ImageData, wgpu::TextureView)> {
    let key = ctx.output_key(output_index);
    if mode == WriteMode::Update {
        warn_if_narrowing(ctx, &image, format, || {
            format!("rendering into the attachment at output {output_index}")
        });
    }
    let target = image.into_writable(
        key,
        mode,
        TextureRequirement {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
        },
        &mut ctx.texture_context(),
    )?;
    let texture = target.as_gpu_texture(&mut ctx.texture_context())?;
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: 0,
        mip_level_count: Some(1),
        ..Default::default()
    });
    Ok((target, view))
}

/// The `WriteMode` of a pass that loads with `load`.
fn write_mode<ClearValue>(load: &wgpu::LoadOp<ClearValue>) -> WriteMode {
    match load {
        wgpu::LoadOp::Load => WriteMode::Update,
        wgpu::LoadOp::Clear(_) | wgpu::LoadOp::DontCare(_) => WriteMode::Overwrite,
    }
}

impl OpRenderPass {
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
                    return Err(internal_error!(
                        "the {wanted:?}-step vertex buffers disagree on how many elements they hold ({count} and {}), so '{pin_name}' cannot be derived - connect it to say how much to draw",
                        buffer.element_count
                    ));
                }
            }
        }
        agreed.with_context(|| {
            format!(
                "'{pin_name}' is not connected and there is no {wanted:?}-step vertex buffer to derive it from - connect it to say how much to draw"
            )
        })
    }
}

impl Execute for OpRenderPass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("RenderPass")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<Execution> {
        Ok(Execution::Ready(
            self.render(ctx)?.into_iter().map(Data::Image).collect(),
        ))
    }
}

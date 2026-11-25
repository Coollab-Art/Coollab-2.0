use crate::index_buffer_data::IndexBufferData;
use crate::operations::gpu::indirect::Draw;
use crate::operations::gpu::{create_bind_groups, verify_lengths_read, writable_texture};
use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpRenderPass {
    /// The linked pipeline to render with. Carries the output format and the
    /// bind group layouts. See `101-MakeShader and MakeRenderPipeline Nodes.md`.
    pub pipeline: InputPin<DtyRenderPipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// Order-independent. The pass builds its bind groups from them when it
    /// runs, on the pipeline's layouts; codegen verified they cover each
    /// layout exactly. See `121-Render Pass Bind Group Indices.md`.
    #[input_pins]
    pub bindings: Vec<Binding>,
    pub depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    pub color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub index_buffer: Option<InputPin<DtyIndexBuffer>>,
    pub vertex_start: Option<InputPin<DtyInteger>>,
    /// The (exclusive) upper bound of the drawn range. Absent means "draw
    /// everything the buffers hold", which each buffer can answer for itself:
    /// the index count when indices are bound, else the count the per-vertex
    /// buffers agree on. Connect it to draw a sub-range or to animate one.
    /// An end only known on the GPU - a Table's rows counted there - draws
    /// indirectly (`Draw::new`).
    pub vertex_end: Option<InputPin<DtyCount>>,
    pub instance_start: Option<InputPin<DtyInteger>>,
    pub instance_end: Option<InputPin<DtyCount>>,
}

impl OpRenderPass {
    /// Runs the pass and returns the written-to images: one per color attachment
    /// (in pin order), then the depth image if present. Each is the image that
    /// arrived through the attachment pin, written in place when the pass
    /// holds it alone, and otherwise a copy of it (or, cleared, a fresh
    /// texture), so an image anything else holds stays intact (see
    /// `225-Ownership and In-Place Writes.md`).
    fn render(&self, ctx: &mut GpuContext) -> Result<Vec<ImageData>> {
        let label = Some(ctx.op_label()?);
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

        let (color_images, color_targets) = self.take_color_attachments(&pipeline_data, ctx)?;
        let depth = self.take_depth_attachment(color_images.len(), &pipeline_data, ctx)?;

        // Take before resolve (`guidelines/runtime.md`), so a texture both
        // bound and written is held twice and its write goes to a copy. Held
        // as pooled allocations until the pass is recorded.
        let bound_resources = self
            .bindings
            .iter()
            .map(|binding| Ok((binding.location, binding.resolve_read(ctx)?)))
            .collect::<Result<Vec<_>>>()?;

        let draw = self.draw(
            &pipeline_data,
            &vertex_buffers_data,
            index_buffer_data.as_ref(),
            ctx,
        )?;
        // A known empty range, or an empty buffer, draws nothing, so skip the
        // bind groups and the binds too - which is also what keeps a per-frame
        // producer that wrote no geometry (text with no visible glyph) from
        // tripping `wgpu::Buffer::slice`'s panic on an empty buffer, and a
        // length its shader would read wrong from being refused: drawing
        // nothing, it reads none. The pass itself still runs, so its
        // attachments are cleared either way. An indirect draw's range is
        // otherwise the GPU's.
        let binds_an_empty_buffer = vertex_buffers_data
            .iter()
            .map(|vertex_buffer| vertex_buffer.buffer.size())
            .chain(
                index_buffer_data
                    .iter()
                    .map(|indices| indices.buffer.size()),
            )
            .any(|size| size == 0);
        let draw = draw.filter(|_| !binds_an_empty_buffer);
        let bind_groups = if draw.is_some() {
            verify_lengths_read(&bound_resources)?;
            create_bind_groups(
                ctx.shared.gpu,
                label,
                &pipeline_data.bind_group_layouts,
                &bound_resources,
            )?
        } else {
            Vec::new()
        };

        // Record the pass
        {
            let color_attachments: Vec<_> = color_targets
                .iter()
                .map(|(view, ops)| {
                    Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view,
                        resolve_target: None,
                        ops: *ops,
                    })
                })
                .collect();
            let mut render_pass = ctx.shared.frame.begin_render_pass(
                label,
                &color_attachments,
                depth.as_ref().map(
                    |(_, view, depth_ops)| wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(*depth_ops),
                        stencil_ops: None,
                    },
                ),
            );

            if let Some(draw) = draw {
                render_pass.set_pipeline(&pipeline_data.pipeline);
                for (group_index, bind_group) in &bind_groups {
                    render_pass.set_bind_group(*group_index, bind_group, &[]);
                }
                for (index, vertex_buffer) in vertex_buffers_data.iter().enumerate() {
                    render_pass.set_vertex_buffer(index as u32, vertex_buffer.buffer.slice(..));
                }
                if let Some(index_buffer) = &index_buffer_data {
                    render_pass
                        .set_index_buffer(index_buffer.buffer.slice(..), index_buffer.format);
                }
                match (draw, index_buffer_data.is_some()) {
                    (
                        Draw::Direct {
                            vertices,
                            instances,
                        },
                        true,
                    ) => {
                        render_pass.draw_indexed(vertices, 0, instances);
                    }
                    (
                        Draw::Direct {
                            vertices,
                            instances,
                        },
                        false,
                    ) => {
                        render_pass.draw(vertices, instances);
                    }
                    (Draw::Indirect(arguments), true) => {
                        render_pass.draw_indexed_indirect(&arguments, 0);
                    }
                    (Draw::Indirect(arguments), false) => {
                        render_pass.draw_indirect(&arguments, 0);
                    }
                }
            }
        }

        Ok(color_images
            .into_iter()
            .chain(depth.map(|(image, _, _)| image))
            .collect())
    }

    /// The color attachments taken and made writable, and the target each
    /// renders into: the pass's first outputs, in pin order.
    #[expect(
        clippy::type_complexity,
        reason = "the outputs and their targets, returned together and read once"
    )]
    fn take_color_attachments(
        &self,
        pipeline_data: &RenderPipelineData,
        ctx: &mut GpuContext,
    ) -> Result<(
        Vec<ImageData>,
        Vec<(wgpu::TextureView, wgpu::Operations<wgpu::Color>)>,
    )> {
        let mut images = Vec::with_capacity(self.color_attachments.len());
        let mut targets = Vec::with_capacity(self.color_attachments.len());
        for pin in &self.color_attachments {
            let attachment = ctx.take(pin)?;
            let output_index = images.len();
            let format = pipeline_data
                .color_formats
                .get(output_index)
                .copied()
                .with_internal_context(|| {
                    format!(
                        "the render pass has a color attachment at @location({output_index}), but its pipeline has no color target there"
                    )
                })?;
            let mode = write_mode(&attachment.ops.load);
            let (image, view) =
                writable_attachment(attachment.image, mode, format, output_index, ctx)?;
            images.push(image);
            targets.push((view, attachment.ops));
        }
        Ok((images, targets))
    }

    /// The depth attachment taken and made writable, and its target: the
    /// pass's output at `output_index`, after the color ones.
    fn take_depth_attachment(
        &self,
        output_index: usize,
        pipeline_data: &RenderPipelineData,
        ctx: &mut GpuContext,
    ) -> Result<Option<(ImageData, wgpu::TextureView, wgpu::Operations<f32>)>> {
        let Some(pin) = &self.depth_stencil_attachment else {
            return Ok(None);
        };
        let attachment = ctx.take(pin)?;
        let format = pipeline_data.depth_format.with_internal_context(|| {
            "the render pass has a depth attachment, but its pipeline has no depth state".to_owned()
        })?;
        let mode = write_mode(&attachment.depth_ops.load);
        let (image, view) = writable_attachment(attachment.image, mode, format, output_index, ctx)?;
        Ok(Some((image, view, attachment.depth_ops)))
    }

    /// The vertices and the instances to draw. No pin = "everything the
    /// buffers hold", and each buffer knows how much that is: an indexed draw
    /// counts indices, otherwise the per-vertex buffers must agree. A
    /// connected pin always wins, so a sub-range or an animated range stays
    /// expressible.
    fn draw(
        &self,
        pipeline_data: &RenderPipelineData,
        vertex_buffers: &[VertexBufferData],
        index_buffer: Option<&IndexBufferData>,
        ctx: &mut GpuContext,
    ) -> Result<Option<Draw>> {
        let step_modes = &pipeline_data.vertex_step_modes;
        let vertex_end = match &self.vertex_end {
            Some(pin) => ctx.resolve(pin)?,
            None => CountData::Known(match index_buffer {
                Some(indices) => indices.index_count,
                None => agreed_element_count(
                    vertex_buffers,
                    step_modes,
                    wgpu::VertexStepMode::Vertex,
                    "vertex_end",
                )?,
            }),
        };
        let vertex_start = ctx
            .resolve_optional_u32(&self.vertex_start, "vertex_start")?
            .unwrap_or(0);
        let instance_start = ctx
            .resolve_optional_u32(&self.instance_start, "instance_start")?
            .unwrap_or(0);
        // No pin and no per-instance buffer = the identity range: a single,
        // non-instanced draw. With such a buffer, its length is the count.
        let instance_end = match &self.instance_end {
            Some(pin) => ctx.resolve(pin)?,
            None if step_modes.contains(&wgpu::VertexStepMode::Instance) => {
                CountData::Known(agreed_element_count(
                    vertex_buffers,
                    step_modes,
                    wgpu::VertexStepMode::Instance,
                    "instance_end",
                )?)
            }
            None => CountData::Known(1),
        };
        Draw::new(
            (vertex_start, &vertex_end),
            (instance_start, &instance_end),
            index_buffer.is_some(),
            &mut ctx.frame_context(),
        )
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
    let (image, texture) = writable_texture(
        image,
        mode,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        output_index,
        || format!("rendering into the attachment at output {output_index}"),
        ctx,
    )?;
    Ok((image, texture.base_level_view().clone()))
}

/// The `WriteMode` of a pass that loads with `load`.
fn write_mode<ClearValue>(load: &wgpu::LoadOp<ClearValue>) -> WriteMode {
    match load {
        wgpu::LoadOp::Load => WriteMode::Update,
        wgpu::LoadOp::Clear(_) | wgpu::LoadOp::DontCare(_) => WriteMode::Overwrite,
    }
}

/// How many elements the buffers of one step mode hold, for an absent
/// `vertex_end` / `instance_end`. They must agree: two buffers advancing at
/// the same rate but holding different counts cannot both be drawn in full,
/// and guessing which one the author meant would silently draw the wrong
/// geometry. Slot N's step mode comes from the pipeline, which is where the
/// vertex layouts live.
// TODO(Runtime) both errors are our bug while only our code builds render
// passes; revisit them, as user errors with a fix, once a raw render-pass UiNode
// is user-facing.
fn agreed_element_count(
    buffers: &[VertexBufferData],
    step_modes: &[wgpu::VertexStepMode],
    wanted: wgpu::VertexStepMode,
    pin_name: &str,
) -> Result<u32> {
    let mut agreed: Option<u32> = None;
    for (buffer, step_mode) in buffers.iter().zip(step_modes) {
        if *step_mode != wanted {
            continue;
        }
        match agreed {
            None => agreed = Some(buffer.element_count),
            Some(count) if count == buffer.element_count => {}
            Some(count) => {
                return Err(internal_error!(
                    "the {wanted:?}-step vertex buffers disagree on how many elements they hold ({count} and {}), so '{pin_name}' cannot be derived",
                    buffer.element_count
                ));
            }
        }
    }
    agreed.with_internal_context(|| {
        format!("'{pin_name}' is not connected and there is no {wanted:?}-step vertex buffer to derive it from")
    })
}

impl Execute for OpRenderPass {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ExecuteOutcome::Ready(
            self.render(ctx)?.into_iter().map(Data::Image).collect(),
        ))
    }
}

impl OpTraits for OpRenderPass {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

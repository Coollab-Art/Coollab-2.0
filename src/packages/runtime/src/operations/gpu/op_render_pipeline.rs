use crate::Counter;
use crate::operations::gpu::{FixedOrFromPin, create_pipeline_layout, resolve_bind_group_layouts};
use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct VertexBufferLayoutDesc {
    pub array_stride: wgpu::BufferAddress,
    pub step_mode: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

impl VertexBufferLayoutDesc {
    pub fn to_wgpu(&self) -> wgpu::VertexBufferLayout<'_> {
        wgpu::VertexBufferLayout {
            array_stride: self.array_stride,
            step_mode: self.step_mode,
            attributes: &self.attributes,
        }
    }
}

/// A colour target of a render pipeline, `wgpu::ColorTargetState` but for
/// its format, which may be known only at runtime.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct ColorTargetDesc {
    #[input_pins]
    pub format: TargetFormat,
    pub blend: Option<wgpu::BlendState>,
    pub write_mask: wgpu::ColorWrites,
}

/// The format a pipeline renders a colour target in: that of the encoding
/// its pin gives, when known only at runtime (`texture_format_of`).
pub type TargetFormat = FixedOrFromPin<wgpu::TextureFormat>;

/// Links a vertex + fragment shader module into a `wgpu::RenderPipeline`,
/// against the bind-group layouts arriving through pins (position = group
/// index, a wgpu requirement; a `None` slot is an empty `@group(N)` that needs
/// no bind group at draw). Its output carries the layouts, which the render
/// pass builds its bind groups on. A target whose format is known only at
/// runtime is linked again when the encoding its pin gives changes. See
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpRenderPipeline {
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    pub primitive: wgpu::PrimitiveState,
    #[input_pins]
    pub color_targets: Vec<ColorTargetDesc>,
    pub depth_stencil: Option<wgpu::DepthStencilState>,
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
}

impl Execute for OpRenderPipeline {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let formats = (self.color_targets.iter())
            .map(|target| {
                target
                    .format
                    .resolve(ctx, |encoding| texture_format_of(&encoding))
            })
            .collect::<Result<Vec<_>>>()?;
        let pipeline = self.link_pipeline_data(ctx, &formats)?;
        Ok(ExecuteOutcome::Ready(vec![Data::RenderPipeline(Arc::new(
            pipeline,
        ))]))
    }
}

impl OpTraits for OpRenderPipeline {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyRenderPipeline::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl OpRenderPipeline {
    /// The pipeline, its colour targets in `formats`. Errs on a target
    /// blending into a format that can't blend.
    fn link_pipeline_data(
        &self,
        ctx: &mut GpuContext,
        formats: &[wgpu::TextureFormat],
    ) -> Result<RenderPipelineData> {
        let vertex = ctx.resolve(&self.vertex_shader)?;
        let fragment = ctx.resolve(&self.fragment_shader)?;
        let bind_group_layouts = resolve_bind_group_layouts(&self.bind_group_layouts, ctx)?;
        let features = ctx.shared.gpu.device.features();
        for (target, format) in self.color_targets.iter().zip(formats) {
            let blendable = (format.guaranteed_format_features(features).flags)
                .contains(wgpu::TextureFormatFeatureFlags::BLENDABLE);
            if target.blend.is_some() && !blendable {
                return Err(internal_error!(
                    "a render pipeline blends into {format:?}, which cannot blend"
                ));
            }
        }
        ctx.shared.frame.count(Counter::PipelinesLinked);
        let vertex_buffer_layouts: Vec<_> = self
            .vertex_buffer_layouts
            .iter()
            .map(|layout| Some(layout.to_wgpu()))
            .collect();
        let pipeline = self.create_wgpu_pipeline(
            ctx.shared.gpu,
            ctx.op_label()?,
            (&vertex, &fragment),
            &bind_group_layouts,
            formats,
            &vertex_buffer_layouts,
        )?;
        Ok(RenderPipelineData {
            pipeline,
            vertex_step_modes: self
                .vertex_buffer_layouts
                .iter()
                .map(|layout| layout.step_mode)
                .collect(),
            color_formats: formats.to_vec(),
            depth_format: self
                .depth_stencil
                .as_ref()
                .map(|depth_stencil| depth_stencil.format),
            bind_group_layouts,
        })
    }

    /// A `None` entry in `bind_group_layouts` is an empty `@group(N)` slot: it keeps
    /// the array index-aligned (slot N is `@group(N)`, a wgpu requirement) without
    /// demanding a bind group be set at draw - a `Some` slot demands one, even for
    /// an entry-less layout. Captures wgpu's async errors
    /// (see `27-Wgpu Error Handling.md`); see
    /// `121-Render Pass Bind Group Indices.md` for the `None`-hole model.
    fn create_wgpu_pipeline(
        &self,
        gpu: &GpuDevice,
        label: &str,
        (vertex, fragment): (&CompiledShader, &CompiledShader),
        bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
        formats: &[wgpu::TextureFormat],
        vertex_buffer_layouts: &[Option<wgpu::VertexBufferLayout>],
    ) -> Result<wgpu::RenderPipeline> {
        gpu.catch_errors("link render pipeline", || {
            let pipeline_layout = create_pipeline_layout(gpu, Some(label), bind_group_layouts);

            let targets: Vec<Option<wgpu::ColorTargetState>> = (self.color_targets.iter())
                .zip(formats)
                .map(|(target, format)| {
                    Some(wgpu::ColorTargetState {
                        format: *format,
                        blend: target.blend,
                        write_mask: target.write_mask,
                    })
                })
                .collect();

            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    // TODO(GPU) reuse the label for the shader stages, with a per-stage suffix
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &vertex.module,
                        entry_point: Some(&vertex.entry_point),
                        buffers: vertex_buffer_layouts,
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &fragment.module,
                        entry_point: Some(&fragment.entry_point),
                        targets: &targets,
                        compilation_options: Default::default(),
                    }),
                    primitive: self.primitive,
                    depth_stencil: self.depth_stencil.clone(),
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
        })
    }
}

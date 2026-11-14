// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use crate::op_profiler::PassTimestamps;
use utils::{ImageSize, Rect};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, Buffer, BufferBindingType, ColorTargetState, ColorWrites,
    CommandEncoder, Device, FilterMode, FragmentState, FrontFace, LoadOp, MultisampleState,
    PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, ShaderStages, StoreOp,
    TextureFormat, TextureSampleType, TextureView, TextureViewDimension, VertexState, include_wgsl,
};

/// Where a blit writes and how it samples.
#[derive(Debug, Clone, Copy)]
pub struct BlitSettings {
    /// The rect of the destination to write into; fragments outside it keep what
    /// `load` gave them. Use `Rect::from_size(destination_size)` to fill the whole destination.
    pub destination_rect: Rect<f32>,
    /// What the destination holds before the blit: `Clear` also covers what lies
    /// outside `destination_rect`, `Load` keeps it.
    pub load: LoadOp<wgpu::Color>,
    /// How to interpolate between source texels.
    pub filter: FilterMode,
    /// When the source holds sRGB values *and* the destination format is sRGB,
    /// converts to linear first so the hardware's linear->sRGB encoding cancels out
    /// and the original values survive. See `59-Surface Color Space Handling.md`.
    pub source_is_srgb: bool,
}

impl BlitSettings {
    /// Fills a destination of `size` from a source of the same size: Nearest
    /// copies texels exactly.
    pub fn exact_copy(size: ImageSize) -> Self {
        Self {
            destination_rect: Rect::from_size(size),
            load: LoadOp::Load,
            filter: FilterMode::Nearest,
            source_is_srgb: false,
        }
    }

    /// The parameters [`TextureBlitter::blit`] binds, to upload in a
    /// `UNIFORM` buffer.
    pub fn uniform_bytes(&self) -> [u8; size_of::<BlitParams>()] {
        let rect = self.destination_rect;
        let params = BlitParams {
            rect: [rect.x, rect.y, rect.w, rect.h],
            filter_mode: match self.filter {
                FilterMode::Nearest => 0,
                FilterMode::Linear => 1,
            },
            _padding: [0; 3],
        };
        bytemuck::cast(params)
    }
}

/// Matches the `BlitParams` struct in blit.wgsl (uniform layout: vec4<f32> + u32,
/// padded to a 16-byte multiple).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BlitParams {
    rect: [f32; 4],
    filter_mode: u32,
    _padding: [u32; 3],
}

/// Texture Blitting (Copying) Utility
///
/// Use this if you want to just render/copy texture A to texture B where [`CommandEncoder::copy_texture_to_texture`] would not work because:
/// - Textures are in incompatible formats.
/// - Textures are of different sizes.
/// - Your copy destination is the surface texture and does not have the `COPY_DST` usage.
#[derive(Debug)]
pub struct TextureBlitter {
    pipeline: RenderPipeline,
    /// Present only when the destination format is sRGB. Applies sRGB->linear conversion
    /// so the hardware's automatic linear->sRGB encoding preserves the original sRGB values.
    /// See `59-Surface Color Space Handling.md`.
    srgb_to_linear_pipeline: Option<RenderPipeline>,
    bind_group_layout: BindGroupLayout,
}

impl TextureBlitter {
    /// A blitter writing to `format`, which the destination must have, with
    /// the `RENDER_ATTACHMENT` usage.
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("TextureBlitter::bind_group_layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        // The shader uses `textureLoad`, which doesn't
                        // require a filterable texture.
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("TextureBlitter::pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let shader = device.create_shader_module(include_wgsl!("blit.wgsl"));

        let make_pipeline = |entry_point: &str| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("TextureBlitter::pipeline"),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: MultisampleState::default(),
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(entry_point),
                    compilation_options: PipelineCompilationOptions::default(),
                    targets: &[Some(ColorTargetState {
                        format,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let pipeline = make_pipeline("fs_main");
        // Only create the sRGB->linear pipeline when the destination format is sRGB,
        // since it's the only case where the conversion is needed.
        let srgb_to_linear_pipeline = if format.is_srgb() {
            Some(make_pipeline("fs_main_srgb_to_linear"))
        } else {
            None
        };

        TextureBlitter {
            pipeline,
            srgb_to_linear_pipeline,
            bind_group_layout,
        }
    }

    /// Copies the data from the source [`TextureView`] to the destination [`TextureView`]
    ///
    /// # Arguments
    /// - `device` - A [`Device`]
    /// - `encoder` - A [`CommandEncoder`]
    /// - `source` - A [`TextureView`] that gets copied. The format does not matter.
    /// - `destination` - A [`TextureView`] that gets the data copied from the `source`. It has to be the same format as the format specified in [`TextureBlitter::new`]
    /// - `settings` - How it blits; `params` holds their [`BlitSettings::uniform_bytes`].
    /// - `params` - A `UNIFORM` buffer.
    /// - `timestamps` - What the pass writes when the frame is timed.
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles into the frame, not a configuration to bundle"
    )]
    pub fn blit(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        source: &TextureView,
        destination: &TextureView,
        settings: &BlitSettings,
        params: &Buffer,
        timestamps: Option<&PassTimestamps>,
    ) {
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("TextureBlitter::bind_group"),
            layout: &self.bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
            ],
        });

        #[expect(
            clippy::disallowed_methods,
            reason = "its caller hands over the timestamps: a frame's blit `FrameEncoder::pass_timestamps`, the window's present none"
        )]
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("TextureBlitter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: destination,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: settings.load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps.map(PassTimestamps::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pipeline = if settings.source_is_srgb {
            // Falls back to the normal pipeline if destination is not sRGB (no conversion needed)
            self.srgb_to_linear_pipeline
                .as_ref()
                .unwrap_or(&self.pipeline)
        } else {
            &self.pipeline
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

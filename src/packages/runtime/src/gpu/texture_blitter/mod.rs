// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use utils::Rect;
use wgpu::util::DeviceExt;
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, BufferBindingType, ColorTargetState,
    ColorWrites, CommandEncoder, Device, FilterMode, FragmentState, FrontFace, LoadOp,
    MultisampleState, PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState,
    PrimitiveTopology, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    ShaderStages, StoreOp, TextureFormat, TextureSampleType, TextureView, TextureViewDimension,
    VertexState, include_wgsl,
};

/// A builder for the [`TextureBlitter`] utility.
/// If you want the default [`TextureBlitter`] use [`TextureBlitter::new`] instead.
pub struct TextureBlitterBuilder<'a> {
    device: &'a Device,
    format: TextureFormat,
    blend_state: Option<BlendState>,
}

impl<'a> TextureBlitterBuilder<'a> {
    /// Returns a new [`TextureBlitterBuilder`]
    ///
    /// # Arguments
    /// - `device` - A [`Device`]
    /// - `format` - The [`TextureFormat`] of the texture that will be copied to. This has to have the `RENDER_TARGET` usage.
    pub fn new(device: &'a Device, format: TextureFormat) -> Self {
        Self {
            device,
            format,
            blend_state: None,
        }
    }

    /// Returns a new [`TextureBlitter`] with given settings.
    pub fn build(self) -> TextureBlitter {
        let bind_group_layout = self
            .device
            .create_bind_group_layout(&BindGroupLayoutDescriptor {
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

        let pipeline_layout = self
            .device
            .create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("TextureBlitter::pipeline_layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            });

        let shader = self.device.create_shader_module(include_wgsl!("blit.wgsl"));

        let make_pipeline = |entry_point: &str| {
            self.device
                .create_render_pipeline(&RenderPipelineDescriptor {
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
                            format: self.format,
                            blend: self.blend_state,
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
        let srgb_to_linear_pipeline = if self.format.is_srgb() {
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
}

/// Where a blit writes and how it samples.
#[derive(Debug, Clone, Copy)]
pub struct BlitSettings {
    /// The rect of the destination to write into; fragments outside it are left
    /// untouched. Use `Rect::from_size(dst_size)` to fill the whole destination.
    pub dst_rect: Rect<f32>,
    /// How to interpolate between source texels.
    pub filter: FilterMode,
    /// When the source holds sRGB values *and* the destination format is sRGB,
    /// converts to linear first so the hardware's linear->sRGB encoding cancels out
    /// and the original values survive. See `59-Surface Color Space Handling.md`.
    pub src_is_srgb: bool,
}

/// Matches the `BlitParams` struct in blit.wgsl (uniform layout: vec4<f32> + u32,
/// padded to a 16-byte multiple).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlitParams {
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
    /// Returns a [`TextureBlitter`] with default settings.
    ///
    /// # Arguments
    /// - `device` - A [`Device`]
    /// - `format` - The [`TextureFormat`] of the texture that will be copied to. This has to have the `RENDER_TARGET` usage.
    ///
    /// Properties of the blitting (such as the [`BlendState`]) can be customised by using [`TextureBlitterBuilder`] instead.
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        TextureBlitterBuilder::new(device, format).build()
    }

    /// Copies the data from the source [`TextureView`] to the destination [`TextureView`]
    ///
    /// # Arguments
    /// - `device` - A [`Device`]
    /// - `encoder` - A [`CommandEncoder`]
    /// - `src` - A [`TextureView`] that gets copied. The format does not matter.
    /// - `dst` - A [`TextureView`] that gets the data copied from the `src`. It has to be the same format as the format specified in [`TextureBlitter::new`]
    /// - `settings` - Where in the destination to write, and how to sample the source.
    pub fn blit(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        src: &TextureView,
        dst: &TextureView,
        settings: BlitSettings,
    ) {
        let BlitSettings {
            dst_rect,
            filter,
            src_is_srgb,
        } = settings;
        let params = BlitParams {
            rect: [dst_rect.x, dst_rect.y, dst_rect.w, dst_rect.h],
            filter_mode: match filter {
                FilterMode::Nearest => 0,
                FilterMode::Linear => 1,
            },
            _padding: [0; 3],
        };
        // TODO(Runtime) Go through `GpuContext::upload_buffer()` like every other buffer
        // (`guidelines/runtime.md`): `create_buffer_init` panics after device loss.
        let params_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TextureBlitter::params"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("TextureBlitter::bind_group"),
            layout: &self.bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: params_buffer.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("TextureBlitter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pipeline = if src_is_srgb {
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

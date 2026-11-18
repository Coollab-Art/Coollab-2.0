// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{AlphaEncoding, ColorSpace, Encoding};
use utils::{ImageSize, Rect, Result, internal_error};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, Buffer, BufferBindingType, ColorTargetState, ColorWrites,
    Device, FilterMode, FragmentState, FrontFace, LoadOp, MultisampleState,
    PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology,
    RenderPipeline, RenderPipelineDescriptor, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState, include_wgsl,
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
    /// What each texel's colour goes through once sampled.
    pub conversion: ColorConversion,
}

/// What a blit does to a colour once sampled, in this order: unpremultiply,
/// decode sRGB to linear, encode linear to sRGB, premultiply. A destination
/// of an `*Srgb` format encodes in hardware after it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColorConversion {
    pub unpremultiply: bool,
    pub decode_srgb: bool,
    pub encode_srgb: bool,
    pub premultiply: bool,
}

impl ColorConversion {
    /// From a colour encoded as `from` to one encoded as `to`: their spaces
    /// and alphas, their widths left to the formats. Errs for what is not a
    /// colour.
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        let parts = |encoding: &Encoding| match encoding {
            Encoding::SdrColor { space, alpha, .. } | Encoding::Color { space, alpha, .. } => {
                Ok((*space, *alpha))
            }
            encoding => Err(internal_error!("{encoding:?} is no colour to convert")),
        };
        let ((from_space, from_alpha), (to_space, to_alpha)) = (parts(from)?, parts(to)?);
        let premultiplied = |alpha| alpha == AlphaEncoding::Premultiplied;
        let space_changes = from_space != to_space;
        let alpha_changes = from_alpha != to_alpha;
        // Premultiplied colours are multiplied in their own space: one
        // changing space is unpremultiplied first, and premultiplied after.
        Ok(Self {
            unpremultiply: premultiplied(from_alpha) && (alpha_changes || space_changes),
            decode_srgb: space_changes && from_space == ColorSpace::Srgb,
            encode_srgb: space_changes && to_space == ColorSpace::Srgb,
            premultiply: premultiplied(to_alpha) && (alpha_changes || space_changes),
        })
    }

    fn flags(self) -> u32 {
        u32::from(self.unpremultiply)
            | u32::from(self.decode_srgb) << 1
            | u32::from(self.encode_srgb) << 2
            | u32::from(self.premultiply) << 3
    }
}

impl BlitSettings {
    /// Fills a destination of `size` from a source of the same size: Nearest
    /// copies texels exactly.
    pub fn exact_copy(size: ImageSize) -> Self {
        Self {
            destination_rect: Rect::from_size(size),
            load: LoadOp::Load,
            filter: FilterMode::Nearest,
            conversion: ColorConversion::default(),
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
            conversion: self.conversion.flags(),
            _padding: [0; 2],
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
    conversion: u32,
    _padding: [u32; 2],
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

        TextureBlitter {
            pipeline: make_pipeline("fs_main"),
            bind_group_layout,
        }
    }

    /// The attachment a blit into `destination` renders to: its caller begins
    /// the pass on it - on the frame, which times it, or on an encoder of its
    /// own - and hands the pass to [`Self::blit`].
    pub fn color_attachment<'a>(
        destination: &'a TextureView,
        settings: &BlitSettings,
    ) -> wgpu::RenderPassColorAttachment<'a> {
        wgpu::RenderPassColorAttachment {
            view: destination,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: settings.load,
                store: StoreOp::Store,
            },
        }
    }

    /// Records into `pass`, begun on [`Self::color_attachment`], the copy of
    /// `source` - of any format - as the settings `params` holds say: a
    /// `UNIFORM` buffer of their [`BlitSettings::uniform_bytes`].
    pub fn blit(
        &self,
        device: &Device,
        pass: &mut wgpu::RenderPass<'_>,
        source: &TextureView,
        params: &Buffer,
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
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

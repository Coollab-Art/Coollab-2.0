// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{AlphaEncoding, ColorSpace, Encoding, NormalizedWidth};
use utils::{ImageSize, Rect, Result, internal_error};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, Buffer, BufferBindingType, ColorTargetState, ColorWrites,
    Device, FilterMode, FragmentState, FrontFace, LoadOp, MultisampleState,
    PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology,
    RenderPipeline, RenderPipelineDescriptor, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState,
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
    /// What the colours go through.
    pub conversion: ColorConversion,
}

/// What a blit, or a mip level's generation, does to colours: `per_texel`
/// to each texel it reads, then `after_filtering` to the colour it filters
/// from them. See `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ColorConversion {
    pub per_texel: ColorSteps,
    pub after_filtering: ColorSteps,
}

/// Where colours are filtered: averaging what pixels emit, without the
/// colour of transparent ones bleeding in. Its width is the formats'.
const FILTERED_IN: Encoding = Encoding::SdrColor {
    width: NormalizedWidth::F32,
    space: ColorSpace::LinearSrgb,
    alpha: AlphaEncoding::Premultiplied,
};

impl ColorConversion {
    /// From a colour encoded as `from` to one encoded as `to`, each texel
    /// converted on its own: what a copy of the same size needs.
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        Ok(Self {
            per_texel: ColorSteps::between(from, to)?,
            after_filtering: ColorSteps::default(),
        })
    }

    /// From a colour encoded as `from` to one encoded as `to`, filtered in
    /// linear premultiplied light between the two: what a resampling needs.
    /// What is not a colour on either side is filtered as it is stored.
    pub fn filtering_linear_light(from: &Encoding, to: &Encoding) -> Result<Self> {
        if from.color_space().is_none() && to.color_space().is_none() {
            return Ok(Self::default());
        }
        Ok(Self {
            per_texel: ColorSteps::between(from, &FILTERED_IN)?,
            after_filtering: ColorSteps::between(&FILTERED_IN, to)?,
        })
    }

    /// `per_texel`'s flags in the low four bits, `after_filtering`'s in the
    /// next four, as the shaders read them (`color_conversion.wgsl`).
    pub(crate) fn flags(self) -> u32 {
        self.per_texel.flags() | self.after_filtering.flags() << 4
    }
}

/// What is done to a colour, in this order: unpremultiply, decode sRGB to
/// linear, encode linear to sRGB, premultiply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ColorSteps {
    pub unpremultiply: bool,
    pub decode_srgb: bool,
    pub encode_srgb: bool,
    pub premultiply: bool,
}

impl ColorSteps {
    /// From a colour encoded as `from` to one encoded as `to`: their spaces
    /// and alphas, their widths left to the formats. Errs for what is not a
    /// colour.
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        let parts = |encoding: &Encoding| match (encoding.color_space(), encoding.alpha()) {
            (Some(space), Some(alpha)) => Ok((space, alpha)),
            _ => Err(internal_error!("{encoding:?} is not a colour to convert")),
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

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("blit.wgsl"),
                    include_str!("../color_conversion.wgsl")
                )
                .into(),
            ),
        });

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

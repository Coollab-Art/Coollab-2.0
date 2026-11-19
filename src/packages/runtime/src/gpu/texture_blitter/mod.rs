// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{AlphaEncoding, ColorSpace, DirectionStorage, Encoding, FloatWidth, NormalizedWidth};
use utils::{ImageSize, Rect, Result, internal_error, unsupported_error};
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
    /// What the texels go through.
    pub conversion: TexelConversion,
}

/// What a blit, or a mip level's generation, does to texels: `per_texel`
/// to each texel it reads, then `after_filtering` to the value it filters
/// from them. A texel is a colour, a direction or plain numbers, each
/// filtered as its type wants. See `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelConversion {
    pub per_texel: TexelSteps,
    pub after_filtering: TexelSteps,
}

impl TexelConversion {
    /// From texels encoded as `from` to texels encoded as `to`, each
    /// converted on its own: what a copy of the same size needs.
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        Ok(Self {
            per_texel: TexelSteps::between(from, to)?,
            after_filtering: TexelSteps::default(),
        })
    }

    /// From texels encoded as `from` to texels encoded as `to`, filtered in
    /// between as their type wants (`filtered_in`): what a resampling and a
    /// mip level need.
    pub fn filtering(from: &Encoding, to: &Encoding) -> Result<Self> {
        let filtered_in = filtered_in(to);
        Ok(Self {
            per_texel: TexelSteps::between(from, &filtered_in)?,
            after_filtering: TexelSteps::between(&filtered_in, to)?,
        })
    }

    /// `per_texel`'s flags in the low eight bits, `after_filtering`'s in the
    /// next eight, as the shaders read them (`texel_conversion.wgsl`).
    pub(crate) fn flags(self) -> u32 {
        self.per_texel.flags() | self.after_filtering.flags() << 8
    }
}

/// Where texels to be encoded as `to` are filtered, which follows their type:
/// a colour in linear premultiplied light, averaging what its pixels emit
/// without the colour of transparent ones bleeding in - one without alpha
/// plainly, its alpha never hiding its colour; a direction unmapped,
/// to be renormalised once averaged (`TexelSteps::between`); plain numbers as
/// they are. Its width is the formats'.
fn filtered_in(to: &Encoding) -> Encoding {
    match to {
        Encoding::SdrColor { .. } | Encoding::Color { .. } => Encoding::SdrColor {
            width: NormalizedWidth::F32,
            space: ColorSpace::LinearSrgb,
            alpha: if to.has_alpha() {
                AlphaEncoding::Premultiplied
            } else {
                AlphaEncoding::Opaque
            },
        },
        Encoding::Direction3D { space, .. } => Encoding::Direction3D {
            storage: DirectionStorage::Float(FloatWidth::F32),
            space: *space,
        },
        other => *other,
    }
}

/// What is done to a texel, in this order: unpremultiply, set its alpha to
/// 1, decode sRGB to linear, unmap a direction out of [0, 1], normalise it,
/// encode linear to sRGB, map a direction into [0, 1], premultiply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelSteps {
    pub unpremultiply: bool,
    /// Into or out of a colour without alpha (`AlphaEncoding::Opaque`): its
    /// alpha channel holds 1.
    pub make_opaque: bool,
    pub decode_srgb: bool,
    pub unmap_direction: bool,
    pub normalize: bool,
    pub encode_srgb: bool,
    pub map_direction: bool,
    pub premultiply: bool,
}

impl TexelSteps {
    /// From a texel encoded as `from` to one encoded as `to`, their widths
    /// left to the formats: a colour's space and alpha, a direction's
    /// mapping - renormalised on the way, since a quantised or an averaged
    /// one is no longer of unit length. Errs between two kinds, and where
    /// another part differs (a direction's space).
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        match (from, to) {
            (
                Encoding::SdrColor { .. } | Encoding::Color { .. },
                Encoding::SdrColor { .. } | Encoding::Color { .. },
            ) => Self::between_colors(from, to),
            (
                Encoding::Direction3D {
                    storage: from_storage,
                    space: from_space,
                },
                Encoding::Direction3D {
                    storage: to_storage,
                    space: to_space,
                },
            ) => {
                if from_space != to_space {
                    return Err(unsupported_error!(
                        "converting directions from {from_space:?} space to {to_space:?} space"
                    ));
                }
                let is_mapped =
                    |storage: &DirectionStorage| matches!(storage, DirectionStorage::Mapped(_));
                Ok(Self {
                    unmap_direction: is_mapped(from_storage),
                    normalize: true,
                    map_direction: is_mapped(to_storage),
                    ..Self::default()
                })
            }
            _ if from.differs_only_in_width(to) => Ok(Self::default()),
            _ if from.kind() == to.kind() => Err(unsupported_error!(
                "converting an image from {from:?} to {to:?}"
            )),
            _ => Err(internal_error!(
                "an image of {:?} read as {:?}: no conversion turns one kind into another",
                from.kind(),
                to.kind()
            )),
        }
    }

    fn between_colors(from: &Encoding, to: &Encoding) -> Result<Self> {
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
        // Dropping an alpha keeps the straight colour.
        Ok(Self {
            unpremultiply: premultiplied(from_alpha) && (alpha_changes || space_changes),
            make_opaque: alpha_changes && !(from_alpha.has_alpha() && to_alpha.has_alpha()),
            decode_srgb: space_changes && from_space == ColorSpace::Srgb,
            encode_srgb: space_changes && to_space == ColorSpace::Srgb,
            premultiply: premultiplied(to_alpha) && (alpha_changes || space_changes),
            ..Self::default()
        })
    }

    fn flags(self) -> u32 {
        u32::from(self.unpremultiply)
            | u32::from(self.decode_srgb) << 1
            | u32::from(self.unmap_direction) << 2
            | u32::from(self.normalize) << 3
            | u32::from(self.encode_srgb) << 4
            | u32::from(self.map_direction) << 5
            | u32::from(self.premultiply) << 6
            | u32::from(self.make_opaque) << 7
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
            conversion: TexelConversion::default(),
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
                    include_str!("../texel_conversion.wgsl")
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

#[cfg(test)]
mod tests {
    use super::*;
    use slots::CoordinateSpace;

    fn directions(storage: DirectionStorage, space: CoordinateSpace) -> Encoding {
        Encoding::Direction3D { storage, space }
    }

    /// A direction is unmapped out of its 8 bits before it is filtered, and
    /// renormalised then mapped back after.
    #[test]
    fn a_mapped_direction_is_filtered_unmapped() {
        let mapped = directions(
            DirectionStorage::Mapped(NormalizedWidth::U8),
            CoordinateSpace::Tangent,
        );
        let conversion = TexelConversion::filtering(&mapped, &mapped).unwrap();
        assert!(conversion.per_texel.unmap_direction);
        assert!(conversion.after_filtering.normalize);
        assert!(conversion.after_filtering.map_direction);
    }

    fn srgb_u8(alpha: AlphaEncoding) -> Encoding {
        Encoding::SdrColor {
            width: NormalizedWidth::U8,
            space: ColorSpace::Srgb,
            alpha,
        }
    }

    /// Dropping a straight alpha keeps the colour as it is, even where alpha
    /// is 0; a premultiplied one is unpremultiplied first.
    #[test]
    fn dropping_alpha_keeps_the_straight_colour() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let from_straight = TexelSteps::between(&Encoding::SRGB_U8_STRAIGHT, &opaque).unwrap();
        assert_eq!(
            from_straight,
            TexelSteps {
                make_opaque: true,
                ..TexelSteps::default()
            }
        );
        let from_premultiplied =
            TexelSteps::between(&Encoding::SRGB_U8_PREMULTIPLIED, &opaque).unwrap();
        assert!(from_premultiplied.unpremultiply && from_premultiplied.make_opaque);
        let into_straight = TexelSteps::between(&opaque, &Encoding::SRGB_U8_STRAIGHT).unwrap();
        assert!(into_straight.make_opaque);
    }

    /// A colour without alpha is averaged as it is: premultiplying it by an
    /// alpha it does not have would blacken it.
    #[test]
    fn a_colour_without_alpha_is_filtered_unpremultiplied() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let conversion = TexelConversion::filtering(&opaque, &opaque).unwrap();
        assert!(!conversion.per_texel.premultiply);
        assert!(!conversion.after_filtering.unpremultiply);
        assert!(conversion.per_texel.decode_srgb && conversion.after_filtering.encode_srgb);
    }

    /// No conversion turns a direction into a colour, nor one space into
    /// another: that takes more than the texel (a tangent frame).
    #[test]
    fn what_no_texel_step_can_do_is_refused() {
        let tangent = directions(
            DirectionStorage::Float(FloatWidth::F16),
            CoordinateSpace::Tangent,
        );
        let world = directions(
            DirectionStorage::Float(FloatWidth::F16),
            CoordinateSpace::World,
        );
        assert!(TexelSteps::between(&tangent, &world).is_err());
        assert!(TexelSteps::between(&tangent, &Encoding::SRGB_U8_STRAIGHT).is_err());
        assert_eq!(
            TexelSteps::between(
                &Encoding::Normalized(NormalizedWidth::U8),
                &Encoding::Normalized(NormalizedWidth::F16)
            )
            .unwrap(),
            TexelSteps::default()
        );
    }
}

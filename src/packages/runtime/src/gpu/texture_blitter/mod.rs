// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{
    AlphaEncoding, AlphaRemoval, ColorSpace, DirectionStorage, Encoding, FloatWidth,
    NormalizedWidth,
};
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
    /// converted on its own, an alpha removed as `alpha_removal` says: what
    /// a copy of the same size needs.
    pub fn between(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        Ok(Self {
            per_texel: TexelSteps::between(from, to, alpha_removal)?,
            after_filtering: TexelSteps::default(),
        })
    }

    /// From texels encoded as `from` to texels encoded as `to`, filtered in
    /// between as their type wants (`filtered_in`), an alpha removed as
    /// `alpha_removal` says: what a resampling and a mip level need.
    pub fn filtering(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        let filtered_in = filtered_in(from, to, alpha_removal);
        Ok(Self {
            per_texel: TexelSteps::between(from, &filtered_in, alpha_removal)?,
            after_filtering: TexelSteps::between(&filtered_in, to, alpha_removal)?,
        })
    }

    /// `per_texel`'s flags in the low sixteen bits, `after_filtering`'s in
    /// the next sixteen, as the shaders read them (`texel_conversion.wgsl`).
    pub(crate) fn flags(self) -> u32 {
        self.per_texel.flags() | self.after_filtering.flags() << 16
    }
}

/// Where texels encoded as `from`, to be encoded as `to`, are filtered,
/// which follows their type: a colour in linear premultiplied light,
/// averaging what its pixels emit without the colour of transparent ones
/// bleeding in - one without alpha, or whose alpha is dropped, plainly, its
/// alpha never hiding its colour; a direction unmapped, to be renormalised
/// once averaged (`TexelSteps::between`); plain numbers as they are. Its
/// width is the formats'.
fn filtered_in(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Encoding {
    let keeps_alpha =
        to.has_alpha() || (from.has_alpha() && alpha_removal == AlphaRemoval::CompositeOverBlack);
    match to {
        Encoding::SdrColor { .. } | Encoding::Color { .. } => Encoding::SdrColor {
            width: NormalizedWidth::F32,
            space: ColorSpace::LinearSrgb,
            alpha: if keeps_alpha {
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
/// encode linear to sRGB, map a direction into [0, 1], premultiply,
/// composite over black.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelSteps {
    pub unpremultiply: bool,
    /// Into a colour with alpha from one without (`AlphaEncoding::Opaque`),
    /// whose alpha channel holds 1; out of one whose alpha is dropped
    /// (`AlphaRemoval::Drop`), or that is premultiplied already.
    pub make_opaque: bool,
    pub decode_srgb: bool,
    pub unmap_direction: bool,
    pub normalize: bool,
    pub encode_srgb: bool,
    pub map_direction: bool,
    pub premultiply: bool,
    /// Out of a colour with alpha into one without, as it shows over black
    /// (`AlphaRemoval::CompositeOverBlack`): multiplied by its alpha in the
    /// space it is converted to, its alpha then 1.
    pub composite_over_black: bool,
}

impl TexelSteps {
    /// From a texel encoded as `from` to one encoded as `to`, their widths
    /// left to the formats: a colour's space and alpha, a direction's
    /// mapping - renormalised on the way, since a quantised or an averaged
    /// one is no longer of unit length. A colour losing its alpha loses it as
    /// `alpha_removal` says. Errs between two kinds, and where another part
    /// differs (a direction's space).
    pub fn between(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        match (from, to) {
            (
                Encoding::SdrColor { .. } | Encoding::Color { .. },
                Encoding::SdrColor { .. } | Encoding::Color { .. },
            ) => Self::between_colors(from, to, alpha_removal),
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

    fn between_colors(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        let parts = |encoding: &Encoding| match (encoding.color_space(), encoding.alpha()) {
            (Some(space), Some(alpha)) => Ok((space, alpha)),
            _ => Err(internal_error!("{encoding:?} is not a colour to convert")),
        };
        let ((from_space, from_alpha), (to_space, to_alpha)) = (parts(from)?, parts(to)?);
        let premultiplied = |alpha| alpha == AlphaEncoding::Premultiplied;
        let space_changes = from_space != to_space;
        let alpha_changes = from_alpha != to_alpha;
        let composites = from_alpha.has_alpha()
            && !to_alpha.has_alpha()
            && alpha_removal == AlphaRemoval::CompositeOverBlack;
        // A premultiplied colour staying in its space already is what it
        // shows over black.
        let is_composited_already = composites && premultiplied(from_alpha) && !space_changes;
        // Premultiplied colours are multiplied in their own space: one
        // changing space is unpremultiplied first, and premultiplied after;
        // one composited over black too, as a premultiplied colour of the
        // space it is converted to. Dropping an alpha keeps the straight
        // colour.
        Ok(Self {
            unpremultiply: premultiplied(from_alpha)
                && (alpha_changes || space_changes)
                && !is_composited_already,
            make_opaque: alpha_changes
                && !(from_alpha.has_alpha() && to_alpha.has_alpha())
                && (!composites || is_composited_already),
            decode_srgb: space_changes && from_space == ColorSpace::Srgb,
            encode_srgb: space_changes && to_space == ColorSpace::Srgb,
            premultiply: premultiplied(to_alpha) && (alpha_changes || space_changes),
            composite_over_black: composites && !is_composited_already,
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
            | u32::from(self.composite_over_black) << 8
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
        let conversion =
            TexelConversion::filtering(&mapped, &mapped, AlphaRemoval::default()).unwrap();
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

    fn linear_f16(alpha: AlphaEncoding) -> Encoding {
        Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha,
        }
    }

    /// By default a colour loses its alpha as it shows over black, multiplied
    /// in the space it is converted to: a premultiplied one staying in its
    /// space already is, and only its alpha becomes 1.
    #[test]
    fn removing_alpha_composites_over_black_by_default() {
        let composited = |from: &Encoding, to: &Encoding| {
            TexelSteps::between(from, to, AlphaRemoval::default()).unwrap()
        };
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        assert_eq!(
            composited(&Encoding::SRGB_U8_STRAIGHT, &opaque),
            TexelSteps {
                composite_over_black: true,
                ..TexelSteps::default()
            }
        );
        assert_eq!(
            composited(&Encoding::SRGB_U8_PREMULTIPLIED, &opaque),
            TexelSteps {
                make_opaque: true,
                ..TexelSteps::default()
            }
        );
        let into_linear = composited(
            &Encoding::SRGB_U8_PREMULTIPLIED,
            &linear_f16(AlphaEncoding::Opaque),
        );
        assert!(into_linear.unpremultiply && into_linear.decode_srgb);
        assert!(into_linear.composite_over_black && !into_linear.make_opaque);
    }

    /// Dropping a straight alpha keeps the colour as it is, even where alpha
    /// is 0; a premultiplied one is unpremultiplied first.
    #[test]
    fn dropping_alpha_keeps_the_straight_colour() {
        let dropped = |from: &Encoding, to: &Encoding| {
            TexelSteps::between(from, to, AlphaRemoval::Drop).unwrap()
        };
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        assert_eq!(
            dropped(&Encoding::SRGB_U8_STRAIGHT, &opaque),
            TexelSteps {
                make_opaque: true,
                ..TexelSteps::default()
            }
        );
        let from_premultiplied = dropped(&Encoding::SRGB_U8_PREMULTIPLIED, &opaque);
        assert!(from_premultiplied.unpremultiply && from_premultiplied.make_opaque);
        assert!(!from_premultiplied.composite_over_black);
    }

    /// A colour gaining an alpha holds 1 there, whatever its texture's alpha
    /// channel held.
    #[test]
    fn a_colour_without_alpha_gains_an_alpha_of_one() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        for alpha_removal in [AlphaRemoval::CompositeOverBlack, AlphaRemoval::Drop] {
            let into_straight =
                TexelSteps::between(&opaque, &Encoding::SRGB_U8_STRAIGHT, alpha_removal).unwrap();
            assert!(into_straight.make_opaque && !into_straight.composite_over_black);
        }
    }

    /// A colour without alpha is averaged as it is: premultiplying it by an
    /// alpha it does not have would blacken it.
    #[test]
    fn a_colour_without_alpha_is_filtered_unpremultiplied() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let conversion =
            TexelConversion::filtering(&opaque, &opaque, AlphaRemoval::default()).unwrap();
        assert!(!conversion.per_texel.premultiply);
        assert!(!conversion.after_filtering.unpremultiply);
        assert!(conversion.per_texel.decode_srgb && conversion.after_filtering.encode_srgb);
    }

    /// A colour composited over black while resampled is filtered
    /// premultiplied and composited once filtered, in the space it is
    /// converted to, as a copy of the same size composites it; one whose
    /// alpha is dropped is filtered without it.
    #[test]
    fn a_colour_losing_its_alpha_is_filtered_as_its_removal_wants() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let composited = TexelConversion::filtering(
            &Encoding::SRGB_U8_STRAIGHT,
            &opaque,
            AlphaRemoval::CompositeOverBlack,
        )
        .unwrap();
        assert!(composited.per_texel.premultiply);
        assert!(composited.after_filtering.composite_over_black);
        let dropped =
            TexelConversion::filtering(&Encoding::SRGB_U8_STRAIGHT, &opaque, AlphaRemoval::Drop)
                .unwrap();
        assert!(dropped.per_texel.make_opaque && !dropped.per_texel.premultiply);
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
        let between =
            |from: &Encoding, to: &Encoding| TexelSteps::between(from, to, AlphaRemoval::default());
        assert!(between(&tangent, &world).is_err());
        assert!(between(&tangent, &Encoding::SRGB_U8_STRAIGHT).is_err());
        assert_eq!(
            between(
                &Encoding::Normalized(NormalizedWidth::U8),
                &Encoding::Normalized(NormalizedWidth::F16)
            )
            .unwrap(),
            TexelSteps::default()
        );
    }
}

// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{
    Affine, AlphaEncoding, AlphaRemoval, Backdrop, BoundFit, BoundReading, ColorRange, ColorSpace,
    ColorStorage, ColorToNumber, DirectionStorage, Encoding, FloatWidth, KindStep,
    NormalizedToNumber, REFERENCE_WHITE_IN_NITS, RadianceToColor, RadianceUnit, Rounding, TypeKind,
    WireReading,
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
/// from them, which it also reads as `reading` says, in linear straight
/// light. A texel is a colour, a direction or plain numbers, each filtered
/// as its type wants. See `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelConversion {
    pub per_texel: TexelSteps,
    pub after_filtering: TexelSteps,
    /// What a colour is composited over (`TexelSteps::composite`).
    pub backdrop: Backdrop,
    pub reading: TexelReading,
}

impl TexelConversion {
    /// From texels encoded as `from` to texels encoded as `to`, each
    /// converted on its own, an alpha removed as `alpha_removal` says: what
    /// a copy of the same size needs.
    pub fn between(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        // Composited in linear premultiplied light, where a colour is
        // filtered: one set of steps can't both reach it and leave it.
        if is_composited_into(from, to, alpha_removal) {
            return Self::through_filtering(from, to, alpha_removal);
        }
        Ok(Self {
            per_texel: TexelSteps::between(from, to, alpha_removal)?,
            ..Self::default()
        })
    }

    /// From texels encoded as `from` to texels encoded as `to`, filtered in
    /// between as their type wants (`filtered_in`), an alpha removed as
    /// `alpha_removal` says: what a resampling and a mip level need.
    pub fn through_filtering(
        from: &Encoding,
        to: &Encoding,
        alpha_removal: AlphaRemoval,
    ) -> Result<Self> {
        let filtered_in = filtered_in(from, to, alpha_removal);
        Ok(Self {
            per_texel: TexelSteps::between(from, &filtered_in, alpha_removal)?,
            after_filtering: TexelSteps::between(&filtered_in, to, alpha_removal)?,
            backdrop: match alpha_removal {
                AlphaRemoval::CompositeOver(backdrop) => backdrop,
                AlphaRemoval::Drop => Backdrop::BLACK,
            },
            reading: TexelReading::default(),
        })
    }

    /// [`Self::through_filtering`], each filtered texel then read as
    /// `reading` says (a tonemap, a remap), in linear straight light: a
    /// premultiplied one is unpremultiplied around it.
    pub fn with_reading(
        from: &Encoding,
        to: &Encoding,
        alpha_removal: AlphaRemoval,
        reading: TexelReading,
    ) -> Result<Self> {
        // A number read as a grey is a level of linear light, which the
        // reading copies from its first channel into the others.
        let grey_source = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Opaque,
        };
        let from = match reading.kind {
            Some(PixelKindStep::Grey) => &grey_source,
            Some(
                PixelKindStep::Luminance
                | PixelKindStep::Average
                | PixelKindStep::Tonemap
                | PixelKindStep::Remap(_)
                | PixelKindStep::Round(_),
            )
            | None => from,
        };
        let mut conversion = Self::through_filtering(from, to, alpha_removal)?;
        let filtered = filtered_in(from, to, alpha_removal);
        if filtered.alpha() == Some(AlphaEncoding::Premultiplied)
            && !is_composited_into(from, to, alpha_removal)
        {
            conversion.after_filtering.unpremultiply = true;
            conversion.after_filtering.premultiply |=
                to.alpha() == Some(AlphaEncoding::Premultiplied);
        }
        conversion.reading = reading;
        Ok(conversion)
    }

    /// `per_texel`'s flags in the low sixteen bits, `after_filtering`'s in
    /// the next sixteen, as the shaders read them (`texel_conversion.wgsl`).
    pub(crate) fn flags(self) -> u32 {
        self.per_texel.flags() | self.after_filtering.flags() << 16
    }

    /// What `texel_conversion.wgsl`'s `TexelParams` holds.
    fn params(self) -> TexelParams {
        let [red, green, blue] = self.backdrop.in_linear_light();
        TexelParams {
            backdrop: [red, green, blue, 1.],
            kind: self.reading.kind_params(),
            fit: self.reading.fit_params(),
            reading: self.reading.flags(),
            _padding: [0; 3],
        }
    }
}

/// How a filtered texel is read, in linear straight light, before it is
/// encoded: a wire's bound reading (`slots::BoundReading`), per pixel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelReading {
    pub kind: Option<PixelKindStep>,
    pub fit: Option<BoundFit>,
}

/// What a kind step does to a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelKindStep {
    /// A number read as a grey: its first channel in all three.
    Grey,
    Luminance,
    Average,
    Tonemap,
    Remap(Affine),
    Round(Rounding),
}

/// The name the shaders know each flag of a [`TexelReading`] by, the flag
/// being the bit at its index: a kind step's, then a fit's.
const READING_FLAGS: [&str; 11] = [
    "READ_GREY",
    "READ_LUMINANCE",
    "READ_AVERAGE",
    "READ_TONEMAP",
    "READ_KIND_AFFINE",
    "READ_ROUND",
    "READ_FLOOR",
    "READ_CEIL",
    "FIT_CLAMP",
    "FIT_WRAP",
    "FIT_AFFINE",
];

impl TexelReading {
    /// What an image encoded as `from` is read as, per pixel, into `to`.
    /// Errs on a kind step no image is converted by.
    pub fn new(reading: &BoundReading, from: &Encoding, to: &Encoding) -> Result<Self> {
        Ok(Self {
            kind: match &reading.kind {
                Some(step) => pixel_kind_step(step, from, to)?,
                None => None,
            },
            fit: reading.fit,
        })
    }

    fn flags(self) -> u32 {
        let kind = self.kind.map(|step| match step {
            PixelKindStep::Grey => "READ_GREY",
            PixelKindStep::Luminance => "READ_LUMINANCE",
            PixelKindStep::Average => "READ_AVERAGE",
            PixelKindStep::Tonemap => "READ_TONEMAP",
            PixelKindStep::Remap(_) => "READ_KIND_AFFINE",
            PixelKindStep::Round(Rounding::Round) => "READ_ROUND",
            PixelKindStep::Round(Rounding::Floor) => "READ_FLOOR",
            PixelKindStep::Round(Rounding::Ceil) => "READ_CEIL",
        });
        let fit = self.fit.map(|fit| match fit {
            BoundFit::Clamp { .. } => "FIT_CLAMP",
            BoundFit::Wrap { .. } => "FIT_WRAP",
            BoundFit::Remap(_) => "FIT_AFFINE",
        });
        [kind, fit]
            .into_iter()
            .flatten()
            .filter_map(|name| READING_FLAGS.iter().position(|flag| *flag == name))
            .fold(0, |flags, bit| flags | 1 << bit)
    }

    /// `READ_KIND_AFFINE`'s scale and offset.
    fn kind_params(self) -> [f32; 4] {
        match self.kind {
            Some(PixelKindStep::Remap(affine)) => affine_params(affine),
            Some(
                PixelKindStep::Grey
                | PixelKindStep::Luminance
                | PixelKindStep::Average
                | PixelKindStep::Tonemap
                | PixelKindStep::Round(_),
            )
            | None => [0.; 4],
        }
    }

    /// `FIT_CLAMP`'s bounds, `FIT_WRAP`'s start and period, or
    /// `FIT_AFFINE`'s scale and offset.
    fn fit_params(self) -> [f32; 4] {
        match self.fit {
            Some(BoundFit::Clamp { min, max }) => [min.0 as f32, max.0 as f32, 0., 0.],
            Some(BoundFit::Wrap { start, period }) => [start.0 as f32, period.0 as f32, 0., 0.],
            Some(BoundFit::Remap(affine)) => affine_params(affine),
            None => [0.; 4],
        }
    }
}

fn affine_params(affine: Affine) -> [f32; 4] {
    [affine.scale.0 as f32, affine.offset.0 as f32, 0., 0.]
}

/// What `step` does to each pixel of an image encoded as `from`, into `to`:
/// nothing where only its type changes (a display colour read as light is
/// decoded by its encoding conversion). Only light shown as a display colour
/// is tonemapped: a display colour typed as light (an IR image pin) is
/// clamped like any other, by the encoding conversion into `to`, in [0, 1]
/// (`KindStep::yields_in_range`), as a clamp's reading is. Errs on a step no
/// image is converted by.
fn pixel_kind_step(
    step: &KindStep,
    from: &Encoding,
    to: &Encoding,
) -> Result<Option<PixelKindStep>> {
    Ok(match step {
        KindStep::Subtype => (!from.kind().is_color()).then_some(PixelKindStep::Grey),
        KindStep::ShaderStorage => {
            return Err(internal_error!("an image is never stored as another kind"));
        }
        KindStep::Narrowed => None,
        KindStep::Reading(reading) => match reading {
            WireReading::NumberToInteger(rounding) => Some(PixelKindStep::Round(*rounding)),
            WireReading::NormalizedToNumber(NormalizedToNumber::AsIs) => None,
            WireReading::NormalizedToNumber(NormalizedToNumber::Remap(range)) => {
                Some(PixelKindStep::Remap(range.from_unit()))
            }
            WireReading::RadianceToColor(RadianceToColor::Clamp) => None,
            WireReading::RadianceToColor(RadianceToColor::Tonemap) => {
                (from.kind() == TypeKind::Radiance && to.kind() == TypeKind::Color)
                    .then_some(PixelKindStep::Tonemap)
            }
            WireReading::ColorToNumber(ColorToNumber::Luminance) => Some(PixelKindStep::Luminance),
            WireReading::ColorToNumber(ColorToNumber::Average) => Some(PixelKindStep::Average),
            WireReading::DurationToNumber(_)
            | WireReading::TimePointToNumber(_)
            | WireReading::FrequencyToNumber(_)
            | WireReading::Size2DToImageSize(_) => {
                return Err(unsupported_error!("converting an image by {reading:?}"));
            }
        },
    })
}

/// Matches `TexelParams` in `texel_conversion.wgsl` (uniform layout: three
/// `vec4<f32>` and a `u32`, padded to a 16-byte multiple).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TexelParams {
    backdrop: [f32; 4],
    kind: [f32; 4],
    fit: [f32; 4],
    reading: u32,
    _padding: [u32; 3],
}

/// Where texels encoded as `from`, to be encoded as `to`, are filtered,
/// which follows their type: a colour in linear premultiplied light,
/// averaging what its pixels emit without the colour of transparent ones
/// bleeding in - one without alpha, or whose alpha is dropped, plainly, its
/// alpha never hiding its colour; a direction unmapped, to be renormalised
/// once averaged (`TexelSteps::between`); plain numbers as they are. Its
/// width is the formats'. A colour composited over its backdrop is too, its
/// alpha set to 1 once there. Light is filtered relative to the reference
/// white, with all it holds. Its range is `from`'s: filtering colours in
/// [0, 1] keeps them there; an overshoot is clamped afterwards if `to` is in
/// range.
fn filtered_in(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Encoding {
    let keeps_alpha = to.has_alpha() || is_composited_into(from, to, alpha_removal);
    match to {
        Encoding::Color { .. } | Encoding::Radiance { .. } => Encoding::Color {
            storage: ColorStorage::float(
                FloatWidth::F32,
                if from.is_in_range() {
                    ColorRange::InRange
                } else {
                    ColorRange::Overshoot
                },
            ),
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

/// Whether a colour encoded as `from` loses its alpha into `to` as it shows
/// over its backdrop: its light times its alpha, plus the backdrop's.
fn is_composited_into(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> bool {
    from.has_alpha() && to.alpha() == Some(AlphaEncoding::Opaque) && alpha_removal.is_composite()
}

/// What is done to a texel, in this order: unpremultiply, set its alpha to
/// 1, decode sRGB to linear, unmap a direction out of [0, 1], normalise it,
/// take light out of nits, read it (after filtering), put it in nits, clamp
/// a colour into [0, 1], encode linear to sRGB, map a direction into [0, 1],
/// premultiply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelSteps {
    pub unpremultiply: bool,
    /// Into a colour with alpha from one without (`AlphaEncoding::Opaque`),
    /// whose alpha channel holds 1; out of one, its alpha dropped
    /// (`AlphaRemoval::Drop`), or composited once in linear premultiplied
    /// light (`composite`).
    pub make_opaque: bool,
    /// Out of a colour in linear premultiplied light, compositing it over
    /// `TexelConversion::backdrop` before its alpha is set to 1: adding
    /// the backdrop where its alpha leaves room.
    pub composite: bool,
    pub decode_srgb: bool,
    pub unmap_direction: bool,
    pub normalize: bool,
    /// Light from nits to relative to the reference white
    /// (`REFERENCE_WHITE_IN_NITS`).
    pub from_nits: bool,
    /// Light from relative to the reference white to nits.
    pub to_nits: bool,
    /// A display colour's channels into [0, 1], in straight light: what
    /// the compiler narrows an overshoot into an encoding in range by.
    pub clamp_into_range: bool,
    pub encode_srgb: bool,
    pub map_direction: bool,
    pub premultiply: bool,
}

impl TexelSteps {
    /// From a texel encoded as `from` to one encoded as `to`, their widths
    /// left to the formats: a colour's space and alpha, a direction's
    /// mapping - renormalised on the way, since a quantised or an averaged
    /// one is no longer of unit length. A colour losing its alpha loses it as
    /// `alpha_removal` says. Errs between two kinds, and where another part
    /// differs (a direction's space), and where a colour composited over its
    /// backdrop is not in linear premultiplied light already
    /// (`TexelConversion::between` goes through it).
    pub fn between(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Result<Self> {
        match (from, to) {
            (
                Encoding::Color { .. } | Encoding::Radiance { .. },
                Encoding::Color { .. } | Encoding::Radiance { .. },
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
            _ if from.differs_only_in_storage(to) => Ok(Self::default()),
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
        // A colour in linear premultiplied light is its light times its
        // alpha: compositing it adds the backdrop where alpha leaves room,
        // and sets its alpha to 1.
        let composites = is_composited_into(from, to, alpha_removal);
        let is_linear_premultiplied =
            (from_space, from_alpha) == (ColorSpace::LinearSrgb, AlphaEncoding::Premultiplied);
        if composites && !is_linear_premultiplied {
            return Err(internal_error!(
                "{from:?} composited over its backdrop into {to:?} without going through linear premultiplied light"
            ));
        }
        // An overshoot read where only [0, 1] is: clamped, in straight light.
        let clamps = from.is_clamped_into(to);
        let is_nits = |encoding: &Encoding| encoding.radiance_unit() == Some(RadianceUnit::Nits);
        // Premultiplied colours are multiplied in their own space: one
        // changing space, or clamped, is unpremultiplied first, and
        // premultiplied after. Dropping an alpha keeps the straight colour.
        // A scale is the same premultiplied or not.
        Ok(Self {
            unpremultiply: premultiplied(from_alpha)
                && (alpha_changes || space_changes || clamps)
                && !composites,
            make_opaque: alpha_changes && !(from_alpha.has_alpha() && to_alpha.has_alpha()),
            composite: composites,
            decode_srgb: space_changes && from_space == ColorSpace::Srgb,
            from_nits: is_nits(from) && !is_nits(to),
            to_nits: is_nits(to) && !is_nits(from),
            clamp_into_range: clamps,
            encode_srgb: space_changes && to_space == ColorSpace::Srgb,
            premultiply: premultiplied(to_alpha) && (alpha_changes || space_changes || clamps),
            ..Self::default()
        })
    }

    /// Each step, by the name the shaders know its flag by, the flag being
    /// the bit at its index.
    fn steps(self) -> [(&'static str, bool); 12] {
        [
            ("UNPREMULTIPLY", self.unpremultiply),
            ("DECODE_SRGB", self.decode_srgb),
            ("UNMAP_DIRECTION", self.unmap_direction),
            ("NORMALIZE", self.normalize),
            ("ENCODE_SRGB", self.encode_srgb),
            ("MAP_DIRECTION", self.map_direction),
            ("PREMULTIPLY", self.premultiply),
            ("MAKE_OPAQUE", self.make_opaque),
            ("COMPOSITE", self.composite),
            ("FROM_NITS", self.from_nits),
            ("TO_NITS", self.to_nits),
            ("CLAMP_INTO_RANGE", self.clamp_into_range),
        ]
    }

    fn flags(self) -> u32 {
        self.steps()
            .iter()
            .enumerate()
            .fold(0, |flags, (bit, (_, on))| flags | u32::from(*on) << bit)
    }
}

/// A shader module of `source`, `texel_conversion.wgsl` appended.
pub(crate) fn texel_conversion_shader(
    device: &wgpu::Device,
    label: &str,
    source: &str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl((source.to_owned() + &texel_conversion_wgsl()).into()),
    })
}

/// `texel_conversion.wgsl`, preceded by the constants naming each of
/// `TexelSteps`' and `TexelReading`'s flags, which it reads: written once, by
/// [`TexelSteps::flags`] and `TexelReading::flags`.
fn texel_conversion_wgsl() -> String {
    let constants = |names: &mut dyn Iterator<Item = &str>| -> String {
        names
            .enumerate()
            .map(|(bit, name)| format!("const {name}: u32 = {}u;\n", 1u32 << bit))
            .collect()
    };
    constants(&mut TexelSteps::default().steps().iter().map(|(name, _)| *name))
        + &constants(&mut READING_FLAGS.into_iter())
        + &format!("const REFERENCE_WHITE_IN_NITS: f32 = {REFERENCE_WHITE_IN_NITS:?};\n")
        + include_str!("../texel_conversion.wgsl")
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
            texel: self.conversion.params(),
        };
        bytemuck::cast(params)
    }
}

/// Matches the `BlitParams` struct in blit.wgsl (uniform layout: vec4<f32> +
/// two u32, padded to a 16-byte multiple, then the `TexelParams`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BlitParams {
    rect: [f32; 4],
    filter_mode: u32,
    conversion: u32,
    _padding: [u32; 2],
    texel: TexelParams,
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

        let shader = texel_conversion_shader(device, "blit.wgsl", include_str!("blit.wgsl"));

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
    use slots::{CoordinateSpace, NormalizedWidth};

    /// The shader applies every step the Rust sets, under the name of the
    /// constant written for its flag.
    #[test]
    fn the_shader_reads_every_step_s_flag() {
        let shader = include_str!("../texel_conversion.wgsl");
        let steps = TexelSteps::default().steps().map(|(name, _)| name);
        for name in steps.iter().chain(&READING_FLAGS) {
            assert!(
                shader.contains(&format!("(steps & {name})")),
                "texel_conversion.wgsl applies no step {name}"
            );
        }
        let all = TexelSteps {
            unpremultiply: true,
            make_opaque: true,
            composite: true,
            decode_srgb: true,
            unmap_direction: true,
            normalize: true,
            encode_srgb: true,
            map_direction: true,
            premultiply: true,
            from_nits: true,
            to_nits: true,
            clamp_into_range: true,
        };
        assert_eq!(all.flags(), 0xFFF, "one bit per step");
    }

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
            TexelConversion::through_filtering(&mapped, &mapped, AlphaRemoval::default()).unwrap();
        assert!(conversion.per_texel.unmap_direction);
        assert!(conversion.after_filtering.normalize);
        assert!(conversion.after_filtering.map_direction);
    }

    fn srgb_u8(alpha: AlphaEncoding) -> Encoding {
        Encoding::Color {
            storage: ColorStorage::U8,
            space: ColorSpace::Srgb,
            alpha,
        }
    }

    fn linear_f16(alpha: AlphaEncoding) -> Encoding {
        Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
            space: ColorSpace::LinearSrgb,
            alpha,
        }
    }

    fn light(unit: RadianceUnit, alpha: AlphaEncoding) -> Encoding {
        Encoding::Radiance {
            width: FloatWidth::F16,
            unit,
            alpha,
        }
    }

    /// An overshoot read where only [0, 1] is is clamped, in straight light:
    /// a premultiplied one unpremultiplied around it. Nothing clamps what is
    /// in range already.
    #[test]
    fn an_overshoot_into_an_encoding_in_range_gets_a_clamp_step() {
        let premultiplied = AlphaEncoding::Premultiplied;
        let overshoot = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha: premultiplied,
        };
        let steps =
            TexelSteps::between(&overshoot, &linear_f16(premultiplied), OVER_BLACK).unwrap();
        assert!(steps.clamp_into_range && steps.unpremultiply && steps.premultiply);
        let in_range =
            TexelSteps::between(&linear_f16(premultiplied), &overshoot, OVER_BLACK).unwrap();
        assert_eq!(in_range, TexelSteps::default());
        let into_8_bits = TexelSteps::between(
            &light(RadianceUnit::Relative, premultiplied),
            &srgb_u8(premultiplied),
            OVER_BLACK,
        )
        .unwrap();
        assert!(into_8_bits.clamp_into_range && into_8_bits.encode_srgb);
    }

    /// Light changing unit is scaled by the reference white, either way,
    /// and filtered relative to it.
    #[test]
    fn light_is_scaled_between_units() {
        let straight = AlphaEncoding::Straight;
        let (relative, nits) = (
            light(RadianceUnit::Relative, straight),
            light(RadianceUnit::Nits, straight),
        );
        let to_nits = TexelSteps::between(&relative, &nits, OVER_BLACK).unwrap();
        assert!(to_nits.to_nits && !to_nits.from_nits && !to_nits.clamp_into_range);
        let from_nits = TexelSteps::between(&nits, &relative, OVER_BLACK).unwrap();
        assert!(from_nits.from_nits && !from_nits.to_nits);
        let resampled = TexelConversion::through_filtering(&nits, &nits, OVER_BLACK).unwrap();
        assert!(resampled.per_texel.from_nits && resampled.after_filtering.to_nits);
    }

    /// Light shown as a display colour is tonemapped; a display colour,
    /// even overshooting, is not, nor light kept as light.
    #[test]
    fn only_light_into_a_display_colour_is_tonemapped() {
        let tonemap = KindStep::Reading(WireReading::RadianceToColor(RadianceToColor::Tonemap));
        let reading = |from: &Encoding, to: &Encoding| {
            TexelReading::new(
                &BoundReading {
                    kind: Some(tonemap),
                    fit: None,
                },
                from,
                to,
            )
            .unwrap()
            .kind
        };
        let straight = AlphaEncoding::Straight;
        let light = light(RadianceUnit::Relative, straight);
        let display = srgb_u8(straight);
        assert_eq!(reading(&light, &display), Some(PixelKindStep::Tonemap));
        assert_eq!(reading(&light, &light), None);
        let overshoot = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha: straight,
        };
        assert_eq!(reading(&overshoot, &display), None);
        assert_eq!(reading(&Encoding::SRGB_U8_STRAIGHT, &display), None);
    }

    const OVER_BLACK: AlphaRemoval = AlphaRemoval::CompositeOver(Backdrop::BLACK);

    /// Over black, a colour loses its alpha as it shows: its light times its
    /// alpha, decoded to linear light and premultiplied there, as filtering
    /// does, then its alpha set to 1 and encoded - even a premultiplied
    /// colour staying in sRGB, premultiplied in the wrong space.
    #[test]
    fn removing_alpha_composites_over_black() {
        let composited = |from: &Encoding, to: &Encoding| {
            TexelConversion::between(from, to, OVER_BLACK).unwrap()
        };
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let from_straight = composited(&Encoding::SRGB_U8_STRAIGHT, &opaque);
        assert_eq!(
            from_straight.per_texel,
            TexelSteps {
                decode_srgb: true,
                premultiply: true,
                ..TexelSteps::default()
            }
        );
        assert_eq!(
            from_straight.after_filtering,
            TexelSteps {
                make_opaque: true,
                composite: true,
                encode_srgb: true,
                ..TexelSteps::default()
            }
        );
        let from_premultiplied = composited(&Encoding::SRGB_U8_PREMULTIPLIED, &opaque);
        assert!(from_premultiplied.per_texel.unpremultiply);
        let per_texel = from_premultiplied.per_texel;
        assert!(per_texel.decode_srgb && per_texel.premultiply);
        let from_linear = composited(
            &linear_f16(AlphaEncoding::Premultiplied),
            &linear_f16(AlphaEncoding::Opaque),
        );
        assert_eq!(
            from_linear.after_filtering,
            TexelSteps {
                make_opaque: true,
                composite: true,
                ..TexelSteps::default()
            }
        );
    }

    /// One set of steps premultiplies after it encodes, so it can't
    /// composite in linear light what isn't there already.
    #[test]
    fn compositing_outside_linear_premultiplied_light_is_refused() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let steps = TexelSteps::between(&Encoding::SRGB_U8_STRAIGHT, &opaque, OVER_BLACK);
        assert!(steps.is_err());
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
        assert!(!from_premultiplied.decode_srgb && !from_premultiplied.premultiply);
    }

    /// A colour gaining an alpha holds 1 there, whatever its texture's alpha
    /// channel held.
    #[test]
    fn a_colour_without_alpha_gains_an_alpha_of_one() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        for alpha_removal in [OVER_BLACK, AlphaRemoval::Drop] {
            let into_straight =
                TexelSteps::between(&opaque, &Encoding::SRGB_U8_STRAIGHT, alpha_removal).unwrap();
            assert!(into_straight.make_opaque && !into_straight.premultiply);
        }
    }

    /// A colour without alpha is averaged as it is: premultiplying it by an
    /// alpha it does not have would blacken it.
    #[test]
    fn a_colour_without_alpha_is_filtered_unpremultiplied() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let conversion = TexelConversion::through_filtering(&opaque, &opaque, OVER_BLACK).unwrap();
        assert!(!conversion.per_texel.premultiply);
        assert!(!conversion.after_filtering.unpremultiply);
        assert!(conversion.per_texel.decode_srgb && conversion.after_filtering.encode_srgb);
    }

    /// A colour composited over black while resampled is filtered in linear
    /// premultiplied light and composited once filtered, as a copy of the
    /// same size composites it; one whose alpha is dropped is filtered
    /// without it.
    #[test]
    fn a_colour_losing_its_alpha_is_filtered_as_its_removal_wants() {
        let opaque = srgb_u8(AlphaEncoding::Opaque);
        let composited =
            TexelConversion::through_filtering(&Encoding::SRGB_U8_STRAIGHT, &opaque, OVER_BLACK)
                .unwrap();
        assert!(composited.per_texel.premultiply);
        assert_eq!(
            composited,
            TexelConversion::between(&Encoding::SRGB_U8_STRAIGHT, &opaque, OVER_BLACK).unwrap()
        );
        let dropped = TexelConversion::through_filtering(
            &Encoding::SRGB_U8_STRAIGHT,
            &opaque,
            AlphaRemoval::Drop,
        )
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
        let between = |from: &Encoding, to: &Encoding| TexelSteps::between(from, to, OVER_BLACK);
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

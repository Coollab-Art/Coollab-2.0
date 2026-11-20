// Originally copied from wgpu::util::texture_blitter, heavily modified since:
// filtering is done manually in the shader (see blit.wgsl) so that blits are
// deterministic across platforms - hardware samplers quantize the bilinear
// fraction with vendor-specific precision, which made renders differ between
// e.g. macOS and Windows. See `132-Texture Sampling and VVISF Parity.md`.
use slots::{
    AlphaEncoding, AlphaRemoval, Backdrop, Bound, ColorSpace, ColorToNumber, ColorToSdrColor,
    DirectionStorage, DomainFit, Encoding, FitToDomain, FloatWidth, KindConversion,
    NormalizedToNumber, NormalizedWidth, Rounding, TypeKind,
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
        if composites(from, to, alpha_removal) {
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
    pub fn reading(
        from: &Encoding,
        to: &Encoding,
        alpha_removal: AlphaRemoval,
        reading: TexelReading,
    ) -> Result<Self> {
        let mut conversion = Self::through_filtering(from, to, alpha_removal)?;
        if reading == TexelReading::default() {
            return Ok(conversion);
        }
        let filtered = filtered_in(from, to, alpha_removal);
        if filtered.alpha() == Some(AlphaEncoding::Premultiplied)
            && !composites(from, to, alpha_removal)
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
            kind: self.reading.kind,
            fit: self.reading.fit,
            reading: self.reading.flags(),
            _padding: [0; 3],
        }
    }
}

/// How a filtered texel is read, in linear straight light, before it is
/// encoded: the per-pixel half of a wire's kind conversion and domain fit
/// (`slots::Conversion`). Compared and hashed by its floats' bits.
#[derive(Debug, Clone, Copy, Default)]
pub struct TexelReading {
    pub steps: ReadingSteps,
    /// `KIND_AFFINE`'s scale and offset, then unused.
    pub kind: [f32; 4],
    /// `FIT_CLAMP`'s bounds, or `FIT_WRAP`'s start and (third) period, or
    /// `FIT_AFFINE`'s (third) scale and (fourth) offset.
    pub fit: [f32; 4],
}

/// The steps of a [`TexelReading`], in this order: a kind conversion
/// (grey, luminance, average, a clamp to [0, 1], a tonemap, a scale and
/// offset, a rounding), then a domain fit (clamp, wrap, remap).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ReadingSteps {
    pub grey: bool,
    pub luminance: bool,
    pub average: bool,
    pub clamp_unit: bool,
    pub tonemap: bool,
    pub kind_affine: bool,
    pub round: bool,
    pub floor: bool,
    pub ceil: bool,
    pub fit_clamp: bool,
    pub fit_wrap: bool,
    pub fit_affine: bool,
}

impl TexelReading {
    /// What an image encoded as `from` is read as, per pixel, through
    /// `kind` then `fit`. An SDR image passes a colour clamp or tonemap as it
    /// is: its encoding shows it is in [0, 1] already. Errs on a kind no
    /// image is converted by.
    pub fn new(
        kind: Option<&KindConversion>,
        fit: Option<&FitToDomain>,
        from: &Encoding,
    ) -> Result<Self> {
        let mut reading = Self::default();
        let steps = &mut reading.steps;
        match kind {
            None => {}
            Some(KindConversion::Subtype) => steps.grey = !from.kind().is_color(),
            Some(KindConversion::Stored) => {
                return Err(internal_error!("an image is never stored as another kind"));
            }
            Some(KindConversion::NumberToInteger(rounding)) => match rounding {
                Rounding::Round => steps.round = true,
                Rounding::Floor => steps.floor = true,
                Rounding::Ceil => steps.ceil = true,
            },
            Some(KindConversion::NormalizedToNumber(NormalizedToNumber::AsIs)) => {}
            Some(KindConversion::NormalizedToNumber(NormalizedToNumber::Remap(range))) => {
                steps.kind_affine = true;
                reading.kind = [(range.max - range.min) as f32, range.min as f32, 0., 0.];
            }
            Some(KindConversion::ColorToSdrColor(reading)) => {
                let is_sdr = from.kind() == TypeKind::SdrColor;
                match reading {
                    ColorToSdrColor::Clamp => steps.clamp_unit = !is_sdr,
                    ColorToSdrColor::Tonemap => steps.tonemap = !is_sdr,
                }
            }
            Some(KindConversion::ColorToNumber(ColorToNumber::Luminance)) => steps.luminance = true,
            Some(KindConversion::ColorToNumber(ColorToNumber::Average)) => steps.average = true,
            Some(
                kind @ (KindConversion::DurationToNumber(_)
                | KindConversion::TimePointToNumber(_)
                | KindConversion::FrequencyToNumber(_)
                | KindConversion::Size2DToImageSize(_)),
            ) => {
                return Err(unsupported_error!("converting an image by {kind:?}"));
            }
        }
        if let Some(FitToDomain { fit, domain }) = fit {
            let value = |bound: Bound, unbounded: f32| match bound {
                Bound::Unbounded => unbounded,
                Bound::Inclusive(value) | Bound::Exclusive(value) => value as f32,
            };
            let (min, max) = (
                value(domain.min(), f32::NEG_INFINITY),
                value(domain.max(), f32::INFINITY),
            );
            match fit {
                DomainFit::Wrap if domain.is_bounded() => {
                    steps.fit_wrap = true;
                    reading.fit = [min, max, max - min, 0.];
                }
                DomainFit::Remap(range) if domain.is_bounded() => {
                    steps.fit_affine = true;
                    let span = (range.max - range.min) as f32;
                    let scale = if span == 0. { 0. } else { (max - min) / span };
                    reading.fit = [min, max, scale, min - range.min as f32 * scale];
                }
                DomainFit::Clamp | DomainFit::Wrap | DomainFit::Remap(_) => {
                    steps.fit_clamp = true;
                    reading.fit = [min, max, 0., 0.];
                }
            }
        }
        Ok(reading)
    }

    /// Each step, by the name the shaders know its flag by, the flag being
    /// the bit at its index.
    fn steps(self) -> [(&'static str, bool); 12] {
        let steps = self.steps;
        [
            ("READ_GREY", steps.grey),
            ("READ_LUMINANCE", steps.luminance),
            ("READ_AVERAGE", steps.average),
            ("READ_CLAMP_UNIT", steps.clamp_unit),
            ("READ_TONEMAP", steps.tonemap),
            ("READ_KIND_AFFINE", steps.kind_affine),
            ("READ_ROUND", steps.round),
            ("READ_FLOOR", steps.floor),
            ("READ_CEIL", steps.ceil),
            ("FIT_CLAMP", steps.fit_clamp),
            ("FIT_WRAP", steps.fit_wrap),
            ("FIT_AFFINE", steps.fit_affine),
        ]
    }

    fn flags(self) -> u32 {
        self.steps()
            .iter()
            .enumerate()
            .fold(0, |flags, (bit, (_, on))| flags | u32::from(*on) << bit)
    }

    fn bits(&self) -> (ReadingSteps, [u32; 4], [u32; 4]) {
        (
            self.steps,
            self.kind.map(f32::to_bits),
            self.fit.map(f32::to_bits),
        )
    }
}

impl PartialEq for TexelReading {
    fn eq(&self, other: &Self) -> bool {
        self.bits() == other.bits()
    }
}

impl Eq for TexelReading {}

impl std::hash::Hash for TexelReading {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.bits().hash(hasher);
    }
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
/// width is the formats'. A colour composited over black is too, its alpha
/// set to 1 once there.
fn filtered_in(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Encoding {
    let keeps_alpha = to.has_alpha() || composites(from, to, alpha_removal);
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

/// Whether a colour encoded as `from` loses its alpha into `to` as it shows
/// over black: its light times its alpha.
fn composites(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> bool {
    from.has_alpha() && to.alpha() == Some(AlphaEncoding::Opaque) && alpha_removal.composites()
}

/// What is done to a texel, in this order: unpremultiply, set its alpha to
/// 1, decode sRGB to linear, unmap a direction out of [0, 1], normalise it,
/// encode linear to sRGB, map a direction into [0, 1], premultiply.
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
    /// differs (a direction's space), and where a colour composited over
    /// black is not in linear premultiplied light already
    /// (`TexelConversion::between` goes through it).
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
        // A colour in linear premultiplied light is what it shows over
        // black: compositing it only sets its alpha to 1.
        let composites = composites(from, to, alpha_removal);
        let is_linear_premultiplied =
            (from_space, from_alpha) == (ColorSpace::LinearSrgb, AlphaEncoding::Premultiplied);
        if composites && !is_linear_premultiplied {
            return Err(internal_error!(
                "{from:?} composited over black into {to:?} without going through linear premultiplied light"
            ));
        }
        // Premultiplied colours are multiplied in their own space: one
        // changing space is unpremultiplied first, and premultiplied after.
        // Dropping an alpha keeps the straight colour.
        Ok(Self {
            unpremultiply: premultiplied(from_alpha)
                && (alpha_changes || space_changes)
                && !composites,
            make_opaque: alpha_changes && !(from_alpha.has_alpha() && to_alpha.has_alpha()),
            composite: composites,
            decode_srgb: space_changes && from_space == ColorSpace::Srgb,
            encode_srgb: space_changes && to_space == ColorSpace::Srgb,
            premultiply: premultiplied(to_alpha) && (alpha_changes || space_changes),
            ..Self::default()
        })
    }

    /// Each step, by the name the shaders know its flag by, the flag being
    /// the bit at its index.
    fn steps(self) -> [(&'static str, bool); 9] {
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
    let constants = |steps: &[(&str, bool)]| -> String {
        steps
            .iter()
            .enumerate()
            .map(|(bit, (name, _))| format!("const {name}: u32 = {}u;\n", 1u32 << bit))
            .collect()
    };
    constants(&TexelSteps::default().steps())
        + &constants(&TexelReading::default().steps())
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
    use slots::CoordinateSpace;

    /// The shader applies every step the Rust sets, under the name of the
    /// constant written for its flag.
    #[test]
    fn the_shader_reads_every_step_s_flag() {
        let shader = include_str!("../texel_conversion.wgsl");
        let reading = TexelReading::default().steps();
        for (name, _) in TexelSteps::default().steps().iter().chain(&reading) {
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
        };
        assert_eq!(all.flags(), 0x1FF, "one bit per step");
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

    /// By default a colour loses its alpha as it shows over black, its light
    /// times its alpha: decoded to linear light and premultiplied there, as
    /// filtering does, then its alpha set to 1 and encoded - even a
    /// premultiplied colour staying in sRGB, premultiplied in the wrong space.
    #[test]
    fn removing_alpha_composites_over_black_by_default() {
        let composited = |from: &Encoding, to: &Encoding| {
            TexelConversion::between(from, to, AlphaRemoval::default()).unwrap()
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
        let steps = TexelSteps::between(
            &Encoding::SRGB_U8_STRAIGHT,
            &opaque,
            AlphaRemoval::default(),
        );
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
        for alpha_removal in [AlphaRemoval::default(), AlphaRemoval::Drop] {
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
        let conversion =
            TexelConversion::through_filtering(&opaque, &opaque, AlphaRemoval::default()).unwrap();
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
        let composited = TexelConversion::through_filtering(
            &Encoding::SRGB_U8_STRAIGHT,
            &opaque,
            AlphaRemoval::default(),
        )
        .unwrap();
        assert!(composited.per_texel.premultiply);
        assert_eq!(
            composited,
            TexelConversion::between(
                &Encoding::SRGB_U8_STRAIGHT,
                &opaque,
                AlphaRemoval::default()
            )
            .unwrap()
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

//! An image read as a function of a 2D position (`Called::Sample`): a baked function, or an image
//! wired straight into a function, read at the point it is called at, filtered between its
//! texels as its consumer chooses (`ImageFilter`). It spans the part of the scene frame its
//! producer says, and is outside it what its producer says (`runtime::ImageSpan`, read through
//! `HirReadImageSpan`): by default the frame the image being rendered spans, as `HirImagePixels`
//! places its pixels, and transparent outside it. See `327-The Bake as One Mechanism.md`.

use super::ImageSpanNames;
use crate::gpu_helpers::{enum_position_constants_wgsl, option_constant};
use crate::ir::argument_name;
use crate::uniform_field::shader_type_of;
use runtime::gpu::bilinear_filter::{FilterOutside, bilinear_filter_wgsl};
use runtime::gpu::mip_level::mip_level_wgsl;
use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::DataType;
use runtime::operations::prelude::FlagsFiltering;
use runtime::operations::prelude::Outside;
use slots::{AlphaEncoding, CodeEncoding, Encoding, EnumValueBridge, GridShape, SlotType};
use utils::{Result, unsupported_error};

/// What the constants of the [`Outside`] options a sample compares with are prefixed with.
const OUTSIDE_PREFIX: &str = "outside";

/// `encoding`, its alpha premultiplied where it is straight: what an image is filtered in, so a
/// transparent texel's colour, which it does not show, bleeds into no neighbour.
pub(crate) fn premultiplied(encoding: Encoding) -> Encoding {
    match encoding {
        Encoding::Color {
            space,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Color {
            space,
            alpha: AlphaEncoding::Premultiplied,
        },
        Encoding::Radiance {
            unit,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Radiance {
            unit,
            alpha: AlphaEncoding::Premultiplied,
        },
        encoding => encoding,
    }
}

/// Whether the colours of an image a function samples hold an alpha. An opaque one is opaque past
/// its texels too, where one with alpha, transparent outside them, fades out: a tap there is
/// opaque black, the image composited over black, whatever encoding its reader reads it in
/// (`357-Alpha Forwarding.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageAlpha {
    Held,
    Opaque,
}

impl ImageAlpha {
    /// As the ImageData of `data_type` holds it: an image of colours without alpha is opaque;
    /// anything else - colours with alpha, numbers, vectors - holds what its channels say.
    pub(crate) fn of(data_type: &DataType) -> Self {
        let is_opaque_colour = (data_type.as_slot().and_then(SlotType::as_leaf))
            .is_some_and(|leaf| leaf.value_type().is_color() && !leaf.wrappers().with_alpha);
        if is_opaque_colour {
            ImageAlpha::Opaque
        } else {
            ImageAlpha::Held
        }
    }
}

/// How a function reads an image it samples.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageReading {
    /// As the image is to the scene: past its region what its span says, its texels filtered
    /// weighted by their alpha, so a transparent texel's colour, which it does not show, bleeds
    /// into no neighbour.
    OfTheScene,
    /// As code reads a texture through its read functions: past its edge its edge texel, its
    /// texels filtered as they are stored, a colour where its alpha is 0 included.
    AsATexture,
}

/// What the texels of an image a function samples are, and what its sample returns.
pub(crate) enum SampledTexels<'a> {
    /// Encoded as this: returned as filtered, premultiplied for a hardware sampler
    /// (`ImageFilter`) filtering it premultiplied.
    Encoded(&'a Encoding),
    /// Colours in an encoding known only at runtime, returned converted into `read` by `flags`,
    /// a `vec2<u32>` expression (`OpConversionFlags`): by hand, each texel by its first, the
    /// filtered value by its second; else the filtered value by both.
    ConvertedByFlags {
        flags: &'a str,
        filtering: FlagsFiltering,
        read: &'a CodeEncoding,
    },
}

/// The body of a function of the point `argument_0` reading the texture `texture` there, the
/// texture spanning the frame as the fields `span` names say - fields of `uniform_variable` -
/// filtered by its sampler where `span` names one, else by hand - past its region as `reading`
/// says, so its edge is filtered, never cut - and returning what `texels` says, opaque where its
/// colours are ([`ImageAlpha`]); and the WGSL constants it compares what the image is outside its
/// region with. A hardware sampler wraps as its address modes say, read from the same span, and
/// fades out past the edge of an image transparent outside it as the hand filter does. Read as
/// the scene reads it, at the level its footprint gives, else at its base level, its texels
/// filtered as `reading` says. A row of texels (`GridShape::Texture1D`, a function of one float
/// stored) is read at its point along it, from 0 to 1, its edge texels past them.
pub(crate) fn sample_body_wgsl(
    texture: &str,
    span: &ImageSpanNames,
    uniform_variable: &str,
    texels: &SampledTexels,
    alpha: ImageAlpha,
    reading: ImageReading,
    grid: GridShape,
) -> Result<(String, String)> {
    let point = argument_name(0);
    let shader_type = match texels {
        SampledTexels::Encoded(encoding) => shader_type_of(encoding)?,
        SampledTexels::ConvertedByFlags { .. } => ShaderType::Vec4F32,
    };
    let is_straight_colour = matches!(texels, SampledTexels::Encoded(encoding)
        if reading == ImageReading::OfTheScene
            && shader_type == ShaderType::Vec4F32
            && encoding.alpha() == Some(AlphaEncoding::Straight));
    let field = |name: &str| format!("{uniform_variable}.{name}");
    let constant = |option: Outside| option_constant(OUTSIDE_PREFIX, option.label());
    let fixed_outside = match (grid, reading) {
        (GridShape::Texture1D, _) | (GridShape::Texture2D, ImageReading::AsATexture) => {
            Some(Outside::Clamp)
        }
        (GridShape::Texture2D, ImageReading::OfTheScene) => None,
    };
    let outside = fixed_outside.map_or_else(|| field(&span.outside), constant);
    let filter_outside = match fixed_outside {
        Some(fixed) => FilterOutside::Fixed(fixed),
        None => FilterOutside::Read {
            position: &outside,
            constant: &constant,
        },
    };
    let (min, max) = (field(&span.region_min), field(&span.region_max));
    let level_statements = level_wgsl(texture, grid, reading, &min, &max);
    let level = "i32(sample_level)";
    let filtered = match &span.sampler {
        Some(sampler) => format!(
            r"    let sampled = textureSampleLevel({texture}, {sampler}, uv, sample_level);
    let size = vec2<f32>(textureDimensions({texture}));
    let at = uv * size;
    let coverage = clamp(at + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - at, vec2<f32>(0.0), vec2<f32>(1.0));
    let filtered = sampled * select(1.0, coverage.x * coverage.y, {outside} == {});
",
            constant(Outside::Transparent)
        ),
        None if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", level, filter_outside, |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        None => match texels {
            SampledTexels::ConvertedByFlags {
                flags,
                filtering: FlagsFiltering::ByHand,
                ..
            } => bilinear_filter_wgsl(texture, "uv", level, filter_outside, |texel| {
                format!("converted_by_flags({texel}, vec2<u32>({flags}.x, 0u))")
            }),
            SampledTexels::Encoded(_) | SampledTexels::ConvertedByFlags { .. } => {
                bilinear_filter_wgsl(texture, "uv", level, filter_outside, str::to_owned)
            }
        },
    };
    // Its texels as sampled hold no alpha: the ImageData's colours have none, or they were
    // converted into an encoding without for this sample.
    let holds_no_alpha = alpha == ImageAlpha::Opaque
        || matches!(texels, SampledTexels::Encoded(encoding)
            if encoding.alpha() == Some(AlphaEncoding::Opaque));
    // What it filtered fades to transparent black past the texels, premultiplied: an opaque
    // image composited over black there.
    let filtered_value = if holds_no_alpha && shader_type == ShaderType::Vec4F32 {
        "vec4<f32>(filtered.rgb, 1.0)"
    } else {
        "filtered"
    };
    let result = match texels {
        _ if is_straight_colour && holds_no_alpha => filtered_value.to_owned(),
        _ if is_straight_colour => {
            // A fully transparent colour stays transparent black.
            "vec4<f32>(filtered.rgb / max(filtered.a, 1e-20), filtered.a)".to_owned()
        }
        SampledTexels::Encoded(encoding) => {
            let Some(components) = texel_components(encoding) else {
                return Err(unsupported_error!(
                    "reading an image of `{}`s",
                    shader_type.wgsl()
                ));
            };
            format!("{filtered_value}{components}")
        }
        SampledTexels::ConvertedByFlags {
            flags,
            filtering,
            read,
        } => {
            let after = match filtering {
                FlagsFiltering::ByHand => format!("vec2<u32>(0u, {flags}.y)"),
                FlagsFiltering::AsStored => (*flags).to_owned(),
            };
            let components = if read.has_alpha() { "" } else { ".rgb" };
            format!("converted_by_flags({filtered_value}, {after}){components}")
        }
    };
    let uv = match grid {
        GridShape::Texture2D => format!("uv_from_scene_in_region({point}, {min}, {max})"),
        GridShape::Texture1D => format!("vec2<f32>({point}, 0.5)"),
    };
    Ok((
        enum_position_constants_wgsl::<Outside>(OUTSIDE_PREFIX),
        format!("let uv = {uv};\n{level_statements}{filtered}    return {result};"),
    ))
}

/// The statements binding `sample_level`, the `f32` level of `texture` a sample reads, the
/// texture's region from `min` to `max`. Read as the scene reads it, the level its footprint
/// gives (`mip_level_wgsl`), as a blit picks one; read as a texture, its base level, as a
/// foreign host reads one.
fn level_wgsl(
    texture: &str,
    grid: GridShape,
    reading: ImageReading,
    min: &str,
    max: &str,
) -> String {
    match (grid, reading) {
        // The texture has the level it reads: a sampler's mode decides whether it gets levels
        // (`place_mip_chains`), and the hand filter loads one only as far as they go.
        (GridShape::Texture2D, ImageReading::OfTheScene) => format!(
            r"    let sample_texels_per_unit = vec2<f32>(textureDimensions({texture})) / ({max} - {min});
    let sample_footprint_in_texels = footprint_per_axis() * abs(sample_texels_per_unit);
    let sample_level = {};
",
            mip_level_wgsl(texture, "sample_footprint_in_texels")
        ),
        (GridShape::Texture1D, _) | (GridShape::Texture2D, ImageReading::AsATexture) => {
            "    let sample_level = 0.0;\n".to_owned()
        }
    }
}

/// The components of a filtered texel a function of `encoding` reads, as a swizzle; `None` for
/// an encoding no `texture_2d<f32>` gives: integers, booleans, matrices.
fn texel_components(encoding: &Encoding) -> Option<&'static str> {
    match shader_type_of(encoding).ok()? {
        ShaderType::Vec4F32 => Some(""),
        ShaderType::Vec3F32 => Some(".xyz"),
        ShaderType::Vec2F32 => Some(".xy"),
        ShaderType::F32 => Some(".x"),
        ShaderType::I32
        | ShaderType::U32
        | ShaderType::Vec2I32
        | ShaderType::Vec3I32
        | ShaderType::Vec4I32
        | ShaderType::Vec2U32
        | ShaderType::Vec3U32
        | ShaderType::Vec4U32
        | ShaderType::Mat3F32
        | ShaderType::Mat4F32 => None,
    }
}

/// Whether a function of `encoding` reads an image sampled into it: what a `texture_2d<f32>`
/// gives.
pub(crate) fn reads_images_of(encoding: &Encoding) -> bool {
    texel_components(encoding).is_some()
}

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
use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::FlagsFiltering;
use runtime::operations::prelude::Outside;
use slots::{AlphaEncoding, CodeEncoding, Encoding, EnumValueBridge, GridShape};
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
/// says, so its edge is filtered, never cut - and returning what `texels` says; and the WGSL
/// constants it compares what the image is outside its region with. A hardware sampler
/// wraps as its address modes say, read from the same span, and fades to the texel an image
/// transparent outside it holds there - nothing, or its backdrop - as the hand filter does. Read
/// as the scene reads it, at the level its footprint gives, else at its base level, its texels
/// filtered as `reading` says. A
/// row of texels (`GridShape::Texture1D`, a function of one float stored) is read at its point
/// along it, from 0 to 1, its edge texels past them.
pub(crate) fn sample_body_wgsl(
    texture: &str,
    span: &ImageSpanNames,
    uniform_variable: &str,
    texels: &SampledTexels,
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
    let outside = match (grid, reading) {
        (GridShape::Texture1D, _) | (GridShape::Texture2D, ImageReading::AsATexture) => {
            constant(Outside::Clamp)
        }
        (GridShape::Texture2D, ImageReading::OfTheScene) => field(&span.outside),
    };
    let transparent_texel = field(&span.transparent_texel);
    let read_outside = FilterOutside::Read {
        position: &outside,
        constant: &constant,
        transparent_texel: &transparent_texel,
    };
    let (min, max) = (field(&span.region_min), field(&span.region_max));
    // The level, and the statements binding it. Read as the scene reads it, the finest level at
    // most twice as fine as the footprint, read alone, as `blit.wgsl` picks one: a shrunk image
    // neither shimmers nor blurs. Read as a texture, its base level, as a foreign host reads one.
    // A sampler clamps the level to the texture's own, so its mode alone decides whether the
    // texture gets levels (`place_mip_chains`); the hand filter loads one that must exist.
    let (level_statements, level, level_float) = match (grid, reading) {
        (GridShape::Texture2D, ImageReading::OfTheScene) => {
            let clamped = match span.sampler {
                Some(_) => "max(sample_finest_level, 0.0)".to_owned(),
                None => format!(
                    "clamp(sample_finest_level, 0.0, f32(textureNumLevels({texture}) - 1u))"
                ),
            };
            (
                format!(
                    r"    let sample_texels_per_unit = vec2<f32>(textureDimensions({texture})) / ({max} - {min});
    let sample_footprint_in_texels = footprint_per_axis() * abs(sample_texels_per_unit);
    let sample_finest_level = floor(log2(max(sample_footprint_in_texels.x, sample_footprint_in_texels.y)));
    let sample_level = {clamped};
"
                ),
                "i32(sample_level)",
                "sample_level",
            )
        }
        (GridShape::Texture1D, _) | (GridShape::Texture2D, ImageReading::AsATexture) => {
            (String::new(), "0", "0.0")
        }
    };
    let filtered = match &span.sampler {
        Some(sampler) => format!(
            r"    let sampled = textureSampleLevel({texture}, {sampler}, uv, {level_float});
    let size = vec2<f32>(textureDimensions({texture}));
    let at = uv * size;
    let coverage = clamp(at + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - at, vec2<f32>(0.0), vec2<f32>(1.0));
    let transparent = {transparent_texel} * {transparent_texel}.a;
    let filtered = mix(transparent, sampled, select(1.0, coverage.x * coverage.y, {outside} == {}));
",
            constant(Outside::Transparent)
        ),
        None if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", level, read_outside, |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        None => match texels {
            SampledTexels::ConvertedByFlags {
                flags,
                filtering: FlagsFiltering::ByHand,
                ..
            } => bilinear_filter_wgsl(texture, "uv", level, read_outside, |texel| {
                format!("converted_by_flags({texel}, vec2<u32>({flags}.x, 0u))")
            }),
            SampledTexels::Encoded(_) | SampledTexels::ConvertedByFlags { .. } => {
                bilinear_filter_wgsl(texture, "uv", level, read_outside, str::to_owned)
            }
        },
    };
    let result = match texels {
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
            format!("filtered{components}")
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
            format!("converted_by_flags(filtered, {after}){components}")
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

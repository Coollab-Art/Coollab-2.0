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
use runtime::operations::prelude::Outside;
use slots::{AlphaEncoding, Encoding, EnumValueBridge};
use utils::{Result, unsupported_error};

/// What the constants of the [`Outside`] options a sample compares with are prefixed with.
const OUTSIDE_PREFIX: &str = "outside";

/// `encoding`, its alpha premultiplied where it is straight: what an image is filtered in, so a
/// transparent texel's colour, which it does not show, bleeds into no neighbour.
pub(crate) fn premultiplied(encoding: Encoding) -> Encoding {
    match encoding {
        Encoding::Color {
            transfer,
            range,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Color {
            transfer,
            range,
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

/// Which level of an image a function reads it at.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageLevels {
    /// Its base level: the image at its own resolution, however coarse the footprint.
    Base,
    /// The level its footprint gives - a reader asking for a coarse footprint reads a coarse
    /// level - so the image it reads is built with levels (`place_mip_chains`).
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "no reader picks a level since the ISF reads its base level; kept for the Shadertoy rewrite, whose channels are mipmapped"
        )
    )]
    ByFootprint,
}

/// What a function reads past the edge of an image it samples.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageEdge {
    /// What the image is outside its region, as its span says: what it is to the scene.
    AsItsSpanSays,
    /// Its edge texels, at every level, as a foreign host samples a texture.
    Clamped,
}

/// What a function filters the texels of an image it samples as.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum TexelsFiltered {
    /// A colour's texels each weighed by its alpha, the filtered colour divided back by it: a
    /// texel's colour weighs as much as it covers, so a transparent one's, which it does not show,
    /// bleeds into no neighbour.
    WeightedByAlpha,
    /// What it stores, as it stores it: a colour kept where its alpha is 0 included.
    AsStored,
}

/// How a function reads an image it samples.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ImageReading {
    pub(crate) levels: ImageLevels,
    pub(crate) edge: ImageEdge,
    pub(crate) texels: TexelsFiltered,
}

impl ImageReading {
    /// An image read as it is to the scene, at its base level.
    pub(crate) const OF_THE_SCENE: Self = Self {
        levels: ImageLevels::Base,
        edge: ImageEdge::AsItsSpanSays,
        texels: TexelsFiltered::WeightedByAlpha,
    };

    /// It, at its footprint's level where `levels` says so.
    pub(crate) fn with_levels_at_least(self, levels: ImageLevels) -> Self {
        match levels {
            ImageLevels::ByFootprint => Self { levels, ..self },
            ImageLevels::Base => self,
        }
    }
}

/// The body of a function of the point `argument_0` reading the texture `texture` there, the
/// texture spanning the frame as the fields `span` names say - fields of `uniform_variable` -
/// filtered by its sampler where `span` names one, else by hand - past its region as `reading`'s
/// edge says, so its edge is filtered, never cut - and returning it in `encoding`: what the
/// texture holds, premultiplied for a hardware sampler (`ImageFilter`) filtering it premultiplied;
/// and the WGSL constants it compares what the image is outside its region with. A hardware
/// sampler wraps as its address modes say, read from the same span, and fades out past the edge
/// of an image transparent outside it as the hand filter does. It reads the level `reading` says,
/// filtering its texels as it says.
pub(crate) fn sample_body_wgsl(
    texture: &str,
    span: &ImageSpanNames,
    uniform_variable: &str,
    encoding: &Encoding,
    reading: ImageReading,
) -> Result<(String, String)> {
    let point = argument_name(0);
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour = reading.texels == TexelsFiltered::WeightedByAlpha
        && shader_type == ShaderType::Vec4F32
        && encoding.alpha() == Some(AlphaEncoding::Straight);
    let field = |name: &str| format!("{uniform_variable}.{name}");
    let constant = |option: Outside| option_constant(OUTSIDE_PREFIX, option.label());
    let outside = match reading.edge {
        ImageEdge::AsItsSpanSays => field(&span.outside),
        ImageEdge::Clamped => constant(Outside::Clamp),
    };
    let read_outside = FilterOutside::Read {
        position: &outside,
        constant: &constant,
    };
    let (min, max) = (field(&span.region_min), field(&span.region_max));
    // The level, a WGSL expression, and the statements binding what it reads.
    let (level_statements, level_expression) = match reading.levels {
        ImageLevels::Base => (
            String::new(),
            match span.sampler {
                Some(_) => "0.0",
                None => "0",
            },
        ),
        // The footprint in texels of the base level, as many along each axis as the region
        // spans in the scene; past one texel, a level of half the resolution per doubling.
        ImageLevels::ByFootprint => (
            format!(
                r"    let texels_per_unit = vec2<f32>(textureDimensions({texture})) / ({max} - {min});
    let footprint_in_texels = footprint_per_axis() * abs(texels_per_unit);
    let fractional_level = clamp(log2(max(footprint_in_texels.x, footprint_in_texels.y)), 0.0, f32(textureNumLevels({texture}) - 1));
"
            ),
            match span.sampler {
                Some(_) => "fractional_level",
                // The hand filter reads one level: the nearest.
                None => "i32(round(fractional_level))",
            },
        ),
    };
    let filtered = match &span.sampler {
        Some(sampler) => format!(
            r"    let sampled = textureSampleLevel({texture}, {sampler}, uv, {level_expression});
    let size = vec2<f32>(textureDimensions({texture}));
    let at = uv * size;
    let coverage = clamp(at + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - at, vec2<f32>(0.0), vec2<f32>(1.0));
    let filtered = sampled * select(1.0, coverage.x * coverage.y, {outside} == {});
",
            constant(Outside::Transparent)
        ),
        None if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", level_expression, read_outside, |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        None => bilinear_filter_wgsl(texture, "uv", level_expression, read_outside, str::to_owned),
    };
    let result = if is_straight_colour {
        // A fully transparent colour stays transparent black.
        "vec4<f32>(filtered.rgb / max(filtered.a, 1e-20), filtered.a)".to_owned()
    } else {
        let Some(components) = texel_components(encoding) else {
            return Err(unsupported_error!(
                "reading an image of `{}`s",
                shader_type.wgsl()
            ));
        };
        format!("filtered{components}")
    };
    Ok((
        enum_position_constants_wgsl::<Outside>(OUTSIDE_PREFIX),
        format!(
            "let uv = uv_from_scene_in_region({point}, {min}, {max});\n{level_statements}{filtered}    return {result};"
        ),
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

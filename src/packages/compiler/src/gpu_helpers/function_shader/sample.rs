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
use shader_utils::TextureEdge;
use slots::{AlphaEncoding, Encoding, EnumValueBridge};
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

/// How a function reads an image it samples, always at its base level.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageReading {
    /// As the image is to the scene: past its region what its span says, its texels filtered
    /// weighted by their alpha, so a transparent texel's colour, which it does not show, bleeds
    /// into no neighbour.
    OfTheScene,
    /// As code reads a texture through its read functions: past its edge as `edge` says, its
    /// texels filtered as they are stored, a colour where its alpha is 0 included.
    AsATexture { edge: TextureEdge },
}

/// The body of a function of the point `argument_0` reading the texture `texture` there, the
/// texture spanning the frame as the fields `span` names say - fields of `uniform_variable` -
/// filtered by its sampler where `span` names one, else by hand - past its region as `reading`
/// says, so its edge is filtered, never cut - and returning it in `encoding`: what the texture
/// holds, premultiplied for a hardware sampler (`ImageFilter`) filtering it premultiplied; and
/// the WGSL constants it compares what the image is outside its region with. A hardware sampler
/// wraps as its address modes say, read from the same span, and fades out past the edge of an
/// image transparent outside it as the hand filter does. It reads the base level, filtering its
/// texels as `reading` says.
pub(crate) fn sample_body_wgsl(
    texture: &str,
    span: &ImageSpanNames,
    uniform_variable: &str,
    encoding: &Encoding,
    reading: ImageReading,
) -> Result<(String, String)> {
    let point = argument_name(0);
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour = reading == ImageReading::OfTheScene
        && shader_type == ShaderType::Vec4F32
        && encoding.alpha() == Some(AlphaEncoding::Straight);
    let field = |name: &str| format!("{uniform_variable}.{name}");
    let constant = |option: Outside| option_constant(OUTSIDE_PREFIX, option.label());
    let outside = match reading {
        ImageReading::OfTheScene => field(&span.outside),
        ImageReading::AsATexture {
            edge: TextureEdge::ClampToEdgeTexel,
        } => constant(Outside::Clamp),
    };
    let read_outside = FilterOutside::Read {
        position: &outside,
        constant: &constant,
    };
    let (min, max) = (field(&span.region_min), field(&span.region_max));
    let filtered = match &span.sampler {
        Some(sampler) => format!(
            r"    let sampled = textureSampleLevel({texture}, {sampler}, uv, 0.0);
    let size = vec2<f32>(textureDimensions({texture}));
    let at = uv * size;
    let coverage = clamp(at + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - at, vec2<f32>(0.0), vec2<f32>(1.0));
    let filtered = sampled * select(1.0, coverage.x * coverage.y, {outside} == {});
",
            constant(Outside::Transparent)
        ),
        None if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", "0", read_outside, |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        None => bilinear_filter_wgsl(texture, "uv", "0", read_outside, str::to_owned),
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
            "let uv = uv_from_scene_in_region({point}, {min}, {max});\n{filtered}    return {result};"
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

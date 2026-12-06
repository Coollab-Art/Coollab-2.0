//! An image read as a function of a 2D position (`Called::Sample`): a baked function, or an image
//! wired straight into a function, read at the point it is called at, filtered between its
//! texels as its consumer chooses (`ImageFilter`). It spans the part of the scene frame its
//! producer says, and is outside it what its producer says (`runtime::ImageSpan`, read through
//! `HirImageSpan`): by default the frame the image being rendered spans, as `HirImagePixels`
//! places its pixels, and transparent outside it. See `327-The Bake as One Mechanism.md`.

use super::ImageFilter;
use crate::gpu_helpers::sampler_name;
use crate::ir::argument_name;
use crate::uniform_field::shader_type_of;
use runtime::gpu::bilinear_filter::bilinear_filter_outside_wgsl;
use runtime::gpu::shader_type::ShaderType;
use slots::{AlphaEncoding, Encoding, Outside};
use utils::{Result, unsupported_error};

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

/// The WGSL expressions of how an image a function reads spans the frame (`HirImageSpan`).
pub(crate) struct SampledSpan {
    /// The corners of the region it spans, `vec2f`s.
    pub(crate) min: String,
    pub(crate) max: String,
    /// What it is outside it, an `i32` (`slots::Outside::shader_index`).
    pub(crate) outside: String,
}

/// The body of a function of the point `argument_0` reading the texture `texture` there, the
/// texture spanning the frame as `span` says, filtered as `filter` says - past its region as
/// `span` says too, so its edge is filtered, never cut - in premultiplied light, and returning it
/// in `encoding`: what the texture holds, premultiplied for a hardware sampler (`ImageFilter`).
/// A hardware sampler wraps as its address modes say, read from the same span
/// (`HirLinearSampler`), and fades out past the edge of an image transparent outside it as the
/// hand filter does.
pub(crate) fn sample_body_wgsl(
    texture: &str,
    span: SampledSpan,
    filter: ImageFilter,
    encoding: &Encoding,
) -> Result<String> {
    let point = argument_name(0);
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour =
        shader_type == ShaderType::Vec4F32 && encoding.alpha() == Some(AlphaEncoding::Straight);
    let SampledSpan { min, max, outside } = span;
    let filtered = match filter {
        ImageFilter::Hardware => format!(
            r"    let sampled = textureSampleLevel({texture}, {}, uv, 0.0);
    let size = vec2<f32>(textureDimensions({texture}));
    let at = uv * size;
    let coverage = clamp(at + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - at, vec2<f32>(0.0), vec2<f32>(1.0));
    let filtered = sampled * select(1.0, coverage.x * coverage.y, {outside} == {});
",
            sampler_name(texture),
            Outside::Transparent.shader_index()
        ),
        ImageFilter::ByHand if is_straight_colour => {
            bilinear_filter_outside_wgsl(texture, "uv", "0", &outside, |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        ImageFilter::ByHand => {
            bilinear_filter_outside_wgsl(texture, "uv", "0", &outside, str::to_owned)
        }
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
    Ok(format!(
        "let uv = uv_in_region({point}, {min}, {max});\n{filtered}    return {result};"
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

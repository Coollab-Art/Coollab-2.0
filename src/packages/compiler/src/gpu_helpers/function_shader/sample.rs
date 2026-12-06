//! An image read as a function of a 2D position (`Called::Sample`): a baked function, or an image
//! wired straight into a function, read at the point it is called at, filtered between its
//! texels as its consumer chooses (`ImageFilter`) and clamped to its edges. It spans the scene
//! frame as the image being rendered does (`uv_from_scene`, as `HirImagePixels` places its
//! pixels). See `327-The Bake as One Mechanism.md`.

use super::ImageFilter;
use crate::gpu_helpers::sampler_name;
use crate::ir::argument_name;
use crate::uniform_field::shader_type_of;
use runtime::gpu::bilinear_filter::bilinear_filter_wgsl;
use runtime::gpu::shader_type::ShaderType;
use slots::{AlphaEncoding, Encoding};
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

/// The body of a function of the point `argument_0` reading the texture `texture` there,
/// filtered as `filter` says, clamped to its edges, in premultiplied light, and returning it in
/// `encoding`: what the texture holds, premultiplied for a hardware sampler (`ImageFilter`).
pub(crate) fn sample_body_wgsl(
    texture: &str,
    filter: ImageFilter,
    encoding: &Encoding,
) -> Result<String> {
    let point = argument_name(0);
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour =
        shader_type == ShaderType::Vec4F32 && encoding.alpha() == Some(AlphaEncoding::Straight);
    let filtered = match filter {
        ImageFilter::Hardware => format!(
            "    let filtered = textureSampleLevel({texture}, {}, uv, 0.0);\n",
            sampler_name(texture)
        ),
        ImageFilter::ByHand if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", "0", |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        ImageFilter::ByHand => bilinear_filter_wgsl(texture, "uv", "0", str::to_owned),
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
        "let size = vec2<f32>(textureDimensions({texture}));\n    let uv = uv_from_scene({point}, size);\n{filtered}    return {result};"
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

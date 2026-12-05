use super::{ImageFilter, sampler_name};
use crate::image::uv_of_position_wgsl;
use crate::ir::argument_name;
use crate::uniform_field::shader_type_of;
use runtime::gpu::bilinear_filter::bilinear_filter_wgsl;
use runtime::gpu::shader_type::ShaderType;
use slots::{AlphaEncoding, Encoding};
use utils::{Result, unsupported_error};

/// `encoding`, its alpha premultiplied where it is straight: what an image is filtered in, so a
/// transparent texel's colour, which it does not show, bleeds into no neighbour.
pub(super) fn premultiplied(encoding: Encoding) -> Encoding {
    match encoding {
        Encoding::Color {
            storage,
            space,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Color {
            storage,
            space,
            alpha: AlphaEncoding::Premultiplied,
        },
        Encoding::Radiance {
            width,
            unit,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Radiance {
            width,
            unit,
            alpha: AlphaEncoding::Premultiplied,
        },
        encoding => encoding,
    }
}

/// The body of a function of the position `argument_0` reading the texture `texture` there,
/// placed as `HirImagePixels` places its pixels (`compiler::image::uv_of_position_wgsl`),
/// filtered as `filter` says, clamped to its edges, in premultiplied light, and returning it in
/// `encoding`: what the texture holds, premultiplied for a hardware sampler (`ImageFilter`).
pub(super) fn image_read_body_wgsl(
    texture: &str,
    filter: ImageFilter,
    encoding: &Encoding,
) -> Result<String> {
    let position = argument_name(0);
    let uv = uv_of_position_wgsl(&position, "size");
    // The texture's rows go down, the 2D space's y up.
    let texture_uv = "vec2<f32>(uv.x, 1.0 - uv.y)";
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour =
        shader_type == ShaderType::Vec4F32 && encoding.alpha() == Some(AlphaEncoding::Straight);
    let filtered = match filter {
        ImageFilter::Hardware => format!(
            "    let filtered = textureSampleLevel({texture}, {}, {texture_uv}, 0.0);\n",
            sampler_name(texture)
        ),
        ImageFilter::ByHand if is_straight_colour => {
            bilinear_filter_wgsl(texture, texture_uv, "0", |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        ImageFilter::ByHand => bilinear_filter_wgsl(texture, texture_uv, "0", str::to_owned),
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
        "let size = vec2<f32>(textureDimensions({texture}));\n    let uv = {uv};\n{filtered}    return {result};"
    ))
}

/// The components of a filtered texel a function of `encoding` reads, as a swizzle; `None` for
/// an encoding no `texture_2d<f32>` gives: integers, booleans, matrices.
fn texel_components(encoding: &Encoding) -> Option<&'static str> {
    match ShaderType::of(encoding)? {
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

/// Whether a function of `encoding` reads an image wired into its pin (`LeafKind::Image`): what
/// a `texture_2d<f32>` gives.
pub(crate) fn reads_images_of(encoding: &Encoding) -> bool {
    texel_components(encoding).is_some()
}

use crate::prelude::*;
use slots::Format;

/// The texture format an image of `value_type` stored in `format` is, which the type picks the
/// channels of: four for a colour, a direction, a position or a `Vector4`, one for a number or a
/// depth. An sRGB colour stays raw in unorm bytes, never in an `*Srgb` format that sampling would
/// decode: a reader wanting linear light gets a conversion (`59-Surface Color Space Handling.md`).
/// Exact both ways with [`format_of_texture`]. Errs for a pair no texture stores: a format no
/// texture has, a ValueType no image holds.
pub fn texture_format_of(value_type: ValueType, format: &Format) -> Result<wgpu::TextureFormat> {
    use wgpu::TextureFormat;
    let texture_format = match value_type {
        ValueType::Color
        | ValueType::Radiance
        | ValueType::Vector4
        | ValueType::Direction3D
        | ValueType::Position3D => match *format {
            Format::UNORM8 => Some(TextureFormat::Rgba8Unorm),
            Format::UNORM16 => Some(TextureFormat::Rgba16Unorm),
            Format::F16 => Some(TextureFormat::Rgba16Float),
            Format::F32 => Some(TextureFormat::Rgba32Float),
            _ => None,
        },
        ValueType::Number | ValueType::Percentage | ValueType::Opacity => match *format {
            Format::UNORM8 => Some(TextureFormat::R8Unorm),
            Format::UNORM16 => Some(TextureFormat::R16Unorm),
            Format::F16 => Some(TextureFormat::R16Float),
            Format::F32 => Some(TextureFormat::R32Float),
            _ => None,
        },
        ValueType::Depth => match *format {
            Format::UNORM16 => Some(TextureFormat::Depth16Unorm),
            Format::F32 => Some(TextureFormat::Depth32Float),
            _ => None,
        },
        _ => None,
    };
    texture_format.ok_or_else(|| {
        unsupported_error!("an image of {value_type:?} whose pixels are stored as {format:?}")
    })
}

/// The format of the channels of a texture of `texture_format`: what [`texture_format_of`]
/// stores a format as, read back. Errs for a texture format no image is stored in.
pub fn format_of_texture(texture_format: wgpu::TextureFormat) -> Result<Format> {
    use wgpu::TextureFormat;
    Ok(match texture_format {
        TextureFormat::Rgba8Unorm | TextureFormat::R8Unorm => Format::UNORM8,
        TextureFormat::Rgba16Unorm | TextureFormat::R16Unorm | TextureFormat::Depth16Unorm => {
            Format::UNORM16
        }
        TextureFormat::Rgba16Float | TextureFormat::R16Float => Format::F16,
        TextureFormat::Rgba32Float | TextureFormat::R32Float | TextureFormat::Depth32Float => {
            Format::F32
        }
        texture_format => {
            return Err(unsupported_error!("an image stored as {texture_format:?}"));
        }
    })
}

/// Whether a shader reads `format` as float - a unorm, snorm or float
/// format, not an integer or depth one.
pub(super) fn samples_as_float(format: wgpu::TextureFormat) -> bool {
    matches!(
        format.sample_type(None, None),
        Some(wgpu::TextureSampleType::Float { .. })
    )
}

fn is_renderable(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
    format
        .guaranteed_format_features(features)
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
}

/// Whether a fragment shader writing `vec4f` can render into `format`: what
/// a blit into it and its mipmap generation need.
pub(super) fn renders_as_float(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
    samples_as_float(format) && is_renderable(format, features)
}

/// `spec` with `RENDER_ATTACHMENT` where its format can be rendered to.
pub(crate) fn with_render_usage_where_supported(
    spec: TextureSpec,
    features: wgpu::Features,
) -> TextureSpec {
    TextureSpec {
        usage: if is_renderable(spec.format, features) {
            spec.usage | wgpu::TextureUsages::RENDER_ATTACHMENT
        } else {
            spec.usage
        },
        ..spec
    }
}

/// A warning when converting an image from `from` to `to` loses information:
/// fewer channels, fewer bits per channel, or float to a normalized format.
pub(crate) fn narrowing_conversion(
    from: wgpu::TextureFormat,
    to: wgpu::TextureFormat,
) -> Option<Error> {
    if from == to {
        return None;
    }
    let bits_per_channel = |format: wgpu::TextureFormat| {
        Some(format.block_copy_size(None)? * 8 / u32::from(format.components()))
    };
    let fewer_channels = to.components() < from.components();
    let fewer_bits = match (bits_per_channel(from), bits_per_channel(to)) {
        (Some(from_bits), Some(to_bits)) => to_bits < from_bits,
        _ => false,
    };
    let loses_range = is_float_format(from) && !is_float_format(to);
    (fewer_channels || fewer_bits || loses_range).then(|| {
        user_error!("the image is converted from {from:?} to {to:?}, which loses information").fix(
            format!("declare {from:?} where {to:?} is declared, or feed a {to:?} image"),
        )
    })
}

/// Whether `format` stores floating-point values, unbounded unlike a
/// normalized one.
fn is_float_format(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::R16Float
            | wgpu::TextureFormat::Rg16Float
            | wgpu::TextureFormat::Rgba16Float
            | wgpu::TextureFormat::R32Float
            | wgpu::TextureFormat::Rg32Float
            | wgpu::TextureFormat::Rgba32Float
            | wgpu::TextureFormat::Rg11b10Ufloat
            | wgpu::TextureFormat::Rgb9e5Ufloat
    )
}

/// Warns, with the op's output, when `image` used as `format` goes through a
/// conversion that loses information; `doing` says what the op was doing.
pub(crate) fn warn_if_narrowing(
    ctx: &mut GpuContext,
    image: &ImageData,
    format: wgpu::TextureFormat,
    doing: impl FnOnce() -> String,
) -> Result<()> {
    if let Some(warning) = narrowing_conversion(image.format()?, format) {
        ctx.warn(warning.context(doing()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat;

    /// Every texture format an image is stored in gives back the format it stores, and that format
    /// the same texture format, for each ValueType stored in it.
    #[test]
    fn a_texture_format_and_the_format_it_stores_round_trip() {
        let four_channels = [
            TextureFormat::Rgba8Unorm,
            TextureFormat::Rgba16Unorm,
            TextureFormat::Rgba16Float,
            TextureFormat::Rgba32Float,
        ];
        let one_channel = [
            TextureFormat::R8Unorm,
            TextureFormat::R16Unorm,
            TextureFormat::R16Float,
            TextureFormat::R32Float,
        ];
        let depth = [TextureFormat::Depth16Unorm, TextureFormat::Depth32Float];
        let stored_in = [
            (ValueType::Color, &four_channels[..]),
            (ValueType::Radiance, &four_channels),
            (ValueType::Vector4, &four_channels),
            (ValueType::Direction3D, &four_channels),
            (ValueType::Position3D, &four_channels),
            (ValueType::Number, &one_channel),
            (ValueType::Percentage, &one_channel),
            (ValueType::Opacity, &one_channel),
            (ValueType::Depth, &depth),
        ];
        for (value_type, texture_formats) in stored_in {
            for &texture_format in texture_formats {
                let format = format_of_texture(texture_format).unwrap();
                assert_eq!(
                    texture_format_of(value_type, &format).unwrap(),
                    texture_format,
                    "{value_type:?} in {format:?}"
                );
            }
        }
    }

    /// A format no texture has is refused rather than widened.
    #[test]
    fn a_format_no_texture_has_is_refused() {
        assert!(texture_format_of(ValueType::Color, &Format::F64).is_err());
        assert!(texture_format_of(ValueType::Depth, &Format::UNORM8).is_err());
        assert!(format_of_texture(TextureFormat::Bgra8UnormSrgb).is_err());
    }
}

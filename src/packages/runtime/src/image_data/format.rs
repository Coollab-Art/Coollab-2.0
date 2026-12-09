use crate::prelude::*;
use slots::{Encoding, Format};

/// The texture format an image stored as `stored` is, its channels its ValueType's components:
/// one for a number, four for a colour, a 3D direction or position (padded) or a `Vector4`; a
/// depth a depth texture's. An sRGB colour stays raw in unorm bytes, never in an `*Srgb` format
/// that sampling would decode: a reader wanting linear light gets a conversion
/// (`59-Surface Color Space Handling.md`). Exact both ways with [`format_of_texture`]. Errs for a
/// pair no texture stores: a format no texture has, a ValueType no image holds.
pub fn texture_format_of(stored: &Stored) -> Result<wgpu::TextureFormat> {
    use wgpu::TextureFormat;
    let format = stored.format();
    let unsupported = || {
        unsupported_error!(
            "an image of {:?} whose pixels are stored as {format}",
            stored.value_type()
        )
    };
    if stored.encoding() == Encoding::Depth {
        return match format {
            Format::UNORM16 => Ok(TextureFormat::Depth16Unorm),
            Format::F32 => Ok(TextureFormat::Depth32Float),
            _ => Err(unsupported()),
        };
    }
    let one_channel = match stored.value_type().component_count() {
        Some(1) => true,
        Some(3 | 4) => false,
        Some(_) | None => return Err(unsupported()),
    };
    let texture_format = match (format, one_channel) {
        (Format::UNORM8, true) => TextureFormat::R8Unorm,
        (Format::UNORM16, true) => TextureFormat::R16Unorm,
        (Format::F16, true) => TextureFormat::R16Float,
        (Format::F32, true) => TextureFormat::R32Float,
        (Format::UNORM8, false) => TextureFormat::Rgba8Unorm,
        (Format::UNORM16, false) => TextureFormat::Rgba16Unorm,
        (Format::F16, false) => TextureFormat::Rgba16Float,
        (Format::F32, false) => TextureFormat::Rgba32Float,
        _ => return Err(unsupported()),
    };
    Ok(texture_format)
}

/// Every colour format [`texture_format_of`] gives, the most common first: what a blit may write.
/// A test checks none is missing.
pub(crate) const COLOR_TEXTURE_FORMATS: [wgpu::TextureFormat; 8] = [
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba16Float,
    wgpu::TextureFormat::Rgba32Float,
    wgpu::TextureFormat::Rgba16Unorm,
    wgpu::TextureFormat::R8Unorm,
    wgpu::TextureFormat::R16Float,
    wgpu::TextureFormat::R32Float,
    wgpu::TextureFormat::R16Unorm,
];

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
pub(crate) fn renders_as_float(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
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
    let fewer_channels = to.components() < from.components();
    let loses = match (format_of_texture(from), format_of_texture(to)) {
        (Ok(from), Ok(to)) => to.bits < from.bits || (from.is_float() && !to.is_float()),
        (Err(_), _) | (_, Err(_)) => false,
    };
    (fewer_channels || loses).then(|| {
        user_error!("the image is converted from {from:?} to {to:?}, which loses information").fix(
            format!("declare {from:?} where {to:?} is declared, or feed a {to:?} image"),
        )
    })
}

/// Warns, with the op's output, when `image` used as `format` goes through a
/// conversion that loses information; `doing` says what the op was doing.
pub(crate) fn warn_if_narrowing(
    ctx: &mut GpuContext,
    image: &ImageData,
    format: wgpu::TextureFormat,
    doing: impl FnOnce() -> String,
) -> Result<()> {
    if let Some(warning) = narrowing_conversion(image.texture_format()?, format) {
        ctx.warn(warning.context(doing()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::ColorSpace;
    use wgpu::TextureFormat;

    /// Every texture format an image is stored in gives back the format it stores, and that format
    /// the same texture format, for each ValueType stored in it; every image format has a
    /// texture format.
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
        let colour = Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::InRange,
            },
            AlphaEncoding::Straight,
        );
        for texture_format in four_channels {
            let format = format_of_texture(texture_format).unwrap();
            let stored = Stored::new(colour, format).unwrap();
            assert_eq!(texture_format_of(&stored).unwrap(), texture_format);
        }
        for texture_format in one_channel {
            let format = format_of_texture(texture_format).unwrap();
            let stored = Stored::new(Encoding::Percentage, format).unwrap();
            assert_eq!(texture_format_of(&stored).unwrap(), texture_format);
        }
        for texture_format in [TextureFormat::Depth16Unorm, TextureFormat::Depth32Float] {
            let format = format_of_texture(texture_format).unwrap();
            let stored = Stored::new(Encoding::Depth, format).unwrap();
            assert_eq!(texture_format_of(&stored).unwrap(), texture_format);
        }
        for format in Format::IMAGE_FORMATS {
            let stored = Stored::new(colour, format).unwrap();
            assert!(texture_format_of(&stored).is_ok(), "{format}");
        }
    }

    /// Every colour texture an image is stored in has its blitter built ahead.
    #[test]
    fn every_colour_texture_format_is_listed() {
        let colour = Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::InRange,
            },
            AlphaEncoding::Straight,
        );
        for format in Format::IMAGE_FORMATS {
            for encoding in [colour, Encoding::Percentage] {
                let Ok(stored) = Stored::new(encoding, format) else {
                    continue;
                };
                if let Ok(texture_format) = texture_format_of(&stored) {
                    assert!(
                        COLOR_TEXTURE_FORMATS.contains(&texture_format),
                        "{texture_format:?}"
                    );
                }
            }
        }
    }

    /// A format no texture has is refused rather than widened.
    #[test]
    fn a_format_no_texture_has_is_refused() {
        assert!(texture_format_of(&Stored::SRGB_F64_STRAIGHT).is_err());
        assert!(format_of_texture(TextureFormat::Bgra8UnormSrgb).is_err());
    }

    /// A float image narrowed to unorm bytes loses its range; widened, nothing.
    #[test]
    fn a_narrowing_conversion_is_warned_of() {
        assert!(
            narrowing_conversion(TextureFormat::Rgba16Float, TextureFormat::Rgba8Unorm).is_some()
        );
        assert!(
            narrowing_conversion(TextureFormat::Rgba8Unorm, TextureFormat::Rgba16Float).is_none()
        );
        assert!(
            narrowing_conversion(TextureFormat::Rgba16Float, TextureFormat::Rgba16Unorm).is_some()
        );
    }
}

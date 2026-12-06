use crate::prelude::*;

/// The texture format an image of `encoding` is stored in, which its type
/// picks the channels of: four for a colour, a direction, a position or a
/// `Vector4`, one for a number. An sRGB colour stays raw in unorm bytes,
/// never in an `*Srgb` format that sampling would decode: a reader wanting
/// linear light gets a conversion (`59-Surface Color Space Handling.md`).
/// Errs for an encoding no texture stores: a width no format has, a ValueType no
/// image holds.
pub fn texture_format_of(encoding: &Encoding) -> Result<wgpu::TextureFormat> {
    use slots::{ChannelWidth, DepthWidth, DirectionStorage, FloatWidth};
    use wgpu::TextureFormat;
    let four_channels = |width: ChannelWidth| match width {
        ChannelWidth::U8 => Some(TextureFormat::Rgba8Unorm),
        ChannelWidth::U16 => Some(TextureFormat::Rgba16Unorm),
        ChannelWidth::F16 => Some(TextureFormat::Rgba16Float),
        ChannelWidth::F32 => Some(TextureFormat::Rgba32Float),
        ChannelWidth::F64 => None,
    };
    let four_floats = |width: FloatWidth| match width {
        FloatWidth::F16 => Some(TextureFormat::Rgba16Float),
        FloatWidth::F32 => Some(TextureFormat::Rgba32Float),
        FloatWidth::F64 => None,
    };
    let format = match encoding {
        // A linear colour in 8 bits would band: `Encoding::color` refuses it.
        Encoding::Color {
            storage: ColorStorage::U8,
            space: ColorSpace::LinearSrgb,
            ..
        } => None,
        Encoding::Color { storage, .. } => four_channels(storage.width()),
        Encoding::Radiance { width, .. } | Encoding::Vector4(width) => four_floats(*width),
        Encoding::Direction3D { storage, .. } => match storage {
            DirectionStorage::Mapped(width) => four_channels(*width),
            DirectionStorage::Float(width) => four_floats(*width),
        },
        Encoding::Position3D { width, .. } => four_floats(*width),
        Encoding::Percentage(ChannelWidth::U8) | Encoding::Opacity(ChannelWidth::U8) => {
            Some(TextureFormat::R8Unorm)
        }
        Encoding::Percentage(ChannelWidth::U16) | Encoding::Opacity(ChannelWidth::U16) => {
            Some(TextureFormat::R16Unorm)
        }
        Encoding::Percentage(ChannelWidth::F16)
        | Encoding::Opacity(ChannelWidth::F16)
        | Encoding::Number(FloatWidth::F16) => {
            Some(TextureFormat::R16Float)
        }
        Encoding::Percentage(ChannelWidth::F32)
        | Encoding::Opacity(ChannelWidth::F32)
        | Encoding::Number(FloatWidth::F32) => {
            Some(TextureFormat::R32Float)
        }
        Encoding::Depth(DepthWidth::U16) => Some(TextureFormat::Depth16Unorm),
        Encoding::Depth(DepthWidth::F32) => Some(TextureFormat::Depth32Float),
        _ => None,
    };
    format.ok_or_else(|| unsupported_error!("an image whose pixels are stored as {encoding:?}"))
}

/// What a texture of `format` holds when its maker declares no more: a
/// storage texture reflected from a shader, an ISF pass's target. A
/// four-channel format is taken as a colour, the display values a shader
/// writes - sRGB with straight alpha, past 1 in a float format - and a
/// one-channel one as numbers: a maker writing anything else (a direction, a
/// position) declares it.
pub fn encoding_of_format(format: wgpu::TextureFormat) -> Result<Encoding> {
    use wgpu::TextureFormat;
    let srgb = |width| Encoding::Color {
        storage: ColorStorage::float(width, ColorRange::Overshoot),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };
    Ok(match format {
        TextureFormat::Rgba8Unorm => Encoding::SRGB_U8_STRAIGHT,
        TextureFormat::Rgba16Float => srgb(FloatWidth::F16),
        TextureFormat::Rgba32Float => srgb(FloatWidth::F32),
        TextureFormat::R8Unorm => Encoding::Percentage(ChannelWidth::U8),
        TextureFormat::R16Float => Encoding::Number(FloatWidth::F16),
        TextureFormat::R32Float => Encoding::Number(FloatWidth::F32),
        TextureFormat::Depth16Unorm => Encoding::Depth(DepthWidth::U16),
        TextureFormat::Depth32Float | TextureFormat::Depth32FloatStencil8 => {
            Encoding::Depth(DepthWidth::F32)
        }
        format => {
            return Err(unsupported_error!("an image stored as {format:?}"));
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

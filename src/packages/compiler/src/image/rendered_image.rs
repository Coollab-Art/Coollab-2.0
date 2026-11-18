use runtime::operations::wgpu::TextureFormat;
use slots::{AlphaEncoding, ColorSpace, Encoding, FloatWidth, NormalizedWidth, SimpleType, SlotType, TypeKind};
use utils::{Result, unsupported_error};

/// What a pass rendering into a colour target of `format` outputs, as a slot
/// type and its encoding, its colours in `space` with straight alpha, as a
/// shader writes them: an 8-bit unorm target only
/// holds [0, 1], so it renders an SDR image. Errors for a format no scene
/// renders its output into.
pub fn rendered_image_slot(
    format: TextureFormat,
    space: ColorSpace,
) -> Result<(SlotType, Encoding)> {
    let sdr = || SlotType::Simple(SimpleType::image(TypeKind::SdrColor).with_alpha());
    let color = |width| {
        let encoding = Encoding::Color {
            width,
            space,
            alpha: AlphaEncoding::Straight,
        };
        (SlotType::IMAGE, encoding)
    };
    Ok(match format {
        TextureFormat::Rgba8Unorm => (
            sdr(),
            Encoding::SdrColor {
                width: NormalizedWidth::U8,
                space,
                alpha: AlphaEncoding::Straight,
            },
        ),
        TextureFormat::Rgba16Float => color(FloatWidth::F16),
        TextureFormat::Rgba32Float => color(FloatWidth::F32),
        other => {
            return Err(unsupported_error!(
                "a scene rendering its image into a {other:?} target"
            ));
        }
    })
}

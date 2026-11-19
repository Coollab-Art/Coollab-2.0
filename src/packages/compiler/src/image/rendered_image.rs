use runtime::encoding_of_format;
use runtime::operations::wgpu::TextureFormat;
use slots::{Encoding, SimpleType, SlotType, TypeKind};
use utils::{Result, unsupported_error};

/// What a pass rendering into a colour target of `format` outputs, as a slot
/// type and its encoding (`encoding_of_format`): an 8-bit unorm target only
/// holds [0, 1], so it renders an SDR image. Errors for a format no scene
/// renders its output into.
pub fn rendered_image_slot(format: TextureFormat) -> Result<(SlotType, Encoding)> {
    let encoding = encoding_of_format(format)?;
    let slot_type = match encoding {
        Encoding::SdrColor { .. } => {
            SlotType::Simple(SimpleType::image(TypeKind::SdrColor).with_alpha())
        }
        Encoding::Color { .. } => SlotType::IMAGE,
        _ => {
            return Err(unsupported_error!(
                "a scene rendering its image into a {format:?} target"
            ));
        }
    };
    Ok((slot_type, encoding))
}

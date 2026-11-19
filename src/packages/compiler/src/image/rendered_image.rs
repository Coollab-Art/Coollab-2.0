use runtime::encoding_of_format;
use runtime::operations::wgpu::TextureFormat;
use slots::{Encoding, SimpleType, TypeKind};
use utils::Result;

/// What a pass rendering into a target of `format` outputs, as a slot type
/// and its encoding, which is what its format holds when its maker declares
/// no more (`encoding_of_format`): a colour, or numbers. Errors for a format
/// no scene renders its output into.
pub fn rendered_image_slot(format: TextureFormat) -> Result<(SimpleType, Encoding)> {
    let encoding = encoding_of_format(format)?;
    Ok((image_type_of(&encoding), encoding))
}

/// The type of an image stored in `encoding`: an image of its kind, a
/// colour's with alpha - an 8-bit unorm target only holds [0, 1], so it
/// renders an SDR image.
pub fn image_type_of(encoding: &Encoding) -> SimpleType {
    match encoding.kind() {
        TypeKind::Color => SimpleType::IMAGE,
        TypeKind::SdrColor => SimpleType::image(TypeKind::SdrColor).with_alpha(),
        kind => SimpleType::image(kind),
    }
}

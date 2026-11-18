use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::Encoding;
use utils::Result;

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    pub encoding: Encoding,
    /// How its pixels are stored: `texture_format_of(encoding)`, or its
    /// `*Srgb` view for a pass the hardware encodes into.
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedImage {
    /// An image of `encoding`, stored in its format.
    pub fn new(encoding: Encoding) -> Result<Self> {
        Ok(Self::stored_as(encoding, texture_format_of(&encoding)?))
    }

    /// An image of `encoding`, stored as `format`.
    pub fn stored_as(encoding: Encoding, format: wgpu::TextureFormat) -> Self {
        dtn_uninitialized_image_with_pins!({
            label: None,
            encoding,
            format,
        })
    }
}

impl_ir_node!(DtnUninitializedImage => DtyImage, UninitializedImage);

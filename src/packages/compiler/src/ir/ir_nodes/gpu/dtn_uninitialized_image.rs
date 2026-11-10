use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedImage {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_uninitialized_image_with_pins!({
            label: None,
            format,
        })
    }
}

impl_ir_node!(DtnUninitializedImage => DtyImage, UninitializedImage);

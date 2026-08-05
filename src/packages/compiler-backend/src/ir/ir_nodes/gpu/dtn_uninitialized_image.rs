use crate::ir::{DataNode, InputPin, impl_ir_node};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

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

impl_ir_node!(DtnUninitializedImage => Image, UninitializedImage);

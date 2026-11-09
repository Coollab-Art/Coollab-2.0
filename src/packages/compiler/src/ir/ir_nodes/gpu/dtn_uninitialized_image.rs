use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpUninitializedImage)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    /// What it is written through beyond what every image allows (sampling,
    /// copies, rendering): `STORAGE_BINDING` for a compute pass's target.
    pub extra_usage: wgpu::TextureUsages,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedImage {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_uninitialized_image_with_pins!({
            label: None,
            format,
            extra_usage: wgpu::TextureUsages::empty(),
        })
    }
}

impl_ir_node!(DtnUninitializedImage => DtyImage, UninitializedImage);

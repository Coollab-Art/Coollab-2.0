use crate::ir::{DataNode, InputPin, impl_ir_node};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedDepth {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_uninitialized_depth_with_pins!({
            label: None,
            format,
        })
    }
}

impl_ir_node!(DtnUninitializedDepth => Depth, UninitializedDepth);

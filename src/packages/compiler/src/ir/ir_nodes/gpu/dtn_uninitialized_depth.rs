use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpUninitializedDepth)]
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

impl_ir_node!(DtnUninitializedDepth => DtyDepthImage, UninitializedDepth);

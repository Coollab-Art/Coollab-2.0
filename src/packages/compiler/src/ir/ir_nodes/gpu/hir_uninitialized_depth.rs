use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
#[hir_node(op = OpUninitializedDepth)]
pub struct HirUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl HirUninitializedDepth {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        hir_uninitialized_depth_with_pins!({
            label: None,
            format,
        })
    }
}

impl_ir_node!(HirUninitializedDepth => DtyDepthImage, UninitializedDepth);

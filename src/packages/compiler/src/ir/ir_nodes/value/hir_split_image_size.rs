use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// An image size's width and height.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSplitImageSize)]
pub struct HirSplitImageSize {
    pub label: Option<String>,
    pub size: InputPin<DtyImageSize>,
}

impl HirSplitImageSize {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs)]
pub struct SplitImageSizeOutputs {
    pub width: OutputPin<DtyInteger>,
    pub height: OutputPin<DtyInteger>,
}

impl_ir_node!(HirSplitImageSize => outputs SplitImageSizeOutputs, SplitImageSize);

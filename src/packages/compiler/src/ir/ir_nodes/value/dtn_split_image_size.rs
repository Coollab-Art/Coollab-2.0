use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// An image size's width and height.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpSplitImageSize)]
pub struct DtnSplitImageSize {
    pub label: Option<String>,
    pub size: InputPin<DtyImageSize>,
}

impl DtnSplitImageSize {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs)]
pub struct SplitImageSizeOutputs {
    pub width: OutputPin<DtyInteger>,
    pub height: OutputPin<DtyInteger>,
}

impl_ir_node!(DtnSplitImageSize => outputs SplitImageSizeOutputs, SplitImageSize);

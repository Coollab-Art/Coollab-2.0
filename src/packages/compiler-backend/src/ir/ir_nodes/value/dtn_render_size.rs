use crate::ir::{InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use runtime::operations::prelude::*;

/// The ambient per-frame render size.
#[derive(Debug, Clone)]
pub struct DtnRenderSize;

impl DataNode for DtnRenderSize {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnRenderSize => ImageSize, RenderSize);

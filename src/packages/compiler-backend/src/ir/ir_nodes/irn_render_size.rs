use crate::ir::{InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::*;

/// The ambient per-frame render size.
#[derive(Debug, Clone)]
pub struct IrnRenderSize;

impl IrNodeView for IrnRenderSize {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnRenderSize => ImageSize, RenderSize);

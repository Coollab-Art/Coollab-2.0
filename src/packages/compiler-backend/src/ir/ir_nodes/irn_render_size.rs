use crate::ir::{ir_input_pins, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// The ambient per-frame render size.
#[derive(Debug, Clone)]
pub struct IrnRenderSize;

impl IrNodeView for IrnRenderSize {
    fn label(&self) -> Option<&str> {
        None
    }
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::ImageSize)]
    }
}

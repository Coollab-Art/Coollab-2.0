use crate::ir::{ir_input_pins, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// The ambient wall-clock date.
#[derive(Debug, Clone)]
pub struct IrnCurrentDate;

impl IrNodeView for IrnCurrentDate {
    fn label(&self) -> Option<&str> {
        None
    }
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::Date)]
    }
}

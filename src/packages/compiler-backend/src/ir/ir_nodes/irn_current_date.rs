use crate::ir::{InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::*;

/// The ambient wall-clock date.
#[derive(Debug, Clone)]
pub struct IrnCurrentDate;

impl IrNodeView for IrnCurrentDate {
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
impl_ir_node!(IrnCurrentDate => Date, CurrentDate);

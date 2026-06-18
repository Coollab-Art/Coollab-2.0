use crate::ir::{image_output, ir_input_pins, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Reads the read-side of a ping-pong texture resource.
#[derive(Debug, Clone)]
pub struct IrnPingPongRead {
    pub resource_index: ResourceIndex,
}

impl IrnPingPongRead {
    pub fn new(resource_index: ResourceIndex) -> Self {
        Self { resource_index }
    }
}

impl IrNodeView for IrnPingPongRead {
    fn label(&self) -> Option<&str> {
        None
    }
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}

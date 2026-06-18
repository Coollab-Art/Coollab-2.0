use crate::ir::{image_output, ir_input_pins, IrGraph, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// A nested graph, inlined away by `lower`. Dynamic-arity: one image input pin
/// per the inner graph's `signature_input_pins`, wired by index by the linker.
#[derive(Debug, Clone)]
pub struct IrnSubgraph {
    pub label: Option<String>,
    pub inner: Box<IrGraph>,
    pub image_inputs: Vec<IrInputPin<data_type::Image>>,
}

impl IrNodeView for IrnSubgraph {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(spread image_inputs);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}

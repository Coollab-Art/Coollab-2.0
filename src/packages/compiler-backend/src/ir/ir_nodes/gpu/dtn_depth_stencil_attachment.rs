use crate::ir::{
    ConnectInto, DataNode, InputPin, InputPinView, OutputPinSpec, connected_pin, impl_ir_node,
};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// A depth attachment: binds a depth texture and an optional clear value. With a
/// clear value the pass clears the depth at its start; without one it loads
/// (preserves) the incoming depth. See `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone, InputPins)]
pub struct DtnDepthStencilAttachment {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepth>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl DtnDepthStencilAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear the depth to `producer`'s value at the pass's start (otherwise the
    /// pass loads/preserves the incoming depth).
    pub fn set_clear_depth<P: ConnectInto<DtyFloat>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("clear_depth", producer);
        self.clear_depth = Some(pin);
        result
    }
}

impl DataNode for DtnDepthStencilAttachment {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins_impl()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins_mut_impl()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnDepthStencilAttachment => DepthStencilAttachment, DepthStencilAttachment);

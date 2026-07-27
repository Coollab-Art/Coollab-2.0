use crate::ir::{
    ConnectInto, InputPin, InputPinView, IrNodeView, IrOutputPin, connected_pin, impl_ir_node,
};
use runtime::operations::prelude::*;

/// A depth attachment: binds a depth texture and an optional clear value. With a
/// clear value the pass clears the depth at its start; without one it loads
/// (preserves) the incoming depth. See `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone, Default)]
pub struct IrnDepthStencilAttachment {
    pub label: Option<String>,
    pub input_pins: DepthStencilAttachmentPins,
}

impl IrnDepthStencilAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear the depth to `producer`'s value at the pass's start (otherwise the
    /// pass loads/preserves the incoming depth).
    pub fn set_clear_depth<P: ConnectInto<DtyFloat>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("clear_depth", producer);
        self.input_pins.clear_depth = Some(pin);
        result
    }
}

#[derive(Debug, Clone)]
pub struct DepthStencilAttachmentPins {
    pub depth: InputPin<DtyDepth>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl Default for DepthStencilAttachmentPins {
    fn default() -> Self {
        Self {
            depth: InputPin::new("depth"),
            clear_depth: None,
        }
    }
}

impl IrNodeView for IrnDepthStencilAttachment {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.input_pins.depth];
        if let Some(pin) = &self.input_pins.clear_depth {
            pins.push(pin as &dyn InputPinView);
        }
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.input_pins.depth];
        if let Some(pin) = &mut self.input_pins.clear_depth {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnDepthStencilAttachment => DepthStencilAttachment, DepthStencilAttachment);

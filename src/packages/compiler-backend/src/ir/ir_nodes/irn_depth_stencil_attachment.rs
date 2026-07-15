use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::*;

/// A depth-stencil attachment that binds an image and an optional clear depth.
#[derive(Debug, Clone, Default)]
pub struct IrnDepthStencilAttachment {
    pub label: Option<String>,
    pub input_pins: DepthStencilAttachmentPins,
}

#[derive(Debug, Clone)]
pub struct DepthStencilAttachmentPins {
    pub image: InputPin<DtyImage>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl Default for DepthStencilAttachmentPins {
    fn default() -> Self {
        Self {
            image: InputPin::new("image"),
            clear_depth: None,
        }
    }
}

impl IrNodeView for IrnDepthStencilAttachment {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.input_pins.image];
        if let Some(pin) = &self.input_pins.clear_depth {
            pins.push(pin as &dyn InputPinView);
        }
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.input_pins.image];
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

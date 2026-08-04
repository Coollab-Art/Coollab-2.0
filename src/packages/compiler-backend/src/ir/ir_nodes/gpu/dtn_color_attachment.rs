use crate::ir::{
    ConnectInto, InputPin, InputPinView, DataNode, OutputPinSpec, connected_pin, impl_ir_node,
};
use runtime::operations::prelude::*;

/// A color attachment that binds an image and an optional clear color (no clear
/// color -> the pass loads/preserves the incoming image).
#[derive(Debug, Clone, Default)]
pub struct DtnColorAttachment {
    pub label: Option<String>,
    pub input_pins: ColorAttachmentPins,
}

impl DtnColorAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear the image to `producer`'s color at the pass's start (otherwise the
    /// pass loads/preserves the incoming image).
    pub fn set_clear_color<P: ConnectInto<DtyColor>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("clear_color", producer);
        self.input_pins.clear_color = Some(pin);
        result
    }
}

#[derive(Debug, Clone)]
pub struct ColorAttachmentPins {
    pub image: InputPin<DtyImage>,
    pub clear_color: Option<InputPin<DtyColor>>,
}

impl Default for ColorAttachmentPins {
    fn default() -> Self {
        Self {
            image: InputPin::new("image"),
            clear_color: None,
        }
    }
}

impl DataNode for DtnColorAttachment {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.input_pins.image];
        if let Some(pin) = &self.input_pins.clear_color {
            pins.push(pin as &dyn InputPinView);
        }
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.input_pins.image];
        if let Some(pin) = &mut self.input_pins.clear_color {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnColorAttachment => ColorAttachment, ColorAttachment);

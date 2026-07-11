use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Uploads a multi-channel buffer (e.g. audio) to a texture so it can bind as an
/// image. The buffer-to-texture layout lives in the runtime op. See `56-ISF Audio.md`
/// and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, Default)]
pub struct IrnMultiChannelBufferToImage {
    pub label: Option<String>,
    pub input_pins: MultiChannelBufferToImagePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct MultiChannelBufferToImagePins {
    pub buffer: InputPin<dtype::MultiChannelBuffer>,
}

impl IrNodeView for IrnMultiChannelBufferToImage {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnMultiChannelBufferToImage => Image, MultiChannelBufferToImage);

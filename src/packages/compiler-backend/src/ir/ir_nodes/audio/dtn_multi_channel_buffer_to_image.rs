use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// Uploads a multi-channel buffer (e.g. audio) to a texture so it can bind as an
/// image. The buffer-to-texture layout lives in the runtime op. See `56-ISF Audio.md`
/// and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, InputPins)]
pub struct DtnMultiChannelBufferToImage {
    pub label: Option<String>,
    pub buffer: InputPin<DtyMultiChannelBuffer>,
}

impl DataNode for DtnMultiChannelBufferToImage {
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
impl_ir_node!(DtnMultiChannelBufferToImage => Image, MultiChannelBufferToImage);

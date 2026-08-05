use crate::ir::{ConnectInto, DataNode, InputPin, connected_pin, impl_ir_node};
use runtime::operations::prelude::*;

/// A color attachment that binds an image and an optional clear color (no clear
/// color -> the pass loads/preserves the incoming image).
#[derive(Debug, Clone, DataNode)]
pub struct DtnColorAttachment {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub clear_color: Option<InputPin<DtyColor>>,
}

impl DtnColorAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear the image to `producer`'s color at the pass's start (otherwise the
    /// pass loads/preserves the incoming image).
    pub fn set_clear_color<P: ConnectInto<DtyColor>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("clear_color", producer);
        self.clear_color = Some(pin);
        result
    }
}

impl_ir_node!(DtnColorAttachment => ColorAttachment, ColorAttachment);

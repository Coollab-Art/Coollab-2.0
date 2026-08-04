use crate::ir::{InputPin, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// For deliberate, in-graph resizing to a chosen resolution. NOT how the graph
/// output is fit to the requested render size - the runtime does that at the
/// output boundary. See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone, Default)]
pub struct IrnResizeImage {
    pub label: Option<String>,
    pub input_pins: ResizeImagePins,
}

impl IrnResizeImage {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct ResizeImagePins {
    pub image: InputPin<DtyImage>,
    pub placement: InputPin<DtyResizePlacement>,
    pub filter: InputPin<DtyInterpolationFilter>,
    pub target_size: InputPin<DtyImageSize>,
}

impl DataNode for IrnResizeImage {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnResizeImage => Image, ResizeImage);

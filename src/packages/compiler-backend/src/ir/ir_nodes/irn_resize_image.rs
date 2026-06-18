use crate::ir::{image_output, ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// For deliberate, in-graph resizing to a chosen resolution. NOT how the graph
/// output is fit to the requested render size - the runtime does that at the
/// output boundary. See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone)]
pub struct IrnResizeImage {
    pub label: Option<String>,
    pub image: IrInputPin<data_type::Image>,
    pub placement: IrInputPin<data_type::Enum>,
    pub filter: IrInputPin<data_type::Enum>,
    pub target_size: IrInputPin<data_type::ImageSize>,
}

impl IrnResizeImage {
    pub fn new() -> Self {
        Self {
            label: None,
            image: IrInputPin::new("image"),
            placement: IrInputPin::new("placement"),
            filter: IrInputPin::new("filter"),
            target_size: IrInputPin::new("target_size"),
        }
    }
}

impl Default for IrnResizeImage {
    fn default() -> Self {
        Self::new()
    }
}

impl IrNodeView for IrnResizeImage {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(image, placement, filter, target_size);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}

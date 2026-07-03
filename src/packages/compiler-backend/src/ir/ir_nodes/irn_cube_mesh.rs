use crate::ir::{InputPinView, IrInputPin, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Generates a cube mesh according the the scale parameter. Default scale is 1.0.
#[derive(Debug, Clone)]
pub struct IrnCubeMesh {
    pub label: Option<String>,
    pub input_pins: CubeMeshPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct CubeMeshPins {
    pub scale: IrInputPin<dtype::Float>,
}

impl IrnCubeMesh {
    pub fn new() -> Self {
        Self {
            label: None,
            input_pins: CubeMeshPins::default(),
        }
    }
}

impl IrNodeView for IrnCubeMesh {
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
impl_ir_node!(IrnCubeMesh => Mesh, CubeMesh);

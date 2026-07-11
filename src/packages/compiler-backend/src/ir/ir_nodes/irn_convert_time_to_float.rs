use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// The dedicated `Time -> Float` conversion node: extracts a `component` of its
/// `Time` input in a `unit`. See `120-Convert Redesign.md`.
#[derive(Debug, Clone)]
pub struct IrnConvertTimeToFloat {
    pub label: Option<String>,
    pub component: TimeComponent,
    pub unit: TimeUnit,
    pub input_pins: ConvertTimeToFloatPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct ConvertTimeToFloatPins {
    pub time: InputPin<dtype::Time>,
}

impl IrnConvertTimeToFloat {
    pub fn new(component: TimeComponent, unit: TimeUnit) -> Self {
        Self {
            label: None,
            component,
            unit,
            input_pins: ConvertTimeToFloatPins::default(),
        }
    }
}

impl IrNodeView for IrnConvertTimeToFloat {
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
impl_ir_node!(IrnConvertTimeToFloat => Float, ConvertTimeToFloat);

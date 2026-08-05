use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// The dedicated `Time -> Float` conversion node: extracts a `component` of its
/// `Time` input in a `unit`. See `120-Convert Redesign.md`.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnConvertTimeToFloat {
    pub label: Option<String>,
    pub component: TimeComponent,
    pub unit: TimeUnit,
    pub time: InputPin<DtyTime>,
}

impl DtnConvertTimeToFloat {
    pub fn new(component: TimeComponent, unit: TimeUnit) -> Self {
        Self {
            time: InputPin::new("time"),
            label: None,
            component,
            unit,
        }
    }
}

impl DataNode for DtnConvertTimeToFloat {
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
impl_ir_node!(DtnConvertTimeToFloat => Float, ConvertTimeToFloat);

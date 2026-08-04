use crate::ir::{InputPin, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Produces a flat single-color image (also the magenta unwired-pin fallback).
/// The color is a `Pin<Color>` so it can be driven by a variable or another
/// node; see `88-DtnFlatColor Color Pin.md`. The `size` pin (normally fed by
/// `DtnRenderSize`) sizes the image so it fills its target rather than being
/// letterboxed at the output boundary; see `103-FlatColor Output Size Pin.md`.
#[derive(Debug, Clone, Default)]
pub struct DtnFlatColor {
    pub label: Option<String>,
    pub input_pins: FlatColorPins,
}

impl DtnFlatColor {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct FlatColorPins {
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
}

impl DataNode for DtnFlatColor {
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
impl_ir_node!(DtnFlatColor => Image, FlatColor);

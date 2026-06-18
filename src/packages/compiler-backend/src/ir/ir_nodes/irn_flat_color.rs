use crate::ir::{image_output, ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Produces a flat single-color image (also the magenta unwired-pin fallback).
/// The color is a `Pin<Color>` so it can be driven by a variable or another
/// node; see `88-IrnFlatColor Color Pin.md`.
#[derive(Debug, Clone)]
pub struct IrnFlatColor {
    pub label: Option<String>,
    pub color: IrInputPin<data_type::Color>,
}

impl IrnFlatColor {
    pub fn new() -> Self {
        Self {
            label: None,
            color: IrInputPin::new("color"),
        }
    }
}

impl Default for IrnFlatColor {
    fn default() -> Self {
        Self::new()
    }
}

impl IrNodeView for IrnFlatColor {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(color);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}

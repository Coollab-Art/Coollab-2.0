// See `90-DtnLoadImage Path Pin and Preload Context.md` and `60-Lock Contention and Image Preloading.md`

use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// Loads an image from disk into a GPU texture. Hot-reloads on disk changes
/// when `is_hot_reloaded` is set.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnLoadImage {
    pub label: Option<String>,
    // TODO(DtnLoadImage) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    pub path: InputPin<DtyPath>,
}

#[allow(clippy::derivable_impls)]
impl Default for DtnLoadImage {
    fn default() -> Self {
        Self {
            path: InputPin::new("path"),
            label: None,
            is_hot_reloaded: false,
        }
    }
}

impl DtnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DataNode for DtnLoadImage {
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
impl_ir_node!(DtnLoadImage => Image, LoadImage);

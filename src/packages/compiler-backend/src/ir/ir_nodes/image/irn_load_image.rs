// See `90-IrnLoadImage Path Pin and Preload Context.md` and `60-Lock Contention and Image Preloading.md`

use crate::ir::{InputPin, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Loads an image from disk into a GPU texture. Hot-reloads on disk changes
/// when `is_hot_reloaded` is set.
#[derive(Debug, Clone)]
pub struct IrnLoadImage {
    pub label: Option<String>,
    // TODO(IrnLoadImage) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    pub input_pins: LoadImagePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct LoadImagePins {
    pub path: InputPin<DtyPath>,
}

#[allow(clippy::derivable_impls)]
impl Default for IrnLoadImage {
    fn default() -> Self {
        Self {
            label: None,
            is_hot_reloaded: false,
            input_pins: LoadImagePins::default(),
        }
    }
}

impl IrnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DataNode for IrnLoadImage {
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
impl_ir_node!(IrnLoadImage => Image, LoadImage);

// See `90-IrnLoadImage Path Pin and Preload Context.md` and `60-Lock Contention and Image Preloading.md`

use crate::ir::{image_output, ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Loads an image from disk into a GPU texture. Hot-reloads on disk changes
/// when `is_hot_reloaded` is set.
#[derive(Debug, Clone)]
pub struct IrnLoadImage {
    pub label: Option<String>,
    // TODO(IrnLoadImage) option to choose if we hot reload or not; default "Only in Preview".
    pub path: IrInputPin<data_type::Path>,
    pub is_hot_reloaded: bool,
}

impl IrnLoadImage {
    pub fn new(is_hot_reloaded: bool) -> Self {
        Self {
            label: None,
            path: IrInputPin::new("path"),
            is_hot_reloaded,
        }
    }
}

impl IrNodeView for IrnLoadImage {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(path);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}

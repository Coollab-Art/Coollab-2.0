use crate::ir::{InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::*;
use std::sync::Arc;

/// Loads an image from an in-memory byte buffer (e.g. PNG/JPEG bytes from an embedded GLTF texture).
#[derive(Debug, Clone)]
pub struct IrnLoadImageFromMemory {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

#[allow(clippy::derivable_impls)]
impl Default for IrnLoadImageFromMemory {
    fn default() -> Self {
        Self {
            label: None,
            data: Arc::new(Vec::new()),
        }
    }
}

impl IrnLoadImageFromMemory {
    pub fn new() -> Self {
        Self::default()
    }
}

impl IrNodeView for IrnLoadImageFromMemory {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnLoadImageFromMemory => Image, LoadImageFromMemory);

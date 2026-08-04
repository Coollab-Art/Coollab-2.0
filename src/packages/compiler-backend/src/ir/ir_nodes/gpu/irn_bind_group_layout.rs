use crate::ir::{BindGroupLayout, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use runtime::operations::prelude::*;

/// The layout shape is build-time config (the frontend reflects it from the shader's declared
/// globals - changing it means a different binding interface, i.e. a graph
/// recompile); the entries keep their shader-side names, which lowering
/// `IrnBindGroup` resolves against. See `115-Bind Groups and Layouts as IR Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnBindGroupLayout {
    pub label: Option<String>,
    pub layout: BindGroupLayout,
}

impl DataNode for IrnBindGroupLayout {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnBindGroupLayout => BindGroupLayout, BindGroupLayout);

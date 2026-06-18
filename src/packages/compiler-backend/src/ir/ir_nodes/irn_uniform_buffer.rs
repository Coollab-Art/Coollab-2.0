use crate::ir::{ir_input_pins, ErasedValuePin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// A single uniform buffer, which may be shared between several render passes.
/// Its fields are value pins, each plugged into a value-producing node
/// (`IrnVariable`, `IrnTime`, `IrnRenderSizeExpression`, ...). The backend
/// computes their std140 byte layout at lowering. See
/// `6-Uniform Buffer as Operation.md` and `95-Uniform Buffer Pins and Backend Layout.md`.
#[derive(Debug, Clone)]
pub struct IrnUniformBuffer {
    pub label: Option<String>,
    pub uniforms: Vec<ErasedValuePin>,
}

impl IrNodeView for IrnUniformBuffer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(spread uniforms);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("uniforms", DataType::UniformBuffer)]
    }
}

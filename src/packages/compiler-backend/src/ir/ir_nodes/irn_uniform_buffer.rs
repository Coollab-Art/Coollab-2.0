use crate::ir::{impl_ir_node, ErasedValuePin, InputPinView, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// A single uniform buffer, which may be shared between several render passes.
/// Its fields are value pins, each plugged into a value-producing node
/// (`IrnVariable`, `IrnTime`, `IrnRenderSizeExpression`, ...). The backend
/// computes their std140 byte layout at lowering. See
/// `6-Uniform Buffer as Operation.md` and `95-Uniform Buffer Pins and Backend Layout.md`.
#[derive(Debug, Clone)]
pub struct IrnUniformBuffer {
    pub label: Option<String>,
    /// Dynamic-arity: each field is a value pin, so the pins are a `Vec`, not a
    /// `#[derive(IrInputPins)]` sub-struct.
    pub uniforms: Vec<ErasedValuePin>,
}

impl IrNodeView for IrnUniformBuffer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.uniforms
            .iter()
            .map(|pin| pin as &dyn InputPinView)
            .collect()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.uniforms
            .iter_mut()
            .map(|pin| pin as &mut dyn InputPinView)
            .collect()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnUniformBuffer => UniformBuffer, UniformBuffer);

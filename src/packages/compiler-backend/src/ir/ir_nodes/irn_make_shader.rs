use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Compiles one shader stage into a reusable shader module. Every input is a pin:
/// `code` from a constant (static) or a `String` variable (live coding),
/// `language`/`stage` from constant enums, `entry_point` from a constant string.
/// Outputs a `Shader` for `IrnMakeRenderPipeline` to link. See
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, Default)]
pub struct IrnMakeShader {
    pub label: Option<String>,
    pub input_pins: MakeShaderPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct MakeShaderPins {
    pub code: IrInputPin<dtype::String>,
    pub language: IrInputPin<dtype::Enum>,
    pub stage: IrInputPin<dtype::Enum>,
    pub entry_point: IrInputPin<dtype::String>,
}

impl IrNodeView for IrnMakeShader {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnMakeShader => Shader, MakeShader);

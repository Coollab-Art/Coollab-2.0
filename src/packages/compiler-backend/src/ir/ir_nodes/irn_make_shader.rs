use crate::ir::{ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Compiles one shader stage into a reusable shader module. Every input is a pin:
/// `code` from a constant (static) or a `String` variable (live coding),
/// `language`/`stage` from constant enums, `entry_point` from a constant string.
/// Outputs a `Shader` for `IrnMakeRenderPipeline` to link. See
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnMakeShader {
    pub label: Option<String>,
    pub code: IrInputPin<dtype::String>,
    pub language: IrInputPin<dtype::Enum>,
    pub stage: IrInputPin<dtype::Enum>,
    pub entry_point: IrInputPin<dtype::String>,
}

impl IrnMakeShader {
    pub fn new() -> Self {
        Self {
            label: None,
            code: IrInputPin::new("code"),
            language: IrInputPin::new("language"),
            stage: IrInputPin::new("stage"),
            entry_point: IrInputPin::new("entry_point"),
        }
    }
}

impl Default for IrnMakeShader {
    fn default() -> Self {
        Self::new()
    }
}

impl IrNodeView for IrnMakeShader {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(code, language, stage, entry_point);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::Shader)]
    }
}

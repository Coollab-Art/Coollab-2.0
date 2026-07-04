use crate::ir::{impl_ir_node, InputPinView, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Compiles one shader stage into a reusable shader module. All fields are
/// build-time config - a runtime-varying source is intentionally
/// unrepresentable; changing a shader (code or interface) goes through a
/// frontend recompile of the graph. Outputs a `Shader` for `IrnRenderPipeline`
/// to link. See `109-Baked Shader Source.md` and
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnShaderModule {
    pub label: Option<String>,
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl IrnShaderModule {
    pub fn new(
        code: impl Into<String>,
        language: ShaderLanguage,
        stage: ShaderStage,
        entry_point: impl Into<String>,
    ) -> Self {
        Self {
            label: None,
            code: code.into(),
            language,
            stage,
            entry_point: entry_point.into(),
        }
    }

    /// A WGSL module with the `main` entry point - what the GLSL -> naga -> WGSL
    /// pipeline emits.
    pub fn wgsl(code: impl Into<String>, stage: ShaderStage) -> Self {
        Self::new(code, ShaderLanguage::Wgsl, stage, "main")
    }
}

impl IrNodeView for IrnShaderModule {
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
impl_ir_node!(boxed IrnShaderModule => Shader, ShaderModule);

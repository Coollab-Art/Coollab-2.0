use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// Compiles one shader stage into a reusable shader module. All fields are
/// build-time config - a runtime-varying source is intentionally
/// unrepresentable; changing a shader (code or interface) goes through a
/// frontend recompile of the graph. Outputs a `Shader` for `DtnRenderPipeline`
/// to link. See `109-Baked Shader Source.md` and
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnShaderModule {
    pub label: Option<String>,
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl DtnShaderModule {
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

impl_ir_node!(boxed DtnShaderModule => Shader, ShaderModule);

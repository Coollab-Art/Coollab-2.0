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
#[data_node(op = OpShaderModule)]
pub struct DtnShaderModule {
    pub label: Option<String>,
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl DtnShaderModule {
    /// A WGSL module with the `main` entry point - what the GLSL -> naga -> WGSL
    /// pipeline emits. Another language or entry point is a struct literal away;
    /// there is deliberately no general constructor.
    pub fn wgsl(code: impl Into<String>, stage: ShaderStage) -> Self {
        Self {
            label: None,
            code: code.into(),
            language: ShaderLanguage::Wgsl,
            stage,
            entry_point: "main".to_owned(),
        }
    }
}

impl_ir_node!(boxed DtnShaderModule => DtyShader, ShaderModule);

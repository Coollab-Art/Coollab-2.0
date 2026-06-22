/// The source language a `MakeShader` node compiles from. These are the
/// GPU-ready languages the runtime can hand to wgpu directly; converting
/// OpenGL-GLSL/ISF/HLSL into one of these stays a frontend/transform concern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, values::EnumValueBridge)]
pub enum ShaderLanguage {
    Wgsl,
    /// Vulkan-dialect GLSL (explicit `layout(set=, binding=)`). Not compiled yet
    /// - it needs wgpu's `glsl` feature or a frontend naga pass.
    VulkanGlsl,
}

/// Which pipeline stage a shader module is used for. Only meaningful when the
/// source language needs the stage to compile (GLSL); WGSL carries it in the
/// entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, values::EnumValueBridge)]
pub enum ShaderStage {
    Vertex,
    Fragment,
}

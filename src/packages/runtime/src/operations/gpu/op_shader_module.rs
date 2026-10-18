use crate::operations::gpu::shader::{ShaderLanguage, ShaderStage};
use crate::prelude::*;
use std::borrow::Cow;

/// Compiles one shader stage into a `wgpu::ShaderModule`. All fields are
/// build-time config, so the module compiles exactly once per sequence; the
/// module flows out as `Data::Shader` for `OpRenderPipeline` to link. See
/// `109-Baked Shader Source.md` and `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct OpShaderModuleDesc {
    pub label: Option<String>,
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl OpShaderModuleDesc {
    /// No pins - all config is baked.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

pub type OpShaderModule = OpShaderModuleDesc;

impl Operation for OpShaderModule {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ShaderModule")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let source = match self.language {
            ShaderLanguage::Wgsl => wgpu::ShaderSource::Wgsl(Cow::Borrowed(&self.code)),
            // TODO(Shader) Wire Vulkan-GLSL: compile GLSL -> naga -> ShaderSource
            // once the naga fork is bumped to match wgpu's naga (the frontend's
            // `glsl` module would move into the runtime). `stage` feeds that path.
            // See `101-MakeShader and MakeRenderPipeline Nodes.md`.
            ShaderLanguage::VulkanGlsl => {
                return Err(user_error!(
                    "Vulkan-GLSL shader compilation is not supported yet; provide WGSL"
                ));
            }
        };

        let module = make_shader_module(ctx.wgpu, source)?;
        Ok(vec![Data::Shader(Arc::new(CompiledShader {
            module,
            entry_point: self.entry_point.clone(),
        }))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        // Everything affecting the output is baked config, immutable for this
        // op instance's lifetime.
        Ok(OpVersion::NeverChanges)
    }
}

/// Captures wgpu's async errors, which `create_shader_module` alone
/// would not surface (see `27-Wgpu Error Handling.md`).
// TODO(Runtime) Built on the UI thread, at the first render after each recompile - 100ms+ for a big graph, seconds with DX12's shader compiler. Build it while instantiating, inside the compile task (the vault's `Graph Warm-Up.md`).
fn make_shader_module(ctx: &WgpuContext, source: wgpu::ShaderSource) -> Result<wgpu::ShaderModule> {
    ctx.catch_errors("compile shader", || {
        ctx.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source,
            })
    })
}

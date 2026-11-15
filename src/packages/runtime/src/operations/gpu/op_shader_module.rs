use crate::operations::gpu::shader::{ShaderLanguage, ShaderStage};
use crate::prelude::*;
use std::borrow::Cow;

/// Compiles one shader stage into a `wgpu::ShaderModule`, at instantiation (its
/// config is all baked). See `109-Baked Shader Source.md` and
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpShaderModule {
    pub label: Option<String>,
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl Execute for OpShaderModule {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let source = match self.language {
            ShaderLanguage::Wgsl => wgpu::ShaderSource::Wgsl(Cow::Borrowed(&self.code)),
            // TODO(Shader) Wire Vulkan-GLSL: compile GLSL -> naga -> ShaderSource
            // once the naga fork is bumped to match wgpu's naga (the frontend's
            // `glsl` module would move into the runtime). `stage` feeds that path.
            // See `101-MakeShader and MakeRenderPipeline Nodes.md`.
            ShaderLanguage::VulkanGlsl => {
                return Err(unsupported_error!("Vulkan-GLSL shaders").fix("write it in WGSL"));
            }
        };

        let module = make_shader_module(ctx.shared.gpu, self.label.as_deref(), source)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Shader(Arc::new(
            CompiledShader {
                module,
                entry_point: self.entry_point.clone(),
            },
        ))]))
    }
}

impl OpTraits for OpShaderModule {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// Captures wgpu's async errors, which `create_shader_module` alone
/// would not surface (see `27-Wgpu Error Handling.md`).
fn make_shader_module(
    gpu: &GpuDevice,
    label: Option<&str>,
    source: wgpu::ShaderSource,
) -> Result<wgpu::ShaderModule> {
    gpu.catch_errors("compile shader", || {
        gpu.device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label, source })
    })
}

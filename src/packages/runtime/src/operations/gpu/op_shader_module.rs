use crate::gpu::shader_module::create_shader_module;
use crate::operations::gpu::shader::{ShaderLanguage, ShaderStage};
use crate::prelude::*;

/// Compiles one shader stage into a `wgpu::ShaderModule`, at instantiation (its
/// config is all baked). See `109-Baked Shader Source.md` and
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpShaderModule {
    pub code: String,
    pub language: ShaderLanguage,
    pub stage: ShaderStage,
    pub entry_point: String,
}

impl Execute for OpShaderModule {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let label = ctx.op_label()?;
        // TODO(Shader) Wire Vulkan-GLSL: compile GLSL -> naga -> ShaderSource
        // once the naga fork is bumped to match wgpu's naga (the frontend's
        // `glsl` module would move into the runtime). `stage` feeds that path.
        // See `101-MakeShader and MakeRenderPipeline Nodes.md`.
        let ShaderLanguage::Wgsl = self.language else {
            return Err(unsupported_error!("Vulkan-GLSL shaders").fix("write it in WGSL"));
        };

        // `catch_errors` surfaces wgpu's validation errors, which wgpu reports asynchronously
        // rather than through a `Result` (see `27-Wgpu Error Handling.md`).
        let gpu = ctx.shared.gpu;
        let module = gpu.catch_errors("compile shader", || {
            create_shader_module(&gpu.device, label, &self.code)
        })??;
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
        output_types: || Some(vec![DtyShader::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

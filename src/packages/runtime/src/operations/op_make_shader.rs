use crate::gpu::render_pipeline::make_shader_module;
use crate::operations::shader::{ShaderLanguage, ShaderStage};
use crate::prelude::*;
use std::borrow::Cow;
use values::prelude::{EnumValueBridge, StringValue, Value};

/// Compiles one shader stage into a `wgpu::ShaderModule`. A pure operation: its
/// source/language/stage/entry-point are input pins, so a constant-fed shader
/// compiles once (stable version, executor skips re-exec) and a variable-fed one
/// recompiles on change. The module flows out as `Data::Shader` for
/// `OpMakeRenderPipeline` to link. See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct OpMakeShaderDesc {
    pub label: Option<String>,
    pub code: InputPin<dtype::String>,
    pub language: InputPin<dtype::Enum>,
    pub stage: InputPin<dtype::Enum>,
    pub entry_point: InputPin<dtype::String>,
}

impl OpMakeShaderDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.code.from,
            self.language.from,
            self.stage.from,
            self.entry_point.from,
        ]
    }
}

#[derive(Debug)]
pub struct OpMakeShader {
    desc: OpMakeShaderDesc,
}

impl OpMakeShader {
    pub fn new(desc: &OpMakeShaderDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

fn resolve_string(ctx: &GpuContext, pin: InputPin<dtype::String>) -> Result<String> {
    match ctx.resolve_value(pin.from)? {
        Value::String(StringValue(string)) => Ok(string),
        value => Err(format!("MakeShader: expected a String pin, got {value:?}").into()),
    }
}

fn resolve_enum<T: EnumValueBridge>(ctx: &GpuContext, pin: InputPin<dtype::Enum>) -> Result<T> {
    let value = ctx.resolve_value(pin.from)?;
    T::from_value(&value).map_err(|e| format!("MakeShader: {e}").into())
}

impl Operation for OpMakeShader {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("MakeShader")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let code = resolve_string(ctx, self.desc.code)?;
        let language: ShaderLanguage = resolve_enum(ctx, self.desc.language)?;
        let stage: ShaderStage = resolve_enum(ctx, self.desc.stage)?;
        let entry_point = resolve_string(ctx, self.desc.entry_point)?;

        let source = match language {
            ShaderLanguage::Wgsl => wgpu::ShaderSource::Wgsl(Cow::Owned(code)),
            // TODO(Shader) Wire Vulkan-GLSL: compile GLSL -> naga -> ShaderSource
            // once the naga fork is bumped to match wgpu's naga (the frontend's
            // `glsl` module would move into the runtime). `stage` feeds that path.
            // See `101-MakeShader and MakeRenderPipeline Nodes.md`.
            ShaderLanguage::VulkanGlsl => {
                let _ = stage;
                return Err(
                    "Vulkan-GLSL shader compilation is not supported yet; provide WGSL".into(),
                );
            }
        };

        let module = make_shader_module(ctx.wgpu, source)?;
        Ok(Data::Shader(Arc::new(CompiledShader {
            module,
            entry_point,
        })))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}

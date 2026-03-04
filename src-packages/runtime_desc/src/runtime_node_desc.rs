use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct RtnTransparentDesc {
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RtnUniformBufferDesc {
    pub label: Option<String>,
    pub size: u32,
    pub uniforms: Vec<UniformDesc>,
}

#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Offset inside the buffer to send to the GPU
    pub offset: u32,
    pub source: UniformSourceDesc,
}

#[derive(Debug, Clone)]
pub enum UniformSourceDesc {
    BlackboardVariable { id: String },
    RuntimeInternalVariable { id: String }, // TODO IDs should be int not string
    RuntimeNode { id: RuntimeNodeId },
    RenderSize(RenderSizeDesc),
}

#[derive(Debug, Clone)]
pub enum RuntimeNodeDesc {
    FullscreenShader(RtnFullscreenShaderDesc),
    LoadImage(RtnLoadImageDesc),
    Transparent(RtnTransparentDesc),
    UniformBuffer(RtnUniformBufferDesc),
}

#[derive(Debug, Clone)]
pub struct RtnFullscreenShaderDesc {
    pub label: Option<String>,
    pub pipeline: FullscreenPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub output_size: RenderSizeDesc,
}

impl RuntimeNodeDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            RuntimeNodeDesc::FullscreenShader(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::LoadImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Transparent(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::UniformBuffer(desc) => desc.label.as_deref(),
        }
    }

    pub fn nodes_we_depend_on(&self) -> Vec<RuntimeNodeId> {
        match self {
            RuntimeNodeDesc::FullscreenShader(desc) => {
                let mut deps = Vec::new();
                for bg in &desc.bind_groups {
                    bg.collect_nodes_we_depend_on(&mut deps);
                }
                deps
            }
            RuntimeNodeDesc::UniformBuffer(desc) => {
                let mut deps = Vec::new();
                for uniform in &desc.uniforms {
                    if let UniformSourceDesc::RuntimeNode { id } = &uniform.source {
                        deps.push(id.clone());
                    }
                }
                deps
            }
            RuntimeNodeDesc::LoadImage(_) | RuntimeNodeDesc::Transparent(_) => vec![],
        }
    }
}

#[derive(Debug, Clone)]
pub struct RtnLoadImageDesc {
    pub label: Option<String>,
    // TODO The "load image" node should have an option to choose if we hot reload or not. By default it should be "Only in Preview", so that when exporting a final project we don't spend time checking
    pub path: PathBuf, // TODO should be a Variable, so that we can change it with OSC at runtime
    pub is_hot_reloaded: bool,
}

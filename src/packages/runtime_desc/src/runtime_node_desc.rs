use crate::prelude::*;
use variables::prelude::VariableId;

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

/// Internal variables managed by the Runtime (not exposed to the user).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InternalVariableId {
    DeltaTime,
    FrameIndex,
}

#[derive(Debug, Clone)]
pub enum UniformSourceDesc {
    BlackboardVariable { id: VariableId },
    InternalVariable(InternalVariableId),
    RuntimeNode { index: RuntimeNodeIndex },
    RenderSize(RenderSizeDesc),
}

/// See `Resize Node in RuntimeGraph.md`
#[derive(Debug, Clone)]
pub struct RtnResizeToRenderSizeDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
    pub behaviour: ResizeBehaviour,
}

/// See `Switcher Node Architecture.md`
#[derive(Debug, Clone)]
pub struct RtnSwitcherDesc {
    pub label: Option<String>,
    pub subgraphs: Vec<RuntimeGraphDesc>,
    pub active_subgraph_variable_id: VariableId,
}

#[derive(Debug, Clone)]
pub enum RuntimeNodeDesc {
    RenderPass(RtnRenderPassDesc),
    LoadImage(RtnLoadImageDesc),
    UniformBuffer(RtnUniformBufferDesc),
    ResizeToRenderSize(RtnResizeToRenderSizeDesc),
    Switcher(RtnSwitcherDesc),
}

#[derive(Debug, Clone)]
pub struct RtnRenderPassDesc {
    pub label: Option<String>,
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub output_size: RenderSizeDesc,
}

impl RuntimeNodeDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            RuntimeNodeDesc::RenderPass(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::LoadImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::UniformBuffer(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::ResizeToRenderSize(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Switcher(desc) => desc.label.as_deref(),
        }
    }

    pub fn nodes_we_depend_on(&self) -> Vec<RuntimeNodeIndex> {
        match self {
            RuntimeNodeDesc::RenderPass(desc) => {
                let mut deps = Vec::new();
                for bind_group in &desc.bind_groups {
                    bind_group.collect_nodes_we_depend_on(&mut deps);
                }
                deps
            }
            RuntimeNodeDesc::UniformBuffer(desc) => {
                let mut deps = Vec::new();
                for uniform in &desc.uniforms {
                    if let UniformSourceDesc::RuntimeNode { index } = &uniform.source {
                        deps.push(*index);
                    }
                }
                deps
            }
            RuntimeNodeDesc::LoadImage(_) => vec![],
            RuntimeNodeDesc::ResizeToRenderSize(desc) => vec![desc.input_node],
            RuntimeNodeDesc::Switcher(_) => vec![],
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

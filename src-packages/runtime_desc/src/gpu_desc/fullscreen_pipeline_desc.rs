use crate::prelude::*;
pub use wgpu::ShaderSource;

#[derive(Debug, Clone)]
pub struct FullscreenPipelineDesc {
    pub fragment_source: ShaderSource<'static>, // We use 'static to simplify using FullscreenPipelineDesc: we force to always own the data, so we don't need to add a lifetime annotation to FullscreenPipelineDesc
    pub entry_point: Option<&'static str>,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>, // TODO remove that explanation: Just the info we need to create the pipeline, so we give the bind group layout, but not the content of the bind groups themselves: the content will be determined by the runtime node and the nodes it is connected to
}

use crate::prelude::*;
pub use wgpu::ShaderSource;

#[derive(Debug, Clone)]
pub struct RenderPipelineDesc {
    // NB/HACK(RuntimeDesc) We use 'static to simplify using RenderPipelineDesc: we force to always own the data, so we don't need to add a lifetime annotation to RenderPipelineDesc
    pub vertex_source: ShaderSource<'static>,
    pub vertex_entry_point: Option<&'static str>,
    pub vertex_count: u32,
    pub fragment_source: ShaderSource<'static>,
    pub fragment_entry_point: Option<&'static str>,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>,
}

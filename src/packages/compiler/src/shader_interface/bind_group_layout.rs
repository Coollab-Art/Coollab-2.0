use crate::ir::TextureSampling;
use runtime::operations::wgpu;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BindGroupLayout {
    pub entries: Vec<BindGroupLayoutEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BindGroupLayoutEntry {
    pub name: String,
    pub entry: wgpu::BindGroupLayoutEntry,
    /// How the shader reads its levels, for a color texture it samples.
    pub sampling: TextureSampling,
}

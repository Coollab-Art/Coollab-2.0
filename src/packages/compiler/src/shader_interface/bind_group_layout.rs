use crate::ir::TextureSampling;
use runtime::operations::wgpu;
use slots::Encoding;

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
    /// What a storage buffer's array holds; `None` for any other binding.
    pub buffer_element: Option<Encoding>,
}

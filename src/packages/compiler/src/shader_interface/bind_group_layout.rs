use crate::ir::{StorageContent, TextureSampling};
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
    /// What a storage binding holds; `None` for any other binding.
    pub storage: Option<StorageContent>,
    /// Whether a stage reads its `arrayLength`, for a storage array.
    pub length_read: bool,
}

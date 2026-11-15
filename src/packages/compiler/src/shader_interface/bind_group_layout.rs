use runtime::operations::wgpu;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BindGroupLayout {
    pub entries: Vec<BindGroupLayoutEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BindGroupLayoutEntry {
    pub name: String,
    pub entry: wgpu::BindGroupLayoutEntry,
    /// For a texture, the samplers the shader samples it with at a level that
    /// may be above 0, by name: it reads its mips through them. Empty for
    /// anything else.
    pub reads_mips_through: Vec<String>,
}

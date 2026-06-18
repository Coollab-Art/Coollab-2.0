#[derive(Debug, Clone)]
pub enum BindGroupLayoutEntryDesc {
    UniformBuffer,
    Texture2D,
}

#[derive(Debug, Clone)]
pub struct BindGroupLayoutDesc {
    pub entries: Vec<BindGroupLayoutEntryDesc>,
}

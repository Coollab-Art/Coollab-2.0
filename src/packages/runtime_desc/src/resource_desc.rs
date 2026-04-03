/// Description of a persistent resource owned by the Runtime.
/// Resources live across frames and are referenced by nodes via ResourceIndex.
#[derive(Debug, Clone)]
pub enum ResourceDesc {
    PingPongTexture(PingPongTextureDesc),
}

#[derive(Debug, Clone)]
pub struct PingPongTextureDesc {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
}

impl ResourceDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            ResourceDesc::PingPongTexture(desc) => desc.label.as_deref(),
        }
    }
}

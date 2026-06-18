/// A resource the Runtime owns and keeps alive across frames; nodes reference
/// it via `ResourceIndex`.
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

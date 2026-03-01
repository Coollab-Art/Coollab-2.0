/// Description of a persistent resource owned by the Runtime.
/// Resources live across frames and are referenced by nodes via ResourceId.
#[derive(Debug, Clone)]
pub enum ResourceDesc {
    PingPongTexture(PingPongTextureDesc),
}

#[derive(Debug, Clone)]
pub struct PingPongTextureDesc {
    pub format: wgpu::TextureFormat,
}

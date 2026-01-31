pub trait TextureRenderer {
    fn render(&self, texture: &wgpu::Texture, encoder: &mut wgpu::CommandEncoder);
}

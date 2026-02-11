use crate::{texture_blitter::TextureBlitter, wgpu_context::WgpuContext};
use std::ops::Deref;
use utils::Rect;

#[derive(Debug)]
pub struct PreviewRect(pub Rect<f32>);
impl Deref for PreviewRect {
    type Target = Rect<f32>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

// TODO should be renamed PreviewOutput? Or WindowOutput?
pub struct Output {
    // output_texture: Option<wgpu::Texture>,
    pub swapchain_format: wgpu::TextureFormat,
    output_blitter: TextureBlitter,
}

impl Output {
    pub fn new(ctx: &WgpuContext) -> Self {
        let swapchain_capabilities = ctx.surface.get_capabilities(&ctx.adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        Output {
            swapchain_format,
            output_blitter: TextureBlitter::new(&ctx.device, swapchain_format),
        }
    }

    pub fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Option<()> {
        let frame = ctx.surface.get_current_texture().ok()?; // Exit as early as possible if no texture is available for rendering
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Output"),
            });

        self.output_blitter.blit(
            &ctx.device,
            &mut encoder,
            &output_texture_view,
            &frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            Some(preview_rect.0.clone()),
        );

        ctx.queue.submit([encoder.finish()]);
        frame.present();
        Some(())
    }
}

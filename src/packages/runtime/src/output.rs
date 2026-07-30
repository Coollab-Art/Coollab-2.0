use crate::gpu::texture_blitter::TextureBlitter;
use crate::gpu::wgpu_context::prefer_non_srgb_surface_format;
use crate::prelude::*;
use std::ops::Deref;

/// Sub-rectangle of the surface (in pixels) where the rendered frame is
/// blitted, leaving the rest for the UI to draw over.
#[derive(Debug)]
pub struct PreviewRect(pub Rect<f32>);
impl Deref for PreviewRect {
    type Target = Rect<f32>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Where the runtime sends its rendered frames (window surface, screen, NDI,
/// future video file...). Each implementation owns whatever resources it
/// needs to publish a `wgpu::TextureView` of the rendered frame.
pub trait Output: Send + Sync + std::fmt::Debug {
    fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Option<()>;
}

/// `Output` implementation that blits to the runtime's main wgpu surface
/// (i.e. the editor's preview window).
// TODO(Runtime) should be renamed PreviewOutput?
#[derive(Debug)]
pub struct WindowOutput {
    // output_texture: Option<wgpu::Texture>,
    output_blitter: TextureBlitter,
}

impl WindowOutput {
    pub fn new(ctx: &WgpuContext) -> Self {
        // TODO(Runtime) splitting WgpuContext into a base GPU context and a windowed context would avoid this unwrap
        let surface = ctx
            .surface
            .as_ref()
            .expect("WindowOutput requires a WgpuContext with a surface");
        let swapchain_capabilities = surface.get_capabilities(&ctx.adapter);
        let swapchain_format = prefer_non_srgb_surface_format(&swapchain_capabilities.formats);

        Self {
            output_blitter: TextureBlitter::new(&ctx.device, swapchain_format),
        }
    }
}

impl Output for WindowOutput {
    fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Option<()> {
        // Exit as early as possible if no texture is available for rendering
        let frame = match ctx.surface.as_ref()?.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            _ => return None,
        };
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
            BlitSettings {
                dst_rect: preview_rect.0,
                filter: wgpu::FilterMode::Linear,
                src_is_srgb: true, // Shaders output sRGB
            },
        );

        ctx.queue.submit([encoder.finish()]);
        frame.present();
        Some(())
    }
}

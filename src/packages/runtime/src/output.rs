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

/// A frame not reaching the output is routine, not a failure - the surface may
/// have nothing to give us this tick - so it arrives here rather than as an `Err`.
#[derive(Debug, Clone, Copy)]
pub enum PresentOutcome {
    Presented,
    /// No frame was available (the surface timed out, or the window is occluded).
    /// Skip this one and try again; there is nothing to fix.
    NoFrameAvailable,
    /// The surface is stale or was lost. Reconfigure (or recreate) it, then retry.
    SurfaceOutOfDate,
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
    ) -> Result<PresentOutcome>;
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
    pub fn new(ctx: &WgpuContext) -> Result<Self> {
        // TODO(Runtime) a windowed context type of its own (the surface half of `WgpuContext`, `GpuDevice` being the other) would make this error impossible
        let surface = ctx
            .surface
            .as_ref()
            .internal_context("a window output needs a GPU context with a surface")?;
        let swapchain_capabilities = surface.get_capabilities(&ctx.gpu.adapter);
        let swapchain_format = prefer_non_srgb_surface_format(&swapchain_capabilities.formats);

        Ok(Self {
            output_blitter: TextureBlitter::new(&ctx.gpu.device, swapchain_format),
        })
    }
}

impl Output for WindowOutput {
    fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Result<PresentOutcome> {
        let surface = ctx.surface.as_ref().context(
            "WindowOutput needs a WgpuContext with a surface - it cannot present in headless mode",
        )?;
        // Exit as early as possible if no texture is available for rendering
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            // TODO(Runtime) `Suboptimal` only recommends reconfiguring; its texture is fine to present, but maybe we should reconfigure nonetheless?
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(PresentOutcome::NoFrameAvailable);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                return Ok(PresentOutcome::SurfaceOutOfDate);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(internal_error!("A validation error was raised while acquiring the next surface frame - see the error scope / uncaptured error for the cause"));
            }
        };
        let mut encoder = ctx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Output"),
            });

        self.output_blitter.blit(
            &ctx.gpu.device,
            &mut encoder,
            &output_texture_view,
            &frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            BlitSettings {
                dst_rect: preview_rect.0,
                filter: wgpu::FilterMode::Linear,
                src_is_srgb: true,
            },
        );

        ctx.gpu.submit(encoder)?;
        ctx.gpu.queue.present(frame);
        Ok(PresentOutcome::Presented)
    }
}

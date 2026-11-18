use crate::gpu::texture_blitter::{BlitParams, TextureBlitter};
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
    output_blitter: TextureBlitter,
    /// The blit's parameters, rewritten each frame: presenting runs outside
    /// any pull, with no frame or store to upload them through.
    blit_params: wgpu::Buffer,
    /// An `*Srgb` one encodes in hardware: the preview's sRGB values are
    /// decoded first, so they come out as they are.
    surface_format: wgpu::TextureFormat,
}

impl WindowOutput {
    #[expect(
        clippy::disallowed_methods,
        reason = "outside any pull, the buffer is owned here"
    )]
    pub fn new(ctx: &WgpuContext) -> Result<Self> {
        // The surface half of `WgpuContext` as a type of its own would make this
        // error impossible: see the TODO(GPU) on `WgpuContext`.
        let surface = ctx
            .surface
            .as_ref()
            .internal_context("a window output needs a GPU context with a surface")?;
        let swapchain_capabilities = surface.get_capabilities(&ctx.gpu.adapter);
        let swapchain_format = prefer_non_srgb_surface_format(&swapchain_capabilities.formats)?;

        Ok(Self {
            output_blitter: ctx
                .gpu
                .catch_errors("create the window output's blitter", || {
                    TextureBlitter::new(&ctx.gpu.device, swapchain_format)
                })?,
            blit_params: ctx.gpu.catch_errors(
                "create the window output's blit parameters",
                || {
                    ctx.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("WindowOutput blit parameters"),
                        size: size_of::<BlitParams>() as wgpu::BufferAddress,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                },
            )?,
            surface_format: swapchain_format,
        })
    }
}

impl Output for WindowOutput {
    #[expect(
        clippy::disallowed_methods,
        reason = "outside any pull, no frame records the upload; the submit below orders it"
    )]
    fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Result<PresentOutcome> {
        let surface = ctx
            .surface
            .as_ref()
            .internal_context("a window output needs a GPU context with a surface")?;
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
        let settings = BlitSettings {
            destination_rect: preview_rect.0,
            // Keeps the UI drawn around the preview.
            load: wgpu::LoadOp::Load,
            filter: wgpu::FilterMode::Linear,
            conversion: ColorConversion {
                decode_srgb: self.surface_format.is_srgb(),
                ..ColorConversion::default()
            },
        };
        ctx.gpu
            .queue
            .write_buffer(&self.blit_params, 0, &settings.uniform_bytes());
        // Outside any pull: presenting records and submits an encoder of its own.
        let mut encoder = ctx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Output"),
            });

        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            #[expect(
                clippy::disallowed_methods,
                reason = "outside any pull: the window's present, which nothing profiles"
            )]
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Output"),
                color_attachments: &[Some(TextureBlitter::color_attachment(
                    &frame_view,
                    &settings,
                ))],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.output_blitter.blit(
                &ctx.gpu.device,
                &mut pass,
                &output_texture_view,
                &self.blit_params,
            );
        }

        ctx.gpu.submit(encoder)?;
        ctx.gpu.queue.present(frame);
        Ok(PresentOutcome::Presented)
    }
}

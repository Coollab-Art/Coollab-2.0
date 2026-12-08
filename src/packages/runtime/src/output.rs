use crate::gpu::texture_blitter::{BlitParams, TextureBlitter};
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
/// needs to publish a `wgpu::TextureView` of the rendered frame. A driver,
/// like a preview or an export: it renders a root graph asking what it holds
/// ([`Output::output_storage`]), and then only copies the frame out.
pub trait Output: Send + Sync + std::fmt::Debug {
    /// What the driver presenting to it gives `InheritedRole::OutputStorage`
    /// at each render: what it holds, so the compiler converts the frame and
    /// `present` converts nothing.
    fn output_storage(&self) -> Result<Stored>;

    /// Copies the frame, rendered in [`Self::output_storage`], out.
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
    surface_format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
}

impl WindowOutput {
    #[expect(
        clippy::disallowed_methods,
        reason = "outside any pull, the buffer is owned here"
    )]
    pub fn new(ctx: &WgpuContext) -> Result<Self> {
        // The surface half of `WgpuContext` as a type of its own would make this
        // error impossible: see the TODO(GPU) on `WgpuContext`.
        let surface_config = ctx
            .surface_config
            .as_ref()
            .internal_context("a window output needs a GPU context with a surface")?;
        let swapchain_format = surface_config.format;

        Ok(Self {
            output_blitter: ctx
                .gpu
                .catch_errors("create the window output's blitter", || {
                    TextureBlitter::new(&ctx.gpu.device, swapchain_format)
                })??,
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
            alpha_mode: surface_config.alpha_mode,
        })
    }
}

impl Output for WindowOutput {
    fn output_storage(&self) -> Result<Stored> {
        surface_storage(self.surface_format, self.alpha_mode)
    }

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
            // The frame is already in `output_storage`.
            conversion: TexelConversion::default(),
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

/// What the frame presented to a surface of `format`, composited as
/// `alpha_mode` says, is rendered in: not the surface's own format, which the
/// blit to it writes (its BGRA order, its 10-bit packing), but the texture
/// holding the same colours before. An opaque window ignores alpha,
/// so it holds colours without (`AlphaEncoding::Opaque`): the frame's are
/// composited over black on the way (`AlphaRemoval::default()`, the
/// root's conversion), so a transparent pixel shows black rather than its
/// colour. Otherwise premultiplied, but for a compositor that multiplies
/// itself. An `*Srgb` format encodes in hardware, so it is handed linear
/// light. A `Color` is clamped into [0, 1] on the way, by the root's
/// conversion to it; one of extended range (`Rgba16Float`) holds `Radiance`.
fn surface_storage(
    format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
) -> Result<Stored> {
    use wgpu::TextureFormat;
    let alpha = match alpha_mode {
        wgpu::CompositeAlphaMode::Opaque => AlphaEncoding::Opaque,
        wgpu::CompositeAlphaMode::PostMultiplied => AlphaEncoding::Straight,
        wgpu::CompositeAlphaMode::Auto
        | wgpu::CompositeAlphaMode::PreMultiplied
        | wgpu::CompositeAlphaMode::Inherit => AlphaEncoding::Premultiplied,
    };
    let in_range = |space: ColorSpaceId| Encoding::Color {
        space: space.with_range(ColorRange::InRange),
        alpha,
    };
    let (encoding, format) = match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm => {
            (in_range(ColorSpaceId::Srgb), Format::UNORM8)
        }
        // More than 8 bits: rendered in halves, narrowed by the copy.
        TextureFormat::Rgb10a2Unorm => (in_range(ColorSpaceId::Srgb), Format::F16),
        TextureFormat::Rgba8UnormSrgb | TextureFormat::Bgra8UnormSrgb => {
            (in_range(ColorSpaceId::LinearSrgb), Format::F16)
        }
        // TODO(Color) what 1 is on an extended-range surface depends on the
        // platform (the SDR white on macOS, 80 nits in Windows' scRGB): nits,
        // with a reference white setting, once a window presents to one
        // (`271-Color and Radiance.md`).
        TextureFormat::Rgba16Float => (Encoding::relative_radiance(alpha), Format::F16),
        format => {
            return Err(unsupported_error!(
                "presenting to a surface of format {format:?}"
            ));
        }
    };
    Stored::new(encoding, format).internal_context("the frame presented to a surface")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An opaque window asks colours without alpha, which the frame's lose
    /// composited over black by default.
    #[test]
    fn an_opaque_surface_asks_colours_without_alpha() {
        let stored = surface_storage(
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::CompositeAlphaMode::Opaque,
        )
        .unwrap();
        assert_eq!(stored.encoding().alpha(), Some(AlphaEncoding::Opaque));
    }
}

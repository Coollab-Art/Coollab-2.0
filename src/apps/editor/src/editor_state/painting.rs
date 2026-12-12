//! Drawing the UI egui built onto the host's surface, and into a texture
//! read back for `window.screenshot`.

use super::EditorState;
use crate::frame_times::Phase;
use crate::frame_times::thread_cpu_time;
use crate::theme;
use runtime::gpu::cache_store::{PooledTexture, TextureSpec};
use runtime::{ImageData, ImageSpan, Key};
use slots::Stored;
use utils::{ImageSize, Result};
use web_time::Instant;

/// What a host paints a frame onto.
pub struct PaintTarget {
    /// The surface texture to present, when there is one on screen.
    pub surface_texture: Option<wgpu::SurfaceTexture>,
    /// The target's size, and so the size of a `window.screenshot`.
    pub size_in_pixels: [u32; 2],
}

impl EditorState {
    /// Rasterize the UI egui just built onto `target`, and submit the
    /// readbacks of the window captures that were waiting for this frame -
    /// their tasks await and encode them. The target's format is the
    /// one `EditorState::new` was given.
    #[tracing::instrument(skip_all)]
    pub fn paint(
        &mut self,
        ctx: &egui::Context,
        shapes: Vec<egui::epaint::ClippedShape>,
        mut textures_delta: egui::TexturesDelta,
        pixels_per_point: f32,
        target: PaintTarget,
    ) {
        self.frame_times.enter(Phase::Tessellate);
        let began = Instant::now();
        let shapes = self
            .color_emoji
            .paint_over(ctx, shapes, &mut textures_delta);
        let paint_jobs = {
            let _scope = tracing::info_span!("tessellate").entered();
            ctx.tessellate(shapes, pixels_per_point)
        };
        let tessellated = Instant::now();
        self.frame_times.enter(Phase::Paint);
        self.frame_times
            .add_phase_time(Phase::Tessellate, tessellated.duration_since(began));

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: target.size_in_pixels,
            pixels_per_point,
        };

        // Upload egui textures
        for (id, image_deltas) in textures_delta.set.drain() {
            for image_delta in &image_deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, id, image_delta);
            }
        }

        // Update egui vertex/index buffers
        let mut upload_encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut command_buffers = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut upload_encoder,
            &paint_jobs,
            &screen_descriptor,
        );
        command_buffers.push(upload_encoder.finish());

        if let Some(surface_texture) = &target.surface_texture {
            let view = surface_texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            command_buffers.push(self.encode_egui_pass(&view, &paint_jobs, &screen_descriptor));
        }

        // The UI is drawn a second time, into a texture of its own, rather than
        // copied off the surface: a surface need not allow copies, and it is not
        // there at all while minimized. See `182-Window and Preview Screenshots.md`.
        // A capture nobody waits for any more is not worth drawing.
        let due: Vec<_> = std::mem::take(&mut self.window_captures)
            .into_iter()
            .filter(|waiting| !waiting.is_abandoned())
            .collect();
        let capture = (!due.is_empty()).then(|| -> Result<PooledTexture> {
            let capture_target = self.acquire_capture_target(target.size_in_pixels)?;
            let view = capture_target.base_level_view();
            command_buffers.push(self.encode_egui_pass(view, &paint_jobs, &screen_descriptor));
            Ok(capture_target)
        });

        self.queue.submit(command_buffers);
        if let Some(surface_texture) = target.surface_texture {
            self.queue.present(surface_texture);
        }

        match capture {
            Some(Ok(capture_target)) => {
                // egui writes gamma-encoded values to the surface's non-sRGB format.
                let image = ImageData::from_gpu(
                    Key::unique(),
                    capture_target,
                    Stored::SRGB_U8_STRAIGHT,
                    ImageSpan::default(),
                );
                // One readback each: a `PendingImageReadback` is awaited once, and
                // two captures in one frame are rare.
                for waiting in due {
                    waiting.send(self.gpu_lane.runtime.submit_image_readback(&image));
                }
            }
            Some(Err(error)) => {
                for waiting in due {
                    waiting.send(Err(error.clone()));
                }
            }
            None => {}
        }

        // Free released egui textures
        for id in textures_delta.free.drain() {
            self.egui_renderer.free_texture(&id);
        }
        self.frame_times
            .add_phase_time(Phase::Paint, tessellated.elapsed());
        self.frame_times.end_frame(thread_cpu_time());
    }

    fn encode_egui_pass(
        &mut self,
        view: &wgpu::TextureView,
        paint_jobs: &[egui::ClippedPrimitive],
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
    ) -> wgpu::CommandBuffer {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("egui render"),
            });
        // TODO(Profiling) Time egui's paint on the GPU, with timestamps of its own (the editor's frame times).
        #[expect(
            clippy::disallowed_methods,
            reason = "egui's paint, not an op: no frame encoder to begin it on"
        )]
        let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(theme::to_wgpu_color(
                        self.settings.theme().palette().background,
                    )),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        });
        // forget_lifetime() converts RenderPass<'encoder> to RenderPass<'static>,
        // required by egui_wgpu::Renderer::render.
        let mut render_pass = render_pass.forget_lifetime();
        self.egui_renderer
            .render(&mut render_pass, paint_jobs, screen_descriptor);
        drop(render_pass);
        encoder.finish()
    }

    /// Same size and format as the host's target, since egui's pipeline was
    /// built for that format.
    fn acquire_capture_target(&mut self, [width, height]: [u32; 2]) -> Result<PooledTexture> {
        self.gpu_lane.runtime.acquire_texture(&TextureSpec {
            size: ImageSize::new_clamped(width, height),
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            mip_level_count: 1,
        })
    }
}

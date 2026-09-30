//! Putting the UI egui built on the window's surface, and into a PNG for
//! `window.screenshot`.

use super::{AppState, WindowMode, encode_png};
use crate::command::CommandOutput;
use crate::theme;
use runtime::gpu::texture_pool::{PooledTexture, TextureSpec};
use runtime::{ColorSpace, ImageData};
use utils::{ImageSize, Result};

impl AppState {
    pub fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    /// Rasterize the UI egui just built and put it on the screen, and answer
    /// the window captures that were waiting for this frame.
    pub(super) fn paint_egui(&mut self, mut full_output: egui::FullOutput) {
        self.egui_winit_state
            .handle_platform_output(&self.window, full_output.platform_output);

        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.surface_config.width, self.surface_config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        // Upload egui textures
        for (id, image_deltas) in full_output.textures_delta.set.drain() {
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

        // A minimized window has no surface to draw on, and a hidden one has
        // nobody to show it to. The capture below needs neither.
        let surface_texture = match self.window_mode {
            WindowMode::Hidden => None,
            WindowMode::Visible => match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(texture)
                | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => Some(texture),
                _ => None,
            },
        };
        if let Some(surface_texture) = &surface_texture {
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
        let capture = (!due.is_empty()).then(|| {
            let target = self.acquire_capture_target();
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            command_buffers.push(self.encode_egui_pass(&view, &paint_jobs, &screen_descriptor));
            target
        });

        self.queue.submit(command_buffers);
        if let Some(surface_texture) = surface_texture {
            self.queue.present(surface_texture);
        }

        if let Some(target) = capture {
            let png = self.read_back_png(target);
            for waiting in due {
                // An error is not `Clone`; a client only ever reads its message.
                waiting.send(match &png {
                    Ok(png) => Ok(CommandOutput::Image(png.clone())),
                    Err(error) => Err(error.to_string().into()),
                });
            }
        }

        // Free released egui textures
        for id in full_output.textures_delta.free.drain() {
            self.egui_renderer.free_texture(&id);
        }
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
        let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(theme::to_wgpu_color(
                        theme::Palette::dark().background,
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

    /// Same size and format as the surface, since egui's pipeline was built
    /// for that format.
    fn acquire_capture_target(&mut self) -> PooledTexture {
        self.runtime.texture_pool_mut().acquire(
            &self.device,
            &TextureSpec {
                size: ImageSize::new_clamped(self.surface_config.width, self.surface_config.height),
                format: self.surface_config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                mip_level_count: 1,
            },
        )
    }

    fn read_back_png(&mut self, target: PooledTexture) -> Result<Vec<u8>> {
        // egui writes gamma-encoded values to the surface's non-sRGB format.
        let image = ImageData::from_gpu(target, ColorSpace::Srgb);
        encode_png(&self.runtime.to_cpu_image_rgba8(&image)?)
    }
}

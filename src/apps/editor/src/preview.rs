// See `wgpu Integration in Dioxus Desktop.md`

use dioxus_desktop::tao::window::Window;
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use runtime::prefer_non_srgb_surface_format;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use utils::{ImageSize, Rect};
use variables::prelude::Blackboard;

/// Messages sent from the main thread to the preview render thread.
pub enum PreviewMessage {
    Resize(ImageSize),
}

/// A wgpu surface that renders behind the Dioxus webview on the same window.
/// The webview sits on top as a child window with a transparent background,
/// so transparent CSS areas show the wgpu content through.
pub struct PreviewSurface {
    sender: mpsc::Sender<PreviewMessage>,
}

impl PreviewSurface {
    /// Creates a wgpu surface on the given window using the shared instance and device,
    /// and spawns a render thread.
    pub fn new(
        window: Arc<Window>,
        instance: &wgpu::Instance,
        runtime: Arc<Mutex<Runtime>>,
        blackboard: Arc<Mutex<Blackboard>>,
    ) -> Self {
        let (surface, surface_config, blitter) = {
            let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
            let wgpu = rt.wgpu();

            let surface = instance.create_surface(window.clone()).unwrap();

            let surface_caps = surface.get_capabilities(&wgpu.adapter);
            let surface_format = prefer_non_srgb_surface_format(&surface_caps.formats);
            let size = window.inner_size();
            let surface_config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: surface_format,
                width: size.width.max(1),
                height: size.height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                alpha_mode: surface_caps.alpha_modes[0],
                view_formats: vec![],
                desired_maximum_frame_latency: 2,
            };
            surface.configure(&wgpu.device, &surface_config);

            let blitter = TextureBlitter::new(&wgpu.device, surface_format);
            (surface, surface_config, blitter)
        };

        let (sender, receiver) = mpsc::channel();

        std::thread::spawn(move || {
            render_loop(
                surface,
                surface_config,
                blitter,
                runtime,
                blackboard,
                receiver,
            );
        });

        Self { sender }
    }

    pub fn send(&self, message: PreviewMessage) {
        let _ = self.sender.send(message);
    }
}

fn render_loop(
    surface: wgpu::Surface<'static>,
    mut surface_config: wgpu::SurfaceConfiguration,
    blitter: TextureBlitter,
    runtime: Arc<Mutex<Runtime>>,
    blackboard: Arc<Mutex<Blackboard>>,
    receiver: mpsc::Receiver<PreviewMessage>,
) {
    loop {
        while let Ok(message) = receiver.try_recv() {
            match message {
                PreviewMessage::Resize(size) => {
                    surface_config.width = size.width;
                    surface_config.height = size.height;
                    let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
                    surface.configure(&rt.wgpu().device, &surface_config);
                }
            }
        }

        // Read the current preview width (CSS pixels) and scale factor
        let preview_css_width = crate::PREVIEW_WIDTH.load(Ordering::Relaxed) as f32;
        let scale = crate::SCALE_FACTOR.load(Ordering::Relaxed) as f32 / 100.0;
        let preview_physical_width = preview_css_width * scale;
        let window_width = surface_config.width as f32;
        let window_height = surface_config.height as f32;

        // Compute viewport: preview is on the right edge of the window.
        // The right panel has: preview (flex:1) + nodes menu (200px) + console (100px) + blackboard (200px)
        // The preview takes the remaining height.
        let panels_height = (200.0 + 100.0 + 200.0) * scale; // nodes menu + console + blackboard
        let viewport_width = preview_physical_width.min(window_width).max(1.0);
        let viewport_height = (window_height - panels_height).max(1.0);
        let viewport = Rect {
            x: window_width - viewport_width,
            y: 0.0,
            w: viewport_width,
            h: viewport_height,
        };

        // Render at the viewport's size (not the full window)
        let render_size = ImageSize {
            width: (viewport.w as u32).max(1),
            height: (viewport.h as u32).max(1),
        };

        // Lock ordering: Runtime first, then Blackboard. See `Editor architecture` in CLAUDE.md.
        let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());

        // Update all system variables (time, date) and snapshot Blackboard.
        // The lock is held only briefly for the update + clone.
        // See `Lock Contention and Image Preloading.md`.
        let bb_snapshot = {
            let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
            rt.update_variables(&mut *bb);
            bb.clone()
        };

        let image_data = match rt.render(&bb_snapshot, render_size) {
            Ok(data) => data,
            Err(error) => {
                tracing::error!("Preview render error: {error}");
                continue;
            }
        };

        let src_view = match image_data.first_gpu_texture_view() {
            Some(view) => view,
            None => continue,
        };

        // get_current_texture() blocks on Fifo until vsync
        let surface_texture = match surface.get_current_texture() {
            Ok(tex) => tex,
            Err(_) => continue,
        };
        let dst_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder =
            rt.wgpu()
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Preview blit"),
                });

        // Clear the entire surface to transparent (so opaque webview areas remain clean)
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Preview clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        });

        // Blit the shader output to the preview viewport rect only
        blitter.blit(
            &rt.wgpu().device,
            &mut encoder,
            &src_view,
            &dst_view,
            Some(viewport),
            true, // Shaders output sRGB
        );
        rt.wgpu().queue.submit([encoder.finish()]);
        drop(rt);

        surface_texture.present();
    }
}

// See `wgpu Integration in Dioxus Desktop.md` and `Output System Implementation.md`

use dioxus_desktop::tao::window::Window;
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use runtime::prefer_non_srgb_surface_format;
use runtime::render_loop::{RenderLoop, RenderLoopConfig};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use variables::prelude::Blackboard;

/// Re-export for use in main.rs without reaching into runtime internals.
pub use runtime::render_loop::RenderMessage as PreviewMessage;

/// A wgpu surface that renders behind the Dioxus webview on the same window.
/// Thin wrapper: delegates rendering to `RenderLoop` in the runtime package.
pub struct PreviewSurface {
    render_loop: RenderLoop,
}

impl PreviewSurface {
    /// Creates a wgpu surface on the given window and spawns a render thread.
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

        let viewport_size_fn = Box::new(|| {
            let preview_css_width = crate::PREVIEW_WIDTH.load(Ordering::Relaxed) as f32;
            let preview_css_height = crate::PREVIEW_HEIGHT.load(Ordering::Relaxed) as f32;
            let scale = crate::SCALE_FACTOR.load(Ordering::Relaxed) as f32 / 100.0;
            (preview_css_width * scale, preview_css_height * scale)
        });

        let render_loop = RenderLoop::new(
            surface,
            surface_config,
            blitter,
            runtime,
            blackboard,
            RenderLoopConfig {
                is_time_driver: true,
                last_frame: None,
                viewport_size_fn: Some(viewport_size_fn),
                clear_before_blit: true,
            },
        );

        Self { render_loop }
    }

    pub fn send(&self, message: PreviewMessage) {
        self.render_loop.send(message);
    }
}

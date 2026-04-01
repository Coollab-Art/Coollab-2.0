// See `Multi-Window Architecture.md` and `Wrapping Shell Implementation.md`

use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use std::sync::{Arc, Mutex};
use utils::ImageSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowId};

/// A raw wgpu output window — renders the shader directly onto a native surface
/// without a webview. Owns the wgpu surface and blits the Runtime's output texture
/// to it every frame.
pub struct OutputWindow {
    window: Arc<dyn Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    blitter: TextureBlitter,
    pub runtime: Arc<Mutex<Runtime>>,
}

impl OutputWindow {
    /// Creates the output window and initializes wgpu from scratch using a device
    /// compatible with the window's surface.
    pub fn new(event_loop: &dyn ActiveEventLoop) -> Self {
        let window: Arc<dyn Window> = Arc::from(
            event_loop
                .create_window(
                    WindowAttributes::default()
                        .with_title("Preview")
                        .with_surface_size(winit::dpi::LogicalSize::new(800.0, 600.0)),
                )
                .unwrap(),
        );

        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone()).unwrap();

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))
        .unwrap();

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Output Window Device"),
            // ISF shaders use Rgba32f, so FLOAT32_FILTERABLE is required
            required_features: wgpu::Features::FLOAT32_FILTERABLE,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .unwrap();

        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps.formats[0];
        let size = window.surface_size();
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Mailbox,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &surface_config);

        // Blitter must be created before device is moved into Runtime
        let blitter = TextureBlitter::new(&device, surface_format);
        let runtime = Arc::new(Mutex::new(Runtime::new_from_existing(adapter, device, queue)));

        Self {
            window,
            surface,
            surface_config,
            blitter,
            runtime,
        }
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    pub fn handle_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::SurfaceResized(size) => self.resize(ImageSize {
                width: size.width.max(1),
                height: size.height.max(1),
            }),
            // Don't close the preview window — just ignore the request
            WindowEvent::CloseRequested => {}
            _ => {}
        }
    }

    fn resize(&mut self, size: ImageSize) {
        self.surface_config.width = size.width;
        self.surface_config.height = size.height;
        let runtime = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        self.surface
            .configure(&runtime.wgpu().device, &self.surface_config);
    }

    pub fn render(&mut self) {
        // Lock blackboard first, then runtime, to maintain consistent lock ordering
        let Some(blackboard_arc) = crate::BLACKBOARD.get() else { return };
        let mut blackboard = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
        let mut runtime = self.runtime.lock().unwrap_or_else(|e| e.into_inner());

        let size = ImageSize {
            width: self.surface_config.width,
            height: self.surface_config.height,
        };

        let image_data = match runtime.render(&*blackboard, size) {
            Ok(data) => data,
            Err(_) => return,
        };

        let src_view = match image_data.first_gpu_texture_view() {
            Some(view) => view,
            None => return,
        };

        let surface_texture = match self.surface.get_current_texture() {
            Ok(tex) => tex,
            Err(_) => return,
        };
        let dst_view =
            surface_texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder =
            runtime
                .wgpu()
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("OutputWindow blit"),
                });
        self.blitter
            .blit(&runtime.wgpu().device, &mut encoder, &src_view, &dst_view, None);
        runtime.wgpu().queue.submit([encoder.finish()]);

        runtime.update_variables(&mut *blackboard);
        drop(runtime);
        drop(blackboard);

        surface_texture.present();
    }
}

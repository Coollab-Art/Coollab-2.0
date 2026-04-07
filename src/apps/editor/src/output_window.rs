// See `wgpu Integration in Dioxus Desktop.md`

use dioxus_desktop::LogicalSize;
use dioxus_desktop::tao::event_loop::EventLoopWindowTarget;
use dioxus_desktop::tao::window::{Window, WindowBuilder, WindowId};
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use runtime::prefer_non_srgb_surface_format;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use utils::ImageSize;
use variables::prelude::Blackboard;

/// Messages sent from the main thread to the render thread.
enum RenderMessage {
    Resize(ImageSize),
}

/// Handle kept on the main thread to forward events.
pub struct OutputWindow {
    window_id: WindowId,
    sender: mpsc::Sender<RenderMessage>,
}

impl OutputWindow {
    /// Creates the output window on the given event loop, creates a wgpu surface
    /// using the shared instance and device, and spawns a dedicated render thread.
    pub fn new<T: 'static>(
        event_loop_target: &EventLoopWindowTarget<T>,
        instance: &wgpu::Instance,
        runtime: Arc<Mutex<Runtime>>,
        blackboard: Arc<Mutex<Blackboard>>,
    ) -> Self {
        let window: Arc<Window> = Arc::new(
            WindowBuilder::new()
                .with_title("Output")
                .with_inner_size(LogicalSize::new(800.0, 600.0))
                .build(event_loop_target)
                .unwrap(),
        );
        let window_id = window.id();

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

        Self { window_id, sender }
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }

    pub fn handle_event(&self, event: &dioxus_desktop::tao::event::WindowEvent) {
        use dioxus_desktop::tao::event::WindowEvent;
        if let WindowEvent::Resized(size) = event {
            let _ = self.sender.send(RenderMessage::Resize(ImageSize {
                width: size.width.max(1),
                height: size.height.max(1),
            }));
        }
    }
}

fn render_loop(
    surface: wgpu::Surface<'static>,
    mut surface_config: wgpu::SurfaceConfiguration,
    blitter: TextureBlitter,
    runtime: Arc<Mutex<Runtime>>,
    blackboard: Arc<Mutex<Blackboard>>,
    receiver: mpsc::Receiver<RenderMessage>,
) {
    loop {
        while let Ok(message) = receiver.try_recv() {
            match message {
                RenderMessage::Resize(size) => {
                    surface_config.width = size.width;
                    surface_config.height = size.height;
                    let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
                    surface.configure(&rt.wgpu().device, &surface_config);
                }
            }
        }

        render_frame(&surface, &surface_config, &blitter, &runtime, &blackboard);
    }
}

fn render_frame(
    surface: &wgpu::Surface<'_>,
    surface_config: &wgpu::SurfaceConfiguration,
    blitter: &TextureBlitter,
    runtime: &Arc<Mutex<Runtime>>,
    blackboard: &Arc<Mutex<Blackboard>>,
) {
    // Lock ordering: Runtime first, then Blackboard. See `Editor architecture` in CLAUDE.md.
    let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());

    // Update all system variables (time, date) and snapshot Blackboard.
    // The lock is held only briefly for the update + clone.
    // See `Lock Contention and Image Preloading.md`.
    let bb_snapshot = {
        let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
        runtime.update_variables(&mut *bb);
        bb.clone()
    };

    let size = ImageSize {
        width: surface_config.width,
        height: surface_config.height,
    };

    let image_data = match runtime.render(&bb_snapshot, size) {
        Ok(data) => data,
        Err(error) => {
            tracing::error!("Output window render error: {error}");
            return;
        }
    };

    let src_view = match image_data.first_gpu_texture_view() {
        Some(view) => view,
        None => return,
    };

    // get_current_texture() blocks here with Fifo until vsync
    let surface_texture = match surface.get_current_texture() {
        Ok(tex) => tex,
        Err(_) => return,
    };
    let dst_view = surface_texture
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());

    let mut encoder =
        runtime
            .wgpu()
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("OutputWindow blit"),
            });
    blitter.blit(
        &runtime.wgpu().device,
        &mut encoder,
        &src_view,
        &dst_view,
        None,
        true, // Shaders output sRGB
    );
    runtime.wgpu().queue.submit([encoder.finish()]);
    drop(runtime);

    surface_texture.present();
}

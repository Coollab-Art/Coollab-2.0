// See `52-wgpu Integration in Dioxus Desktop.md` and `62-Output System.md`

use dioxus_desktop::LogicalSize;
use dioxus_desktop::tao::dpi::PhysicalSize;
use dioxus_desktop::tao::event_loop::EventLoopWindowTarget;
use dioxus_desktop::tao::monitor::MonitorHandle;
use dioxus_desktop::tao::window::{Fullscreen, Window, WindowBuilder, WindowId};
use runtime::ImageData;
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use runtime::prefer_non_srgb_surface_format;
use runtime::render_loop::{RenderLoop, RenderLoopConfig, RenderMessage};
use runtime_desc::output_configuration::{OutputConfig, OutputId, OutputKind, SizeConstraint};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use utils::ImageSize;
use variables::prelude::Blackboard;

const DOUBLE_CLICK_THRESHOLD_MS: u128 = 400;

/// Handle kept on the main thread to forward events and manage the window.
/// Thin wrapper: delegates rendering to `RenderLoop` in the runtime package.
pub struct OutputWindow {
    output_id: OutputId,
    window: Arc<Window>,
    render_loop: RenderLoop,
    last_frame: Arc<Mutex<Option<ImageData>>>,
    /// Whether this output drives time (only one output should).
    is_time_driver: bool,
    /// For manual double-click detection (tao doesn't provide it).
    last_left_click: Option<Instant>,
    is_fullscreen: bool,
}

impl OutputWindow {
    /// Creates an output window on the given event loop and spawns a render thread.
    #[allow(clippy::too_many_arguments)] // All args are independent infrastructure handles, no natural sub-grouping
    pub fn new<T: 'static>(
        event_loop_target: &EventLoopWindowTarget<T>,
        instance: &wgpu::Instance,
        runtime: Arc<Mutex<Runtime>>,
        blackboard: Arc<Mutex<Blackboard>>,
        output_id: OutputId,
        name: &str,
        is_time_driver: bool,
        fullscreen_monitor: Option<MonitorHandle>,
        size_constraint: SizeConstraint,
    ) -> Self {
        let fullscreen = fullscreen_monitor.map(|m| Fullscreen::Borderless(Some(m)));
        // Override Windows OS default that caps borderless windows to the screen dimensions.
        // tao's WM_GETMINMAXINFO handler falls back to SM_CXMAXTRACK (screen size) when no
        // explicit max is set, so we set one large enough to never be a real constraint.
        let no_size_cap = PhysicalSize::new(i32::MAX as u32, i32::MAX as u32);
        let window: Arc<Window> = Arc::new(
            WindowBuilder::new()
                .with_title(name)
                .with_decorations(false)
                .with_inner_size(LogicalSize::new(800.0, 600.0))
                .with_max_inner_size(no_size_cap)
                .with_fullscreen(fullscreen.clone())
                .build(event_loop_target)
                // TODO(Error) return Result instead of panicking
                .expect("Failed to create output window"),
        );

        let (surface, surface_config, blitter) = {
            let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
            let wgpu = rt.wgpu();

            // TODO(Error) return Result instead of panicking
            let surface = instance
                .create_surface(window.clone())
                .expect("Failed to create wgpu surface for output window");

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

        let last_frame = Arc::new(Mutex::new(None));
        let render_loop = RenderLoop::new(
            surface,
            surface_config,
            blitter,
            runtime,
            blackboard,
            RenderLoopConfig {
                is_time_driver,
                last_frame: Some(last_frame.clone()),
                viewport_size_fn: None,
                clear_before_blit: false,
            },
        );
        render_loop.send(RenderMessage::SetSizeConstraint(size_constraint));

        Self {
            output_id,
            window,
            render_loop,
            last_frame,
            is_time_driver,
            last_left_click: None,
            is_fullscreen: fullscreen.is_some(),
        }
    }

    pub fn output_id(&self) -> OutputId {
        self.output_id
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn last_frame(&self) -> &Arc<Mutex<Option<ImageData>>> {
        &self.last_frame
    }

    pub fn set_time_driver(&mut self, value: bool) {
        self.is_time_driver = value;
        // TODO(Output) communicate this to the render thread if needed at runtime
    }

    pub fn close(&self) {
        self.render_loop.send(RenderMessage::Close);
    }

    /// Apply config changes that can be updated on a live window.
    pub fn apply_config(&self, config: &OutputConfig) {
        self.window.set_title(&config.name);
        let (size, options) = match &config.kind {
            OutputKind::Window { size, options, .. } | OutputKind::Screen { size, options, .. } => {
                (size, options)
            }
            OutputKind::Ndi { .. } => return, // NDI outputs don't have window options
        };
        self.window.set_always_on_top(options.always_on_top);
        self.window.set_cursor_visible(options.cursor_visible);
        self.render_loop
            .send(RenderMessage::SetSizeConstraint(size.clone()));
    }

    pub fn handle_event(&mut self, event: &dioxus_desktop::tao::event::WindowEvent) {
        use dioxus_desktop::tao::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
        use dioxus_desktop::tao::keyboard::Key;

        match event {
            WindowEvent::Resized(size) => {
                self.render_loop.send(RenderMessage::Resize(ImageSize {
                    width: size.width.max(1),
                    height: size.height.max(1),
                }));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // Double-click detection
                let now = Instant::now();
                if let Some(last) = self.last_left_click
                    && now.duration_since(last).as_millis() < DOUBLE_CLICK_THRESHOLD_MS
                {
                    self.toggle_fullscreen();
                    self.last_left_click = None;
                    return;
                }
                self.last_left_click = Some(now);

                // Drag from anywhere (only when not fullscreen)
                if !self.is_fullscreen {
                    let _ = self.window.drag_window();
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Escape,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                if self.is_fullscreen {
                    self.toggle_fullscreen();
                }
            }
            _ => {}
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.is_fullscreen = !self.is_fullscreen;
        if self.is_fullscreen {
            let monitor = self.window.current_monitor();
            self.window
                .set_fullscreen(Some(Fullscreen::Borderless(monitor)));
        } else {
            self.window.set_fullscreen(None);
        }
    }
}

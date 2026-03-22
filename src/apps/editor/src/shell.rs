// See `Wrapping Shell Implementation.md` and `Multi-Window Architecture.md`

use crate::output_window::OutputWindow;
use dioxus_native::DioxusNativeApplication;
use std::collections::HashMap;
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

/// Top-level application handler.
///
/// Wraps `DioxusNativeApplication` for the UI window (rendered by Blitz/Vello)
/// and manages raw wgpu output windows for preview / projector outputs.
pub struct CoollabApp {
    dioxus_app: DioxusNativeApplication,
    output_windows: HashMap<WindowId, OutputWindow>,
}

impl CoollabApp {
    pub fn new(dioxus_app: DioxusNativeApplication) -> Self {
        Self {
            dioxus_app,
            output_windows: HashMap::new(),
        }
    }
}

impl ApplicationHandler for CoollabApp {
    /// Called when the OS is ready for us to create surfaces/windows.
    /// We create the output window first (so the Runtime is initialized before
    /// Dioxus renders any components that call `crate::RUNTIME.get()`).
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let output_window = OutputWindow::new(event_loop);
        let window_id = output_window.window_id();
        crate::RUNTIME.set(output_window.runtime.clone()).ok();
        self.output_windows.insert(window_id, output_window);

        self.dioxus_app.can_create_surfaces(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if let Some(output_window) = self.output_windows.get_mut(&window_id) {
            output_window.handle_event(event);
        } else {
            self.dioxus_app.window_event(event_loop, window_id, event);
        }
    }

    /// Render every output window directly each iteration.
    /// We can't use `request_redraw()` because on Windows it's ignored for unfocused windows.
    /// See `Wrapping Shell Implementation.md` for details.
    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        for output_window in self.output_windows.values_mut() {
            output_window.render();
        }
        self.dioxus_app.about_to_wait(event_loop);
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.dioxus_app.proxy_wake_up(event_loop);
    }

    fn new_events(&mut self, event_loop: &dyn ActiveEventLoop, cause: StartCause) {
        self.dioxus_app.new_events(event_loop, cause);
    }

    fn suspended(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.dioxus_app.suspended(event_loop);
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.dioxus_app.destroy_surfaces(event_loop);
    }

    #[cfg(target_os = "macos")]
    fn macos_handler(&mut self) -> Option<&mut dyn winit::platform::macos::ApplicationHandlerExtMacOS> {
        self.dioxus_app.macos_handler()
    }
}

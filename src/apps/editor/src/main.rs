//! Active Coollab editor app: egui + winit, single window. Owns a
//! `NodesLibrary`, a `Document`, a `NodeGraphState` and a `Runtime`, and renders egui on each
//! `RedrawRequested`. What it owns and what one frame does live in
//! `app_state.rs`.
//!
//! UI-only - anything that other apps (MapGyver, Chataigne) might also want
//! belongs in `compiler-frontend`, `compiler`, `runtime`, or a shared
//! package, not here. The legacy
//! `editor-dioxus` crate is deprecated; do not add features there.

mod app_state;
mod command;
mod document;
// No tab hosts it any more: a gradient editor belongs in the Inspector, as the
// widget for a gradient parameter, which the Inspector does not show yet.
#[allow(dead_code)]
mod gradient_editor;
mod node_graph;
mod nodes_library;
mod nodes_menu;
mod preview;
mod tabs;
mod theme;

use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{WindowAttributes, WindowId};

use crate::app_state::AppState;

fn main() {
    tracing_subscriber::fmt::init();

    let mut app = App {
        state: None,
        port: port_argument(),
    };
    let event_loop = EventLoop::new().expect("Failed to create event loop");

    event_loop.run_app(&mut app).expect("Event loop failed");
}

#[derive(Default)]
struct App {
    state: Option<AppState>,
    /// Where the HTTP server starts looking for a free port; `--port N`.
    port: Option<u16>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let window = Arc::new(
            event_loop
                .create_window(
                    WindowAttributes::default()
                        .with_title("Coollab Editor (egui experiment)")
                        .with_maximized(true)
                        .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0)),
                )
                .expect("Failed to create window"),
        );
        self.state = Some(AppState::new(window, self.port));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = &mut self.state else {
            return;
        };

        let response = state
            .egui_winit_state
            .on_window_event(&state.window, &event);
        if response.repaint {
            state.window.request_redraw();
        }
        if response.consumed {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                state.resize(size);
                state.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                state.render();
                state.window.request_redraw();
            }
            _ => {}
        }
    }
}

/// `--port N`: the first port the HTTP server tries, instead of the default.
/// For when the default range is taken by something unrelated.
fn port_argument() -> Option<u16> {
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--port" {
            return arguments.next().and_then(|port| port.parse().ok());
        }
        if let Some(port) = argument.strip_prefix("--port=") {
            return port.parse().ok();
        }
    }
    None
}

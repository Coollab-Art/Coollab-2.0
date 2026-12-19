//! Active Coollab editor app: egui + winit, single window. Owns a
//! `SceneLibrary`, a `Document`, a `NodeGraphState` and a `Runtime`, and renders egui on each
//! `RedrawRequested`. What it owns and what one frame does live in
//! `editor_state/`; the window that hosts it in `editor_window`.
//!
//! UI-only - anything that other apps (MapGyver, Chataigne) might also want
//! belongs in `coollab-formats`, `compiler`, `runtime`, or a shared
//! package, not here. The legacy
//! `editor-dioxus` crate is deprecated; do not add features there.
//!
//! A library, which `main.rs` runs and the editor bench drives headless
//! (`TestEditor`, behind the `test-support` feature).

// Proving a `Simulation` is `Send` (the compile task hands one over) unfolds
// wgpu's types deeper than the default limit of 128.
#![recursion_limit = "256"]

mod attribute_icons;
mod audio_window;
#[cfg(feature = "test-support")]
#[expect(
    clippy::print_stdout,
    clippy::expect_used,
    reason = "a dev-only bench: it fails loudly, and reports to its terminal"
)]
pub mod benchmarking;
mod cleanup_prompt;
mod command;
mod command_button;
mod conflicts_window;
mod controller_widgets;
mod controllers;
mod controllers_window;
mod cursor;
mod debug_options;
mod directories;
mod document;
mod editor_state;
mod editor_window;
mod errors;
mod feedback;
// Native only: a browser has no path to pick.
#[cfg(not(target_arch = "wasm32"))]
mod file_picker;
mod files;
mod frame_times;
#[cfg(not(target_arch = "wasm32"))]
mod freeze_watchdog;
mod image_export_dialog;
mod import_prompt;
mod inspector;
mod interact_cursor;
mod logging;
mod mappable_value;
mod node_graph;
mod nodes_menu;
mod number_widget;
mod performance_report;
mod placeable;
mod preview;
mod preview_capture;
mod preview_png;
mod preview_profile;
mod preview_reach;
mod progress_bars;
mod project;
mod project_tab;
mod quit;
mod random;
mod resource_monitor;
mod runtime_jobs;
mod scene_library;
mod scope_recordings;
mod searchable_dropdown;
mod settings;
mod slow_preview;
mod sortable_table;
mod switchers_shown;
mod table_tab;
mod tabs;
#[cfg(any(test, feature = "test-support"))]
#[expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "test code, which may panic, and print the log of a failed test"
)]
pub mod test_harness;
#[cfg(test)]
mod tests;
mod theme;
mod toasts;
mod type_look;
mod ui_tree;
mod watching;
mod whos_here;
mod widgets;
mod window_placement;
mod wire_conversion;

use egui_winit::accesskit_winit;
use std::sync::Arc;
use std::time::Duration;
use utils::{Result, ResultExt};
use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Icon, WindowAttributes, WindowId};

use crate::command::server::DEFAULT_PORT;
use crate::directories::Directories;
use crate::editor_state::EditorEnvironment;
use crate::editor_window::{EditorWindow, WindowMode};
use crate::errors::Errors;
use crate::scene_library::shipped_library_folder;
use coollab_scenes::SceneLibrary;

/// Must match the names of the `.desktop` file and the icons in `app-resources/`
/// (and `APP_ID` in `scripts/generate_icons.py`): Linux desktops find our icon
/// through the `.desktop` file named after the window's app id.
#[cfg(target_os = "linux")]
const APP_ID: &str = "com.coollab_art.Coollab";

/// The editor, until its window closes.
pub fn run() {
    // The log before anything else, so even a failure to start is in it.
    // The error sink right after: what goes wrong before the editor exists
    // is logged as it happens, and shown once the editor is up.
    let mut errors = Errors::default();
    let directories = Directories::of_this_build();
    let log_directory = directories
        .as_ref()
        .map_err(Clone::clone)
        .map(Directories::logs);
    let mut logging = match log_directory.and_then(|directory| logging::init(Some(&directory))) {
        Ok(logging) => logging,
        Err(error) => {
            // No file: the console is all there is.
            #[expect(
                clippy::expect_used,
                reason = "without a file there is nothing to open"
            )]
            let logging = logging::init(None).expect("the console log cannot fail to start");
            errors.report(
                error
                    .context("this session has no log file")
                    .fix("a bug report sent from it will have no log: say what happened in it"),
                None,
            );
            logging
        }
    };
    for warning in std::mem::take(&mut logging.warnings) {
        errors.report(warning, None);
    }
    logging::install_panic_hook();
    logging::install_fatal_handlers();
    tracing::info!(target: "coollab::system", "{}", logging::system_info());
    if let Some(session) = &logging.session {
        tracing::info!(target: "coollab::system", "log: {}", session.file.display());
    }

    // AccessKit's events - a screen reader attaching, or asking for a click -
    // arrive through the event loop.
    #[expect(
        clippy::expect_used,
        reason = "nothing can show an error before the event loop exists"
    )]
    let event_loop = EventLoop::<accesskit_winit::Event>::with_user_event()
        .build()
        .expect("Failed to create event loop");
    let mut app = App {
        state: None,
        logging: Some(logging),
        errors: Some(errors),
        directories,
        port: port_argument(),
        window_mode: window_mode_argument(),
        last_paced_frame: None,
        quitting_since: None,
        accesskit_proxy: event_loop.create_proxy(),
    };

    #[expect(
        clippy::expect_used,
        reason = "the event loop is gone, so is anything that could show the error"
    )]
    event_loop.run_app(&mut app).expect("Event loop failed");
}

struct App {
    state: Option<EditorWindow>,
    /// The log, until the app exits: dropping it flushes the file. Its
    /// session is handed to the editor for `log.read`.
    logging: Option<logging::Logging>,
    /// The error sink until the editor takes it, holding what went wrong
    /// before it existed.
    errors: Option<Errors>,
    /// Computed once, before the log that lives in them.
    directories: Result<Directories>,
    /// Where the HTTP server starts looking for a free port; `--port N`.
    port: Option<u16>,
    window_mode: WindowMode,
    /// When a window off screen last ran a frame. Nothing paces its frames -
    /// a hidden window gets no `RedrawRequested`, and a covered or minimized
    /// one's surface refuses a texture at once rather than waiting for the
    /// display - so the app paces them itself.
    last_paced_frame: Option<Instant>,
    /// When the window disappeared for quitting, while the work that must
    /// finish does.
    quitting_since: Option<Instant>,
    accesskit_proxy: EventLoopProxy<accesskit_winit::Event>,
}

impl ApplicationHandler<accesskit_winit::Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let mut errors = self.errors.take().unwrap_or_default();
        #[expect(
            clippy::expect_used,
            reason = "the window is what shows errors; without one, the panic hook's report is all there is"
        )]
        let window = Arc::new(
            event_loop
                .create_window(window_attributes(&mut errors))
                .expect("Failed to create window"),
        );
        let started = (|| -> Result<EditorWindow> {
            let scene_library = SceneLibrary::new(shipped_library_folder()?)?;
            let environment = EditorEnvironment {
                directories: self.directories.clone()?,
                log: self
                    .logging
                    .as_ref()
                    .and_then(|logging| logging.session.clone()),
                errors,
                feedback_endpoint: Some(feedback::links::FEEDBACK_ENDPOINT.to_owned()),
                library_events: self
                    .logging
                    .as_ref()
                    .map(|logging| logging.library_events.clone())
                    .unwrap_or_default(),
                scope_recorder: self
                    .logging
                    .as_ref()
                    .map(|logging| logging.scope_recorder.clone())
                    .unwrap_or_default(),
                scene_library,
                load_library_files: true,
                server_port: Some(self.port.unwrap_or(DEFAULT_PORT)),
                window: Some(window.clone()),
                watch_for_freezes: true,
                build_blitters_ahead: true,
                clock: None,
                open_devices: control::OpenDevices::Yes,
            };
            EditorWindow::new(window.clone(), self.window_mode, environment)
        })();
        let mut state = match started {
            Ok(state) => state,
            Err(error) => {
                tracing::error!("the editor could not start: {error}");
                // A released build has no console to read the log in.
                #[cfg(not(target_arch = "wasm32"))]
                if self.window_mode == WindowMode::Visible {
                    rfd::MessageDialog::new()
                        .set_level(rfd::MessageLevel::Error)
                        .set_title("Coollab could not start")
                        .set_description(error.to_string())
                        .show();
                }
                event_loop.exit();
                return;
            }
        };
        state.egui_winit_state.init_accesskit(
            event_loop,
            &state.window,
            self.accesskit_proxy.clone(),
        );
        if self.window_mode == WindowMode::Visible {
            state.show();
        }
        self.state = Some(state);
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: accesskit_winit::Event) {
        if let Some(state) = &mut self.state {
            state.on_accesskit_event(event.window_event);
        }
    }

    /// The mouse's own movement, which a locked cursor still reports
    /// (`PointerState::motion`): what drags a number where the cursor cannot
    /// be moved back (Wayland).
    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (Some(state), DeviceEvent::MouseMotion { delta }) = (&mut self.state, event)
            && state.egui_winit_state.on_mouse_motion(delta)
        {
            state.request_frame();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        const FRAME_INTERVAL: Duration = Duration::from_millis(16);
        // Long enough for any save; short enough that a task that never ends
        // cannot leave an invisible Coollab running for good.
        const QUIT_PATIENCE: Duration = Duration::from_secs(60);

        let Some(state) = &mut self.state else {
            return;
        };
        let now = Instant::now();
        if state.is_quitting() {
            // Gone from the screen at once; the rest happens unseen.
            let since = *self.quitting_since.get_or_insert_with(|| {
                state.window.set_visible(false);
                now
            });
            let gave_up = now.duration_since(since) >= QUIT_PATIENCE;
            if state.may_exit() || gave_up {
                if gave_up {
                    tracing::error!(
                        "quitting without waiting any longer for the work that should have finished first"
                    );
                }
                state.shut_down();
                event_loop.exit();
                return;
            }
        } else if state.is_on_screen() {
            // The redraws pace the frames. A deadline left from when the
            // window was off screen would, once past, wake the loop at once,
            // again and again.
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self
            .last_paced_frame
            .is_none_or(|last| now.duration_since(last) >= FRAME_INTERVAL)
        {
            state.render();
            self.last_paced_frame = Some(now);
            if state.is_on_screen() {
                // Back on screen: the display paces the frames again.
                state.window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(now + FRAME_INTERVAL));
    }

    /// Every way out that is not a crash comes here - the editor quitting,
    /// and macOS's Cmd+Q, after which `run_app` never returns - so the
    /// marker goes and the file is flushed here, not after `run_app`.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // The editor first, so what it writes as it goes (the gesture under
        // way) still reaches the file.
        self.state = None;
        if let Some(logging) = self.logging.take() {
            logging.exit_cleanly();
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = &mut self.state else {
            return;
        };

        let response = state
            .egui_winit_state
            .on_window_event(&state.window, &event);
        if response.repaint {
            state.request_frame();
        }
        if response.consumed {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                state.request_quit();
                state.request_frame();
            }
            WindowEvent::Resized(size) => {
                state.resize(size);
                state.remember_placement();
                state.request_frame();
            }
            WindowEvent::Moved(_) => state.remember_placement(),
            WindowEvent::RedrawRequested => {
                // Off screen, `about_to_wait` paces the frames: one asked for
                // before the window left the screen is not drawn.
                if state.is_on_screen() {
                    state.render();
                    state.request_frame();
                }
            }
            WindowEvent::Occluded(occluded) => {
                state.set_occluded(occluded);
                state.request_frame();
            }
            _ => {}
        }
    }
}

fn window_attributes(errors: &mut Errors) -> WindowAttributes {
    let icon = window_icon()
        .internal_context("the window icon could not be decoded")
        .inspect_err(|error| errors.report(error.clone(), None))
        .ok();
    let attributes = WindowAttributes::default()
        // A checkout's build beside an installed Coollab: told apart in the
        // taskbar. The version is in Help > About, not in the title.
        .with_title(if cfg!(debug_assertions) {
            "Coollab (dev)"
        } else {
            "Coollab"
        })
        .with_window_icon(icon)
        .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0))
        // AccessKit must be attached before the window is first shown. Not
        // maximized yet either: on Windows, winit maximizes a hidden window by
        // showing it, then hides it again, which flashes it on screen.
        .with_visible(false);
    // Both traits name the method `with_name`, hence the qualified calls.
    #[cfg(target_os = "linux")]
    let attributes = {
        use winit::platform::wayland::WindowAttributesExtWayland;
        use winit::platform::x11::WindowAttributesExtX11;
        let attributes = WindowAttributesExtWayland::with_name(attributes, APP_ID, "Coollab");
        WindowAttributesExtX11::with_name(attributes, APP_ID, "Coollab")
    };
    attributes
}

/// The icon in the title bar, the taskbar and alt-tab on Windows and X11.
/// macOS takes it from the `.app` bundle and Wayland from the `.desktop` file,
/// and both ignore this.
fn window_icon() -> Result<Icon> {
    let image =
        image::load_from_memory(include_bytes!("../app-resources/icons/window.png"))?.into_rgba8();
    let (width, height) = image.dimensions();
    Ok(Icon::from_rgba(image.into_raw(), width, height)?)
}

/// `--hidden`: run without showing the window, for a client driving the
/// editor over HTTP. It still renders, and `window.screenshot` still
/// captures the UI - at 1280x720 points, since a hidden window is never
/// maximized. It neither opens where the last window was nor remembers
/// where it is.
fn window_mode_argument() -> WindowMode {
    if std::env::args_os()
        .skip(1)
        .any(|argument| argument == "--hidden")
    {
        WindowMode::Hidden
    } else {
        WindowMode::Visible
    }
}

/// `--port N`: the first port the HTTP server tries, instead of the default.
/// For when the default range is taken by something unrelated.
fn port_argument() -> Option<u16> {
    // `args_os`: `args` panics on an argument that is not Unicode, which
    // the OS may well pass (a file path, on Windows).
    let mut arguments = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned());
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

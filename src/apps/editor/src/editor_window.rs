//! Hosts the `EditorState` in a winit window: its surface, its input, and
//! the OS accessibility layer.

use egui_winit::accesskit_winit;
use std::sync::Arc;
use utils::{ImageSize, Result, ResultExt, UiThreadScope, internal_error};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::monitor::MonitorHandle;
use winit::window::Window;

use crate::command::commands;
use crate::cursor;
use crate::editor_state::{EditorEnvironment, EditorState, PaintTarget};
use crate::errors::StatusKey;
use crate::frame_times::{Phase, WindowPresence};
use crate::window_placement::{
    Area, Monitor, NormalWindow, Observed, Size, WindowPlacement, where_to_open,
};
use runtime::{Runtime, configure_default_surface, new_instance, request_gpu};

/// Whether the window is on screen. A hidden one draws nothing to its
/// surface, but runs every frame and answers every command the same.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Visible,
    Hidden,
}

pub struct EditorWindow {
    editor: EditorState,
    pub window: Arc<Window>,
    window_mode: WindowMode,
    /// What makes the surface again when it is lost.
    instance: wgpu::Instance,
    device: wgpu::Device,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    /// The OS said the window is covered or minimized
    /// (`WindowEvent::Occluded`, on macOS and X11).
    occluded: bool,
    /// The surface's last frame was refused as unseen (`Occluded` on macOS,
    /// where wgpu asks the window) or not given in time: tried again at the
    /// paced frames' rate until one is given.
    surface_unseen: bool,
    egui_ctx: egui::Context,
    pub egui_winit_state: egui_winit::State,
    /// What egui-winit keeps of the window while applying its commands.
    viewport_info: egui::ViewportInfo,
    /// A screen reader or another assistive technology is reading the UI, so
    /// egui describes it every frame.
    assistive_technology_attached: bool,
    /// The thread running the window is the UI thread for the window's life, once the editor is
    /// made - its frames, its events, the Main and Gpu slices polled in them: slow work there fails
    /// a debug build (`utils::debug_assert_off_ui_thread`).
    _ui_thread: UiThreadScope,
}

impl EditorWindow {
    pub fn new(
        window: Arc<Window>,
        window_mode: WindowMode,
        environment: EditorEnvironment,
    ) -> Result<Self> {
        let instance = new_instance();
        let surface = instance
            .create_surface(window.clone())
            .context("could not create the window's surface")?;

        let (adapter, device, queue) = pollster::block_on(request_gpu(&instance, Some(&surface)))?;
        {
            let info = adapter.get_info();
            tracing::info!(
                target: "coollab::system",
                "gpu: {} ({:?}, {}, driver {} {})",
                info.name, info.device_type, info.backend, info.driver, info.driver_info
            );
            for monitor in window.available_monitors() {
                let size = monitor.size();
                tracing::info!(
                    target: "coollab::system",
                    "display: {} {}x{} at {:.2}x, {} Hz",
                    monitor.name().unwrap_or_default(),
                    size.width,
                    size.height,
                    monitor.scale_factor(),
                    monitor
                        .refresh_rate_millihertz()
                        .map(|millihertz| (millihertz / 1000).to_string())
                        .unwrap_or_else(|| "?".to_owned())
                );
            }
        }

        let surface_caps = surface.get_capabilities(&adapter);
        let size = window.inner_size();
        let surface_config = configure_default_surface(
            &surface,
            &device,
            &surface_caps,
            ImageSize::new_clamped(size.width, size.height),
        )?;

        let egui_ctx = egui::Context::default();
        let egui_winit_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui_ctx.viewport_id(),
            &window,
            None,
            None,
            None,
        );
        cursor::record_platform_capabilities(&window, &egui_ctx);
        let runtime = Runtime::new_from_existing(adapter, device.clone(), queue);
        let editor = EditorState::new(&egui_ctx, runtime, surface_config.format, environment)?;

        Ok(Self {
            editor,
            window,
            window_mode,
            instance,
            device,
            surface,
            surface_config,
            occluded: false,
            surface_unseen: false,
            egui_ctx,
            egui_winit_state,
            viewport_info: egui::ViewportInfo::default(),
            assistive_technology_attached: false,
            _ui_thread: UiThreadScope::enter(),
        })
    }

    pub fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    /// Shows the window where it was when the editor last ran, or maximized
    /// on the primary monitor when its monitor is gone (`window_placement`).
    /// Placed before it is shown, so it never appears anywhere else first.
    pub fn show(&self) {
        let window = &self.window;
        let monitors: Vec<Monitor> = window
            .available_monitors()
            .map(|handle| monitor_of(&handle))
            .collect();
        let saved = self.editor.settings().window_placement.as_ref();
        match saved.and_then(|saved| Some((saved, where_to_open(saved, &monitors)?))) {
            Some((saved, open_at)) => {
                // The position first: a monitor of another scale changes the size.
                // TODO(Editor) on macOS a physical position is converted with the window's scale,
                // not the target monitor's: on a second monitor of another scale, it lands elsewhere.
                window.set_outer_position(PhysicalPosition::new(open_at.outer_x, open_at.outer_y));
                if let Some(inner) = open_at.inner {
                    // Applied later, through a `Resized`, where it is not at once.
                    let _ = window.request_inner_size(PhysicalSize::new(inner.width, inner.height));
                }
                window.set_maximized(saved.maximized);
            }
            None => {
                if let Some(primary) = window.primary_monitor() {
                    window.set_outer_position(primary.position());
                }
                window.set_maximized(true);
            }
        }
        window.set_visible(true);
    }

    /// Keeps where the window is now, for the next start. Only a window the
    /// user sees: not a hidden editor's, nor one quitting, nor one not shown
    /// yet, whose size at creation is not where the user put it. The window
    /// mode is checked apart, since some platforms cannot tell visibility.
    pub fn remember_placement(&mut self) {
        if self.window_mode != WindowMode::Visible
            || self.editor.is_quitting()
            || self.window.is_visible() == Some(false)
            || self.window.is_minimized() == Some(true)
        {
            return;
        }
        let Some(observed) = observe(&self.window) else {
            return;
        };
        let placement =
            WindowPlacement::of(observed, self.editor.settings().window_placement.as_ref());
        self.editor.remember_window_placement(placement);
    }

    /// The OS covered or minimized the window, or showed it again.
    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
    }

    /// Whether the frames are drawn on screen, the display pacing them. When
    /// not, nothing waits for the display, so the app paces them itself.
    pub fn is_on_screen(&self) -> bool {
        self.may_draw() && !self.surface_unseen
    }

    /// Whether this frame asks the surface for a texture to draw on: a
    /// minimized window has no surface, and a hidden one - or one quitting,
    /// already gone from the screen - has nobody to show it to. A window
    /// capture needs neither.
    fn may_draw(&self) -> bool {
        self.window_mode == WindowMode::Visible
            && !self.editor.is_quitting()
            && !self.occluded
            && self.window.is_minimized() != Some(true)
    }

    fn presence(&self) -> WindowPresence {
        if !self.is_on_screen() {
            WindowPresence::Unseen
        } else if self.window.has_focus() {
            WindowPresence::Frontmost
        } else {
            WindowPresence::Unfocused
        }
    }

    /// One frame of the editor, put on the window's surface.
    #[tracing::instrument(name = "frame", skip_all)]
    pub fn render(&mut self) {
        self.editor.before_frame(self.presence());
        let mut raw_input = self.egui_winit_state.take_egui_input(&self.window);
        raw_input.events.extend(self.editor.take_input_events());
        let editor = &mut self.editor;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| editor.ui(ui));
        self.editor.after_frame();
        if self.assistive_technology_attached || self.editor.wants_accesskit() {
            self.egui_ctx.enable_accesskit();
        } else {
            self.egui_ctx.disable_accesskit();
        }

        self.egui_winit_state.handle_platform_output(
            &self.window,
            std::mem::take(&mut full_output.platform_output),
        );
        if let Some(viewport) = full_output.viewport_output.remove(&egui::ViewportId::ROOT) {
            self.apply_viewport_commands(viewport.commands);
        }
        let surface_texture = if self.may_draw() {
            let timer = self.editor.begin_phase(Phase::AcquireSurface);
            let texture = self.surface_texture();
            self.editor.end_phase(timer);
            texture
        } else {
            None
        };
        self.editor.paint(
            &self.egui_ctx,
            full_output.shapes,
            full_output.textures_delta,
            full_output.pixels_per_point,
            PaintTarget {
                surface_texture,
                size_in_pixels: [self.surface_config.width, self.surface_config.height],
            },
        );
    }

    /// Applies what the frame asked of the window: the cursor's commands
    /// ourselves, so a refusal reaches `PointerCapabilities`; the others as
    /// egui-winit does, a cut, copy or paste a widget asked for arriving
    /// as the keys' would, in the next frame's input.
    fn apply_viewport_commands(&mut self, commands: Vec<egui::ViewportCommand>) {
        let others: Vec<_> = (commands.into_iter())
            .filter(|command| {
                !cursor::try_apply_cursor_command(&self.window, &self.egui_ctx, command)
            })
            .collect();
        let mut actions = Vec::new();
        egui_winit::process_viewport_commands(
            &self.egui_ctx,
            &mut self.viewport_info,
            others,
            &self.window,
            &mut actions,
        );
        for action in actions {
            let event = match action {
                egui_winit::ActionRequested::Cut => Some(egui::Event::Cut),
                egui_winit::ActionRequested::Copy => Some(egui::Event::Copy),
                egui_winit::ActionRequested::Paste => (self.egui_winit_state.clipboard_text())
                    .map(|text| text.replace("\r\n", "\n"))
                    .filter(|text| !text.is_empty())
                    .map(egui::Event::Paste),
                // The editor takes its screenshots from the frame it paints
                // (`window.screenshot`), never through egui.
                egui_winit::ActionRequested::Screenshot(_) => None,
                // A hidden editor already runs its UI every frame (`--hidden`).
                egui_winit::ActionRequested::PaintWhileHidden => None,
            };
            if let Some(event) = event {
                self.egui_winit_state.egui_input_mut().events.push(event);
                self.request_frame();
            }
        }
    }

    /// The surface's next texture, when it gives one. A surface outdated (a
    /// display changed) is configured again and a lost one made again, for
    /// the next frame to draw on.
    fn surface_texture(&mut self) -> Option<wgpu::SurfaceTexture> {
        let mut texture = None;
        let mut unseen = false;
        let mut failed = None;
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(acquired)
            | wgpu::CurrentSurfaceTexture::Suboptimal(acquired) => texture = Some(acquired),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                unseen = true;
            }
            wgpu::CurrentSurfaceTexture::Outdated => self.configure_surface(),
            wgpu::CurrentSurfaceTexture::Lost => failed = self.recreate_surface().err(),
            wgpu::CurrentSurfaceTexture::Validation => {
                failed = Some(internal_error!(
                    "the window's surface gave no texture to draw the UI on: wgpu raised a validation error"
                ));
            }
        }
        self.surface_unseen = unseen;
        match failed {
            Some(error) => self
                .editor
                .errors
                .set_status(StatusKey::WindowSurface, error, None),
            None => self.editor.errors.clear_status(&StatusKey::WindowSurface),
        }
        texture
    }

    fn configure_surface(&mut self) {
        let size = self.window.inner_size();
        self.resize(size);
    }

    fn recreate_surface(&mut self) -> Result<()> {
        self.surface = self
            .instance
            .create_surface(self.window.clone())
            .context("could not make the window's surface again, once lost")?;
        self.configure_surface();
        Ok(())
    }

    /// What closing the window does: `process.quit`, run with the next frame.
    pub fn request_quit(&mut self) {
        self.editor.push_command(commands::process::Quit);
    }

    /// The window should disappear: only work that must finish is left.
    pub fn is_quitting(&self) -> bool {
        self.editor.is_quitting()
    }

    /// Quitting, and nothing that must finish is left.
    pub fn may_exit(&self) -> bool {
        self.editor.may_exit()
    }

    pub fn shut_down(&self) {
        self.editor.shut_down();
    }

    /// From the operating system's accessibility layer, through the event
    /// loop.
    pub fn on_accesskit_event(&mut self, event: accesskit_winit::WindowEvent) {
        match event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.assistive_technology_attached = true;
                self.egui_ctx.enable_accesskit();
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                self.egui_winit_state.on_accesskit_action_request(request);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.assistive_technology_attached = false;
            }
        }
        self.request_frame();
    }

    /// Asks for the next frame. Off screen, nothing does: `about_to_wait`
    /// paces the frames itself, and a redraw asked for would come back at
    /// once - egui answers `RedrawRequested` with a repaint, so each frame
    /// would ask for the next, thousands a second.
    pub fn request_frame(&self) {
        if self.is_on_screen() {
            self.window.request_redraw();
        }
    }
}

/// What `window` tells of where it is; `None` when it is on no monitor.
fn observe(window: &Window) -> Option<Observed> {
    let monitor = monitor_of(&window.current_monitor()?);
    let maximized = window.is_maximized();
    let normal = if maximized {
        None
    } else {
        // Wayland gives no position.
        window.outer_position().ok().map(|position| {
            let outer = window.outer_size();
            let inner = window.inner_size();
            NormalWindow {
                outer: Area {
                    x: position.x,
                    y: position.y,
                    width: outer.width,
                    height: outer.height,
                },
                inner: Size {
                    width: inner.width,
                    height: inner.height,
                },
            }
        })
    };
    Some(Observed {
        monitor,
        maximized,
        normal,
    })
}

fn monitor_of(handle: &MonitorHandle) -> Monitor {
    let position = handle.position();
    let size = handle.size();
    Monitor {
        name: handle.name(),
        area: Area {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        },
    }
}

//! Hosts the `EditorState` in a winit window: its surface, its input, and
//! the OS accessibility layer.

use egui_winit::accesskit_winit;
use std::sync::Arc;
use utils::{ImageSize, Result, ResultExt};
use winit::window::Window;

use crate::command::commands;
use crate::editor_state::{EditorEnvironment, EditorState, PaintTarget};
use runtime::{Runtime, configure_default_surface, request_gpu};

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
    device: wgpu::Device,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    pub egui_winit_state: egui_winit::State,
    /// A screen reader or another assistive technology is reading the UI, so
    /// egui describes it every frame.
    assistive_technology_attached: bool,
}

impl EditorWindow {
    pub fn new(
        window: Arc<Window>,
        window_mode: WindowMode,
        environment: EditorEnvironment,
    ) -> Result<Self> {
        let instance = wgpu::Instance::default();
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
        let runtime = Runtime::new_from_existing(adapter, device.clone(), queue);
        let editor = EditorState::new(&egui_ctx, runtime, surface_config.format, environment)?;

        Ok(Self {
            editor,
            window,
            window_mode,
            device,
            surface,
            surface_config,
            egui_ctx,
            egui_winit_state,
            assistive_technology_attached: false,
        })
    }

    pub fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    /// One frame of the editor, put on the window's surface.
    #[tracing::instrument(name = "frame", skip_all)]
    pub fn render(&mut self) {
        self.editor.before_frame();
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
        // A minimized window has no surface to draw on, and a hidden one -
        // or one quitting, already gone from the screen - has nobody to show
        // it to. A window capture needs neither.
        let shown = self.window_mode == WindowMode::Visible && !self.editor.is_quitting();
        let surface_texture = match shown {
            false => None,
            true => match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(texture)
                | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => Some(texture),
                _ => None,
            },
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
        self.window.request_redraw();
    }
}

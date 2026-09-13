//! Active Coollab editor app: egui + winit, single window. Owns a
//! `NodesLibrary` and a `NodeGraphState`, and renders egui on each
//! `RedrawRequested`. There is no `Runtime` here yet and nothing is compiled
//! or rendered from the graph — how the editor holds and shares a `Runtime`
//! is an open design question (see `obsidian-vault/Coollab/Editor.md`).
//! UI-only — anything that other apps (MapGyver, Chataigne) might also want
//! belongs in `compiler-frontend`, `compiler`, `runtime`, or a shared
//! package, not here. The legacy
//! `editor-dioxus` crate is deprecated; do not add features there.

mod gradient_editor;
mod node_graph;
mod nodes_menu;
mod theme;

use egui_demo_lib::View as _;
use std::sync::Arc;
use values::prelude::ColorGradient;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary, read_node_content};
use runtime::configure_default_surface;
use std::path::Path;
use utils::{ImageSize, foldwatch};

use crate::node_graph::NodeGraphState;
use crate::nodes_menu::nodes_menu;

fn main() {
    tracing_subscriber::fmt::init();

    let mut app = App::default();
    let event_loop = EventLoop::new().expect("Failed to create event loop");

    event_loop.run_app(&mut app).expect("Event loop failed");
}

#[derive(Default)]
struct App {
    state: Option<AppState>,
}

struct AppState {
    nodes_lib: NodesLibrary,
    node_graph: NodeGraphState,
    window: Arc<Window>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    egui_winit_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    dock_state: egui_dock::DockState<Tab>,
}

impl AppState {
    fn new(window: Arc<Window>) -> Self {
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(window.clone())
            .expect("Failed to create surface");

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .expect("Failed to find a suitable GPU adapter");

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("editor device"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("Failed to create GPU device");

        let surface_caps = surface.get_capabilities(&adapter);
        let size = window.inner_size();
        let surface_config = configure_default_surface(
            &surface,
            &device,
            &surface_caps,
            ImageSize::new_clamped(size.width, size.height),
        );

        let egui_ctx = egui::Context::default();
        egui_extras::install_image_loaders(&egui_ctx);
        theme::apply(&egui_ctx, &theme::Palette::dark());
        let egui_winit_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui_ctx.viewport_id(),
            &window,
            None,
            None,
            None,
        );
        let egui_renderer = egui_wgpu::Renderer::new(
            &device,
            surface_config.format,
            egui_wgpu::RendererOptions::default(),
        );

        let nodes_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
        // TODO(Editor) Surface this through Result instead of panicking - needs AppState::new
        // to become Result<Self>. The surrounding .expect() calls follow the same pattern.
        let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"])
            .expect("Failed to start node watcher");

        if let Err(error) = watcher.poll() {
            tracing::error!("Node watcher poll failed: {error}");
        }
        let mut nodes_lib = NodesLibrary::default();
        {
            let mut has_changed = false;
            watcher.for_each_event(|path: &Path, event: foldwatch::Event| {
                has_changed = true;
                match event {
                    foldwatch::Event::Added | foldwatch::Event::Changed => {
                        if let (Ok(id), Ok(content)) = (
                            NodeDefinitionId::from_path(path, &nodes_path),
                            read_node_content(path),
                        ) && let Err(error) = nodes_lib.add_or_replace_node(&id, content)
                        {
                            tracing::warn!("Invalid node '{}': {error}", id.name);
                        }
                    }
                    foldwatch::Event::Removed => {
                        if let Ok(id) = NodeDefinitionId::from_path(path, &nodes_path) {
                            nodes_lib.remove_node(&id);
                        }
                    }
                }
            });
        }

        let node_graph = NodeGraphState::new_with_demo(&nodes_lib);

        Self {
            window,
            nodes_lib,
            node_graph,
            device,
            queue,
            surface,
            surface_config,
            egui_ctx,
            egui_winit_state,
            egui_renderer,
            dock_state: create_dock_state(),
        }
    }

    fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    fn render(&mut self) {
        let raw_input = self.egui_winit_state.take_egui_input(&self.window);

        let dock_state = &mut self.dock_state;
        let nodes_lib = &self.nodes_lib;
        let node_graph = &mut self.node_graph;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            let style = egui_dock::Style::from_egui(ui.style());
            let mut viewer = TabViewerImpl {
                nodes_lib,
                node_graph,
            };
            egui_dock::DockArea::new(dock_state)
                .style(style)
                .show_inside(ui, &mut viewer);
        });

        self.egui_winit_state
            .handle_platform_output(&self.window, full_output.platform_output);

        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.surface_config.width, self.surface_config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        // Upload egui textures
        for (id, image_deltas) in full_output.textures_delta.set.drain() {
            for image_delta in &image_deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, id, image_delta);
            }
        }

        // Update egui vertex/index buffers
        let mut upload_encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let command_buffers = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut upload_encoder,
            &paint_jobs,
            &screen_descriptor,
        );

        // Acquire surface texture
        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            _ => return,
        };
        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // Render egui
        let mut render_encoder =
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("egui render"),
                });
        let render_pass = render_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(theme::to_wgpu_color(
                        theme::Palette::dark().background,
                    )),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        });
        // forget_lifetime() converts RenderPass<'encoder> to RenderPass<'static>,
        // required by egui_wgpu::Renderer::render.
        let mut render_pass = render_pass.forget_lifetime();
        self.egui_renderer
            .render(&mut render_pass, &paint_jobs, &screen_descriptor);
        drop(render_pass);

        // Submit
        let mut all_commands = command_buffers;
        all_commands.push(upload_encoder.finish());
        all_commands.push(render_encoder.finish());
        self.queue.submit(all_commands);
        self.queue.present(surface_texture);

        // Free released egui textures
        for id in full_output.textures_delta.free.drain() {
            self.egui_renderer.free_texture(&id);
        }
    }
}

enum Tab {
    Preview,
    NodeGraph,
    NodesLibrary,
    Properties,
    WidgetGallery(egui_demo_lib::WidgetGallery),
    GradientEditor(ColorGradient),
}

struct TabViewerImpl<'a> {
    nodes_lib: &'a NodesLibrary,
    node_graph: &'a mut NodeGraphState,
}

impl<'a> egui_dock::TabViewer for TabViewerImpl<'a> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        match tab {
            Tab::Preview => "Preview".into(),
            Tab::NodeGraph => "Node Graph".into(),
            Tab::NodesLibrary => "Nodes Library".into(),
            Tab::Properties => "Properties".into(),
            Tab::WidgetGallery(_) => "Widget Gallery".into(),
            Tab::GradientEditor(_) => "Gradient Editor".into(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Preview => {
                ui.centered_and_justified(|ui| {
                    ui.label("Preview (wgpu render target will go here)");
                });
            }
            Tab::NodeGraph => {
                self.node_graph.show(ui, self.nodes_lib);
            }
            Tab::NodesLibrary => {
                // Standalone library tab just shows the generator nodes for now;
                // it doesn't act on selection.
                let _ = nodes_menu(ui, self.nodes_lib, crate::nodes_menu::OpKind::Generator);
            }
            Tab::Properties => {
                ui.label("Properties");
                ui.separator();
                ui.label("Select a node to see its properties.");
            }
            Tab::WidgetGallery(gallery) => {
                gallery.ui(ui);
            }
            Tab::GradientEditor(gradient) => {
                gradient_editor::gradient_editor_ui(ui, gradient);
            }
        }
    }

    /// egui_dock keys each tab's `Ui` off this, so it must not depend on where
    /// the tab currently sits: a positional id flips between egui's two render
    /// passes when the dock re-lays-out, which flips every widget id nested
    /// inside the tab. One id per tab kind, since the layout holds one of each.
    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(match tab {
            Tab::Preview => "preview",
            Tab::NodeGraph => "node_graph",
            Tab::NodesLibrary => "nodes_library",
            Tab::Properties => "properties",
            Tab::WidgetGallery(_) => "widget_gallery",
            Tab::GradientEditor(_) => "gradient_editor",
        })
    }

    fn closeable(&mut self, _tab: &mut Tab) -> bool {
        false
    }
}

fn create_dock_state() -> egui_dock::DockState<Tab> {
    // Layout: [Preview | Node Graph | Library/Properties/Gallery/GradientEditor tabs]
    let mut dock_state = egui_dock::DockState::new(vec![Tab::Preview]);
    let surface = dock_state.main_surface_mut();

    let [_left, center] =
        surface.split_right(egui_dock::NodeIndex::root(), 0.33, vec![Tab::NodeGraph]);
    let [_center, _right_tabs] = surface.split_right(
        center,
        0.5,
        vec![
            Tab::NodesLibrary,
            Tab::Properties,
            Tab::WidgetGallery(egui_demo_lib::WidgetGallery::default()),
            Tab::GradientEditor(ColorGradient::default()),
        ],
    );

    dock_state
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
                        .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0)),
                )
                .expect("Failed to create window"),
        );
        self.state = Some(AppState::new(window));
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

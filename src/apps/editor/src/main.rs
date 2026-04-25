mod gradient_editor;
mod node_graph;
mod nodes_menu;
mod theme;

use egui_demo_lib::View as _;
use std::sync::Arc;
use variables::prelude::ColorGradient;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

use compiler::nodeslib::{NodeDefinitionId, NodesLibrary};
use std::path::Path;
use std::time::Duration;
use utils::foldwatch;

use crate::node_graph::NodeGraphState;
use crate::nodes_menu::nodes_menu;

fn get_node_content(path: &Path) -> utils::Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

fn get_node_definition_id(path: &Path, nodes_root_path: &Path) -> utils::Result<NodeDefinitionId> {
    // Get relative path
    let relative = path
        .strip_prefix(nodes_root_path)
        .expect("target is not inside base");

    // Split into components
    let components: Vec<&str> = relative
        .components()
        .map(|c| c.as_os_str().to_str().unwrap())
        .collect();

    if components.len() != 3 {
        return Err("Wrong nb folders".into()); // TODO nicer error
    }

    Ok(NodeDefinitionId {
        tab: components[0].into(),
        category: components[1].into(),
        name: components[2].into(), // TODO do we need to remove the extension?
    })
}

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
        let surface_format = surface_caps
            .formats
            .iter()
            .find(|f| !f.is_srgb())
            .copied()
            .unwrap_or(surface_caps.formats[0]);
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
        surface.configure(&device, &surface_config);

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
            surface_format,
            egui_wgpu::RendererOptions::default(),
        );

        let nodes_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
        let mut watcher = match foldwatch::Watcher::new([nodes_path.clone()], ["fs"]) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::error!("Failed to start node watcher: {error}");
                panic!("sdfs");
                // return;
            }
        };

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
                            get_node_definition_id(path, &nodes_path),
                            get_node_content(path),
                        ) {
                            if let Err(error) = nodes_lib.add_or_replace_node(&id, content) {
                                tracing::warn!("Invalid node '{}': {error}", id.name);
                            }
                        }
                    }
                    foldwatch::Event::Removed => {
                        if let Ok(id) = get_node_definition_id(path, &nodes_path) {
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
        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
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
        for (id, image_delta) in &full_output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, image_delta);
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
        surface_texture.present();

        // Free released egui textures
        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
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
                let _ = nodes_menu(ui, self.nodes_lib, crate::nodes_menu::NodeKind::Generator);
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

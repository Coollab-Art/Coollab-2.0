//! Active Coollab editor app: egui + winit, single window. Owns a
//! `NodesLibrary`, a `NodeGraphState` and a `Runtime`, and renders egui on each
//! `RedrawRequested`.
//!
//! The `Runtime` shares the wgpu device egui draws with, and both compilation
//! and graph rendering run synchronously on the UI thread, right before egui.
//! That is the simplest shape, deliberately, not the settled one - how the
//! editor should hold and share a `Runtime` is still open, and belongs with the
//! Task system (see `obsidian-vault/Coollab/Editor.md`).
//!
//! UI-only - anything that other apps (MapGyver, Chataigne) might also want
//! belongs in `compiler-frontend`, `compiler`, `runtime`, or a shared
//! package, not here. The legacy
//! `editor-dioxus` crate is deprecated; do not add features there.

// No tab hosts it any more: a gradient editor belongs in the Inspector, as the
// widget for a gradient parameter, which the Inspector does not show yet.
#[allow(dead_code)]
mod gradient_editor;
mod node_graph;
mod nodes_menu;
mod theme;

use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary, read_node_content};
use compiler_frontend::ui_graph::build_data_graph;
use runtime::{ImageData, Runtime, configure_default_surface, register_system_variables};
use std::path::{Path, PathBuf};
use utils::{Error, ImageSize, Result, foldwatch};
use variables::prelude::{Blackboard, VariableStore};

use crate::node_graph::{NodeGraphState, NodesMenuRequest};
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

/// The last frame the graph produced, and its binding into egui.
struct Preview {
    /// Held so the runtime's texture pool cannot recycle the texture egui is
    /// about to sample: it only reuses one nothing else still references.
    image: ImageData,
    texture_id: egui::TextureId,
}

struct AppState {
    nodes_lib: NodesLibrary,
    nodes_path: PathBuf,
    node_watcher: foldwatch::Watcher,
    node_graph: NodeGraphState,
    runtime: Runtime,
    blackboard: Blackboard,
    preview: Option<Preview>,
    /// The size the Preview tab had last frame - an input to rendering, known
    /// before anything has been rendered and kept when a compile fails.
    preview_size: Option<ImageSize>,
    /// What went wrong the last time we tried to compile or render.
    last_error: Option<Error>,
    /// What the nodes menu is open for. `None` while it is closed.
    nodes_menu_request: Option<NodesMenuRequest>,
    /// Smoothed over several frames, because the raw per-frame rate flickers
    /// too fast to read.
    frames_per_second: f32,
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

        // The Runtime shares this device, so it must carry the features the
        // Runtime's own `WgpuContext` asks for - `FLOAT32_FILTERABLE` for
        // float-format ISF buffers, `POLYGON_MODE_LINE` for the wireframe
        // renderer.
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("editor device"),
            required_features: wgpu::Features::FLOAT32_FILTERABLE
                | wgpu::Features::POLYGON_MODE_LINE,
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

        let (nodes_lib, nodes_path, watcher) = load_nodes_library_watched();

        let runtime = Runtime::new_from_existing(adapter, device.clone(), queue.clone());
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);

        Self {
            window,
            nodes_lib,
            nodes_path,
            node_watcher: watcher,
            node_graph: NodeGraphState::new(),
            runtime,
            blackboard,
            preview: None,
            preview_size: None,
            last_error: None,
            nodes_menu_request: None,
            frames_per_second: 0.0,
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

    /// Rebuild the executable graph from what the user authored, and hand it to
    /// the runtime. On failure the runtime keeps the function it already has,
    /// so the preview goes on showing the last good frame.
    fn recompile(&mut self) -> Result<()> {
        let Some(ui_graph) = self.node_graph.to_ui_graph(&self.nodes_lib)? else {
            return Ok(()); // Nothing selected to preview.
        };
        let graph = build_data_graph(&ui_graph, &self.nodes_lib, &self.nodes_path)?;
        let desc = compiler::compile(Box::new(graph))?;
        self.runtime.set_rt_function(&desc)?;

        // Seed the blackboard from the freshly declared variables. The desc is
        // not kept: from here the runtime owns the function and the blackboard
        // owns the variables.
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        for (id, variable) in desc.all_variables() {
            blackboard.register(id.clone(), variable.clone());
        }
        // Carry over what the user had already set, for every variable that
        // still exists. Only as stable as the ids are - two nodes swapping
        // labels would swap values - see [[Node Identity]].
        blackboard.restore_values_from(&self.blackboard);
        self.blackboard = blackboard;
        Ok(())
    }

    /// Render one frame of the graph and bind it into egui.
    fn render_preview(&mut self) -> Result<()> {
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        self.runtime.update_variables(&mut self.blackboard)?;
        let image = self.runtime.render(&self.blackboard, render_size)?;
        let texture = self.runtime.as_gpu_texture(&image)?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        match &mut self.preview {
            // Re-point the id we already handed egui, so ids don't pile up one
            // per frame.
            Some(preview) => {
                self.egui_renderer.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                    preview.texture_id,
                );
                preview.image = image;
            }
            None => {
                let texture_id = self.egui_renderer.register_native_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                );
                self.preview = Some(Preview { image, texture_id });
            }
        }
        Ok(())
    }

    /// Pick up node files added, changed or removed on disk.
    // TODO(Editor) polls every frame. It belongs on a low-priority background
    // task once the Task system exists.
    fn poll_node_files(&mut self) {
        if let Err(error) = self.node_watcher.poll() {
            tracing::error!("Node watcher poll failed: {error}");
            return;
        }
        let changed = nodes_lib_apply_events(
            &mut self.node_watcher,
            &mut self.nodes_lib,
            &self.nodes_path,
        );
        // An edited shader has to reach the preview, so recompile.
        self.node_graph.is_dirty |= changed;
    }

    fn update_frames_per_second(&mut self) {
        const SMOOTHING: f32 = 0.05;

        // `stable_dt` rather than `unstable_dt`: it ignores the outliers a
        // window manager throws in, which are not what the user is measuring.
        let delta_time_in_seconds = self.egui_ctx.input(|input| input.stable_dt);
        if delta_time_in_seconds <= 0.0 {
            return;
        }
        let measured = 1.0 / delta_time_in_seconds;
        self.frames_per_second += (measured - self.frames_per_second) * SMOOTHING;
    }

    fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    /// One frame: bring the graph up to date, render it, then draw the UI that
    /// displays the result. The graph renders *before* egui so its texture is
    /// ready to be drawn this frame - which is also why the preview's size is a
    /// frame old (see `show_preview`).
    fn render(&mut self) {
        self.poll_node_files();

        if self.node_graph.is_dirty {
            self.node_graph.is_dirty = false;
            self.last_error = self.recompile().err();
        }
        if let Err(error) = self.render_preview() {
            self.last_error = Some(error);
        }

        let raw_input = self.egui_winit_state.take_egui_input(&self.window);

        self.update_frames_per_second();

        let dock_state = &mut self.dock_state;
        let nodes_lib = &self.nodes_lib;
        let node_graph = &mut self.node_graph;
        let nodes_menu_request = &mut self.nodes_menu_request;
        let preview = self.preview.as_ref();
        let preview_size = &mut self.preview_size;
        let last_error = self.last_error.as_ref();
        let frames_per_second = self.frames_per_second;
        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            let style = egui_dock::Style::from_egui(ui.style());
            let mut viewer = TabViewerImpl {
                nodes_lib,
                node_graph,
                nodes_menu_request,
                preview,
                preview_size,
                last_error,
                frames_per_second,
            };
            egui_dock::DockArea::new(dock_state)
                .style(style)
                .show_inside(ui, &mut viewer);

            // Outside the dock, so it is centred on the screen and lives on the
            // top layer rather than inside snarl's transformed sublayer.
            show_nodes_menu_modal(ui.ctx(), nodes_lib, node_graph, nodes_menu_request);
        });

        self.paint_egui(full_output);
    }

    /// Rasterize the UI egui just built and put it on the screen.
    fn paint_egui(&mut self, mut full_output: egui::FullOutput) {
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

/// The node files we ship, and the watcher that keeps the library in step with
/// them.
// TODO(Editor) Surface this through Result instead of panicking - needs
// AppState::new to become Result<Self>. The surrounding .expect() calls follow
// the same pattern.
fn load_nodes_library_watched() -> (NodesLibrary, PathBuf, foldwatch::Watcher) {
    let nodes_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
    let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"])
        .expect("Failed to start node watcher");
    if let Err(error) = watcher.poll() {
        tracing::error!("Node watcher poll failed: {error}");
    }
    let mut nodes_lib = NodesLibrary::default();
    nodes_lib_apply_events(&mut watcher, &mut nodes_lib, &nodes_path);
    (nodes_lib, nodes_path, watcher)
}

#[cfg(test)]
fn load_nodes_library() -> (NodesLibrary, PathBuf) {
    let (nodes_lib, nodes_path, _watcher) = load_nodes_library_watched();
    (nodes_lib, nodes_path)
}

/// Drain the watcher's pending events into the library. Shared by startup and
/// the per-frame poll so the two cannot treat a file differently.
fn nodes_lib_apply_events(
    watcher: &mut foldwatch::Watcher,
    nodes_lib: &mut NodesLibrary,
    nodes_path: &Path,
) -> bool {
    let mut has_changed = false;
    watcher.for_each_event(|path: &Path, event: foldwatch::Event| {
        has_changed = true;
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                if let (Ok(id), Ok(content)) = (
                    NodeDefinitionId::from_path(path, nodes_path),
                    read_node_content(path),
                ) && let Err(error) = nodes_lib.add_or_replace_node(&id, content)
                {
                    tracing::warn!("Invalid node '{}': {error}", id.name);
                }
            }
            foldwatch::Event::Removed => {
                if let Ok(id) = NodeDefinitionId::from_path(path, nodes_path) {
                    nodes_lib.remove_node(&id);
                }
            }
        }
    });
    has_changed
}

enum Tab {
    Preview,
    NodeGraph,
    Inspector,
}

/// Draws the rendered graph, and records the size to render the *next* frame at
/// (the graph is rendered before egui lays this out, so a resize takes one frame
/// to follow).
fn show_preview(
    ui: &mut egui::Ui,
    preview: Option<&Preview>,
    preview_size: &mut Option<ImageSize>,
    last_error: Option<&Error>,
    frames_per_second: f32,
) {
    let available = ui.available_size();
    *preview_size = Some(ImageSize::new_clamped(
        (available.x * ui.ctx().pixels_per_point()) as u32,
        (available.y * ui.ctx().pixels_per_point()) as u32,
    ));

    if let Some(preview) = preview {
        egui::Image::from_texture((preview.texture_id, available))
            .fit_to_exact_size(available)
            .paint_at(ui, ui.max_rect());
    }

    // TODO(Editor) a corner of the preview is where it fits today, not where it
    // belongs - it measures the whole app, not the render. It moves to a status
    // bar once there is one; see [[Editor]].
    ui.painter().text(
        ui.max_rect().right_top() + egui::vec2(-6.0, 6.0),
        egui::Align2::RIGHT_TOP,
        format!("{frames_per_second:.0} FPS"),
        egui::FontId::monospace(12.0),
        egui::Color32::from_white_alpha(160),
    );

    // Over the image rather than instead of it: the last good frame stays
    // visible while a broken edit is being fixed.
    if let Some(error) = last_error {
        let (label, color) = if utils::is_internal(error) {
            (
                "Internal error (this is a bug)",
                egui::Color32::from_rgb(0xff, 0x55, 0xff),
            )
        } else {
            ("Error", egui::Color32::from_rgb(0xff, 0x80, 0x40))
        };
        egui::Frame::popup(ui.style())
            .fill(egui::Color32::from_black_alpha(220))
            .show(ui, |ui| {
                ui.colored_label(color, label);
                ui.label(error.to_string());
            });
    }
}

/// The nodes menu, centred on screen and covering most of it - the shape
/// `Editor.md` asks for. A `Modal` rather than a popup: it dims the backdrop
/// and handles Escape and click-outside itself.
fn show_nodes_menu_modal(
    ctx: &egui::Context,
    nodes_lib: &NodesLibrary,
    node_graph: &mut NodeGraphState,
    request: &mut Option<NodesMenuRequest>,
) {
    const SCREEN_FRACTION: f32 = 0.8;

    let Some(open_request) = request.as_ref() else {
        return;
    };
    let size = ctx.content_rect().size() * SCREEN_FRACTION;

    let mut picked = None;
    let response = egui::Modal::new(egui::Id::new("nodes_menu_modal")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        let tabs = nodes_lib
            .generators
            .iter()
            .chain(nodes_lib.post_process.iter());
        if let Some(definition) = nodes_menu(ui, tabs) {
            picked = Some(definition);
            ui.close();
        }
    });
    if let Some(definition) = picked {
        node_graph.insert_node(open_request, definition, nodes_lib);
    }
    // The back button is where a mouse says "dismiss", and egui's Modal only
    // knows about Escape and clicking outside.
    let dismissed = ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Extra1));
    if response.should_close() || dismissed {
        *request = None;
    }
}

struct TabViewerImpl<'a> {
    nodes_lib: &'a NodesLibrary,
    node_graph: &'a mut NodeGraphState,
    nodes_menu_request: &'a mut Option<NodesMenuRequest>,
    preview: Option<&'a Preview>,
    preview_size: &'a mut Option<ImageSize>,
    last_error: Option<&'a Error>,
    frames_per_second: f32,
}

impl<'a> egui_dock::TabViewer for TabViewerImpl<'a> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        match tab {
            Tab::Preview => "Preview".into(),
            Tab::NodeGraph => "Nodes".into(),
            Tab::Inspector => "Inspector".into(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Preview => {
                show_preview(
                    ui,
                    self.preview,
                    self.preview_size,
                    self.last_error,
                    self.frames_per_second,
                );
            }
            Tab::NodeGraph => {
                if let Some(request) = self.node_graph.show(ui, self.nodes_lib) {
                    *self.nodes_menu_request = Some(request);
                }
            }
            Tab::Inspector => {
                ui.label("Select a node to see its properties.");
            }
        }
    }

    /// Must not depend on where the tab currently sits: egui_dock keys the tab's
    /// `Ui` off this, so a positional id flips between egui's two render passes
    /// and takes every widget id nested inside the tab with it.
    /// See `172-Editor UI Libraries.md`.
    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(match tab {
            Tab::Preview => "preview",
            Tab::NodeGraph => "node_graph",
            Tab::Inspector => "inspector",
        })
    }

    fn closeable(&mut self, _tab: &mut Tab) -> bool {
        false
    }
}

/// Layout: the graph across most of the width, and beside it the Inspector over
/// the Preview.
fn create_dock_state() -> egui_dock::DockState<Tab> {
    let mut dock_state = egui_dock::DockState::new(vec![Tab::NodeGraph]);
    let surface = dock_state.main_surface_mut();

    let [_graph, right] =
        surface.split_right(egui_dock::NodeIndex::root(), 0.65, vec![Tab::Inspector]);
    surface.split_below(right, 0.58, vec![Tab::Preview]);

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
                        .with_maximized(true)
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

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_frontend::ui_graph::{UiGraph, UiNode, UiNodeIndex};

    /// Every node we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. Compilation ends at the desc,
    /// so this needs no GPU. A shader that only breaks at instantiation is not
    /// covered - the snapshot suite is what does that.
    #[test]
    fn every_shipped_node_compiles_when_placed_alone() {
        let (nodes_lib, nodes_path) = load_nodes_library();
        let definitions: Vec<NodeDefinitionId> = nodes_lib
            .generators
            .iter()
            .chain(nodes_lib.post_process.iter())
            .flat_map(|tab| {
                tab.categories.iter().flat_map(move |category| {
                    category.nodes.iter().map(move |node| NodeDefinitionId {
                        tab: tab.name.clone(),
                        category: category.name.clone(),
                        name: node.name.clone(),
                    })
                })
            })
            .collect();
        assert!(
            !definitions.is_empty(),
            "no nodes found under {}",
            nodes_path.display()
        );

        let failures: Vec<String> = definitions
            .iter()
            .filter_map(|definition| {
                let ui_graph = UiGraph {
                    nodes: vec![UiNode {
                        definition: definition.clone(),
                        instance_label: definition.name.clone(),
                    }],
                    connections: vec![],
                    root: UiNodeIndex(0),
                };
                build_data_graph(&ui_graph, &nodes_lib, &nodes_path)
                    .and_then(|graph| compiler::compile(Box::new(graph)))
                    .err()
                    .map(|error| format!("{}: {error}", definition.name))
            })
            .collect();

        assert!(
            failures.is_empty(),
            "{} node(s) failed to compile:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

//! Everything the editor owns once the window exists, and the work of one
//! frame: recompile the graph if it changed, render it, then draw the UI that
//! displays the result.
//!
//! The `Runtime` shares the wgpu device egui draws with, and both compilation
//! and graph rendering run synchronously on the UI thread, right before egui.
//! That is the simplest shape, deliberately, not the settled one - how the
//! editor should hold and share a `Runtime` is still open, and belongs with the
//! Task system (see `obsidian-vault/Coollab/Editor.md`).

use std::sync::Arc;
use winit::window::Window;

use compiler::variable_id_of_unwired_pin;
use compiler_frontend::nodeslib::{NodesLibrary, switcher_definition_id};
use compiler_frontend::ui_graph::build_data_graph;
use runtime::{Runtime, configure_default_surface, register_system_variables};
use utils::{Error, ImageSize, Result, foldwatch};
use values::prelude::{IntValue, ValueWithMetadata};
use variables::prelude::{Blackboard, VariableStore};

/// The switcher pin the scene cards drive.
const ACTIVE_SCENE: &str = "active_scene";

use crate::command::server::{CommandAnswer, RequestKind, Server, ServerResponse, mcp};
use crate::command::{
    self, Command, CommandContext, CommandOutcome, CommandQueue, History, Palette, PaletteRow,
    PreviewSource, ReportedError, commands, keymap, registry,
};
use crate::document::{Document, GraphNode, NodeIdMinter, input_id, input_pins_of, instance_label};
use crate::node_graph::{NodeGraphState, NodesMenuRequest};
use crate::nodes_library::{load_nodes_library_watched, nodes_lib_apply_events};
use crate::nodes_menu::show_nodes_menu_modal;
use crate::preview::Preview;
use crate::tabs::{Tab, TabViewerImpl, create_dock_state};
use crate::theme;
use egui_noodle::InPin;

pub struct AppState {
    nodes_lib: NodesLibrary,
    node_watcher: foldwatch::Watcher,
    document: Document,
    history: History,
    /// What the UI asked for this frame, run once the frame is built.
    commands: CommandQueue,
    node_ids: NodeIdMinter,
    palette: Palette,
    /// `None` when it could not start - the editor works without it, and
    /// says so once in the log.
    server: Option<Server>,
    node_graph: NodeGraphState,
    /// What the runtime's function was last compiled from. Recompiling when
    /// the current key differs is what keeps the preview in step with the
    /// graph, without any code path having to remember to set a flag.
    last_compiled: Option<CompileKey>,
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
    pub window: Arc<Window>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    pub egui_winit_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    dock_state: egui_dock::DockState<Tab>,
}

impl AppState {
    pub fn new(window: Arc<Window>, port: Option<u16>) -> Self {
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

        let (nodes_lib, watcher) = load_nodes_library_watched();

        let runtime = Runtime::new_from_existing(adapter, device.clone(), queue.clone());
        let server = match Server::start(
            port.unwrap_or(crate::command::server::DEFAULT_PORT),
            "untitled",
        ) {
            Ok(server) => {
                tracing::info!("HTTP server listening on 127.0.0.1:{}", server.info().port);
                Some(server)
            }
            Err(error) => {
                tracing::error!("the editor cannot be driven over HTTP this session: {error}");
                None
            }
        };
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);

        Self {
            window,
            nodes_lib,
            node_watcher: watcher,
            document: Document::new(),
            history: History::new(),
            commands: CommandQueue::default(),
            node_ids: NodeIdMinter::new().expect("Failed to draw a random session id"),
            palette: Palette::default(),
            server,
            node_graph: NodeGraphState::new(),
            last_compiled: None,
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
        let Some(root) = self.node_graph.preview_root(&self.document) else {
            return Ok(()); // Nothing selected to preview.
        };
        let ui_graph = self.document.to_ui_graph(&self.nodes_lib, root)?;
        let graph = build_data_graph(&ui_graph, &self.nodes_lib)?;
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

    /// Push what the document says into the variables the graph reads it as.
    ///
    /// A switcher's live scene is authored on the node (a card the user clicks)
    /// but *read* through its `active_scene` pin, which the frontend plugs with
    /// a blackboard variable when the user wires nothing into it, so the two
    /// have to be kept in step. A pin the user *did* wire is the graph's to
    /// drive, and the cards stop steering it.
    ///
    // TODO(Variables) this exists only because variables are not part of the
    // document. Once they are, a card click edits the variable and there is
    // nothing to synchronise. See [[Variable]].
    fn push_authored_values_into_variables(&mut self) {
        for (id, node) in self.document.graph().nodes() {
            let GraphNode::Switcher(switcher) = &node.payload else {
                continue;
            };
            let pin = InPin {
                node: id,
                input: input_id(ACTIVE_SCENE),
            };
            if self.document.graph().sources_of(pin).next().is_some() {
                continue;
            }
            // The pin's *label* is what the id is derived from, so it is read
            // off the definition rather than assumed to equal the pin's name.
            let definition = switcher_definition_id();
            let Some(label) = input_pins_of(&self.nodes_lib, &definition)
                .iter()
                .find(|pin| pin.name() == ACTIVE_SCENE)
                .map(|pin| pin.label().to_owned())
            else {
                continue;
            };
            let variable =
                variable_id_of_unwired_pin(&instance_label(&definition, id), &label, ACTIVE_SCENE);
            if let Some(named_variable) = self.blackboard.get_mut(&variable)
                && let ValueWithMetadata::Int(value, _) = &mut named_variable.value
            {
                *value = IntValue(switcher.active_index as i64);
            }
        }
    }

    /// Render one frame of the graph and bind it into egui.
    fn render_preview(&mut self) -> Result<()> {
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        self.push_authored_values_into_variables();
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
        let changed = nodes_lib_apply_events(&mut self.node_watcher, &mut self.nodes_lib);
        // An edited shader may have dropped an input some wire was plugged
        // into. It reaches the preview through the library revision in the
        // compile key.
        if changed {
            self.document.prune_stale_wires(&self.nodes_lib);
        }
    }

    /// Everything the compiled function depends on. Moving a node is not in
    /// it, so a drag does not recompile.
    fn compile_key(&self) -> CompileKey {
        CompileKey {
            topology_revision: self.document.graph().topology_revision(),
            payload_key: self.document.compilation_payload_key(),
            preview_root: self.node_graph.preview_root(&self.document),
            library_revision: self.nodes_lib.revision(),
        }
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

    pub fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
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
    pub fn render(&mut self) {
        self.poll_node_files();

        let compile_key = self.compile_key();
        if self.last_compiled != Some(compile_key) {
            // Recorded before compiling, so a failing graph is not retried
            // every frame: the last good frame stays up with the error over it.
            self.last_compiled = Some(compile_key);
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
        let document = &mut self.document;
        let history = &mut self.history;
        let commands = &mut self.commands;
        let node_ids = &mut self.node_ids;
        let palette = &mut self.palette;
        let server = self.server.as_ref();
        let nodes_menu_request = &mut self.nodes_menu_request;
        let preview = self.preview.as_ref();
        let mut preview_source = RuntimePreview {
            runtime: &mut self.runtime,
            preview,
        };
        let preview_size = &mut self.preview_size;
        let last_error = &mut self.last_error;
        let frames_per_second = self.frames_per_second;
        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            let style = egui_dock::Style::from_egui(ui.style());
            let mut viewer = TabViewerImpl {
                nodes_lib,
                node_graph,
                document,
                commands,
                preview,
                preview_size,
                last_error: last_error.as_ref(),
                frames_per_second,
            };
            egui_dock::DockArea::new(dock_state)
                .style(style)
                .show_inside(ui, &mut viewer);

            // Outside the dock, so it is centred on the screen and lives on the
            // top layer rather than inside the canvas's transformed sublayer.
            show_nodes_menu_modal(ui.ctx(), nodes_lib, nodes_menu_request, commands);
            keymap::issue_shortcut_commands(ui, node_graph, commands);

            if palette.is_open() {
                // Each row is judged against the editor as it stands, with
                // its own `Ui` so the palette can be drawn with this one.
                let mut judging_ui = ui.new_child(egui::UiBuilder::new().invisible());
                let ctx = CommandContext::new(
                    document,
                    nodes_lib,
                    node_graph,
                    nodes_menu_request,
                    palette,
                    node_ids,
                    &mut preview_source,
                    server.map(Server::info),
                    last_error.as_ref().map(ReportedError::of),
                    &mut judging_ui,
                    history,
                );
                let rows = commands::palette_commands()
                    .into_iter()
                    .map(|command| PaletteRow {
                        availability: command.availability(&ctx),
                        command,
                    })
                    .collect();
                let CommandContext { palette, .. } = ctx;
                palette.show(ui.ctx(), rows, commands);
            }

            // Everything the frame asked for - by the UI, then by clients over
            // HTTP - run now that the widgets are built. Inside the egui
            // closure because a command may need the `Ui`, to measure a node
            // before placing it.
            let mut ctx = CommandContext::new(
                document,
                nodes_lib,
                node_graph,
                nodes_menu_request,
                palette,
                node_ids,
                &mut preview_source,
                server.map(Server::info),
                last_error.as_ref().map(ReportedError::of),
                ui,
                history,
            );
            for command in commands.drain() {
                match run_command(command, &mut ctx, server) {
                    Ok(CommandOutcome::Done(_)) => {}
                    Ok(CommandOutcome::Unavailable { reason }) => {
                        tracing::info!("command not run: {reason}");
                    }
                    Err(error) => *last_error = Some(error),
                }
            }
            if let Some(server) = server {
                answer_server_requests(server, &mut ctx);
            }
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

/// Runs one top-level command and tells every `GET /events` subscriber about
/// it - the UI's and a client's alike, so the stream is the whole session.
fn run_command(
    command: Box<dyn Command>,
    ctx: &mut CommandContext,
    server: Option<&Server>,
) -> Result<CommandOutcome> {
    let name = command.display_name();
    let outcome = command::execute(command, ctx);
    if let Some(server) = server {
        server.publish(&serde_json::json!({
            "command": name,
            "status": match &outcome {
                Ok(CommandOutcome::Done(_)) => "done",
                Ok(CommandOutcome::Unavailable { .. }) => "unavailable",
                Err(_) => "error",
            },
        }));
    }
    outcome
}

/// Runs what clients asked over HTTP since last frame and answers each.
fn answer_server_requests(server: &Server, ctx: &mut CommandContext) {
    for request in server.take_requests() {
        let (kind, request) = request.into_parts();
        let response = match kind {
            RequestKind::Command(call) => {
                let answer: CommandAnswer = registry::parse(call)
                    .and_then(|command| run_command(command, ctx, Some(server)))
                    .into();
                ServerResponse::json(200, &answer)
            }
            RequestKind::Mcp(message) => {
                let mut run = |call| {
                    registry::parse(call)
                        .and_then(|command| run_command(command, ctx, Some(server)))
                };
                match mcp::respond(&message, &mut run) {
                    Some(answer) => ServerResponse::json(200, &answer),
                    None => ServerResponse::accepted(),
                }
            }
        };
        request.respond(response);
    }
}

/// The preview as `view.screenshot` reads it: the last rendered frame, read
/// back from the GPU and PNG-encoded.
struct RuntimePreview<'a> {
    runtime: &'a mut Runtime,
    preview: Option<&'a Preview>,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    fn preview_png(&mut self) -> Result<Vec<u8>> {
        let Some(preview) = self.preview else {
            return Err("nothing has been rendered yet".into());
        };
        let image = self.runtime.to_cpu_image_rgba8(&preview.image)?;
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        Ok(png.into_inner())
    }
}

/// What the runtime's function was compiled from - see `AppState::compile_key`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CompileKey {
    topology_revision: u64,
    /// A switcher's scenes and transition live in its payload, so they change
    /// what compiles just as a wire does.
    payload_key: u64,
    preview_root: Option<crate::document::NodeId>,
    library_revision: u64,
}

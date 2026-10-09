//! Everything the editor owns once the window exists, and the work of one
//! frame: recompile the graph if it changed, render it, then draw the UI that
//! displays the result.
//!
//! The `Runtime` shares the wgpu device egui draws with, and graph rendering
//! runs synchronously on the UI thread, right before egui; compiling runs as a
//! task on the Cpu lane (see `graph`). That is the simplest shape, deliberately,
//! not the settled one - how the editor should hold and share a `Runtime` is
//! still open (see `obsidian-vault/Coollab/Editor.md` and `Runtime.md`).
//!
//! The UI thread owns the task system's Main and Gpu lanes, and polls them
//! every frame: Main before the UI, Gpu right after the live render.
//!
//! Keeping the preview compiled and rendered lives in `graph`; putting the UI
//! on the window's surface in `painting`; describing it to screen readers and
//! to `window.ui_tree` / `window.click` in `ui_automation`.

mod graph;
mod painting;
mod ui_automation;

use egui::Button;
use std::sync::Arc;
use std::time::Duration;
use winit::window::Window;

use compiler_frontend::nodeslib::NodesLibrary;
use runtime::{Runtime, configure_default_surface, register_system_variables};
use utils::{Error, ImageSize, Result, foldwatch};
use variables::prelude::Blackboard;

use crate::command::server::{Server, ServerRequest};
use crate::command::{
    self, Command, CommandCompletion, CommandContext, CommandQueue, History, Palette, PaletteRow,
    PendingOutputSender, ReportedError, commands, keymap, registry,
};
use crate::command_button::command_button;
use crate::debug_options::{self, DebugMenu, LOG_RECOMPILES};
use crate::document::{Document, NodeIdMinter};
use crate::image_export_dialog::ImageExportDialog;
use crate::node_graph::{NodeGraphState, NodesMenuRequest};
use crate::nodes_library::load_nodes_library_watched;
use crate::nodes_menu::show_nodes_menu_modal;
use crate::preview::Preview;
use crate::tabs::{Tab, TabViewerImpl, create_dock_state};
use crate::theme;
use graph::{CompileKey, Compiling, RuntimePreview};
use tasks::{Budget, Lane, Tasks};
use ui_automation::UiAutomation;

/// How much of a frame the Main lane may take. Arbitrary: enough to apply a
/// few results, too little to be felt.
const MAIN_LANE_BUDGET: Duration = Duration::from_millis(2);

/// Whether the window is on screen. A hidden one draws nothing to its
/// surface, but runs every frame and answers every command the same.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Visible,
    Hidden,
}

pub struct AppState {
    nodes_lib: NodesLibrary,
    node_watcher: foldwatch::Watcher,
    document: Document,
    history: History,
    /// What the UI asked for this frame, run once the frame is built.
    commands: CommandQueue,
    node_ids: NodeIdMinter,
    palette: Palette,
    image_export_dialog: ImageExportDialog,
    debug_menu: DebugMenu,
    /// The debug options that were on when last saved, to save again when
    /// they differ - whichever command switched one.
    saved_debug_options: Vec<&'static str>,
    /// `None` when it could not start - the editor works without it, and
    /// says so once in the log.
    server: Option<Server>,
    node_graph: NodeGraphState,
    /// What the runtime's function was last compiled from. Recompiling when
    /// the current key differs is what keeps the preview in step with the
    /// graph, without any code path having to remember to set a flag.
    last_compiled: Option<CompileKey>,
    tasks: Tasks,
    /// The preview's compile in flight, until the frame that applies it.
    compiling: Option<Compiling>,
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
    /// Clients waiting for `window.screenshot`, answered once this frame
    /// is painted.
    window_captures: Vec<PendingOutputSender>,
    ui_automation: UiAutomation,
    /// A screen reader or another assistive technology is reading the UI, so
    /// egui describes it every frame.
    assistive_technology_attached: bool,
    pub window: Arc<Window>,
    window_mode: WindowMode,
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
    pub fn new(window: Arc<Window>, port: Option<u16>, window_mode: WindowMode) -> Self {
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

        let tasks = Tasks::new(tasks::Config::default()).expect("Failed to start the task system");
        // The Main and Gpu lanes only run inside a frame, so work for them
        // asks for one.
        tasks.set_wake_hook({
            let egui_ctx = egui_ctx.clone();
            move |lane| {
                if matches!(lane, Lane::Main | Lane::Gpu) {
                    egui_ctx.request_repaint();
                }
            }
        });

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
        match debug_options::load_options() {
            Ok(unknown) if unknown.is_empty() => {}
            Ok(unknown) => tracing::warn!(
                "saved debug options no longer exist, and are ignored: {}",
                unknown.join(", ")
            ),
            Err(error) => tracing::error!("{error}"),
        }

        Self {
            window,
            window_mode,
            nodes_lib,
            node_watcher: watcher,
            document: Document::new(),
            history: History::new(),
            commands: CommandQueue::default(),
            node_ids: NodeIdMinter::new().expect("Failed to draw a random session id"),
            palette: Palette::default(),
            image_export_dialog: ImageExportDialog::default(),
            debug_menu: DebugMenu::default(),
            saved_debug_options: debug_options::options_on(),
            server,
            node_graph: NodeGraphState::new(),
            last_compiled: None,
            tasks,
            compiling: None,
            runtime,
            blackboard,
            preview: None,
            preview_size: None,
            last_error: None,
            nodes_menu_request: None,
            frames_per_second: 0.0,
            window_captures: Vec::new(),
            ui_automation: UiAutomation::default(),
            assistive_technology_attached: false,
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

    fn save_debug_options_if_changed(&mut self) {
        let options_on = debug_options::options_on();
        if options_on == self.saved_debug_options {
            return;
        }
        // Recorded even when saving fails, so the error is logged once
        // rather than every frame.
        self.saved_debug_options = options_on;
        if let Err(error) = debug_options::save_options() {
            tracing::error!("{error}");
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

    /// One frame: bring the graph up to date, render it, then draw the UI that
    /// displays the result. The graph renders *before* egui so its texture is
    /// ready to be drawn this frame - which is also why the preview's size is a
    /// frame old (see `show_preview`).
    pub fn render(&mut self) {
        self.poll_node_files();
        self.tasks
            .poll(Lane::Main, &mut (), Budget::Time(MAIN_LANE_BUDGET));

        let compile_key = self.compile_key();
        if self.last_compiled != Some(compile_key) {
            if LOG_RECOMPILES.is_on() {
                tracing::info!(
                    "recompiling the preview - changed: {}",
                    compile_key.describe_changes_since(self.last_compiled.as_ref())
                );
            }
            // Recorded before compiling, so a failing graph is not retried
            // every frame: the last good frame stays up with the error over it.
            self.last_compiled = Some(compile_key);
            if let Err(error) = self.start_compile() {
                self.last_error = Some(error);
            }
        }
        self.apply_finished_compile();
        if let Err(error) = self.render_preview() {
            self.last_error = Some(error);
        }
        // After the live frame, so background GPU work queues behind it, one
        // slice per frame.
        self.tasks
            .poll(Lane::Gpu, &mut self.runtime, Budget::Count(1));

        self.send_pending_clicks();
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
        let image_export_dialog = &mut self.image_export_dialog;
        let window = self.window.as_ref();
        let debug_menu = &mut self.debug_menu;
        let last_compiled = &mut self.last_compiled;
        let server = self.server.as_ref();
        let nodes_menu_request = &mut self.nodes_menu_request;
        let preview = self.preview.as_ref();
        let mut preview_source = RuntimePreview {
            runtime: &mut self.runtime,
            blackboard: &self.blackboard,
            preview,
        };
        let preview_size = &mut self.preview_size;
        let last_error = &mut self.last_error;
        let frames_per_second = self.frames_per_second;
        let compiling_for = self.compiling.as_ref().map(Compiling::age);
        let tasks = &self.tasks;
        let window_captures = &mut self.window_captures;
        let mut ui_tree_requests = Vec::new();
        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            egui::Panel::top("menu_bar").show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        command_button::<commands::image_export_dialog::Open>(
                            ui,
                            commands,
                            Button::new("Export image..."),
                        );
                    });
                    ui.menu_button("Edit", |ui| {
                        command_button::<commands::history::Undo>(
                            ui,
                            commands,
                            Button::new("Undo"),
                        );
                        command_button::<commands::history::Redo>(
                            ui,
                            commands,
                            Button::new("Redo"),
                        );
                    });
                    debug_menu.show(ui, commands);
                });
            });
            debug_options::show_debug_views(ui.ctx(), commands, tasks);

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
                compiling_for,
            };
            egui_dock::DockArea::new(dock_state)
                .style(style)
                .show_inside(ui, &mut viewer);

            // Outside the dock, so it is centred on the screen and lives on the
            // top layer rather than inside the canvas's transformed sublayer.
            show_nodes_menu_modal(ui.ctx(), nodes_lib, nodes_menu_request, commands);
            image_export_dialog.show(ui.ctx(), window, commands);
            keymap::issue_shortcut_commands(ui, commands);
            node_graph.issue_nudge_commands(ui, commands);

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
                    image_export_dialog,
                    node_ids,
                    &mut preview_source,
                    server.map(Server::info),
                    tasks,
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
                image_export_dialog,
                node_ids,
                &mut preview_source,
                server.map(Server::info),
                tasks,
                last_error.as_ref().map(ReportedError::of),
                ui,
                history,
            );
            for command in commands.drain() {
                match run_command(command, &mut ctx, server) {
                    // Nobody waits for a UI command's answer, so a pending one
                    // is dropped, which abandons its work.
                    Ok(CommandCompletion::Done(_) | CommandCompletion::Pending(_)) => {}
                    Ok(CommandCompletion::Unavailable { reason }) => {
                        tracing::info!("command not run: {reason}");
                    }
                    Err(error) => *last_error = Some(error),
                }
            }
            if let Some(server) = server {
                answer_server_requests(server, &mut ctx);
            }
            window_captures.append(&mut ctx.window_captures);
            ui_tree_requests.append(&mut ctx.ui_tree_requests);
            if ctx.recompile_requested {
                *last_compiled = None;
            }
        });

        self.save_debug_options_if_changed();
        self.answer_ui_tree_requests(
            full_output.platform_output.accesskit_update.as_ref(),
            ui_tree_requests,
        );
        self.paint_egui(full_output);
    }
}

/// Runs one top-level command and tells every `GET /events` subscriber about
/// it - the UI's and a client's alike, so the stream is the whole session.
fn run_command(
    command: Box<dyn Command>,
    ctx: &mut CommandContext,
    server: Option<&Server>,
) -> Result<CommandCompletion> {
    let name = command.display_name();
    let outcome = command::execute(command, ctx);
    if let Some(server) = server {
        server.publish(&serde_json::json!({
            "command": name,
            "status": match &outcome {
                Ok(CommandCompletion::Done(_)) => "done",
                Ok(CommandCompletion::Pending(_)) => "pending",
                Ok(CommandCompletion::Unavailable { .. }) => "unavailable",
                Err(_) => "error",
            },
        }));
    }
    outcome
}

/// Runs what clients asked over HTTP since last frame and answers each. A
/// pending answer is awaited on the server's side, not here.
fn answer_server_requests(server: &Server, ctx: &mut CommandContext) {
    for ServerRequest { call, reply } in server.take_requests() {
        reply.send(
            registry::parse(call).and_then(|command| run_command(command, ctx, Some(server))),
        );
    }
}

fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

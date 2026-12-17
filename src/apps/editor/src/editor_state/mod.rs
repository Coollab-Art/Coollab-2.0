//! Everything the editor owns, and the work of one frame: recompile the graph
//! if it changed, render it, then draw the UI that displays the result.
//!
//! No window: a host runs the frames. `editor_window` hosts it in a winit
//! window, `test_harness` in an `egui_kittest` harness. A host feeds each
//! frame its input, runs `before_frame`, `ui` and `after_frame` in that
//! order, and paints the output if it has somewhere to show it. Why the
//! split: `194-Editor UI Tests.md`.
//!
//! The `Runtime` shares the wgpu device egui draws with and holds what every
//! simulation shares; the editor owns the preview's `Simulation`, stepped
//! and rendered on the UI thread at the display's cadence, right before egui;
//! compiling runs as a task on the Cpu lane (see `graph`). An export renders
//! this same simulation rather than stepping its own (`228-Async Ops as Jobs.md`).
//!
//! The UI thread owns the task system's Main and Gpu lanes, and polls them
//! every frame: Main before the UI, handing its slices the `EditorState`
//! itself (a task applies its result by issuing a command, or by reaching
//! what no command can); Gpu right after the live render, handing its slices
//! the [`GpuLane`]: the `Runtime` and the preview's simulation.

mod audio_source;
mod build_blitters;
mod dispatch;
mod driven_simulation;
mod frame;
mod graph;
mod landing;
mod library_reload;
mod painting;
mod project;
mod project_files;
mod sessions;
mod shared_files;
mod stepped_audio;
#[cfg(any(test, feature = "test-support"))]
mod test_access;
mod thumbnails;
mod ui_automation;
mod widget_renders;

pub use driven_simulation::PlotView;
pub(crate) use driven_simulation::{first_image, role_values};
pub use painting::PaintTarget;
pub use thumbnails::{THUMBNAIL_SIZE, ThumbnailImage, Thumbnails};
pub use widget_renders::{WidgetImage, WidgetRenders, WidgetRequest, WidgetSubject};

use compiler::BakeDecisions;
use coollab_formats::GraphTemplate;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use stepped_audio::SteppedAudio;
use winit::window::Window;

use coollab_scenes::SceneLibrary;
use frame::FrameBudget;
use profiler::ScopeRecorder;
use runtime::{LiveClock, Runtime};
use utils::{Error, ImageSize, Result, foldwatch};
use web_time::Instant;

use crate::cleanup_prompt::Cleanup;
use crate::command::server::{Server, task_event};
use crate::command::{Command, CommandOutput, CommandQueue, History, Palette, Reply};
use crate::controllers::Controllers;
use crate::debug_options::{self, DebugMenu};
use crate::directories::Directories;
use crate::document::{AssetId, AuthoredIdMinter, Document, NodeId, SceneId};
use crate::errors::{Errors, StatusKey};
use crate::feedback::Feedback;
use crate::frame_times::EditorFrameTimes;
#[cfg(not(target_arch = "wasm32"))]
use crate::freeze_watchdog::FreezeWatchdog;
use crate::image_export_dialog::ImageExportDialog;
use crate::import_prompt::LargeImport;
#[cfg(not(target_arch = "wasm32"))]
use crate::logging::LibraryEvents;
use crate::logging::{CommandLog, LogSession, log_task_event};
use crate::node_graph::{NodeGraphState, NodesMenuRequest};
use crate::number_widget;
use crate::preview::BoundTexture;
use crate::preview_capture::PreviewCaptures;
use crate::preview_png::WindowCaptureSender;
use crate::preview_profile::PreviewProfile;
use crate::project::Origins;
use crate::project::{ProjectView, Projects, Switch, SwitchProject};
use crate::quit::Quit;
use crate::resource_monitor::ResourceMonitor;
use crate::runtime_jobs::TaskSpawn;
use crate::scene_library::{StartWatchingLibraryFiles, keep_watching_library_files};
use crate::scope_recordings::ScopeRecordings;
use crate::settings::{SaveEditorFile, Settings};
use crate::slow_preview::SlowPreviewDetector;
use crate::tabs::{Tab, create_dock_state};
use crate::theme::{self, Theme};
use crate::toasts::Toasts;
use crate::window_placement::WindowPlacement;
use control::OpenDevices;
pub use driven_simulation::DrivenSimulation;
use graph::{CompileKey, Compiling};
use runtime::FramesInFlight;
use tasks::Trigger;
use tasks::{Lane, TaskHandle, Tasks, Wake};

use ui_automation::UiAutomation;

/// What every new project's first scene is made from.
pub const NEW_PROJECT_TEMPLATE: GraphTemplate = GraphTemplate::ImageGenerator;

/// Everything the editor takes from outside itself: where it keeps what it
/// remembers between runs, which scenes it offers, whether it serves HTTP,
/// which window its dialogs belong to. Nothing below `EditorState::new` reads
/// a path, a setting or the environment on its own, which is what lets a test
/// start from scratch.
pub struct EditorEnvironment {
    /// Where what the editor remembers between runs is read and written.
    pub directories: Directories,
    /// Where this session logs; `None` when it only logs to the console.
    pub log: Option<LogSession>,
    /// The error sink, holding what went wrong before the editor existed:
    /// shown first.
    pub errors: Errors,
    /// Where a bug report or feedback is posted. `None` sends nothing.
    pub feedback_endpoint: Option<String>,
    /// What libraries log as warnings and errors, for the error sink. Never
    /// filled without a log (a test).
    #[cfg(not(target_arch = "wasm32"))]
    pub library_events: LibraryEvents,
    /// What records the timing scopes, for the profiler's window and
    /// commands: the log's, installed with its subscriber.
    pub scope_recorder: ScopeRecorder,
    pub scene_library: SceneLibrary,
    /// Whether the library files under `scene_library`'s folders are loaded, off
    /// the UI thread once the editor runs, and the library kept in step with
    /// them. `false` for a library that never changes.
    pub load_library_files: bool,
    /// The first port the HTTP server tries. `None` serves nothing, and
    /// writes no session file.
    pub server_port: Option<u16>,
    /// The window the editor shows in: what the OS file picker is modal to,
    /// and whose display a frame's budget comes from. `None` without one.
    pub window: Option<Arc<Window>>,
    /// Watch for a frame that never ends, from a thread of its own. Off where
    /// frames are stepped by hand, which a watchdog would read as stuck.
    pub watch_for_freezes: bool,
    /// Build the runtime's blitters in the background from the start
    /// (`BuildBlitters`). Off in tests, which it would cost seconds of GPU
    /// work each, and in the editor bench, whose first frame converting into
    /// a format then builds its blitter, as it would without the task.
    pub build_blitters_ahead: bool,
    /// Where the task system's "now" comes from: a test drives it by hand.
    /// `None` is the system's clock.
    pub clock: Option<tasks::Clock>,
    /// Whether the devices heard are the computer's - its MIDI ports, its audio input: not in a
    /// test, which hears the virtual controller and a stand-in audio input only.
    pub open_devices: OpenDevices,
}

/// What the files a project uses were looked for at: the project, the
/// document's revision, and the runtime's files read
/// (`Runtime::files_read_revision`).
#[derive(Debug, PartialEq, Eq)]
struct WatchLookedForAt {
    folder: std::path::PathBuf,
    document_revision: u64,
    files_read_revision: u64,
}

pub struct EditorState {
    scene_library: SceneLibrary,
    /// `None` for a library that never changes, and until it is watched.
    /// Only held, so the watcher lives as long as the editor: the task that
    /// polls it shares it, and its callback holds the trigger that reloads
    /// what changed.
    library_watcher: Option<Arc<foldwatch::Watcher>>,
    document: Document,
    history: History,
    /// The project the document is saved in.
    projects: Projects,
    /// What the UI asked for this frame, run once the frame is built.
    commands: CommandQueue,
    node_ids: AuthoredIdMinter,
    palette: Palette,
    image_export_dialog: ImageExportDialog,
    debug_menu: DebugMenu,
    /// The debug options that were on when last saved, to save again when
    /// they differ - whichever command switched one.
    saved_debug_options: Vec<&'static str>,
    /// Writes them, off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    debug_options_saver: Trigger<SaveEditorFile>,
    settings: Settings,
    /// `None` when it could not start - the editor works without it, and
    /// says so once in the log.
    server: Option<Server>,
    node_graph: NodeGraphState,
    /// The theme egui and the canvas were last set to: `None` before the
    /// first frame.
    applied_theme: Option<Theme>,
    /// What the preview's executable was last compiled from. Recompiling when
    /// the current key differs is what keeps the preview in step with the
    /// graph, without any code path having to remember to set a flag.
    last_compiled: Option<CompileKey>,
    /// The revision each stored asset's file was last brought in at
    /// (`project::files_to_bring_in`).
    brought_in_assets: BTreeMap<AssetId, u64>,
    /// The document's revision the assets to bring in were last looked for at.
    bring_ins_looked_for_at: Option<u64>,
    /// The assets' files being brought in, each task with the assets it
    /// brings: the preview compiles once they landed, rather than report as
    /// missing a file still on its way.
    // TODO(Assets) show a UiNode whose file is on its way as loading, and
    // compile meanwhile: a big file copied in holds every edit's preview
    // until it lands.
    bringing_in_assets: Vec<(Vec<AssetId>, tasks::TaskHandle<()>)>,
    /// Which scenes' origins hold a newer version, and which files the
    /// project misses.
    origins: Origins,
    /// The project's files being watched, and their watcher once built.
    project_watch: Option<(
        BTreeSet<std::path::PathBuf>,
        Option<Arc<foldwatch::Watcher>>,
    )>,
    /// What the files to watch were last looked for at.
    watch_looked_for_at: Option<WatchLookedForAt>,
    /// The linked files whose copy into the project, for those who miss them,
    /// failed: reported once, not tried again by itself.
    failed_copies_in: BTreeSet<AssetId>,
    /// The updates taken without asking - a project's own file edited, a hot reload - that
    /// failed, by scene and version: each reported once, not tried again.
    failed_automatic_updates: BTreeSet<(SceneId, u64)>,
    /// The cleanup dialog, while it is open.
    cleanup: Option<Cleanup>,
    /// An import asking the user what to do with its big files.
    large_import: Option<LargeImport>,
    tasks: Tasks,
    /// The preview's compile in flight, until the frame that applies it.
    compiling: Option<Compiling>,
    /// The UiNodes of the graph the preview's simulation was compiled from:
    /// where a render error or warning points.
    simulated_node_ids: Vec<NodeId>,
    /// Whether each function the preview's simulation reads is read baked, and why: what a
    /// UiNode's Inspector says beside its bake switch, and the bakes viewer lists.
    preview_bake_decisions: BakeDecisions,
    /// The runtime and the preview's simulation: what the
    /// Gpu lane's slices are handed.
    gpu_lane: GpuLane,
    preview_texture: Option<BoundTexture>,
    /// The renders the Inspector's widgets draw over.
    widget_renders: WidgetRenders,
    /// The thumbnails of the scenes a Switcher's cells place.
    thumbnails: Thumbnails,
    /// Since when the preview shows, in part, what stands in for a file
    /// still loading - a previous image, a placeholder - while one is.
    preview_loading_since: Option<Instant>,
    /// The size the Preview tab had last frame - an input to rendering, known
    /// before anything has been rendered and kept when a compile fails.
    preview_size: Option<ImageSize>,
    /// Every error the editor surfaces, recorded and logged from here.
    pub errors: Errors,
    /// What the user is told in passing: errors' toasts, and notices.
    pub toasts: Toasts,
    /// The feedback dialog and the About window.
    feedback: Feedback,
    #[cfg(not(target_arch = "wasm32"))]
    library_events: LibraryEvents,
    /// What the nodes menu is open for. `None` while it is closed.
    nodes_menu_request: Option<NodesMenuRequest>,
    /// The controllers heard, and what the session remembers of them.
    controllers: Controllers,
    /// `window.screenshot`s waiting for this frame to be painted, which
    /// submits their readbacks.
    window_captures: Vec<WindowCaptureSender>,
    /// The answers of commands the UI issued that are still being worked
    /// on - an export - kept so that a failure reaches the user as the
    /// preview's error, since nobody else reads them.
    ui_answers: Vec<TaskHandle<CommandOutput>>,
    ui_automation: UiAutomation,
    /// Where closing the editor stands.
    quit: Quit,
    /// The window the editor shows in: what the OS file picker is modal to,
    /// and whose display a frame's budget comes from. `None` without one.
    window: Option<Arc<Window>>,
    log: Option<LogSession>,
    scope_recordings: ScopeRecordings,
    /// What the GPU, the cache and the process hold, sampled all session.
    resource_monitor: ResourceMonitor,
    /// The frames whose GPU work the GPU has not finished: once
    /// `FramesInFlight::MAX` are, a frame submits none.
    frames_in_flight: FramesInFlight,
    /// Why the preview renders nothing: the GPU crashed rendering it, here or in an earlier
    /// session of the project (`ProjectView`), until `preview.resume_after_gpu_crash`.
    preview_gpu_crash: Option<Error>,
    /// `gpu.capture_frames` under way or waiting.
    preview_captures: PreviewCaptures,
    /// What the preview's ops and UiNodes cost, every frame.
    preview_profile: PreviewProfile,
    /// What each frame took on the UI thread, phase by phase.
    frame_times: EditorFrameTimes,
    /// When the compile the preview shows landed.
    preview_compiled_at: Option<Instant>,
    slow_preview: SlowPreviewDetector,
    /// What a UiNode's badge is a share of.
    frame_budget: FrameBudget,
    /// Writes every command run to the log, one line per gesture.
    command_log: CommandLog,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Draws egui with the device the runtime renders with, so the preview's
    /// texture is shown without a copy.
    egui_renderer: egui_wgpu::Renderer,
    /// What `egui_renderer` draws into, which a window capture must match.
    target_format: wgpu::TextureFormat,
    dock_state: egui_dock::DockState<Tab>,
    /// Commands issued in-process, each with where its answer goes. Run
    /// after the UI's, with the server's.
    requests: Vec<(Box<dyn Command>, Reply)>,
}

impl EditorState {
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// See [`Settings::remember_window_placement`].
    pub fn remember_window_placement(&mut self, placement: WindowPlacement) {
        if let Err(error) = self.settings.remember_window_placement(placement) {
            self.errors.report(error, None);
        }
    }

    /// `egui_ctx` is the context the host runs frames with, and
    /// `target_format` the format it paints egui into.
    pub fn new(
        egui_ctx: &egui::Context,
        mut runtime: Runtime,
        target_format: wgpu::TextureFormat,
        environment: EditorEnvironment,
    ) -> Result<Self> {
        let EditorEnvironment {
            directories,
            log,
            mut errors,
            feedback_endpoint,
            #[cfg(not(target_arch = "wasm32"))]
            library_events,
            scope_recorder,
            scene_library,
            load_library_files,
            server_port,
            window,
            watch_for_freezes,
            build_blitters_ahead,
            clock,
            open_devices,
        } = environment;
        let scene_library = scene_library.with_user_root(&directories.library);
        let device = runtime.gpu().device.clone();
        let queue = runtime.gpu().queue.clone();

        egui_extras::install_image_loaders(egui_ctx);
        number_widget::install_cursor_guard(egui_ctx);
        // The theme follows on the first frame, once the settings are read.
        theme::install_fonts(egui_ctx);
        let egui_renderer = egui_wgpu::Renderer::new(
            &device,
            target_format,
            egui_wgpu::RendererOptions::default(),
        );

        // A scene's compile runs naga's GLSL frontend on the workers.
        let config = tasks::Config {
            worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
            ..tasks::Config::default()
        };
        let tasks = match clock {
            Some(clock) => Tasks::with_clock(config, clock)?,
            None => Tasks::new(config)?,
        };
        // The Main and Gpu lanes only run inside a frame, so work for them
        // asks for one; so does a task's end, which a frame reads.
        tasks.set_wake_hook({
            let egui_ctx = egui_ctx.clone();
            move |wake| match wake {
                Wake::LaneGotWork(Lane::Main | Lane::Gpu) | Wake::TaskEnded => {
                    egui_ctx.request_repaint();
                }
                Wake::LaneGotWork(Lane::Cpu | Lane::Blocking) => {}
            }
        });
        // The runtime's slow ops - a file read, a decode - run as tasks, and
        // what they give shows at the frame their end asks for.
        runtime.set_spawner(Arc::new(TaskSpawn {
            tasks: tasks.clone(),
        }));
        // Each Gpu slice in its own error scopes: what the GPU refuses during
        // a background job's step fails that job, not the next live frame.
        tasks.set_slice_scope(Lane::Gpu, |lane: &mut GpuLane, slice| {
            lane.catch_errors("run a background job's step", slice)
        });
        if build_blitters_ahead {
            // `WhenUnwanted::Continue`: dropping the handle leaves it running.
            tasks.spawn(build_blitters::BuildBlitters {
                runtime: runtime.handle(),
            })?;
        }

        errors.set_repaint(egui_ctx);
        let mut toasts = Toasts::new(egui_ctx);
        if log
            .as_ref()
            .is_some_and(|log| log.unanswered_crash.is_some())
        {
            toasts.crash_prompt();
        }
        let server =
            server_port.and_then(
                |port| match Server::start(port, "untitled", tasks.clone()) {
                    Ok(server) => {
                        tracing::info!("HTTP server listening on 127.0.0.1:{}", server.info().port);
                        Some(server)
                    }
                    Err(error) => {
                        errors.set_status(
                            StatusKey::HttpServer,
                            error
                                .context("the editor cannot be driven over HTTP this session")
                                .fix("restart it, with another `--port` if that one is taken"),
                            None,
                        );
                        None
                    }
                },
            );
        // Every task's start and end: in the log, and in `GET /events`.
        let publisher = server.as_ref().map(Server::publisher);
        tasks.set_event_hook(move |info| {
            log_task_event(&info);
            if let Some(publisher) = &publisher {
                publisher.publish(&task_event(&info));
            }
        });

        if load_library_files {
            // `WhenUnwanted::Continue`: dropping the handle leaves it running.
            tasks.spawn(StartWatchingLibraryFiles {
                roots: scene_library.roots().clone(),
            })?;
        }
        load_debug_options(&directories.user, &mut errors, &mut toasts);
        let mut problems = Vec::new();
        let settings = Settings::load(&directories, &tasks, &mut problems)?;
        for problem in problems {
            errors.report(problem, None);
        }
        // The machine's random id, never the person's or the machine's name: a
        // log goes out with bug reports.
        tracing::info!(target: "coollab::system", "machine: {}", settings.machine_id);

        // `WhenUnwanted::Continue`: dropping the handle leaves it running.
        // Empty until the project the editor starts with is open.
        let document = Document::new();
        let history = History::new(&document);
        let projects = Projects::new(
            &tasks,
            directories.machine.join("projects"),
            directories.machine.join("project_views"),
        );
        // Nobody awaits it: a failure reaches the user as a task's nobody
        // read (`surface_unread_task_failures`).
        tasks.spawn(SwitchProject {
            switch: match settings.recent_projects.first() {
                Some(last) => Switch::Reopen(last.clone()),
                None => Switch::New,
            },
            untitled_folder: projects.untitled_folder.clone(),
            views_folder: projects.views_folder.clone(),
        })?;
        #[cfg(not(target_arch = "wasm32"))]
        let frame_times = match watch_for_freezes.then(FreezeWatchdog::start) {
            Some(Ok(watchdog)) => EditorFrameTimes::watched_by(watchdog),
            Some(Err(error)) => {
                errors.report(error.context("could not watch for a stuck UI"), None);
                EditorFrameTimes::default()
            }
            None => EditorFrameTimes::default(),
        };
        #[cfg(target_arch = "wasm32")]
        let frame_times = {
            let _ = watch_for_freezes;
            EditorFrameTimes::default()
        };
        let controllers = Controllers::new(&tasks, open_devices, {
            let egui_ctx = egui_ctx.clone();
            move || egui_ctx.request_repaint()
        });
        Ok(Self {
            scene_library,
            library_watcher: None,
            document,
            history,
            projects,
            commands: CommandQueue::default(),
            node_ids: AuthoredIdMinter::new()?,
            palette: Palette::default(),
            image_export_dialog: ImageExportDialog::default(),
            debug_menu: DebugMenu::default(),
            saved_debug_options: debug_options::options_on(),
            #[cfg(not(target_arch = "wasm32"))]
            debug_options_saver: debug_options::options_saver(&tasks, &directories.user),
            settings,
            server,
            node_graph: NodeGraphState::new(),
            applied_theme: None,
            last_compiled: None,
            brought_in_assets: BTreeMap::new(),
            bring_ins_looked_for_at: None,
            bringing_in_assets: Vec::new(),
            large_import: None,
            cleanup: None,
            origins: Origins::default(),
            failed_automatic_updates: BTreeSet::new(),
            failed_copies_in: BTreeSet::new(),
            project_watch: None,
            watch_looked_for_at: None,
            tasks,
            compiling: None,
            simulated_node_ids: Vec::new(),
            preview_bake_decisions: BakeDecisions::default(),
            gpu_lane: GpuLane {
                runtime,
                preview: DrivenSimulation::default(),
                preview_audio: SteppedAudio::default(),
                clock: ProjectView::default()
                    .preview
                    .clock(PREVIEW_FRAME_RATE_IN_HERTZ),
            },
            preview_texture: None,
            widget_renders: WidgetRenders::default(),
            thumbnails: Thumbnails::default(),
            preview_loading_since: None,
            preview_size: None,
            errors,
            toasts,
            #[cfg(not(target_arch = "wasm32"))]
            library_events,
            feedback: Feedback {
                endpoint: feedback_endpoint,
                ..Feedback::default()
            },
            nodes_menu_request: None,
            controllers,
            window_captures: Vec::new(),
            ui_answers: Vec::new(),
            ui_automation: UiAutomation::installed_on(egui_ctx),
            quit: Quit::Running,
            window,
            log,
            scope_recordings: ScopeRecordings::new(scope_recorder),
            resource_monitor: ResourceMonitor::new(),
            frames_in_flight: FramesInFlight::default(),
            preview_gpu_crash: None,
            preview_captures: PreviewCaptures::default(),
            preview_profile: PreviewProfile::default(),
            frame_times,
            preview_compiled_at: None,
            slow_preview: SlowPreviewDetector::default(),
            frame_budget: FrameBudget::default(),
            command_log: CommandLog::default(),
            device,
            queue,
            egui_renderer,
            target_format,
            dock_state: create_dock_state(),
            requests: Vec::new(),
        })
    }
}

impl EditorState {
    /// Issues `command` with the next frame's: how a task applies its result
    /// from a Main-lane slice, so the change is seen like any other.
    pub fn push_command(&mut self, command: impl Command + 'static) {
        self.commands.push(command);
    }

    pub fn push_boxed_command(&mut self, command: Box<dyn Command>) {
        self.commands.push_boxed(command);
    }

    /// The window should disappear: the user quit, and only work that must
    /// finish is left.
    pub fn is_quitting(&self) -> bool {
        self.quit.is_finishing()
    }

    /// Quitting, and nothing that must finish is left: the app may exit.
    pub fn may_exit(&self) -> bool {
        self.quit.is_finishing()
            && self
                .tasks
                .tasks_to_handle_before_quitting()
                .finish
                .is_empty()
    }

    /// Starts keeping the library in step with the files `watcher` watches,
    /// once their first batch is loaded, which loaded the library
    /// (`SceneLibrary::finish_loading`). What `StartWatchingLibraryFiles` ends with.
    pub fn watch_library_files(&mut self, watcher: Arc<foldwatch::Watcher>) -> Result<()> {
        self.scene_library.finish_loading();
        keep_watching_library_files(&self.tasks, &watcher, self.scene_library.roots().clone())?;
        self.library_watcher = Some(watcher);
        Ok(())
    }

    /// Stops every task, whatever it was doing: the last thing before the
    /// app exits.
    pub fn shut_down(&self) {
        self.tasks.shutdown();
    }
}

/// Switches on the debug options saved in `user_directory`, and only those:
/// every other one is switched off, whatever an earlier editor in this
/// process left on.
fn load_debug_options(user_directory: &Path, errors: &mut Errors, toasts: &mut Toasts) {
    debug_options::switch_all_off();
    #[cfg(not(target_arch = "wasm32"))]
    match debug_options::load_options(user_directory) {
        Ok(unknown) if unknown.is_empty() => {}
        Ok(unknown) => toasts.notice(format!(
            "saved debug options no longer exist, and are ignored: {}",
            unknown.join(", ")
        )),
        Err(error) => errors.report(error, None),
    }
    debug_options::apply_effects();
    // In the log rather than its header: the header is written before the
    // options are loaded.
    let on = debug_options::options_on();
    if !on.is_empty() {
        tracing::info!(target: "coollab::system", "debug options on: {}", on.join(", "));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (user_directory, errors, toasts); // A browser saves none.
}

/// What a Gpu-lane slice is handed: the shared `Runtime`, and the preview's
/// simulation, for a job that renders the preview itself (an export). One owned struct because the lane's resource must be `'static`
/// (`216-Shared Runtime and Simulation.md`).
pub struct GpuLane {
    pub runtime: Runtime,
    /// The preview's simulation, and what of the document it holds.
    pub preview: DrivenSimulation,
    /// The audio the preview hears, taken once per step.
    pub preview_audio: SteppedAudio,
    /// The clock every simulation it drives steps on, moved on once a frame: a recompile keeps
    /// it; a reset starts it over.
    pub clock: LiveClock,
}

/// The rate the preview gives its clock: a nominal one, since one over each
/// frame's real delta would re-key every scene reading it with each jitter.
// TODO(Time) the display's refresh rate, or the root clock's setting.
const PREVIEW_FRAME_RATE_IN_HERTZ: f64 = 60.0;

impl GpuLane {
    /// `GpuDevice::catch_errors`, around a callback that needs the whole lane.
    pub fn catch_errors<T>(
        &mut self,
        what_failed: &str,
        callback: impl FnOnce(&mut GpuLane) -> T,
    ) -> Result<T> {
        let gpu = self.runtime.gpu().clone();
        gpu.catch_errors(what_failed, || callback(self))
    }
}

// See `UI Framework Evaluation (Revised).md` and `wgpu Integration in Dioxus Desktop.md`

mod audio_settings;
mod blackboard;
mod connections;
mod graph;
mod hot_reload;
mod message_console;
mod midi_mappings;
mod midi_settings;
mod ndi_output;
mod node_component;
mod nodes_menu;
mod output_settings;
mod output_window;
mod preview;
mod project_file;
mod switcher_component;
mod switcher_state;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use dioxus::html::MountedData;
use dioxus::html::geometry::WheelDelta;
use dioxus::prelude::*;
use dioxus_desktop::Config;
use dioxus_desktop::tao::event::Event;
use dioxus_desktop::tao::window::Window;

use connections::SvgLayer;
use graph::demo_graph;
use message_console::MessageConsole;
use node_component::NodeWidget;
use nodes_menu::NodesMenu;
use output_window::OutputWindow;
use preview::{PreviewMessage, PreviewSurface};
use runtime::Runtime;
use runtime_desc::output_configuration::*;
use switcher_component::SwitcherWidget;
use switcher_state::SwitcherState;
use utils::ImageSize;
use variables::prelude::Blackboard;

/// Shared runtime accessible from all windows in the same process.
pub static RUNTIME: OnceLock<Arc<Mutex<Runtime>>> = OnceLock::new();
/// Shared blackboard (variable store) accessible from all windows in the same process.
pub static BLACKBOARD: OnceLock<Arc<Mutex<Blackboard>>> = OnceLock::new();
/// Shared MIDI manager (independent of Runtime, has its own lock).
pub static MIDI_MANAGER: OnceLock<Arc<Mutex<runtime::midi::MidiManager>>> = OnceLock::new();
/// Shared MIDI learn state for the editor UI.
pub static MIDI_LEARN: OnceLock<Arc<Mutex<midi_mappings::MidiLearnState>>> = OnceLock::new();
/// Shared node graph, modified by the UI and saved on close.
pub static GRAPH: OnceLock<Arc<Mutex<graph::Graph>>> = OnceLock::new();
/// Scene and layer paths for project save/restore.
pub static SCENE_PATHS: OnceLock<Arc<Mutex<SavedScenePaths>>> = OnceLock::new();

/// Stores scene layer paths + switcher-level post-process layer paths for save/restore.
#[derive(Default, Clone)]
pub struct SavedScenePaths {
    /// Each scene is a list of layer paths (first = base, rest = post-process layers).
    pub scenes: Vec<Vec<String>>,
    /// Switcher-level post-process layers.
    pub post_layers: Vec<String>,
}
/// Saved blackboard snapshot for restoring variable values after scene recompilation.
/// Consumed once on startup, then left empty.
pub static SAVED_BLACKBOARD: OnceLock<Mutex<Option<variables::prelude::Blackboard>>> =
    OnceLock::new();
/// Output configurations, modified by the UI and reconciled by the event handler.
pub static OUTPUT_CONFIGS: OnceLock<Arc<Mutex<Vec<OutputConfig>>>> = OnceLock::new();
/// Counter for generating unique output IDs.
pub static NEXT_OUTPUT_ID: AtomicU64 = AtomicU64::new(1);
/// Available monitors, refreshed by the event handler. Read by the output settings UI.
pub static AVAILABLE_MONITORS: OnceLock<Arc<Mutex<Vec<MonitorInfo>>>> = OnceLock::new();
/// Bumped by the UI whenever OUTPUT_CONFIGS changes. The event handler only reconciles
/// when this differs from its last-seen value, avoiding expensive per-event work.
pub static OUTPUT_CONFIG_VERSION: AtomicU64 = AtomicU64::new(0);

/// NDI library state, loaded lazily on first NDI output creation.
/// Uses Mutex instead of OnceLock so the user can retry with a custom path.
pub static NDI_STATE: OnceLock<Mutex<NdiState>> = OnceLock::new();

pub enum NdiState {
    /// Not yet attempted to load.
    NotLoaded,
    /// Loaded successfully.
    Loaded(runtime::ndi::NdiLibrary),
    /// Failed to load (stores error message for UI display).
    Failed(String),
}

impl NdiState {
    pub fn library(&self) -> Option<&runtime::ndi::NdiLibrary> {
        match self {
            NdiState::Loaded(lib) => Some(lib),
            _ => None,
        }
    }
}

/// Preview panel size in CSS pixels, polled from the actual Dioxus layout.
/// Read by the preview render thread each frame to compute the viewport rect.
static PREVIEW_WIDTH: AtomicU32 = AtomicU32::new(400);
static PREVIEW_HEIGHT: AtomicU32 = AtomicU32::new(400);

/// DPI scale factor, set once from the window on creation.
static SCALE_FACTOR: AtomicU32 = AtomicU32::new(100); // stored as scale * 100

const STYLES: &str = r"
    * { margin: 0; padding: 0; box-sizing: border-box; }
    html, body { background: transparent !important; overflow: hidden; font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; }
    #preview-window { background: transparent; pointer-events: none; }
";

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_file(true)
        .with_line_number(true)
        .with_target(true)
        .init();

    // Create shared GPU: one instance, one device, one Runtime for all windows
    let gpu = create_shared_gpu();

    // Load saved project (or use defaults if no save file / load error)
    let (loaded_scene_paths, loaded_blackboard, loaded_output_configs, loaded_midi_mappings) =
        match project_file::load() {
            Ok(Some(data)) => {
                tracing::info!("Loaded project from {:?}", project_file::file_path());
                let midi_mappings = data.midi_mappings_as_hashmap();
                let saved_paths = SavedScenePaths {
                    scenes: data.scene_paths,
                    post_layers: data.post_layer_paths,
                };
                (
                    saved_paths,
                    Some(data.blackboard),
                    data.output_configs,
                    midi_mappings,
                )
            }
            Ok(None) => {
                tracing::info!("No save file found at {:?}", project_file::file_path());
                (
                    SavedScenePaths::default(),
                    None,
                    Vec::new(),
                    Default::default(),
                )
            }
            Err(error) => {
                tracing::warn!("Failed to load project: {error}");
                (
                    SavedScenePaths::default(),
                    None,
                    Vec::new(),
                    Default::default(),
                )
            }
        };

    // Set global statics so UI components can access Runtime and Blackboard
    RUNTIME.set(gpu.runtime.clone()).ok();
    BLACKBOARD.set(gpu.blackboard.clone()).ok();
    // Store the saved blackboard for restoring after scene recompilation
    SAVED_BLACKBOARD.set(Mutex::new(loaded_blackboard)).ok();
    GRAPH.set(Arc::new(Mutex::new(demo_graph()))).ok();
    SCENE_PATHS
        .set(Arc::new(Mutex::new(loaded_scene_paths.clone())))
        .ok();
    MIDI_LEARN
        .set(Arc::new(Mutex::new(midi_mappings::MidiLearnState::new())))
        .ok();
    // MidiManager lives outside the Runtime -- it has its own lock, no contention with rendering.
    match runtime::midi::MidiManager::new() {
        Ok(mut manager) => {
            println!(
                "[project] Loaded {} MIDI mappings",
                loaded_midi_mappings.len()
            );
            if !loaded_midi_mappings.is_empty() {
                manager.set_mappings(loaded_midi_mappings);
            }
            MIDI_MANAGER.set(Arc::new(Mutex::new(manager))).ok();
        }
        Err(error) => tracing::warn!("Failed to initialize MIDI: {error}"),
    }

    // Set NEXT_OUTPUT_ID past the max loaded output ID to avoid collisions
    let max_loaded_id = loaded_output_configs
        .iter()
        .map(|c| c.id)
        .max()
        .unwrap_or(0);
    NEXT_OUTPUT_ID.store(max_loaded_id + 1, Ordering::Relaxed);
    let has_loaded_configs = !loaded_output_configs.is_empty();
    OUTPUT_CONFIGS
        .set(Arc::new(Mutex::new(loaded_output_configs)))
        .ok();
    // Bump version so the event handler reconciles loaded configs into actual windows
    if has_loaded_configs {
        OUTPUT_CONFIG_VERSION.fetch_add(1, Ordering::Relaxed);
    }
    AVAILABLE_MONITORS
        .set(Arc::new(Mutex::new(Vec::new())))
        .ok();

    let instance = Arc::new(gpu.instance);
    let runtime = gpu.runtime;
    let blackboard = gpu.blackboard;

    let output_windows: Rc<RefCell<Vec<OutputWindow>>> = Rc::new(RefCell::new(Vec::new()));
    let ndi_outputs: Rc<RefCell<Vec<ndi_output::NdiOutput>>> = Rc::new(RefCell::new(Vec::new()));
    let preview_surface: Rc<RefCell<Option<PreviewSurface>>> = Rc::new(RefCell::new(None));
    let last_reconciled_version: Rc<RefCell<u64>> = Rc::new(RefCell::new(0));
    let ow = output_windows.clone();
    let ndi_outs = ndi_outputs.clone();
    let pv = preview_surface.clone();
    let lrv = last_reconciled_version.clone();
    let rt_for_ow = runtime.clone();
    let bb_for_ow = blackboard.clone();
    let inst_for_ow = instance.clone();

    let config = Config::new()
        .with_window(
            dioxus_desktop::WindowBuilder::new()
                .with_title("Coollab")
                .with_inner_size(dioxus_desktop::LogicalSize::new(1400.0, 900.0)),
        )
        .with_as_child_window()
        .with_background_color((0, 0, 0, 0))
        .with_custom_event_handler(move |event, target| {
            // Only reconcile when the config has actually changed
            let current_version = OUTPUT_CONFIG_VERSION.load(Ordering::Relaxed);
            let mut last_version = lrv.borrow_mut();
            if current_version != *last_version {
                *last_version = current_version;
                reconcile_output_windows(
                    &ow,
                    &ndi_outs,
                    target,
                    &inst_for_ow,
                    &rt_for_ow,
                    &bb_for_ow,
                    &pv,
                );
            }

            // Forward window events to the appropriate output window
            if let Event::WindowEvent {
                window_id, event, ..
            } = event
            {
                let mut windows = ow.borrow_mut();
                for window in windows.iter_mut() {
                    if *window_id == window.window_id() {
                        window.handle_event(event);
                        break;
                    }
                }
                // Forward resize to preview surface only for the main window
                // (not output windows, whose size would corrupt the preview's surface config)
                let is_output_window = windows.iter().any(|w| *window_id == w.window_id());
                if !is_output_window {
                    match event {
                        dioxus_desktop::tao::event::WindowEvent::CloseRequested => {
                            if let Some(midi_arc) = MIDI_MANAGER.get() {
                                if let Ok(midi) = midi_arc.lock() {
                                    println!(
                                        "[project] Saving {} MIDI mappings",
                                        midi.mappings().len()
                                    );
                                }
                            }
                            if let Err(error) = project_file::save_from_globals() {
                                println!("[project] Failed to save project: {error}");
                            }
                        }
                        dioxus_desktop::tao::event::WindowEvent::Resized(size) => {
                            if let Some(pv) = pv.borrow().as_ref() {
                                pv.send(PreviewMessage::Resize(utils::ImageSize {
                                    width: size.width.max(1),
                                    height: size.height.max(1),
                                }));
                            }
                        }
                        dioxus_desktop::tao::event::WindowEvent::ScaleFactorChanged {
                            scale_factor,
                            new_inner_size,
                        } => {
                            SCALE_FACTOR.store((*scale_factor * 100.0) as u32, Ordering::Relaxed);
                            if let Some(pv) = pv.borrow().as_ref() {
                                pv.send(PreviewMessage::Resize(utils::ImageSize {
                                    width: new_inner_size.width.max(1),
                                    height: new_inner_size.height.max(1),
                                }));
                            }
                        }
                        _ => {}
                    }
                }
            }
        })
        .with_on_window({
            let preview_surface = preview_surface.clone();
            let runtime = runtime.clone();
            let blackboard = blackboard.clone();
            let instance = instance.clone();
            move |window: Arc<Window>, _vdom| {
                SCALE_FACTOR.store((window.scale_factor() * 100.0) as u32, Ordering::Relaxed);
                *preview_surface.borrow_mut() = Some(PreviewSurface::new(
                    window,
                    &instance,
                    runtime.clone(),
                    blackboard.clone(),
                ));
            }
        });

    LaunchBuilder::new().with_cfg(config).launch(App);
}

struct SharedGpu {
    instance: wgpu::Instance,
    runtime: Arc<Mutex<Runtime>>,
    blackboard: Arc<Mutex<Blackboard>>,
}

fn create_shared_gpu() -> SharedGpu {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }))
    .expect("Failed to find a suitable GPU adapter");

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Shared Device"),
        required_features: wgpu::Features::FLOAT32_FILTERABLE,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("Failed to create GPU device");

    let runtime = Runtime::new_from_existing(adapter, device, queue);
    SharedGpu {
        instance,
        runtime: Arc::new(Mutex::new(runtime)),
        blackboard: Arc::new(Mutex::new(Blackboard::default())),
    }
}

/// A log message displayed in the message console.
#[derive(Clone, Debug)]
pub struct LogMessage {
    pub level: LogLevel,
    pub short_message: String,
    pub details: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

/// Extract a display name from a saved node path.
fn name_from_path(node_path: &str) -> String {
    std::path::Path::new(node_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(node_path)
        .to_owned()
}

#[component]
fn App() -> Element {
    // Shared state for editor panels
    let nodes_library = use_signal(|| compiler::nodeslib::NodesLibrary::default());
    let messages: Signal<Vec<LogMessage>> = use_signal(Vec::new);
    let switcher_state = use_signal(|| {
        let mut state = SwitcherState::new();
        // Restore scenes and layers from saved paths
        if let Some(paths_arc) = SCENE_PATHS.get() {
            if let Ok(saved) = paths_arc.lock() {
                for scene_layer_paths in &saved.scenes {
                    if scene_layer_paths.is_empty() {
                        continue;
                    }
                    let base_path = &scene_layer_paths[0];
                    let scene_index = state.scenes.len();
                    state.add_scene(name_from_path(base_path), base_path.clone());
                    for layer_path in &scene_layer_paths[1..] {
                        state.add_layer_to_scene(
                            scene_index,
                            switcher_state::LayerState {
                                name: name_from_path(layer_path),
                                node_path: layer_path.clone(),
                            },
                        );
                    }
                }
                for layer_path in &saved.post_layers {
                    state.add_post_layer(switcher_state::LayerState {
                        name: name_from_path(layer_path),
                        node_path: layer_path.clone(),
                    });
                }
                if !state.scenes.is_empty() {
                    if let (Some(runtime), Some(blackboard_arc)) = (RUNTIME.get(), BLACKBOARD.get())
                    {
                        if let Err(error) = state.apply_to_runtime(runtime, blackboard_arc) {
                            tracing::warn!("Failed to apply loaded scenes: {error}");
                        }
                        // Restore saved variable values (apply_to_runtime registers defaults)
                        if let Some(saved_lock) = SAVED_BLACKBOARD.get() {
                            if let Ok(mut saved_opt) = saved_lock.lock() {
                                if let Some(saved) = saved_opt.take() {
                                    if let Ok(mut blackboard) = blackboard_arc.lock() {
                                        blackboard.restore_values_from(&saved);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        state
    });
    use_context_provider(|| nodes_library);
    use_context_provider(|| messages);
    hot_reload::use_hot_reload_nodes(nodes_library);

    // MIDI polling loop: drain events, process learn, apply mappings.
    // MidiManager has its own lock, independent of Runtime -- no contention with the render thread.
    // All locks use try_lock() to avoid blocking the main thread's async runtime
    // (a blocking lock() here would freeze the entire Dioxus UI while waiting).
    // See `Lock Contention and Image Preloading.md`.
    use_future(|| async {
        loop {
            if let (Some(midi_arc), Some(blackboard_arc), Some(learn_arc)) =
                (MIDI_MANAGER.get(), BLACKBOARD.get(), MIDI_LEARN.get())
            {
                if let (Ok(mut midi), Ok(mut learn), Ok(mut bb)) = (
                    midi_arc.try_lock(),
                    learn_arc.try_lock(),
                    blackboard_arc.try_lock(),
                ) {
                    let _ = midi.refresh_ports_if_changed();
                    let events = midi.drain_events();
                    if !events.is_empty() {
                        let remaining = midi_mappings::process_learn(events, &mut learn, &mut midi);
                        if !remaining.is_empty() {
                            midi.apply_events(&remaining, &mut *bb);
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });

    // Node graph state (loaded from the global GRAPH static)
    let graph = use_hook(|| {
        let graph = GRAPH
            .get()
            .and_then(|arc| arc.lock().ok().map(|g| g.clone()))
            .unwrap_or_else(demo_graph);
        Rc::new(graph)
    });
    let positions = use_signal(|| {
        graph
            .nodes
            .iter()
            .map(|n| Signal::new(n.position))
            .collect::<Vec<_>>()
    });

    let mut pan = use_signal(|| (0.0f64, 0.0f64));
    let mut zoom = use_signal(|| 1.0f64);
    let mut panning = use_signal(|| false);
    let mut pan_start = use_signal(|| (0.0f64, 0.0f64));
    let mut dragging_node = use_signal(|| None::<usize>);
    let mut drag_offset = use_signal(|| (0.0f64, 0.0f64));

    // Resizable splitter state (between node graph and right panel)
    let mut preview_width = use_signal(|| 400.0f64);
    let mut dragging_splitter = use_signal(|| false);
    let mut splitter_drag_start = use_signal(|| (0.0f64, 0.0f64));

    // Track the preview div's actual size for the render thread
    let mut preview_element = use_signal(|| None::<std::rc::Rc<MountedData>>);
    use_future(move || async move {
        loop {
            if let Some(element) = preview_element.peek().as_ref() {
                if let Ok(rect) = element.get_client_rect().await {
                    PREVIEW_WIDTH.store(rect.size.width as u32, Ordering::Relaxed);
                    PREVIEW_HEIGHT.store(rect.size.height as u32, Ordering::Relaxed);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });

    let on_drag_start = move |(id, screen_x, screen_y): (usize, f64, f64)| {
        dragging_node.set(Some(id));
        let (pan_x, pan_y) = *pan.peek();
        let current_zoom = *zoom.peek();
        let graph_x = (screen_x - pan_x) / current_zoom;
        let graph_y = (screen_y - pan_y) / current_zoom;
        let (node_x, node_y) = *positions.peek()[id].peek();
        drag_offset.set((graph_x - node_x, graph_y - node_y));
    };

    let current_pan = *pan.read();
    let current_zoom = *zoom.read();
    let zoom_label = format!("{:.0}%", current_zoom * 100.0);

    let transform_style = format!(
        "position: absolute; top: 0; left: 0; width: 100%; height: 100%; \
         transform-origin: 0 0; transform: translate({pan_x}px, {pan_y}px) scale({current_zoom});",
        pan_x = current_pan.0,
        pan_y = current_pan.1,
    );

    let current_preview_width = *preview_width.read();

    rsx! {
        style { "{STYLES}" }
        style { {include_str!("../assets/tailwind.css")} }
        style { {include_str!("../assets/main.css")} }
        div {
            style: "display: flex; width: 100vw; height: 100vh;",

            // Global mouse handlers for splitter drag
            onmouseup: move |_| {
                dragging_splitter.set(false);
            },
            onmousemove: move |event: MouseEvent| {
                if *dragging_splitter.peek() {
                    let (start_x, start_width) = *splitter_drag_start.peek();
                    let delta = start_x - event.client_coordinates().x;
                    let new_width = (start_width + delta).clamp(100.0, 1200.0);
                    preview_width.set(new_width);
                    PREVIEW_WIDTH.store(new_width as u32, Ordering::Relaxed);
                }
            },

            // Left pane: node graph (opaque background covers wgpu)
            div {
                style: "flex: 1; position: relative; overflow: hidden; background: #1a1a1a;",

                onmousedown: move |event: MouseEvent| {
                    if event
                        .held_buttons()
                        .contains(dioxus::html::input_data::MouseButton::Auxiliary)
                        || (event
                            .held_buttons()
                            .contains(dioxus::html::input_data::MouseButton::Primary)
                            && event.modifiers().ctrl())
                    {
                        panning.set(true);
                        let coords = event.client_coordinates();
                        let (pan_x, pan_y) = *pan.peek();
                        pan_start.set((coords.x - pan_x, coords.y - pan_y));
                    }
                },

                onmouseup: move |_| {
                    panning.set(false);
                    dragging_node.set(None);
                },

                onmousemove: move |event: MouseEvent| {
                    let coords = event.client_coordinates();

                    if let Some(id) = *dragging_node.peek() {
                        let (offset_x, offset_y) = *drag_offset.peek();
                        let (pan_x, pan_y) = *pan.peek();
                        let current_zoom = *zoom.peek();
                        let graph_x = (coords.x - pan_x) / current_zoom - offset_x;
                        let graph_y = (coords.y - pan_y) / current_zoom - offset_y;
                        let mut position_signal = positions.peek()[id];
                        position_signal.set((graph_x, graph_y));
                        // Sync position back to the global GRAPH for save-on-close
                        if let Some(graph_arc) = GRAPH.get() {
                            if let Ok(mut graph) = graph_arc.try_lock() {
                                if id < graph.nodes.len() {
                                    graph.nodes[id].position = (graph_x, graph_y);
                                }
                            }
                        }
                        return;
                    }

                    if *panning.peek() {
                        let (start_x, start_y) = *pan_start.peek();
                        pan.set((coords.x - start_x, coords.y - start_y));
                    }
                },

                onwheel: move |event: WheelEvent| {
                    let delta = event.delta();
                    let scroll = match delta {
                        WheelDelta::Pixels(p) => p.y,
                        WheelDelta::Lines(l) => l.y * 40.0,
                        WheelDelta::Pages(p) => p.y * 400.0,
                    };
                    let factor = if scroll < 0.0 { 1.1 } else { 1.0 / 1.1 };
                    let old_zoom = *zoom.peek();
                    let new_zoom = (old_zoom * factor).clamp(0.1, 5.0);

                    let coords = event.client_coordinates();
                    let (pan_x, pan_y) = *pan.peek();
                    let new_pan_x = coords.x - (coords.x - pan_x) * (new_zoom / old_zoom);
                    let new_pan_y = coords.y - (coords.y - pan_y) * (new_zoom / old_zoom);

                    zoom.set(new_zoom);
                    pan.set((new_pan_x, new_pan_y));
                },

                // Background grid
                {grid_svg(current_pan, current_zoom)}

                // Transformed container for connections + nodes
                div { style: "{transform_style}",

                    SvgLayer { connections: graph.connections.clone(), positions }

                    for (i , node) in graph.nodes.iter().enumerate() {
                        NodeWidget {
                            key: "{node.id}",
                            id: node.id,
                            title: node.title.clone(),
                            color: node.color.clone(),
                            inputs: node.inputs.clone(),
                            outputs: node.outputs.clone(),
                            position: positions.peek()[i],
                            on_drag_start,
                        }
                    }

                    // Switcher widget (scene row)
                    div { style: "position: relative; margin-top: 20px; margin-left: 20px;",
                        SwitcherWidget { switcher_state }
                    }
                }

                // Zoom indicator
                div { style: "position: absolute; bottom: 12px; right: 16px; color: #666; font-size: 12px; \
                            font-family: monospace; pointer-events: none;",
                    "{zoom_label}"
                }
            }

            // Draggable splitter
            div {
                style: "width: 6px; cursor: col-resize; background: #333; flex-shrink: 0;",
                onmousedown: move |event: MouseEvent| {
                    event.prevent_default();
                    splitter_drag_start.set((event.client_coordinates().x, *preview_width.peek()));
                    dragging_splitter.set(true);
                },
            }

            // Right pane: preview on top, panels below
            div { style: "width: {current_preview_width}px; height: 100%; flex-shrink: 0; display: flex; flex-direction: column;",

                // Preview (transparent — wgpu shows through from behind)
                div {
                    id: "preview-window",
                    style: "flex: 1; background: transparent; pointer-events: none;",
                    onmounted: move |event: MountedEvent| {
                        // Store the mounted element so we can poll its size
                        preview_element.set(Some(event.data()));
                    },
                }

                // Output settings
                div { style: "border-top: 1px solid #333; background: #1a1a1a;",
                    output_settings::OutputSettings {}
                }

                // Message console
                div { style: "height: 100px; overflow: auto; border-top: 1px solid #333; background: #1a1a1a;",
                    MessageConsole {}
                }

                // Audio device selector
                div { style: "border-top: 1px solid #333; background: #1a1a1a;",
                    audio_settings::AudioSettings {}
                }

                // MIDI settings
                div { style: "border-top: 1px solid #333; background: #1a1a1a;",
                    midi_settings::MidiSettings {}
                }

                // Blackboard (variable editor)
                div { style: "height: 200px; overflow: auto; border-top: 1px solid #333; background: #1a1a1a;",
                    blackboard::Blackboard {}
                }
            }
        }
    }
}

fn grid_svg(pan: (f64, f64), zoom: f64) -> Element {
    let grid_size = 20.0;
    let pattern_size = grid_size * zoom;
    let offset_x = pan.0 % pattern_size;
    let offset_y = pan.1 % pattern_size;

    rsx! {
        svg { style: "position: absolute; top: 0; left: 0; width: 100%; height: 100%; pointer-events: none;",

            defs {
                pattern {
                    id: "grid",
                    width: "{pattern_size}",
                    height: "{pattern_size}",
                    pattern_units: "userSpaceOnUse",
                    x: "{offset_x}",
                    y: "{offset_y}",

                    circle {
                        cx: "{pattern_size / 2.0}",
                        cy: "{pattern_size / 2.0}",
                        r: "{1.5 * zoom}",
                        fill: "#555",
                    }
                }
            }

            rect {
                width: "100%",
                height: "100%",
                fill: "url(#grid)",
                pointer_events: "all",
            }
        }
    }
}

/// Compares OUTPUT_CONFIGS against live output windows and creates/destroys as needed.
fn reconcile_output_windows<T: 'static>(
    output_windows: &Rc<RefCell<Vec<OutputWindow>>>,
    ndi_outputs: &Rc<RefCell<Vec<ndi_output::NdiOutput>>>,
    event_loop_target: &dioxus_desktop::tao::event_loop::EventLoopWindowTarget<T>,
    instance: &Arc<wgpu::Instance>,
    runtime: &Arc<Mutex<Runtime>>,
    blackboard: &Arc<Mutex<Blackboard>>,
    preview_surface: &Rc<RefCell<Option<PreviewSurface>>>,
) {
    // Refresh the available monitors list for the UI
    if let Some(monitors_arc) = AVAILABLE_MONITORS.get() {
        let mut monitors = monitors_arc.lock().unwrap_or_else(|e| e.into_inner());
        *monitors = event_loop_target
            .available_monitors()
            .map(|m| {
                let size = m.size();
                let pos = m.position();
                MonitorInfo {
                    id: MonitorId {
                        name: m.name(),
                        position: (pos.x, pos.y),
                    },
                    size: ImageSize {
                        width: size.width,
                        height: size.height,
                    },
                }
            })
            .collect();
    }

    let Some(configs_arc) = OUTPUT_CONFIGS.get() else {
        return;
    };
    let configs = configs_arc.lock().unwrap_or_else(|e| e.into_inner());

    let mut windows = output_windows.borrow_mut();
    let mut ndi_outs = ndi_outputs.borrow_mut();

    // Remove outputs whose id no longer exists in configs,
    // or whose kind changed (e.g. Window switched to NDI — need to tear down and recreate).
    let is_window_config = |id: OutputId| {
        configs.iter().any(|c| {
            c.id == id
                && matches!(
                    c.kind,
                    OutputKind::Window { .. } | OutputKind::Screen { .. }
                )
        })
    };
    let is_ndi_config = |id: OutputId| {
        configs
            .iter()
            .any(|c| c.id == id && matches!(c.kind, OutputKind::Ndi { .. }))
    };
    let stale_windows: Vec<_> = windows
        .iter()
        .filter(|w| !is_window_config(w.output_id()))
        .map(|w| w.output_id())
        .collect();
    for id in &stale_windows {
        if let Some(pos) = windows.iter().position(|w| w.output_id() == *id) {
            windows[pos].close();
            windows.remove(pos);
        }
    }
    let stale_ndi: Vec<_> = ndi_outs
        .iter()
        .filter(|n| !is_ndi_config(n.output_id()))
        .map(|n| n.output_id())
        .collect();
    for id in &stale_ndi {
        if let Some(pos) = ndi_outs.iter().position(|n| n.output_id() == *id) {
            ndi_outs[pos].close();
            ndi_outs.remove(pos);
        }
    }
    let any_removed = !stale_windows.is_empty() || !stale_ndi.is_empty();

    // Create outputs for new configs
    let has_any_output = !windows.is_empty() || !ndi_outs.is_empty();
    for (index, config) in configs.iter().enumerate() {
        let already_exists = windows.iter().any(|w| w.output_id() == config.id)
            || ndi_outs.iter().any(|n| n.output_id() == config.id);
        if already_exists {
            continue;
        }
        let is_time_driver = index == 0;
        let is_first_output = !has_any_output && windows.is_empty() && ndi_outs.is_empty();

        match &config.kind {
            OutputKind::Window { size, .. } | OutputKind::Screen { size, .. } => {
                let monitor_handle = match &config.kind {
                    OutputKind::Screen { monitor, .. } => find_monitor(event_loop_target, monitor),
                    _ => None,
                };
                let window = OutputWindow::new(
                    event_loop_target,
                    instance,
                    runtime.clone(),
                    blackboard.clone(),
                    config.id,
                    &config.name,
                    is_time_driver,
                    monitor_handle,
                    size.clone(),
                );
                // When the first output is created, attach preview to it
                if is_first_output {
                    if let Some(pv) = preview_surface.borrow().as_ref() {
                        pv.send(PreviewMessage::AttachToOutput(window.last_frame().clone()));
                    }
                }
                windows.push(window);
            }
            OutputKind::Ndi { size, framerate } => {
                let ndi_state = NDI_STATE.get_or_init(|| Mutex::new(NdiState::NotLoaded));
                let mut state = ndi_state.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(*state, NdiState::NotLoaded) {
                    *state = match runtime::ndi::NdiLibrary::load() {
                        Ok(lib) => NdiState::Loaded(lib),
                        Err(error) => {
                            tracing::warn!("NDI Runtime not available: {error}");
                            NdiState::Failed(error.to_string())
                        }
                    };
                }
                let Some(ndi_lib) = state.library() else {
                    continue;
                };
                let render_size = *size;
                match ndi_output::NdiOutput::new(
                    ndi_lib,
                    runtime.clone(),
                    blackboard.clone(),
                    config.id,
                    &config.name,
                    is_time_driver,
                    render_size,
                    *framerate,
                ) {
                    Ok(output) => {
                        if is_first_output {
                            if let Some(pv) = preview_surface.borrow().as_ref() {
                                pv.send(PreviewMessage::AttachToOutput(
                                    output.last_frame().clone(),
                                ));
                            }
                        }
                        ndi_outs.push(output);
                    }
                    Err(error) => {
                        tracing::error!("Failed to create NDI output: {error}");
                    }
                }
            }
        }
    }

    // Apply live config changes (name, always on top, cursor, etc.)
    // and ensure time driver is correct: the first window drives time.
    for (index, window) in windows.iter_mut().enumerate() {
        window.set_time_driver(index == 0);
        if let Some(config) = configs.iter().find(|c| c.id == window.output_id()) {
            window.apply_config(config);
        }
    }
    for ndi_out in ndi_outs.iter_mut() {
        if let Some(config) = configs.iter().find(|c| c.id == ndi_out.output_id()) {
            ndi_out.apply_config(config);
        }
    }

    // If all outputs were removed, detach the preview so it renders directly
    if windows.is_empty() && ndi_outs.is_empty() && any_removed {
        if let Some(pv) = preview_surface.borrow().as_ref() {
            pv.send(PreviewMessage::Detach);
        }
    }
}

/// Find a monitor matching the given MonitorId, with fallbacks.
fn find_monitor<T>(
    event_loop_target: &dioxus_desktop::tao::event_loop::EventLoopWindowTarget<T>,
    monitor_id: &MonitorId,
) -> Option<dioxus_desktop::tao::monitor::MonitorHandle> {
    let monitors: Vec<_> = event_loop_target.available_monitors().collect();

    // Try exact match: name + position
    if let Some(name) = &monitor_id.name {
        for m in &monitors {
            if m.name().as_deref() == Some(name) {
                let pos = m.position();
                if (pos.x, pos.y) == monitor_id.position {
                    return Some(m.clone());
                }
            }
        }
    }

    // Fallback: name only
    if let Some(name) = &monitor_id.name {
        for m in &monitors {
            if m.name().as_deref() == Some(name) {
                return Some(m.clone());
            }
        }
    }

    // Fallback: position only
    for m in &monitors {
        let pos = m.position();
        if (pos.x, pos.y) == monitor_id.position {
            return Some(m.clone());
        }
    }

    // No match found, use primary monitor
    event_loop_target.primary_monitor()
}

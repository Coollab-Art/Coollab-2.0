// See `UI Framework Evaluation (Revised).md` and `wgpu Integration in Dioxus Desktop.md`

mod audio_settings;
mod blackboard;
mod connections;
mod graph;
mod hot_reload;
mod message_console;
mod midi_mappings;
mod midi_settings;
mod node_component;
mod nodes_menu;
mod output_window;
mod preview;
mod switcher_component;
mod switcher_state;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use dioxus::html::geometry::WheelDelta;
use dioxus::prelude::*;
use dioxus_desktop::tao::event::Event;
use dioxus_desktop::tao::window::Window;
use dioxus_desktop::Config;

use connections::SvgLayer;
use graph::demo_graph;
use message_console::MessageConsole;
use node_component::NodeWidget;
use nodes_menu::NodesMenu;
use output_window::OutputWindow;
use preview::{PreviewMessage, PreviewSurface};
use switcher_component::SwitcherWidget;
use switcher_state::SwitcherState;
use runtime::Runtime;
use variables::prelude::Blackboard;

/// Shared runtime accessible from all windows in the same process.
pub static RUNTIME: OnceLock<Arc<Mutex<Runtime>>> = OnceLock::new();
/// Shared blackboard (variable store) accessible from all windows in the same process.
pub static BLACKBOARD: OnceLock<Arc<Mutex<Blackboard>>> = OnceLock::new();
/// Shared MIDI manager (independent of Runtime, has its own lock).
pub static MIDI_MANAGER: OnceLock<Arc<Mutex<runtime::midi::MidiManager>>> = OnceLock::new();
/// Shared MIDI learn state for the editor UI.
pub static MIDI_LEARN: OnceLock<Arc<Mutex<midi_mappings::MidiLearnState>>> = OnceLock::new();

/// Preview panel width in CSS pixels, updated by the Dioxus app on splitter drag.
/// Read by the preview render thread each frame to compute the viewport rect.
static PREVIEW_WIDTH: AtomicU32 = AtomicU32::new(400);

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

    // Set global statics so UI components can access Runtime and Blackboard
    RUNTIME.set(gpu.runtime.clone()).ok();
    BLACKBOARD.set(gpu.blackboard.clone()).ok();
    MIDI_LEARN
        .set(Arc::new(Mutex::new(midi_mappings::MidiLearnState::new())))
        .ok();
    // MidiManager lives outside the Runtime -- it has its own lock, no contention with rendering.
    match runtime::midi::MidiManager::new() {
        Ok(manager) => { MIDI_MANAGER.set(Arc::new(Mutex::new(manager))).ok(); }
        Err(error) => tracing::warn!("Failed to initialize MIDI: {error}"),
    }

    let instance = Arc::new(gpu.instance);
    let runtime = gpu.runtime;
    let blackboard = gpu.blackboard;

    let output_window: Rc<RefCell<Option<OutputWindow>>> = Rc::new(RefCell::new(None));
    let preview_surface: Rc<RefCell<Option<PreviewSurface>>> = Rc::new(RefCell::new(None));
    let ow = output_window.clone();
    let pv = preview_surface.clone();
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
            // Lazily create the output window on the first event
            let mut ow = ow.borrow_mut();
            if ow.is_none() {
                *ow = Some(OutputWindow::new(
                    target,
                    &inst_for_ow,
                    rt_for_ow.clone(),
                    bb_for_ow.clone(),
                ));
            }

            // Forward window events to the appropriate window
            if let Event::WindowEvent {
                window_id, event, ..
            } = event
            {
                if let Some(ow) = ow.as_ref() {
                    if *window_id == ow.window_id() {
                        ow.handle_event(event);
                    }
                }
                // Forward resize to preview surface
                if let dioxus_desktop::tao::event::WindowEvent::Resized(size) = event {
                    if let Some(pv) = pv.borrow().as_ref() {
                        pv.send(PreviewMessage::Resize(utils::ImageSize {
                            width: size.width.max(1),
                            height: size.height.max(1),
                        }));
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

#[component]
fn App() -> Element {
    // Shared state for editor panels
    let nodes_library = use_signal(|| compiler::nodeslib::NodesLibrary::default());
    let messages: Signal<Vec<LogMessage>> = use_signal(Vec::new);
    let switcher_state = use_signal(SwitcherState::new);
    use_context_provider(|| nodes_library);
    use_context_provider(|| messages);
    hot_reload::use_hot_reload_nodes(nodes_library);

    // MIDI polling loop: drain events, process learn, apply mappings.
    // MidiManager has its own lock, independent of Runtime -- no contention with the render thread.
    use_future(|| async {
        loop {
            if let (Some(midi_arc), Some(blackboard_arc), Some(learn_arc)) =
                (MIDI_MANAGER.get(), BLACKBOARD.get(), MIDI_LEARN.get())
            {
                // Check for hotplugged devices (internally throttled to once per second)
                {
                    let mut midi = midi_arc.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = midi.refresh_ports_if_changed();
                }

                // Drain events (only needs MIDI lock, very fast)
                let events: Vec<_> = {
                    let midi = midi_arc.lock().unwrap_or_else(|e| e.into_inner());
                    midi.drain_events()
                };

                if !events.is_empty() {
                    let mut midi = midi_arc.lock().unwrap_or_else(|e| e.into_inner());
                    let mut learn = learn_arc.lock().unwrap_or_else(|e| e.into_inner());
                    let mut bb = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
                    let remaining = midi_mappings::process_learn(events, &mut learn, &mut midi);
                    midi.apply_events(&remaining, &mut *bb);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });

    // Node graph state
    let graph = use_hook(|| Rc::new(demo_graph()));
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
                    if event.held_buttons().contains(dioxus::html::input_data::MouseButton::Auxiliary)
                        || (event.held_buttons().contains(dioxus::html::input_data::MouseButton::Primary)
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
                div {
                    style: "{transform_style}",

                    SvgLayer {
                        connections: graph.connections.clone(),
                        positions: positions,
                    }

                    for (i, node) in graph.nodes.iter().enumerate() {
                        NodeWidget {
                            key: "{node.id}",
                            id: node.id,
                            title: node.title.clone(),
                            color: node.color.clone(),
                            inputs: node.inputs.clone(),
                            outputs: node.outputs.clone(),
                            position: positions.peek()[i],
                            on_drag_start: on_drag_start,
                        }
                    }

                    // Switcher widget (scene row)
                    div {
                        style: "position: relative; margin-top: 20px; margin-left: 20px;",
                        SwitcherWidget {
                            switcher_state,
                        }
                    }
                }

                // Zoom indicator
                div {
                    style: "position: absolute; bottom: 12px; right: 16px; color: #666; font-size: 12px; \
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
            div {
                style: "width: {current_preview_width}px; height: 100%; flex-shrink: 0; display: flex; flex-direction: column;",

                // Preview (transparent — wgpu shows through from behind)
                div {
                    id: "preview-window",
                    style: "flex: 1; background: transparent; pointer-events: none;",
                }

                // Message console
                div {
                    style: "height: 100px; overflow: auto; border-top: 1px solid #333; background: #1a1a1a;",
                    MessageConsole {}
                }

                // Audio device selector
                div {
                    style: "border-top: 1px solid #333; background: #1a1a1a;",
                    audio_settings::AudioSettings {}
                }

                // MIDI settings
                div {
                    style: "border-top: 1px solid #333; background: #1a1a1a;",
                    midi_settings::MidiSettings {}
                }

                // Blackboard (variable editor)
                div {
                    style: "height: 200px; overflow: auto; border-top: 1px solid #333; background: #1a1a1a;",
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
        svg {
            style: "position: absolute; top: 0; left: 0; width: 100%; height: 100%; pointer-events: none;",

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

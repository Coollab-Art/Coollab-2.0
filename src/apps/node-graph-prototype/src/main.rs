// See `wgpu Integration in Dioxus Desktop.md`

mod connections;
mod graph;
mod node_component;
mod output_window;
mod preview_surface;

use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use dioxus::html::geometry::WheelDelta;
use dioxus_desktop::tao::event::Event;
use dioxus_desktop::Config;

use connections::SvgLayer;
use graph::demo_graph;
use node_component::NodeWidget;
use dioxus_desktop::tao::window::Window;
use output_window::OutputWindow;
use preview_surface::{PreviewMessage, PreviewSurface};
use runtime::Runtime;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Preview panel width in CSS pixels, updated by the Dioxus app on splitter drag.
/// Read by the preview render thread each frame to compute the viewport rect.
static PREVIEW_WIDTH: AtomicU32 = AtomicU32::new(400);

/// DPI scale factor, set once from the window on creation.
static SCALE_FACTOR: std::sync::atomic::AtomicU32 = AtomicU32::new(100); // stored as scale * 100

const STYLES: &str = r"
    * { margin: 0; padding: 0; box-sizing: border-box; }
    html, body { background: transparent !important; overflow: hidden; font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; }
    #preview-window { background: transparent; pointer-events: none; }
";

const TEST_ISF: &str = include_str!("../../../apps/tests/test-files/isf/complex/black_hole_sun.fs");

/// Shared GPU state: one instance, one device, one Runtime for all windows.
struct SharedGpu {
    instance: wgpu::Instance,
    runtime: Arc<Mutex<Runtime>>,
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

    let mut runtime = Runtime::new_from_existing(adapter, device, queue);
    create_global_coollab_variables(&mut runtime);
    SharedGpu {
        instance,
        runtime: Arc::new(Mutex::new(runtime)),
    }
}

fn create_global_coollab_variables(runtime: &mut Runtime) {
    use variables::prelude::*;
    runtime.blackboard_mut().set(
        "/Coollab/time".to_owned(),
        Variable {
            name: "Time".to_owned(),
            content: Box::new(Float {
                data: FloatData(0.0),
                metadata: FloatMetadata {
                    default: 0.0,
                    identity: None,
                    min: None,
                    max: None,
                    steps: None,
                },
            }),
            version: 0,
        },
    );
    runtime.blackboard_mut().set(
        "/Coollab/time_is_paused".to_owned(),
        Variable {
            name: "Time is Paused".to_owned(),
            content: Box::new(Bool {
                data: BoolData(0),
                metadata: BoolMetadata {
                    default: false,
                    identity: None,
                },
            }),
            version: 0,
        },
    );
    runtime.blackboard_mut().set(
        "/Coollab/date".to_owned(),
        Variable {
            name: "Date".to_owned(),
            content: Box::new(Vec4 {
                data: Vec4Data::new(0.0, 0.0, 0.0, 0.0),
                metadata: Vec4Metadata::default(),
            }),
            version: 0,
        },
    );
}

fn load_test_shader(runtime: &Arc<Mutex<Runtime>>) {
    let fallback = Path::new(".");
    let (graph_desc, output_node_id) = match compiler::compile_isf::compile_isf(
        fallback,
        TEST_ISF,
        "test.fs",
        fallback,
        |id, variable| {
            runtime
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .blackboard_mut()
                .set(id, variable);
        },
    ) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Failed to compile test ISF shader: {error}");
            return;
        }
    };

    let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(error) = runtime.set_runtime_graph(&graph_desc, output_node_id) {
        eprintln!("Failed to set runtime graph: {error}");
    }
}

fn main() {
    // Create a single shared GPU: one instance, one device, one Runtime for all windows
    let gpu = create_shared_gpu();
    load_test_shader(&gpu.runtime);
    // Wrap instance in Arc so it stays alive for all surface creations
    let instance = Arc::new(gpu.instance);
    let runtime = gpu.runtime;

    let output_window: Rc<RefCell<Option<OutputWindow>>> = Rc::new(RefCell::new(None));
    let preview: Rc<RefCell<Option<PreviewSurface>>> = Rc::new(RefCell::new(None));
    let ow = output_window.clone();
    let pv = preview.clone();
    let rt_for_ow = runtime.clone();
    let inst_for_ow = instance.clone();

    let config = Config::new()
        .with_window(
            dioxus_desktop::WindowBuilder::new()
                .with_title("Node Graph Prototype")
                .with_inner_size(dioxus_desktop::LogicalSize::new(1400.0, 900.0)),
        )
        .with_as_child_window()
        .with_background_color((0, 0, 0, 0))
        .with_custom_event_handler(move |event, target| {
            // Lazily create the output window on the first event
            let mut ow = ow.borrow_mut();
            if ow.is_none() {
                *ow = Some(OutputWindow::new(target, &inst_for_ow, rt_for_ow.clone()));
            }

            // Forward window events to the appropriate window
            if let Event::WindowEvent { window_id, event, .. } = event {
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
            let preview = preview.clone();
            let runtime = runtime.clone();
            let instance = instance.clone();
            move |window: Arc<Window>, _vdom| {
                // Create wgpu surface on the Dioxus window (renders behind the webview)
                SCALE_FACTOR.store((window.scale_factor() * 100.0) as u32, Ordering::Relaxed);
                *preview.borrow_mut() = Some(PreviewSurface::new(window, &instance, runtime.clone()));
            }
        });

    LaunchBuilder::new()
        .with_cfg(config)
        .launch(app);
}

fn app() -> Element {
    // Static graph structure — Rc clone is just an atomic increment
    let graph = use_hook(|| Rc::new(demo_graph()));

    // Per-node position signals for fine-grained reactivity.
    // Outer Signal is Copy, so closures capturing it are also Copy.
    // During drag only the dragged node's signal changes, so only ~3 components re-render
    // (the node + its 2 connections) instead of all 200+199.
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

    // Resizable splitter state
    let mut preview_width = use_signal(|| 400.0f64);
    let mut dragging_splitter = use_signal(|| false);
    let mut splitter_drag_start = use_signal(|| (0.0f64, 0.0f64)); // (mouse_x, preview_width at start)

    // All captures are Copy (signals) — so this closure is Copy and works in the for loop
    let on_drag_start = move |(id, screen_x, screen_y): (usize, f64, f64)| {
        dragging_node.set(Some(id));
        let (pan_x, pan_y) = *pan.peek();
        let current_zoom = *zoom.peek();
        let graph_x = (screen_x - pan_x) / current_zoom;
        let graph_y = (screen_y - pan_y) / current_zoom;
        let (node_x, node_y) = *positions.peek()[id].peek();
        drag_offset.set((graph_x - node_x, graph_y - node_y));
    };

    // Subscribe to pan and zoom for the transform style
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
        div {
            style: "display: flex; width: 100vw; height: 100vh;",

            // Global mouse handlers for splitter drag (must be on outer container
            // so dragging works even when the cursor leaves the splitter)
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

                // Background grid — outside transform, tiles the entire viewport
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

            // Right pane: preview (transparent — wgpu shows through from behind)
            div {
                id: "preview-window",
                style: "width: {current_preview_width}px; height: 100%; flex-shrink: 0;",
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

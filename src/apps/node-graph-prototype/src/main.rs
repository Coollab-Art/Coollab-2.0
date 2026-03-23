mod connections;
mod graph;
mod node_component;

use std::rc::Rc;

use dioxus::prelude::*;
use dioxus::html::geometry::WheelDelta;

use connections::SvgLayer;
use graph::demo_graph;
use node_component::NodeWidget;

const STYLES: &str = r"
    * { margin: 0; padding: 0; box-sizing: border-box; }
    body { background: #1a1a1a; overflow: hidden; font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; }
";

fn main() {
    dioxus::launch(app);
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

    rsx! {
        style { "{STYLES}" }
        div {
            style: "position: relative; width: 100vw; height: 100vh; overflow: hidden;",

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

            // Zoom indicator (outside the transform)
            div {
                style: "position: fixed; bottom: 12px; right: 16px; color: #666; font-size: 12px; \
                        font-family: monospace; pointer-events: none;",
                "{zoom_label}"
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

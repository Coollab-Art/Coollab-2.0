use dioxus::prelude::*;

use crate::graph::{Connection, NODE_HEADER_HEIGHT, NODE_WIDTH, PIN_ROW_HEIGHT};

/// Connections in graph space — the parent container applies the pan/zoom transform.
/// Props are stable across renders (same signal identities, same connection data),
/// so this component is memoized. Children re-render independently via signal subscriptions.
#[component]
pub fn SvgLayer(
    connections: Vec<Connection>,
    positions: ReadOnlySignal<Vec<Signal<(f64, f64)>>>,
) -> Element {
    let positions = positions.read();

    rsx! {
        svg {
            style: "position: absolute; top: 0; left: 0; width: 100%; height: 100%; \
                    pointer-events: none; overflow: visible;",

            // Each connection subscribes only to its two endpoint position signals
            for connection in connections.iter() {
                ConnectionPath {
                    key: "{connection.from_node}-{connection.to_node}",
                    from_pin_index: connection.from_pin,
                    to_pin_index: connection.to_pin,
                    from_position: positions[connection.from_node],
                    to_position: positions[connection.to_node],
                }
            }
        }
    }
}

#[component]
fn ConnectionPath(
    from_pin_index: usize,
    to_pin_index: usize,
    from_position: ReadOnlySignal<(f64, f64)>,
    to_position: ReadOnlySignal<(f64, f64)>,
) -> Element {
    // Reading these signals subscribes this component — only re-renders when an endpoint moves
    let (from_base_x, from_base_y) = *from_position.read();
    let (to_base_x, to_base_y) = *to_position.read();

    let from_x = from_base_x + NODE_WIDTH;
    let from_y =
        from_base_y + NODE_HEADER_HEIGHT + PIN_ROW_HEIGHT * (from_pin_index as f64 + 0.5);

    let to_x = to_base_x;
    let to_y = to_base_y + NODE_HEADER_HEIGHT + PIN_ROW_HEIGHT * (to_pin_index as f64 + 0.5);

    // Control points for a smooth horizontal bezier
    let dx = (to_x - from_x).abs() * 0.5;
    let path = format!(
        "M {from_x},{from_y} C {},{from_y} {},{to_y} {to_x},{to_y}",
        from_x + dx,
        to_x - dx,
    );

    rsx! {
        path {
            d: "{path}",
            fill: "none",
            stroke: "#888",
            stroke_width: "2.5",
            pointer_events: "visibleStroke",
            style: "cursor: pointer; transition: stroke 0.15s;",
            onmouseenter: move |_| {
                // Could highlight the connection
            },
        }
        // Invisible wider path for easier hover/click hit area
        path {
            d: "{path}",
            fill: "none",
            stroke: "transparent",
            stroke_width: "12",
            pointer_events: "visibleStroke",
            style: "cursor: pointer;",
        }
    }
}

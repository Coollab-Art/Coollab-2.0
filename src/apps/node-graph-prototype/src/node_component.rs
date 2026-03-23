use dioxus::prelude::*;

use crate::graph::{NODE_WIDTH, PIN_ROW_HEIGHT, Pin};

#[component]
pub fn NodeWidget(
    id: usize,
    title: String,
    color: String,
    inputs: Vec<Pin>,
    outputs: Vec<Pin>,
    position: ReadOnlySignal<(f64, f64)>,
    on_drag_start: EventHandler<(usize, f64, f64)>,
) -> Element {
    let mut hovered = use_signal(|| false);

    let pin_rows = inputs.len().max(outputs.len());

    // Reading the signal subscribes this component — only this node re-renders when its position changes
    let (x, y) = *position.read();

    let style = format!(
        "position: absolute; left: {x}px; top: {y}px; width: {w}px; \
         background: #2a2a2a; border-radius: 8px; box-shadow: 0 4px 12px rgba(0,0,0,0.4); \
         border: 1px solid #444; user-select: none; cursor: default; pointer-events: auto;",
        w = NODE_WIDTH,
    );

    let header_style = format!(
        "background: {color}; padding: 6px 12px; border-radius: 8px 8px 0 0; \
         font-weight: bold; font-size: 13px; color: white; cursor: grab; \
         display: flex; justify-content: space-between; align-items: center;",
    );

    rsx! {
        div {
            style: "{style}",
            onmouseenter: move |_| hovered.set(true),
            onmouseleave: move |_| hovered.set(false),

            // Invisible hover zone above the node so the + button stays reachable
            div {
                style: "position: absolute; top: -36px; left: 0; width: 100%; height: 36px;",
            }

            // "+" button floating above the node on hover
            if *hovered.read() {
                button {
                    style: "position: absolute; top: -32px; left: 50%; transform: translateX(-50%); \
                            background: #555; border: 1px solid #777; color: white; \
                            border-radius: 6px; padding: 2px 10px; cursor: pointer; font-size: 16px; \
                            box-shadow: 0 2px 8px rgba(0,0,0,0.4);",
                    onclick: move |_| {
                        // Placeholder for adding a pin or other action
                    },
                    "+"
                }
            }

            // Header (drag handle)
            div {
                style: "{header_style}",
                onmousedown: move |event: MouseEvent| {
                    let coords = event.client_coordinates();
                    on_drag_start.call((id, coords.x, coords.y));
                },

                span { "{title}" }
            }

            // Pin rows
            div {
                style: "padding: 0;",

                for row_index in 0..pin_rows {
                    div {
                        key: "{row_index}",
                        style: "display: flex; justify-content: space-between; align-items: center; \
                                height: {PIN_ROW_HEIGHT}px; padding: 0 8px; font-size: 12px; color: #ccc;",

                        // Input pin
                        if row_index < inputs.len() {
                            div {
                                style: "display: flex; align-items: center; gap: 6px;",
                                div {
                                    style: "width: 10px; height: 10px; border-radius: 50%; \
                                            background: #888; border: 2px solid #aaa;",
                                }
                                span { "{inputs[row_index].label}" }
                            }
                        } else {
                            div {}
                        }

                        // Output pin
                        if row_index < outputs.len() {
                            div {
                                style: "display: flex; align-items: center; gap: 6px;",
                                span { "{outputs[row_index].label}" }
                                div {
                                    style: "width: 10px; height: 10px; border-radius: 50%; \
                                            background: #888; border: 2px solid #aaa;",
                                }
                            }
                        } else {
                            div {}
                        }
                    }
                }
            }

            // Demo rich content area
            div {
                style: "padding: 8px 12px; border-top: 1px solid #444; font-size: 11px; color: #999;",

                if title == "Blur" {
                    div {
                        style: "display: flex; align-items: center; gap: 8px;",
                        label { "Radius:" }
                        input {
                            r#type: "range",
                            min: "0",
                            max: "100",
                            initial_value: "25",
                            style: "flex: 1; accent-color: {color};",
                        }
                    }
                } else if title == "Color Correction" {
                    div {
                        style: "display: flex; flex-direction: column; gap: 4px;",
                        div {
                            style: "display: flex; align-items: center; gap: 8px;",
                            label { "Brightness:" }
                            input {
                                r#type: "range",
                                min: "-100",
                                max: "100",
                                initial_value: "0",
                                style: "flex: 1; accent-color: {color};",
                            }
                        }
                        div {
                            style: "display: flex; align-items: center; gap: 8px;",
                            label { "Contrast:" }
                            input {
                                r#type: "range",
                                min: "-100",
                                max: "100",
                                initial_value: "0",
                                style: "flex: 1; accent-color: {color};",
                            }
                        }
                    }
                } else if title == "Image Source" {
                    div {
                        style: "text-align: center; padding: 4px;",
                        div {
                            style: "width: 100%; height: 60px; background: linear-gradient(135deg, #667eea, #764ba2); \
                                    border-radius: 4px; display: flex; align-items: center; justify-content: center; \
                                    color: white; font-size: 10px;",
                            "Preview placeholder"
                        }
                    }
                } else {
                    span { "Ready" }
                }
            }
        }
    }
}

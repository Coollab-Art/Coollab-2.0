use runtime_desc::output_configuration::{
    FramerateMode, MonitorId, MonitorInfo, OutputConfig, OutputId, OutputKind, SizeConstraint,
    WindowOptions,
};
use crate::{AVAILABLE_MONITORS, NEXT_OUTPUT_ID, OUTPUT_CONFIGS, OUTPUT_CONFIG_VERSION};
use dioxus::prelude::*;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Panel listing all output configurations with controls to add/remove/edit them.
#[component]
pub fn OutputSettings() -> Element {
    // Periodic refresh so the UI stays in sync with config changes
    let mut tick = use_signal(|| 0u64);
    use_future(move || async move {
        loop {
            let next = tick.peek().wrapping_add(1);
            tick.set(next);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    let _ = tick();

    let configs = match OUTPUT_CONFIGS.get() {
        Some(arc) => {
            let guard = arc.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        }
        None => Vec::new(),
    };

    let output_count = configs.len();

    rsx! {
        div {
            style: "padding: 4px 8px; font-size: 12px;",

            // Header
            div {
                style: "display: flex; align-items: center; justify-content: space-between; margin-bottom: 4px;",
                span {
                    style: "color: #888; font-weight: bold;",
                    "Outputs ({output_count})"
                }
                button {
                    style: "padding: 1px 8px; background: #3a3a3a; border: 1px solid #555; border-radius: 3px; cursor: pointer; color: #ccc; font-size: 12px;",
                    onclick: move |_| add_output(),
                    "+"
                }
            }

            // Output list
            for config in configs {
                {output_card(config)}
            }

            if output_count == 0 {
                div {
                    style: "color: #666; font-style: italic; padding: 4px 0;",
                    "No outputs. Preview renders directly."
                }
            }
        }
    }
}

// --- Config mutation helpers ---

fn bump_version() {
    OUTPUT_CONFIG_VERSION.fetch_add(1, Ordering::Relaxed);
}

fn with_config(id: OutputId, f: impl FnOnce(&mut OutputConfig)) {
    let Some(configs_arc) = OUTPUT_CONFIGS.get() else {
        return;
    };
    let mut configs = configs_arc.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(config) = configs.iter_mut().find(|c| c.id == id) {
        f(config);
        bump_version();
    }
}

fn add_output() {
    let Some(configs_arc) = OUTPUT_CONFIGS.get() else {
        return;
    };
    let id = NEXT_OUTPUT_ID.fetch_add(1, Ordering::Relaxed);
    let config = OutputConfig::new_window(id);
    let mut configs = configs_arc.lock().unwrap_or_else(|e| e.into_inner());
    configs.push(config);
    bump_version();
}

fn remove_output(id: OutputId) {
    let Some(configs_arc) = OUTPUT_CONFIGS.get() else {
        return;
    };
    let mut configs = configs_arc.lock().unwrap_or_else(|e| e.into_inner());
    configs.retain(|c| c.id != id);
    bump_version();
}

fn available_monitors() -> Vec<MonitorInfo> {
    AVAILABLE_MONITORS
        .get()
        .and_then(|arc| arc.lock().ok())
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

// --- UI components ---

const LABEL_STYLE: &str = "color: #888; font-size: 11px;";
const ROW_STYLE: &str = "display: flex; gap: 4px; align-items: center; margin-top: 4px;";
const INPUT_STYLE: &str = "background: #1a1a1a; border: 1px solid #444; border-radius: 2px; padding: 1px 4px; color: #ccc; font-size: 11px;";
const SELECT_STYLE: &str = "background: #1a1a1a; border: 1px solid #444; border-radius: 2px; padding: 1px 4px; color: #ccc; font-size: 11px;";

fn output_card(config: OutputConfig) -> Element {
    let id = config.id;
    let name = config.name.clone();
    let kind_label = match &config.kind {
        OutputKind::Window => "Window",
        OutputKind::Screen { .. } => "Screen",
        OutputKind::Ndi => "NDI",
    };
    let is_screen = matches!(config.kind, OutputKind::Screen { .. });
    let is_window_or_screen = matches!(config.kind, OutputKind::Window | OutputKind::Screen { .. });
    let is_ndi = matches!(config.kind, OutputKind::Ndi);

    // When clicking "Screen", default to the first available monitor
    let default_screen_kind = {
        let monitors = available_monitors();
        let monitor = monitors.first().map(|m| m.id.clone()).unwrap_or(MonitorId {
            name: None,
            position: (0, 0),
        });
        OutputKind::Screen { monitor }
    };

    rsx! {
        div {
            style: "background: #2a2a2a; border: 1px solid #444; border-radius: 3px; padding: 4px 6px; margin-bottom: 4px;",

            // Top row: name + delete
            div {
                style: "display: flex; align-items: center; gap: 4px;",

                input {
                    r#type: "text",
                    value: "{name}",
                    style: "flex: 1; {INPUT_STYLE}",
                    oninput: move |event: FormEvent| {
                        with_config(id, |c| c.name = event.value().clone());
                    },
                }

                button {
                    style: "padding: 0 4px; background: none; border: none; cursor: pointer; color: #888; font-size: 14px;",
                    onclick: move |_| remove_output(id),
                    "x"
                }
            }

            // Kind selector
            div {
                style: "{ROW_STYLE}",

                span { style: "{LABEL_STYLE}", "Type:" }
                {kind_button("Window", kind_label == "Window", id, OutputKind::Window)}
                {kind_button("Screen", kind_label == "Screen", id, default_screen_kind)}
                {kind_button("NDI", kind_label == "NDI", id, OutputKind::Ndi)}
            }

            // Monitor selector (Screen only)
            if is_screen {
                {monitor_selector(id, &config.kind)}
            }

            // Size constraint
            if !is_ndi {
                {size_constraint_row(id, &config.size_constraint)}
            }

            // Framerate
            if !is_ndi {
                {framerate_row(id, &config.framerate)}
            }

            // Window options (Window and Screen only)
            if is_window_or_screen {
                {window_options_row(id, &config.window_options)}
            }

            if is_ndi {
                div {
                    style: "color: #aa8800; font-size: 10px; margin-top: 4px; font-style: italic;",
                    "NDI output is not yet implemented."
                }
            }
        }
    }
}

fn kind_button(label: &str, is_selected: bool, id: OutputId, kind: OutputKind) -> Element {
    let bg = if is_selected {
        "background: #4a4a6a;"
    } else {
        "background: #333;"
    };

    let kind = kind.clone();
    rsx! {
        button {
            style: "padding: 1px 6px; {bg} border: 1px solid #555; border-radius: 2px; cursor: pointer; color: #ccc; font-size: 10px;",
            onclick: {
                let kind = kind.clone();
                move |_| with_config(id, |c| c.kind = kind.clone())
            },
            "{label}"
        }
    }
}

// --- Monitor selector ---

fn monitor_selector(id: OutputId, current_kind: &OutputKind) -> Element {
    let monitors = available_monitors();
    let current_monitor = match current_kind {
        OutputKind::Screen { monitor } => Some(monitor),
        _ => None,
    };

    rsx! {
        div {
            style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "Screen:" }
            select {
                style: "flex: 1; {SELECT_STYLE}",
                onchange: move |event: FormEvent| {
                    let index: usize = event.value().parse().unwrap_or(0);
                    let monitors = available_monitors();
                    if let Some(monitor_info) = monitors.get(index) {
                        with_config(id, |c| {
                            c.kind = OutputKind::Screen {
                                monitor: monitor_info.id.clone(),
                            };
                        });
                    }
                },
                for (index, monitor_info) in monitors.iter().enumerate() {
                    {monitor_option(index, monitor_info, current_monitor)}
                }
                if monitors.is_empty() {
                    option { value: "", disabled: true, "No monitors detected" }
                }
            }
        }
    }
}

fn monitor_option(
    index: usize,
    monitor_info: &MonitorInfo,
    current_monitor: Option<&MonitorId>,
) -> Element {
    let label = monitor_info.display_label();
    let is_selected = current_monitor.is_some_and(|current| {
        current.name == monitor_info.id.name && current.position == monitor_info.id.position
    });

    rsx! {
        option {
            value: "{index}",
            selected: is_selected,
            "{label}"
        }
    }
}

// --- Size constraint ---

fn size_constraint_row(id: OutputId, constraint: &SizeConstraint) -> Element {
    let mode = match constraint {
        SizeConstraint::None => "none",
        SizeConstraint::ForceSize { .. } => "size",
        SizeConstraint::ForceAspectRatio(_) => "ratio",
    };
    let (current_width, current_height) = match constraint {
        SizeConstraint::ForceSize { width, height } => (*width, *height),
        _ => (1920, 1080),
    };
    let current_ratio = match constraint {
        SizeConstraint::ForceAspectRatio(r) => *r,
        _ => 16.0 / 9.0,
    };

    rsx! {
        div {
            style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "Size:" }
            select {
                style: "{SELECT_STYLE}",
                value: "{mode}",
                onchange: move |event: FormEvent| {
                    let value = event.value();
                    with_config(id, |c| {
                        c.size_constraint = match value.as_str() {
                            "size" => SizeConstraint::ForceSize {
                                width: 1920,
                                height: 1080,
                            },
                            "ratio" => SizeConstraint::ForceAspectRatio(16.0 / 9.0),
                            _ => SizeConstraint::None,
                        };
                    });
                },
                option { value: "none", selected: mode == "none", "Window size" }
                option { value: "size", selected: mode == "size", "Fixed size" }
                option { value: "ratio", selected: mode == "ratio", "Aspect ratio" }
            }

            match mode {
                "size" => rsx! {
                    input {
                        r#type: "number",
                        value: "{current_width}",
                        style: "width: 50px; {INPUT_STYLE}",
                        oninput: move |event: FormEvent| {
                            let width: u32 = event.value().parse().unwrap_or(1920);
                            with_config(id, |c| {
                                if let SizeConstraint::ForceSize { width: w, .. } = &mut c.size_constraint {
                                    *w = width.max(1);
                                }
                            });
                        },
                    }
                    span { style: "{LABEL_STYLE}", "x" }
                    input {
                        r#type: "number",
                        value: "{current_height}",
                        style: "width: 50px; {INPUT_STYLE}",
                        oninput: move |event: FormEvent| {
                            let height: u32 = event.value().parse().unwrap_or(1080);
                            with_config(id, |c| {
                                if let SizeConstraint::ForceSize { height: h, .. } = &mut c.size_constraint {
                                    *h = height.max(1);
                                }
                            });
                        },
                    }
                },
                "ratio" => rsx! {
                    input {
                        r#type: "number",
                        value: "{current_ratio:.3}",
                        step: "0.01",
                        style: "width: 60px; {INPUT_STYLE}",
                        oninput: move |event: FormEvent| {
                            let ratio: f32 = event.value().parse().unwrap_or(16.0 / 9.0);
                            with_config(id, |c| {
                                c.size_constraint = SizeConstraint::ForceAspectRatio(ratio.max(0.01));
                            });
                        },
                    }
                },
                _ => rsx! {},
            }
        }
    }
}

// --- Framerate ---

fn framerate_row(id: OutputId, framerate: &FramerateMode) -> Element {
    let mode = match framerate {
        FramerateMode::VSync => "vsync",
        FramerateMode::Custom(_) => "custom",
        FramerateMode::AsFastAsPossible => "afap",
    };
    let current_fps = match framerate {
        FramerateMode::Custom(fps) => *fps,
        FramerateMode::VSync | FramerateMode::AsFastAsPossible => 60.0,
    };
    let is_custom = matches!(framerate, FramerateMode::Custom(_));

    rsx! {
        div {
            style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "FPS:" }
            select {
                style: "{SELECT_STYLE}",
                value: "{mode}",
                onchange: move |event: FormEvent| {
                    with_config(id, |c| {
                        c.framerate = match event.value().as_str() {
                            "custom" => FramerateMode::Custom(60.0),
                            "afap" => FramerateMode::AsFastAsPossible,
                            _ => FramerateMode::VSync,
                        };
                    });
                },
                option { value: "vsync", selected: mode == "vsync", "VSync" }
                option { value: "custom", selected: mode == "custom", "Custom" }
                option { value: "afap", selected: mode == "afap", "As fast as possible" }
            }

            if is_custom {
                input {
                    r#type: "number",
                    value: "{current_fps}",
                    step: "1",
                    style: "width: 50px; {INPUT_STYLE}",
                    oninput: move |event: FormEvent| {
                        let fps: f64 = event.value().parse().unwrap_or(60.0);
                        with_config(id, |c| {
                            c.framerate = FramerateMode::Custom(fps.max(1.0));
                        });
                    },
                }
            }
        }
    }
}

// --- Window options ---

fn window_options_row(id: OutputId, options: &WindowOptions) -> Element {
    let always_on_top = options.always_on_top;
    let cursor_visible = options.cursor_visible;

    rsx! {
        div {
            style: "display: flex; gap: 8px; align-items: center; margin-top: 4px; flex-wrap: wrap;",

            {checkbox("Show cursor", cursor_visible, id, |c, v| c.window_options.cursor_visible = v)}
            {checkbox("Always on top", always_on_top, id, |c, v| c.window_options.always_on_top = v)}
        }
    }
}

fn checkbox(
    label: &str,
    checked: bool,
    id: OutputId,
    setter: fn(&mut OutputConfig, bool),
) -> Element {
    rsx! {
        label {
            style: "display: flex; align-items: center; gap: 2px; cursor: pointer; color: #aaa; font-size: 10px;",
            input {
                r#type: "checkbox",
                checked,
                onchange: move |event: FormEvent| {
                    let value = event.value() == "true";
                    with_config(id, |c| setter(c, value));
                },
            }
            "{label}"
        }
    }
}

use crate::{AVAILABLE_MONITORS, NEXT_OUTPUT_ID, OUTPUT_CONFIG_VERSION, OUTPUT_CONFIGS};
use dioxus::prelude::*;
use runtime_desc::output_configuration::{
    FramerateMode, MonitorId, MonitorInfo, OutputConfig, OutputId, OutputKind, SizeConstraint,
    WindowOptions,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use utils::ImageSize;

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
        div { style: "padding: 4px 8px; font-size: 12px;",

            // Header
            div { style: "display: flex; align-items: center; justify-content: space-between; margin-bottom: 4px;",
                span { style: "color: #888; font-weight: bold;", "Outputs ({output_count})" }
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
                div { style: "color: #666; font-style: italic; padding: 4px 0;",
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
    let mut configs = configs_arc.lock().unwrap_or_else(|e| e.into_inner());
    let mut config = OutputConfig::new_window(id);
    config.name = format!("Coollab Out {id}");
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
        OutputKind::Window { .. } => "Window",
        OutputKind::Screen { .. } => "Screen",
        OutputKind::Ndi { .. } => "NDI",
    };

    // When clicking "Screen", default to the first available monitor
    let default_screen_kind = {
        let monitors = available_monitors();
        let monitor = monitors.first().map(|m| m.id.clone()).unwrap_or(MonitorId {
            name: None,
            position: (0, 0),
        });
        OutputKind::Screen {
            monitor,
            size: SizeConstraint::None,
            framerate: FramerateMode::VSync,
            options: WindowOptions::default(),
        }
    };

    rsx! {
        div { style: "background: #2a2a2a; border: 1px solid #444; border-radius: 3px; padding: 4px 6px; margin-bottom: 4px;",

            // Top row: name + delete
            div { style: "display: flex; align-items: center; gap: 4px;",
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
            div { style: "{ROW_STYLE}",
                span { style: "{LABEL_STYLE}", "Type:" }
                {
                    kind_button(
                        "Window",
                        kind_label == "Window",
                        id,
                        OutputKind::Window {
                            size: SizeConstraint::None,
                            framerate: FramerateMode::VSync,
                            options: WindowOptions::default(),
                        },
                    )
                }
                {kind_button("Screen", kind_label == "Screen", id, default_screen_kind)}
                {
                    kind_button(
                        "NDI",
                        kind_label == "NDI",
                        id,
                        OutputKind::Ndi {
                            size: utils::ImageSize {
                                width: 1920,
                                height: 1080,
                            },
                            framerate: 60.0,
                        },
                    )
                }
            }

            // Per-kind settings
            match &config.kind {
                OutputKind::Window { size, framerate, options } => rsx! {
                    {size_constraint_row(id, size)}
                    {framerate_row(id, framerate)}
                    {window_options_row(id, options)}
                },
                OutputKind::Screen { monitor, size, framerate, options } => rsx! {
                    {monitor_selector(id, monitor)}
                    {size_constraint_row(id, size)}
                    {framerate_row(id, framerate)}
                    {window_options_row(id, options)}
                },
                OutputKind::Ndi { size, framerate } => rsx! {
                    {ndi_size_row(id, size.width, size.height)}
                    {ndi_framerate_row(id, *framerate)}
                    NdiStatusIndicator {}
                },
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

fn monitor_selector(id: OutputId, current_monitor: &MonitorId) -> Element {
    let monitors = available_monitors();

    rsx! {
        div { style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "Screen:" }
            select {
                style: "flex: 1; {SELECT_STYLE}",
                onchange: move |event: FormEvent| {
                    let index: usize = event.value().parse().unwrap_or(0);
                    let monitors = available_monitors();
                    if let Some(monitor_info) = monitors.get(index) {
                        with_config(
                            id,
                            |c| {
                                if let OutputKind::Screen { monitor, .. } = &mut c.kind {
                                    *monitor = monitor_info.id.clone();
                                }
                            },
                        );
                    }
                },
                for (index , monitor_info) in monitors.iter().enumerate() {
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
    current_monitor: &MonitorId,
) -> Element {
    let label = monitor_info.display_label();
    let is_selected = current_monitor.name == monitor_info.id.name
        && current_monitor.position == monitor_info.id.position;

    rsx! {
        option { value: "{index}", selected: is_selected, "{label}" }
    }
}

// --- Size constraint (Window/Screen) ---

fn size_constraint_row(id: OutputId, constraint: &SizeConstraint) -> Element {
    let mode = match constraint {
        SizeConstraint::None => "none",
        SizeConstraint::ForceSize(_) => "size",
        SizeConstraint::ForceAspectRatio(_) => "ratio",
    };
    let current_size = match constraint {
        SizeConstraint::ForceSize(size) => *size,
        _ => ImageSize {
            width: 1920,
            height: 1080,
        },
    };
    let current_ratio = match constraint {
        SizeConstraint::ForceAspectRatio(r) => *r,
        _ => 16.0 / 9.0,
    };

    rsx! {
        div { style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "Size:" }
            select {
                style: "{SELECT_STYLE}",
                value: "{mode}",
                onchange: move |event: FormEvent| {
                    let value = event.value();
                    with_config(
                        id,
                        |c| {
                            let new_size = match value.as_str() {
                                "size" => {
                                    SizeConstraint::ForceSize(ImageSize {
                                        width: 1920,
                                        height: 1080,
                                    })
                                }
                                "ratio" => SizeConstraint::ForceAspectRatio(16.0 / 9.0),
                                _ => SizeConstraint::None,
                            };
                            set_size_constraint(&mut c.kind, new_size);
                        },
                    );
                },
                option { value: "none", selected: mode == "none", "Use window size" }
                option { value: "ratio", selected: mode == "ratio", "Fixed aspect ratio" }
                option { value: "size", selected: mode == "size", "Fixed size" }
            }

            match mode {
                "size" => rsx! {
                    input {
                        r#type: "number",
                        value: "{current_size.width}",
                        style: "width: 50px; {INPUT_STYLE}",
                        oninput: move |event: FormEvent| {
                            let w: u32 = event.value().parse().unwrap_or(1920);
                            with_config(
                                id,
                                |c| {
                                    if let Some(SizeConstraint::ForceSize(size)) = get_size_constraint_mut(
                                        &mut c.kind,
                                    ) {
                                        size.width = w.max(1);
                                    }
                                },
                            );
                        },
                    }
                    span { style: "{LABEL_STYLE}", "x" }
                    input {
                        r#type: "number",
                        value: "{current_size.height}",
                        style: "width: 50px; {INPUT_STYLE}",
                        oninput: move |event: FormEvent| {
                            let h: u32 = event.value().parse().unwrap_or(1080);
                            with_config(
                                id,
                                |c| {
                                    if let Some(SizeConstraint::ForceSize(size)) = get_size_constraint_mut(
                                        &mut c.kind,
                                    ) {
                                        size.height = h.max(1);
                                    }
                                },
                            );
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
                            with_config(
                                id,
                                |c| {
                                    set_size_constraint(
                                        &mut c.kind,
                                        SizeConstraint::ForceAspectRatio(ratio.max(0.01)),
                                    );
                                },
                            );
                        },
                    }
                },
                _ => rsx! {},
            }
        }
    }
}

fn set_size_constraint(kind: &mut OutputKind, new_size: SizeConstraint) {
    match kind {
        OutputKind::Window { size, .. } | OutputKind::Screen { size, .. } => *size = new_size,
        OutputKind::Ndi { .. } => {}
    }
}

fn get_size_constraint_mut(kind: &mut OutputKind) -> Option<&mut SizeConstraint> {
    match kind {
        OutputKind::Window { size, .. } | OutputKind::Screen { size, .. } => Some(size),
        OutputKind::Ndi { .. } => None,
    }
}

// --- Framerate (Window/Screen) ---

/// Framerate selector for Window/Screen outputs.
fn framerate_row(id: OutputId, framerate: &FramerateMode) -> Element {
    let mode = match framerate {
        FramerateMode::VSync => "synced",
        FramerateMode::Custom(_) => "custom",
        FramerateMode::AsFastAsPossible => "afap",
    };
    let current_fps = match framerate {
        FramerateMode::Custom(fps) => *fps,
        FramerateMode::VSync | FramerateMode::AsFastAsPossible => 60.0,
    };
    let is_custom = matches!(framerate, FramerateMode::Custom(_));

    rsx! {
        div { style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "FPS:" }
            select {
                style: "{SELECT_STYLE}",
                value: "{mode}",
                onchange: move |event: FormEvent| {
                    with_config(
                        id,
                        |c| {
                            let new_framerate = match event.value().as_str() {
                                "custom" => FramerateMode::Custom(60.0),
                                "afap" => FramerateMode::AsFastAsPossible,
                                _ => FramerateMode::VSync,
                            };
                            set_framerate(&mut c.kind, new_framerate);
                        },
                    );
                },
                option { value: "synced", selected: mode == "synced", "VSync" }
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
                        with_config(
                            id,
                            |c| {
                                set_framerate(&mut c.kind, FramerateMode::Custom(fps.max(1.0)));
                            },
                        );
                    },
                }
            }
        }
    }
}

fn set_framerate(kind: &mut OutputKind, new_framerate: FramerateMode) {
    match kind {
        OutputKind::Window { framerate, .. } | OutputKind::Screen { framerate, .. } => {
            *framerate = new_framerate;
        }
        OutputKind::Ndi { .. } => unreachable!(), // NDI uses ndi_framerate_row, not framerate_row
    }
}

// --- Window options ---

fn window_options_row(id: OutputId, options: &WindowOptions) -> Element {
    let always_on_top = options.always_on_top;
    let cursor_visible = options.cursor_visible;

    rsx! {
        div { style: "display: flex; gap: 8px; align-items: center; margin-top: 4px; flex-wrap: wrap;",
            {
                checkbox(
                    "Show cursor",
                    cursor_visible,
                    id,
                    |c, v| {
                        if let OutputKind::Window { options, .. }
                        | OutputKind::Screen { options, .. } = &mut c.kind
                        {
                            options.cursor_visible = v;
                        }
                    },
                )
            }
            {
                checkbox(
                    "Always on top",
                    always_on_top,
                    id,
                    |c, v| {
                        if let OutputKind::Window { options, .. }
                        | OutputKind::Screen { options, .. } = &mut c.kind
                        {
                            options.always_on_top = v;
                        }
                    },
                )
            }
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
        label { style: "display: flex; align-items: center; gap: 2px; cursor: pointer; color: #aaa; font-size: 10px;",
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

// --- NDI-specific UI ---

fn ndi_size_row(id: OutputId, width: u32, height: u32) -> Element {
    rsx! {
        div { style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "Size:" }
            input {
                r#type: "number",
                value: "{width}",
                style: "width: 50px; {INPUT_STYLE}",
                oninput: move |event: FormEvent| {
                    let w: u32 = event.value().parse().unwrap_or(1920);
                    with_config(
                        id,
                        |c| {
                            if let OutputKind::Ndi { size, .. } = &mut c.kind {
                                size.width = w.max(1);
                            }
                        },
                    );
                },
            }
            span { style: "{LABEL_STYLE}", "x" }
            input {
                r#type: "number",
                value: "{height}",
                style: "width: 50px; {INPUT_STYLE}",
                oninput: move |event: FormEvent| {
                    let h: u32 = event.value().parse().unwrap_or(1080);
                    with_config(
                        id,
                        |c| {
                            if let OutputKind::Ndi { size, .. } = &mut c.kind {
                                size.height = h.max(1);
                            }
                        },
                    );
                },
            }
        }
    }
}

fn ndi_framerate_row(id: OutputId, current_framerate: f64) -> Element {
    rsx! {
        div { style: "{ROW_STYLE}",
            span { style: "{LABEL_STYLE}", "FPS:" }
            input {
                r#type: "number",
                value: "{current_framerate}",
                step: "1",
                style: "width: 50px; {INPUT_STYLE}",
                oninput: move |event: FormEvent| {
                    let new_framerate: f64 = event.value().parse().unwrap_or(60.0);
                    with_config(
                        id,
                        |c| {
                            if let OutputKind::Ndi { framerate, .. } = &mut c.kind {
                                *framerate = new_framerate.max(1.0);
                            }
                        },
                    );
                },
            }
        }
    }
}

/// Shows NDI availability status, with a manual path input when not found.
#[component]
fn NdiStatusIndicator() -> Element {
    // Signal to force re-render when NDI state changes (Dioxus can't observe a Mutex)
    let mut ndi_loaded = use_signal(|| false);

    let ndi_state =
        crate::NDI_STATE.get_or_init(|| std::sync::Mutex::new(crate::NdiState::NotLoaded));
    let mut state = ndi_state.lock().unwrap_or_else(|e| e.into_inner());

    // Eagerly attempt to load NDI when the indicator is first shown
    if matches!(*state, crate::NdiState::NotLoaded) {
        *state = match runtime::ndi::NdiLibrary::load() {
            Ok(lib) => {
                ndi_loaded.set(true);
                crate::NdiState::Loaded(lib)
            }
            Err(error) => crate::NdiState::Failed(error.to_string()),
        };
    }

    // Re-check: the signal may have been set by NdiManualPath
    if *ndi_loaded.read() || matches!(*state, crate::NdiState::Loaded(_)) {
        return rsx! {
            div { style: "color: #6a6; font-size: 10px; margin-top: 4px;",
                "NDI Runtime successfully loaded"
            }
        };
    }

    let error = match &*state {
        crate::NdiState::Failed(error) => error.clone(),
        _ => String::new(),
    };
    drop(state);

    rsx! {
        div { style: "margin-top: 4px;",
            div { style: "color: #aa8800; font-size: 10px; font-style: italic;", "{error}" }
            div { style: "font-size: 9px; margin-top: 2px;",
                a {
                    href: "https://github.com/DistroAV/DistroAV/wiki/1.-Installation#manual-install-ndi",
                    style: "color: #cc9900; text-decoration: underline; cursor: pointer;",
                    "Install just the NDI Runtime"
                }
                span { style: "color: #666;", " or " }
                a {
                    href: "https://ndi.video/tools/",
                    style: "color: #cc9900; text-decoration: underline; cursor: pointer;",
                    "the full NDI Tools"
                }
                span { style: "color: #666;",
                    "  (much bigger, but this is the officially recommended way)"
                }
            }
            NdiManualPath { on_loaded: move || ndi_loaded.set(true) }
        }
    }
}

/// Input for manually specifying the NDI runtime DLL path.
#[component]
fn NdiManualPath(on_loaded: EventHandler<()>) -> Element {
    let mut path_input = use_signal(|| String::new());
    let mut status_message = use_signal(|| None::<(String, bool)>);

    let mut try_load = move || {
        let path = path_input.read().clone();
        if path.is_empty() {
            status_message.set(Some(("Enter a path first".into(), false)));
            return;
        }
        let path = std::path::PathBuf::from(&path);
        match runtime::ndi::NdiLibrary::load_from_user_path(&path) {
            Ok(lib) => {
                if let Some(ndi_state) = crate::NDI_STATE.get() {
                    let mut state = ndi_state.lock().unwrap_or_else(|e| e.into_inner());
                    *state = crate::NdiState::Loaded(lib);
                }
                bump_version();
                on_loaded.call(());
            }
            Err(error) => {
                status_message.set(Some((format!("Failed: {error}"), false)));
            }
        }
    };

    rsx! {
        div { style: "color: #888; font-size: 9px; margin-top: 4px;",
            "If it's already installed, you can load it manually:"
        }
        div { style: "display: flex; gap: 4px; align-items: center; margin-top: 2px;",
            input {
                r#type: "text",
                placeholder: "Path to NDI install folder or DLL...",
                value: "{path_input}",
                style: "flex: 1; {INPUT_STYLE} font-size: 10px;",
                oninput: move |event: FormEvent| {
                    path_input.set(event.value().clone());
                    status_message.set(None);
                },
                onkeypress: move |event: KeyboardEvent| {
                    if event.key() == Key::Enter {
                        try_load();
                    }
                },
            }
            button {
                style: "padding: 1px 6px; background: #3a3a3a; border: 1px solid #555; border-radius: 2px; cursor: pointer; color: #ccc; font-size: 10px;",
                onclick: move |_| try_load(),
                "Load"
            }
        }
        if let Some((message, is_success)) = status_message.read().as_ref() {
            {
                let color = if *is_success { "#6a6" } else { "#a66" };
                let message = message.clone();
                rsx! {
                    div { style: "color: {color}; font-size: 9px; margin-top: 2px;", "{message}" }
                }
            }
        }
    }
}

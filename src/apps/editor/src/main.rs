// See `UI Framework Evaluation (Revised).md` and `Multi-Window Architecture.md`

mod blackboard;
mod hot_reload;
mod message_console;
mod nodes_menu;
mod output_window;
mod preview;
mod shell;

use dioxus_native::prelude::*;
use dioxus_native::Features;
use message_console::MessageConsole;
use nodes_menu::NodesMenu;
use preview::Preview;
use runtime::Runtime;
use shell::CoollabApp;
use std::sync::{Arc, Mutex, OnceLock};
use variables::prelude::Blackboard;

/// Shared runtime accessible from all windows in the same process.
pub static RUNTIME: OnceLock<Arc<Mutex<Runtime>>> = OnceLock::new();
/// Shared blackboard (variable store) accessible from all windows in the same process.
pub static BLACKBOARD: OnceLock<Arc<Mutex<Blackboard>>> = OnceLock::new();

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_file(true)
        .with_line_number(true)
        .with_target(true)
        .init();

    // Set up the tokio runtime (needed by dioxus-native)
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();

    // Create the winit event loop
    let event_loop = blitz_shell::create_default_event_loop();
    let winit_proxy = event_loop.create_proxy();
    let (proxy, event_queue) = blitz_shell::BlitzShellProxy::new(winit_proxy);

    // Build the Dioxus virtual DOM and document
    // We use DocumentConfig::default() — no network needed since we load local files only
    let vdom = dioxus_core::VirtualDom::new(App);
    let doc = dioxus_native::DioxusDocument::new(vdom, dioxus_native::DocumentConfig::default());
    // Request FLOAT32_FILTERABLE so ISF shaders can use Rgba32Float textures
    let renderer = dioxus_native::DioxusNativeWindowRenderer::with_features_and_limits(
        Some(Features::FLOAT32_FILTERABLE),
        None,
    );
    let window_config = blitz_shell::WindowConfig::with_attributes(
        Box::new(doc),
        renderer,
        winit::window::WindowAttributes::default()
            .with_title("Coollab")
            .with_surface_size(winit::dpi::LogicalSize::new(1400.0, 900.0)),
    );

    // Create the application
    let dioxus_app = dioxus_native::DioxusNativeApplication::new(proxy, event_queue, window_config);
    let app = CoollabApp::new(dioxus_app);

    event_loop.run_app(app).unwrap();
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
    // Shared state
    let nodes_library = use_signal(|| compiler::nodeslib::NodesLibrary::default());
    let messages: Signal<Vec<LogMessage>> = use_signal(Vec::new);

    use_context_provider(|| nodes_library);
    use_context_provider(|| messages);

    hot_reload::use_hot_reload_nodes(nodes_library);

    rsx! {
        style { {include_str!("../assets/tailwind.css")} }
        style { {include_str!("../assets/main.css")} }
        div { class: "flex h-screen w-screen",
            // Left pane: NodesMenu
            div { class: "w-1/2 overflow-auto border-r", NodesMenu {} }
            // Right pane: vertical split
            div { class: "w-1/2 flex flex-col",
                // Top: MessageConsole
                div { class: "h-[15%] overflow-auto border-b", MessageConsole {} }
                // Middle: Preview
                div { class: "h-[55%] border-b", Preview {} }
                // Bottom: Blackboard (variable editor)
                div { class: "h-[30%] overflow-auto", blackboard::Blackboard {} }
            }
        }
    }
}

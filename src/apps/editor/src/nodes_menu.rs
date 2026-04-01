use compiler::nodeslib::NodesLibrary;
use dioxus_native::prelude::*;
use variables::prelude::VariableStore;

#[component]
pub fn NodesMenu() -> Element {
    let nodes_library = use_context::<Signal<NodesLibrary>>();
    let mut selected_tab_index = use_signal(|| 0);
    let library = nodes_library.read();

    if library.tabs.is_empty() {
        return rsx! {
            div { class: "p-4 opacity-50", "No nodes loaded yet..." }
        };
    }

    rsx! {
        div { class: "flex h-full",
            // Tab bar
            div { class: "w-fit p-1 flex flex-col border-r border-gray-700",
                for (index , tab) in library.tabs.iter().enumerate() {
                    div {
                        class: if selected_tab_index() == index { "cursor-pointer px-2 py-1 bg-blue-800" } else { "cursor-pointer px-2 py-1 hover:bg-gray-700" },
                        onclick: move |_| selected_tab_index.set(index),
                        "{tab.name}"
                    }
                }
            }
            // Categories
            div { class: "flex-1 overflow-auto flex flex-wrap gap-2 p-2 items-start",
                if let Some(tab) = library.tabs.get(selected_tab_index()) {
                    for category in tab.categories.iter() {
                        Category {
                            tab_name: tab.name.clone(),
                            category_name: category.name.clone(),
                            nodes: category.nodes.clone(),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Category(
    tab_name: String,
    category_name: String,
    nodes: Vec<compiler::nodeslib::Node>,
) -> Element {
    let mut is_expanded = use_signal(|| false);
    let display_count = if is_expanded() { nodes.len() } else { 6 };

    rsx! {
        div { class: "bg-gray-800 rounded p-2 gap-1 w-fit h-fit",
            div {
                class: "cursor-pointer font-bold mb-1",
                onclick: move |_| is_expanded.set(!is_expanded()),
                "{category_name}"
            }
            div { class: "flex flex-wrap gap-1",
                for node in nodes.iter().take(display_count) {
                    Node {
                        name: node.name.clone(),
                        content: node.content.clone(),
                        tab_name: tab_name.clone(),
                        category_name: category_name.clone(),
                    }
                }
            }
            if nodes.len() > 6 {
                div {
                    class: "text-xs opacity-50 cursor-pointer mt-1",
                    onclick: move |_| is_expanded.set(!is_expanded()),
                    if is_expanded() {
                        "Show less"
                    } else {
                        "Show more ({nodes.len() - 6})"
                    }
                }
            }
        }
    }
}

#[component]
fn Node(name: String, content: String, tab_name: String, category_name: String) -> Element {
    let mut messages = use_context::<Signal<Vec<crate::LogMessage>>>();
    let runtime = crate::RUNTIME.get().unwrap().clone();

    rsx! {
        div {
            class: "bg-gray-700 rounded px-2 py-1 text-sm cursor-pointer hover:bg-gray-600 w-28 overflow-hidden text-ellipsis whitespace-nowrap",
            onclick: move |_| {
                let node_path = format!("{tab_name}/{category_name}/{name}");
                select_node(&runtime, &mut messages, &content, &node_path, &name);
            },
            "{name}"
        }
    }
}

fn select_node(
    runtime: &std::sync::Arc<std::sync::Mutex<runtime::Runtime>>,
    messages: &mut Signal<Vec<crate::LogMessage>>,
    node_content: &str,
    node_path: &str,
    node_name: &str,
) {
    let nodes_base = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default())
        .join("res/Nodes");
    let node_folder = nodes_base
        .join(node_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or(nodes_base.clone());
    let editor_res =
        std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("res");
    let fallback_image = editor_res.join("test_image.png");

    match compiler::compile_isf::compile_isf(&node_folder, node_content, node_name, &fallback_image)
    {
        Ok((graph_desc, output_node_id)) => {
            // Lock blackboard first, then runtime, to maintain consistent lock ordering
            let Some(blackboard_arc) = crate::BLACKBOARD.get() else {
                return;
            };
            let mut blackboard = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
            let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
            // Register variables from the graph desc.
            // System variables (/Exposed/*) are preserved across shader switches
            // so their runtime values (e.g. current time) are not lost.
            blackboard.clear_non_system_variables();
            for (id, desc) in &graph_desc.variables {
                if blackboard.get(id).is_some() {
                    // TODO for non-system variables, silently rename all uses
                    // of the duplicate id to a different unique id instead of skipping.
                    continue;
                }
                blackboard.register(id.clone(), desc.clone());
            }
            if let Err(error) = runtime.set_runtime_graph(&graph_desc, output_node_id) {
                messages.write().push(crate::LogMessage {
                    level: crate::LogLevel::Error,
                    short_message: format!("Failed to set runtime graph: {error}"),
                    details: String::new(),
                });
            }
        }
        Err(error) => {
            messages.write().push(crate::LogMessage {
                level: crate::LogLevel::Error,
                short_message: format!("Invalid node \"{node_name}\""),
                details: error.to_string(),
            });
        }
    }
}

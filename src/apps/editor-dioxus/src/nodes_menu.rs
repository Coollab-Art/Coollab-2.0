use compiler::gpu_helpers::nodeslib::NodesLibrary;
use dioxus::prelude::*;
use std::path::Path;

/// A node selected from the nodes menu, ready to be added to the switcher.
pub struct CompiledNode {
    pub name: String,
    /// Path used to compile this node (e.g. "2D/Test ISF/coco_lasers"), for project save/restore.
    pub node_path: String,
}

pub fn create_video_node(video_path: &Path) -> CompiledNode {
    let file_name = video_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("video");

    CompiledNode {
        name: file_name.to_owned(),
        node_path: format!("video:{}", video_path.display()),
    }
}

/// Callback type for when a node is selected in the menu.
pub type OnNodeSelected = EventHandler<CompiledNode>;

/// Filter for which nodes to show in the menu.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum NodeFilter {
    /// Show all nodes (generators and post-process).
    #[default]
    All,
    /// Show only post-process nodes (ISFs with inputImage).
    PostProcessOnly,
}

/// Special tab index for the Video section (after all ISF tabs).
const VIDEO_TAB_SENTINEL: usize = usize::MAX;

#[component]
pub fn NodesMenu(
    on_node_selected: OnNodeSelected,
    #[props(default)] filter: NodeFilter,
) -> Element {
    let nodes_library = use_context::<Signal<NodesLibrary>>();
    let mut selected_tab_index = use_signal(|| 0);
    let library = nodes_library.read();

    let tabs = match filter {
        NodeFilter::All => &library.generators,
        NodeFilter::PostProcessOnly => &library.post_process,
    };

    if tabs.is_empty() {
        return rsx! {
            div { class: "p-4 opacity-50", "No nodes loaded yet..." }
        };
    }

    rsx! {
        div { class: "flex h-full",
            // Tab bar
            div { class: "w-fit p-1 flex flex-col border-r border-gray-700",
                for (index , tab) in tabs.iter().enumerate() {
                    div {
                        class: if selected_tab_index() == index { "cursor-pointer px-2 py-1 bg-blue-800" } else { "cursor-pointer px-2 py-1 hover:bg-gray-700" },
                        onclick: move |_| selected_tab_index.set(index),
                        "{tab.name}"
                    }
                }
                // Video tab (only for generators / All)
                if filter == NodeFilter::All {
                    div {
                        class: if selected_tab_index() == VIDEO_TAB_SENTINEL { "cursor-pointer px-2 py-1 bg-blue-800" } else { "cursor-pointer px-2 py-1 hover:bg-gray-700" },
                        onclick: move |_| selected_tab_index.set(VIDEO_TAB_SENTINEL),
                        "Video"
                    }
                }
            }
            // Content area
            div { class: "flex-1 overflow-auto flex flex-wrap gap-2 p-2 items-start",
                if selected_tab_index() == VIDEO_TAB_SENTINEL && filter == NodeFilter::All {
                    VideoSection { on_node_selected }
                } else if let Some(tab) = tabs.get(selected_tab_index()) {
                    for category in tab.categories.iter() {
                        Category {
                            tab_name: tab.name.clone(),
                            category_name: category.name.clone(),
                            nodes: category.nodes.clone(),
                            on_node_selected,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn VideoSection(on_node_selected: OnNodeSelected) -> Element {
    rsx! {
        div { class: "p-4",
            div { class: "text-sm opacity-70 mb-4", "Select a video file to add as a scene." }
            div {
                class: "bg-gray-700 rounded px-4 py-2 cursor-pointer hover:bg-gray-600 inline-block",
                onclick: move |_| {
                    let dialog = rfd::FileDialog::new()
                        .add_filter("Video", &["mp4", "mov", "avi", "mkv", "webm"])
                        .set_title("Open Video File");
                    if let Some(path) = dialog.pick_file() {
                        on_node_selected.call(create_video_node(&path));
                    }
                },
                "Open Video..."
            }
        }
    }
}

#[component]
fn Category(
    tab_name: String,
    category_name: String,
    nodes: Vec<compiler_frontend::nodeslib::Node>,
    on_node_selected: OnNodeSelected,
) -> Element {
    let mut is_expanded = use_signal(|| true);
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
                    NodeButton {
                        name: node.name.clone(),
                        tab_name: tab_name.clone(),
                        category_name: category_name.clone(),
                        on_node_selected,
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
fn NodeButton(
    name: String,
    tab_name: String,
    category_name: String,
    on_node_selected: OnNodeSelected,
) -> Element {
    rsx! {
        div {
            class: "bg-gray-700 rounded px-2 py-1 text-sm cursor-pointer hover:bg-gray-600 w-28 overflow-hidden text-ellipsis whitespace-nowrap",
            onclick: move |_| {
                let node_path = format!("{tab_name}/{category_name}/{name}");
                on_node_selected
                    .call(CompiledNode {
                        name: name.clone(),
                        node_path,
                    });
            },
            "{name}"
        }
    }
}

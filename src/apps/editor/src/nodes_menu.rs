use compiler::nodeslib::NodesLibrary;
use dioxus::prelude::*;
use runtime_desc::prelude::*;
use std::path::Path;
use variables::prelude::*;

/// Result of compiling a node from the nodes library.
pub struct CompiledNode {
    pub name: String,
    /// Path used to compile this node (e.g. "2D/Test ISF/coco_lasers"), for project save/restore.
    pub node_path: String,
    pub graph_desc: RuntimeGraphDesc,
    pub variables: Vec<(VariableId, NamedVariable)>,
}

/// Compile a node from its path (e.g. "2D/Test ISF/black_hole_sun.fs") by reading the file from disk.
pub fn compile_node_from_path(node_path: &str) -> Result<CompiledNode, String> {
    let nodes_base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
    let file_path = nodes_base.join(node_path);
    let content = std::fs::read_to_string(&file_path)
        .map_err(|error| format!("Failed to read {file_path:?}: {error}"))?;
    let name = std::path::Path::new(node_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(node_path);
    compile_node(&content, node_path, name)
}

/// Compile an ISF node from the nodes library into a RuntimeGraphDesc.
pub fn compile_node(
    node_content: &str,
    node_path: &str,
    node_name: &str,
) -> Result<CompiledNode, String> {
    let nodes_base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
    let node_folder = nodes_base
        .join(node_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or(nodes_base.clone());
    let editor_res = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res");
    let fallback_image = editor_res.join("test_image.png");

    let graph_desc =
        compiler::compile_isf::compile_isf(&node_folder, node_content, node_name, &fallback_image)
            .map_err(|e| e.to_string())?;

    let variables = graph_desc.variables.clone();
    Ok(CompiledNode {
        name: node_name.to_owned(),
        node_path: node_path.to_owned(),
        graph_desc,
        variables,
    })
}

/// Build a RuntimeGraphDesc for a video player node (no ISF compilation needed).
pub fn create_video_node(video_path: &Path) -> Result<CompiledNode, String> {
    let file_name = video_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("video");

    let time_variable_id = VariableId(format!(
        "VideoTime@{}",
        utils::format_base36(utils::stable_hash_two_strings(
            &video_path.to_string_lossy(),
            "TIME",
        ))
    ));

    let mut graph_desc = RuntimeGraphDesc::default();

    graph_desc.add_variable(
        time_variable_id.clone(),
        NamedVariable {
            name: "Time".to_owned(),
            variable: Variable::Time(TimeData::ZERO, TimeMetadata::default()),
        },
    );

    let video_node = graph_desc.add_node(RuntimeNodeDesc::VideoPlayer(RtnVideoPlayerDesc {
        label: Some(file_name.to_owned()),
        path: video_path.to_path_buf(),
        time_variable_id,
    }));

    // TODO should be done by the compiler (and maybe this whole create_video_node should be in the compiler)
    // TODO the resize node should be at the end of the render graph, not just after the video node right ?
    // Resize to render size with letterboxing so the video adapts to the output window size.
    let resize_node = graph_desc.add_node(RuntimeNodeDesc::ResizeToRenderSize(
        RtnResizeToRenderSizeDesc {
            label: Some(format!("Resize '{file_name}'")),
            input_node: video_node,
            behaviour: ResizeBehaviour {
                placement: ResizePlacement::Fit,
                filter: ResizeFilter::Linear,
            },
        },
    ));
    graph_desc.set_output_node_index(resize_node);

    let variables = graph_desc.variables.clone();
    Ok(CompiledNode {
        name: file_name.to_owned(),
        node_path: format!("video:{}", video_path.display()),
        graph_desc,
        variables,
    })
}

/// Callback type for when a node is selected in the menu.
pub type OnNodeSelected = EventHandler<CompiledNode>;

/// Special tab index for the Video section (after all ISF tabs).
const VIDEO_TAB_SENTINEL: usize = usize::MAX;

#[component]
pub fn NodesMenu(on_node_selected: OnNodeSelected) -> Element {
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
                // Video tab
                div {
                    class: if selected_tab_index() == VIDEO_TAB_SENTINEL { "cursor-pointer px-2 py-1 bg-blue-800" } else { "cursor-pointer px-2 py-1 hover:bg-gray-700" },
                    onclick: move |_| selected_tab_index.set(VIDEO_TAB_SENTINEL),
                    "Video"
                }
            }
            // Content area
            div { class: "flex-1 overflow-auto flex flex-wrap gap-2 p-2 items-start",
                if selected_tab_index() == VIDEO_TAB_SENTINEL {
                    VideoSection { on_node_selected }
                } else if let Some(tab) = library.tabs.get(selected_tab_index()) {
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
    let mut messages = use_context::<Signal<Vec<crate::LogMessage>>>();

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
                        match create_video_node(&path) {
                            Ok(compiled) => {
                                on_node_selected.call(compiled);
                            }
                            Err(error) => {
                                messages
                                    .write()
                                    .push(crate::LogMessage {
                                        level: crate::LogLevel::Error,
                                        short_message: "Failed to add video".to_owned(),
                                        details: error,
                                    });
                            }
                        }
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
    nodes: Vec<compiler::nodeslib::Node>,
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
                        content: node.content.clone(),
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
    content: String,
    tab_name: String,
    category_name: String,
    on_node_selected: OnNodeSelected,
) -> Element {
    let mut messages = use_context::<Signal<Vec<crate::LogMessage>>>();

    rsx! {
        div {
            class: "bg-gray-700 rounded px-2 py-1 text-sm cursor-pointer hover:bg-gray-600 w-28 overflow-hidden text-ellipsis whitespace-nowrap",
            onclick: move |_| {
                let node_path = format!("{tab_name}/{category_name}/{name}");
                match compile_node(&content, &node_path, &name) {
                    Ok(compiled) => {
                        on_node_selected.call(compiled);
                    }
                    Err(error) => {
                        messages
                            .write()
                            .push(crate::LogMessage {
                                level: crate::LogLevel::Error,
                                short_message: format!("Invalid node \"{name}\""),
                                details: error,
                            });
                    }
                }
            },
            "{name}"
        }
    }
}

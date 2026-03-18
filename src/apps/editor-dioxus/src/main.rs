use compiler::nodeslib::NodePath;
pub use compiler::nodeslib::NodesLibrary;
use dioxus::prelude::*;

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut nodes_lib = NodesLibrary::default();
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node2".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node3".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node4".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node5".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node6".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node7".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat1".into(),
            node: "node8".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat2".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat3".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat4".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat5".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab1".into(),
            category: "cat6".into(),
            node: "node1".into(),
        },
        "content".into(),
    );
    nodes_lib.add_or_replace_node(
        &NodePath {
            tab: "tab2".into(),
            category: "cat1".into(),
            node: "node1".into(),
        },
        "content".into(),
    );

    let mut selected_tab_index = use_signal(|| 0);

    rsx! {
        document::Link { rel: "icon", href: asset!("/assets/favicon.ico") }
        document::Stylesheet { href: asset!("/assets/main.css") }
        document::Stylesheet { href: asset!("/assets/tailwind.css") }
        div { class: "bg-fuchsia-800 flex h-full",
            // Left panel, to select a tab
            div { class: "w-fit bg-blue-950",
                // TODO shouldn't need to clone tabs
                for (i , tab) in nodes_lib.tabs.clone().iter().enumerate() {
                    div {
                        class: "bg-amber-800 hover:bg-amber-600 cursor-pointer",
                        onclick: move |_e| selected_tab_index.set(i),
                        "{tab.name}"
                    }
                }
            }
            // Right panel, showing the content of the selected tab
            div {
                div { class: "bg-red-600 flex flex-wrap gap-2 px-2",
                    for cat in &nodes_lib.tabs[selected_tab_index()].categories {
                        Category { name: cat.name.clone(), nodes: cat.nodes.clone() }
                    }
                }
            }
        }
    }
}

#[component]
pub fn Category(name: String, nodes: Vec<compiler::nodeslib::Node>) -> Element {
    let mut is_expanded = use_signal(|| false);
    // TODO should not pass a Node since it also has a content that is not shown in the UI, we don't want to rerender the UI when the content of a Node changes
    rsx! {
        div { class: "bg-blue-500 w-fit h-fit p-1 gap-1",
            div {
                class: "bg-green-400 cursor-pointer",
                onclick: move |_e| is_expanded.set(!is_expanded()),
                "{name}"
            }
            div { class: "grid grid-cols-3 gap-1",
                for node in nodes.iter().take(if is_expanded() { nodes.len() } else { 6 }) {
                    Node { name: node.name.clone() }
                }
            }
        }
    }
}

#[component]
pub fn Node(name: String) -> Element {
    rsx! {
        div { class: "bg-amber-500 w-fit", "{name}" }
    }
}

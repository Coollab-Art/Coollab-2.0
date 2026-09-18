//! Loading the node definitions we ship, and keeping the library in step with
//! the files on disk.

use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary, read_node_content};
use std::path::{Path, PathBuf};
use utils::foldwatch;

/// The node files we ship, and the watcher that keeps the library in step with
/// them.
// TODO(Editor) Surface this through Result instead of panicking - needs
// AppState::new to become Result<Self>. The surrounding .expect() calls follow
// the same pattern.
pub fn load_nodes_library_watched() -> (NodesLibrary, PathBuf, foldwatch::Watcher) {
    let nodes_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
    let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"])
        .expect("Failed to start node watcher");
    if let Err(error) = watcher.poll() {
        tracing::error!("Node watcher poll failed: {error}");
    }
    let mut nodes_lib = NodesLibrary::default();
    nodes_lib_apply_events(&mut watcher, &mut nodes_lib, &nodes_path);
    (nodes_lib, nodes_path, watcher)
}

#[cfg(test)]
fn load_nodes_library() -> (NodesLibrary, PathBuf) {
    let (nodes_lib, nodes_path, _watcher) = load_nodes_library_watched();
    (nodes_lib, nodes_path)
}

/// Drain the watcher's pending events into the library. Shared by startup and
/// the per-frame poll so the two cannot treat a file differently.
pub fn nodes_lib_apply_events(
    watcher: &mut foldwatch::Watcher,
    nodes_lib: &mut NodesLibrary,
    nodes_path: &Path,
) -> bool {
    let mut has_changed = false;
    watcher.for_each_event(|path: &Path, event: foldwatch::Event| {
        has_changed = true;
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                if let (Ok(id), Ok(content)) = (
                    NodeDefinitionId::from_path(path, nodes_path),
                    read_node_content(path),
                ) && let Err(error) = nodes_lib.add_or_replace_node(&id, content)
                {
                    tracing::warn!("Invalid node '{}': {error}", id.name);
                }
            }
            foldwatch::Event::Removed => {
                if let Ok(id) = NodeDefinitionId::from_path(path, nodes_path) {
                    nodes_lib.remove_node(&id);
                }
            }
        }
    });
    has_changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_frontend::ui_graph::{UiGraph, UiNode, UiNodeIndex, build_data_graph};

    /// Every node we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. Compilation ends at the desc,
    /// so this needs no GPU. A shader that only breaks at instantiation is not
    /// covered - the snapshot suite is what does that.
    #[test]
    fn every_shipped_node_compiles_when_placed_alone() {
        let (nodes_lib, nodes_path) = load_nodes_library();
        let definitions: Vec<NodeDefinitionId> = nodes_lib
            .generators
            .iter()
            .chain(nodes_lib.post_process.iter())
            .flat_map(|tab| {
                tab.categories.iter().flat_map(move |category| {
                    category.nodes.iter().map(move |node| NodeDefinitionId {
                        tab: tab.name.clone(),
                        category: category.name.clone(),
                        name: node.name.clone(),
                    })
                })
            })
            .collect();
        assert!(
            !definitions.is_empty(),
            "no nodes found under {}",
            nodes_path.display()
        );

        let failures: Vec<String> = definitions
            .iter()
            .filter_map(|definition| {
                let ui_graph = UiGraph {
                    nodes: vec![UiNode {
                        definition: definition.clone(),
                        instance_label: definition.name.clone(),
                    }],
                    connections: vec![],
                    root: UiNodeIndex(0),
                };
                build_data_graph(&ui_graph, &nodes_lib, &nodes_path)
                    .and_then(|graph| compiler::compile(Box::new(graph)))
                    .err()
                    .map(|error| format!("{}: {error}", definition.name))
            })
            .collect();

        assert!(
            failures.is_empty(),
            "{} node(s) failed to compile:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

//! Loading the node definitions we ship, and keeping the library in step with
//! the files on disk.

use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary, read_node_content};
use std::path::{Path, PathBuf};
use utils::{Result, foldwatch};

/// Where the node definitions we ship live.
// TODO(Editor) Next to the sources, so only a checkout finds them: an
// installed Coollab needs them next to the executable.
pub fn shipped_nodes_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes")
}

/// The node files under `nodes_path`, and the watcher that keeps the library
/// in step with them.
pub fn load_nodes_library_watched(
    nodes_path: PathBuf,
) -> Result<(NodesLibrary, foldwatch::Watcher)> {
    let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"]).map_err(|error| {
        format!(
            "could not watch the node files in {}: {error}",
            nodes_path.display()
        )
    })?;
    watcher.poll()?;
    let mut nodes_lib = NodesLibrary::new(nodes_path);
    nodes_lib_apply_events(&mut watcher, &mut nodes_lib);
    Ok((nodes_lib, watcher))
}

#[cfg(test)]
fn load_nodes_library() -> NodesLibrary {
    load_nodes_library_watched(shipped_nodes_folder())
        .unwrap()
        .0
}

/// Drain the watcher's pending events into the library. Shared by startup and
/// the per-frame poll so the two cannot treat a file differently.
pub fn nodes_lib_apply_events(
    watcher: &mut foldwatch::Watcher,
    nodes_lib: &mut NodesLibrary,
) -> bool {
    // Copied out so the closure below can borrow the library mutably.
    let nodes_path = nodes_lib.nodes_root().to_owned();
    let nodes_path = nodes_path.as_path();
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
    use compiler_frontend::nodeslib::{NodeConfig, switcher_definition_id};
    use compiler_frontend::ui_graph::{UiGraph, UiNode, UiNodeIndex, build_data_graph};

    /// A switcher filled the way the user fills it - shipped generators as its
    /// scenes, a shipped transition to crossfade with - must compile. Placing
    /// one alone (the test below) only proves the *empty* case.
    #[test]
    fn a_switcher_of_shipped_nodes_compiles() {
        let nodes_lib = load_nodes_library();
        let scenes: Vec<NodeDefinitionId> = nodes_lib
            .definitions()
            .filter(|definition| definition.is_scene())
            .take(2)
            .map(|definition| definition.id.clone())
            .collect();
        assert_eq!(scenes.len(), 2, "we ship at least two generators");
        let transition = nodes_lib
            .definitions()
            .find(|definition| definition.is_transition())
            .map(|definition| definition.id.clone())
            .expect("we ship at least one transition");

        let ui_graph = UiGraph {
            nodes: vec![UiNode {
                definition: switcher_definition_id(),
                instance_label: "switcher".to_owned(),
                config: NodeConfig::Switcher {
                    scenes,
                    transition: Some(transition),
                },
            }],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let graph = build_data_graph(&ui_graph, &nodes_lib).unwrap();
        compiler::compile(Box::new(graph)).unwrap();
    }

    /// Every node we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. Compilation ends at the desc,
    /// so this needs no GPU. A shader that only breaks at instantiation is not
    /// covered - the snapshot suite is what does that.
    #[test]
    fn every_shipped_node_compiles_when_placed_alone() {
        let nodes_lib = load_nodes_library();
        let definitions: Vec<(NodeDefinitionId, NodeConfig)> = nodes_lib
            .definitions()
            .map(|definition| (definition.id.clone(), definition.default_config.clone()))
            .collect();
        assert!(
            !definitions.is_empty(),
            "no nodes found under {}",
            nodes_lib.nodes_root().display()
        );

        let failures: Vec<String> = definitions
            .iter()
            .filter_map(|(definition, config)| {
                let ui_graph = UiGraph {
                    nodes: vec![UiNode {
                        definition: definition.clone(),
                        instance_label: definition.name.clone(),
                        config: config.clone(),
                    }],
                    connections: vec![],
                    root: UiNodeIndex(0),
                };
                build_data_graph(&ui_graph, &nodes_lib)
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

//! Loading the node definitions we ship, and keeping the library in step with
//! the files on disk.

mod watch;

pub use watch::watch_node_files;

use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary, read_node_content};
use std::path::{Path, PathBuf};
use utils::{Result, foldwatch};

/// Where the node definitions we ship live. A debug build reads them from the
/// sources, so editing one shows up live. A release build looks where the
/// packages put them first, then in the sources, for a release build run from
/// its `target/` folder. See `201-Cross-Platform Release Builds.md`.
pub fn shipped_nodes_folder() -> Result<PathBuf> {
    let in_sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
    if cfg!(debug_assertions) {
        return Ok(in_sources);
    }
    let packaged = packaged_resources_folder()?.join("Nodes");
    if packaged.is_dir() {
        return Ok(packaged);
    }
    if in_sources.is_dir() {
        return Ok(in_sources);
    }
    // Only the packaged path: the sources one is the build machine's, meaningless to a user.
    Err(format!(
        "the node files are missing from {}. Reinstall Coollab.",
        packaged.display()
    )
    .into())
}

/// Where each package puts `res/`, relative to the executable: inside the
/// `.app` bundle on macOS, in `share/coollab` of the install prefix on Linux
/// (the Flatpak's `/app` and the tarball alike), next to it on Windows.
fn packaged_resources_folder() -> Result<PathBuf> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("could not locate the Coollab executable: {error}"))?;
    let executable_folder = executable
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", executable.display()))?;
    Ok(if cfg!(target_os = "macos") {
        executable_folder.join("../Resources/res")
    } else if cfg!(target_os = "windows") {
        executable_folder.join("res")
    } else {
        executable_folder.join("../share/coollab/res")
    })
}

/// The node files under `nodes_path`, and the watcher that keeps the library
/// in step with them.
pub fn load_nodes_library_watched(
    nodes_path: PathBuf,
) -> Result<(NodesLibrary, foldwatch::Watcher)> {
    let watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"]).map_err(|error| {
        format!(
            "could not watch the node files in {}: {error}",
            nodes_path.display()
        )
    })?;
    let mut nodes_lib = NodesLibrary::new(nodes_path);
    nodes_lib_apply_events(&watcher, &mut nodes_lib);
    Ok((nodes_lib, watcher))
}

#[cfg(test)]
fn load_nodes_library() -> NodesLibrary {
    load_nodes_library_watched(shipped_nodes_folder().unwrap())
        .unwrap()
        .0
}

/// Drain the watcher's pending events into the library. Shared by startup and
/// the reload so the two cannot treat a file differently. `true` if the
/// library changed: an event for a file whose content it already has (a
/// save that changed nothing) changes nothing.
pub fn nodes_lib_apply_events(watcher: &foldwatch::Watcher, nodes_lib: &mut NodesLibrary) -> bool {
    let revision_before = nodes_lib.revision();
    let nodes_path = nodes_lib.nodes_root().to_owned();
    for (path, event) in watcher.take_events() {
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                if let (Ok(id), Ok(content)) = (
                    NodeDefinitionId::from_path(&path, &nodes_path),
                    read_node_content(&path),
                ) && let Err(error) = nodes_lib.add_or_replace_node(&id, content)
                {
                    tracing::warn!("Invalid node '{}': {error}", id.name);
                }
            }
            foldwatch::Event::Removed => {
                if let Ok(id) = NodeDefinitionId::from_path(&path, &nodes_path) {
                    nodes_lib.remove_node(&id);
                }
            }
        }
    }
    nodes_lib.revision() != revision_before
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

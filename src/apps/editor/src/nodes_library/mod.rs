//! Loading the node definitions we ship, and keeping the library in step with
//! the files on disk.

mod watch;

pub use watch::{StartWatchingNodeFiles, watch_node_files};

use compiler_frontend::nodeslib::{
    NodeDefinition, NodeDefinitionId, NodesLibrary, read_node_content,
};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, foldwatch};
use utils::{ResultExt, user_error};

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
    Err(
        user_error!("the node files are missing from {}", packaged.display())
            .fix("reinstall Coollab"),
    )
}

/// Where each package puts `res/`, relative to the executable: inside the
/// `.app` bundle on macOS, in `share/coollab` of the install prefix on Linux
/// (the Flatpak's `/app` and the tarball alike), next to it on Windows.
fn packaged_resources_folder() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("could not locate the Coollab executable")?;
    let executable_folder = executable
        .parent()
        .with_context(|| format!("{} has no parent folder", executable.display()))?;
    Ok(if cfg!(target_os = "macos") {
        executable_folder.join("../Resources/res")
    } else if cfg!(target_os = "windows") {
        executable_folder.join("res")
    } else {
        executable_folder.join("../share/coollab/res")
    })
}

/// Watches `nodes_root` for node files. Its first batch of events is every
/// file there, so taking it loads the whole library. Walks the whole folder:
/// off the UI thread.
pub fn watch_node_folder(nodes_root: &Path) -> Result<foldwatch::Watcher> {
    foldwatch::Watcher::new([nodes_root], ["fs"])
        .with_context(|| format!("could not watch the node files in {}", nodes_root.display()))
        .fix("check the folder exists and is readable")
}

/// The shipped library, loaded at once: what the editor loads in a task.
#[cfg(test)]
fn load_nodes_library() -> NodesLibrary {
    let nodes_root = shipped_nodes_folder().unwrap();
    let watcher = watch_node_folder(&nodes_root).unwrap();
    let mut nodes_lib = NodesLibrary::new(&nodes_root);
    let (changes, watch_failure) = read_node_file_changes(&watcher, &nodes_root);
    assert!(watch_failure.is_none(), "{watch_failure:?}");
    apply_node_file_changes(&mut nodes_lib, changes);
    nodes_lib
}

/// A node file that changed on disk, read and parsed: what the library takes
/// in [`apply_node_file_changes`].
pub enum NodeFileChange {
    /// With what loaded differently from what the file asked for.
    Upsert {
        definition: NodeDefinition,
        warnings: Vec<Error>,
    },
    Remove(NodeDefinitionId),
    /// The file could not be read or parsed: the library keeps its last
    /// good version, and the editor shows the error on the node.
    Invalid {
        id: NodeDefinitionId,
        error: Error,
    },
}

/// Drains the watcher's pending events, reading and parsing each file - the
/// slow half of a reload, which needs no library and so runs off the UI
/// thread. A file that does not parse is an `Invalid` change: the library
/// keeps its last good version, and the editor reports it. Also what kept
/// the folder from being watched since the last drain, if anything did.
pub fn read_node_file_changes(
    watcher: &foldwatch::Watcher,
    nodes_root: &Path,
) -> (Vec<NodeFileChange>, Option<Error>) {
    let (events, watch_errors) = watcher.take_events();
    let watch_failure = (!watch_errors.is_empty()).then(|| {
        Error::with_children(
            format!(
                "some node files in {} could not be watched",
                nodes_root.display()
            ),
            watch_errors,
        )
        .fix("check the node folder is readable: changes to those files are not picked up")
    });
    let mut changes = Vec::new();
    for (path, event) in events {
        let Ok(id) = NodeDefinitionId::from_path(&path, nodes_root) else {
            continue;
        };
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                let parsed = read_node_content(&path)
                    .and_then(|content| NodeDefinition::parse(nodes_root, &id, &content));
                match parsed {
                    Ok((definition, warnings)) => {
                        changes.push(NodeFileChange::Upsert {
                            definition,
                            warnings,
                        });
                    }
                    Err(error) => changes.push(NodeFileChange::Invalid {
                        id: id.clone(),
                        error: error
                            .context(format!("the node file '{}' is invalid", path.display()))
                            .fix("fix the file - the node keeps its last good version until then"),
                    }),
                }
            }
            foldwatch::Event::Removed => changes.push(NodeFileChange::Remove(id)),
        }
    }
    (changes, watch_failure)
}

/// `true` if the library changed: a file whose content it already has (a
/// save that changed nothing) changes nothing.
pub fn apply_node_file_changes(nodes_lib: &mut NodesLibrary, changes: Vec<NodeFileChange>) -> bool {
    let revision_before = nodes_lib.revision();
    for change in changes {
        match change {
            NodeFileChange::Upsert { definition, .. } => {
                nodes_lib.add_or_replace_definition(definition);
            }
            NodeFileChange::Remove(id) => nodes_lib.remove_node(&id),
            NodeFileChange::Invalid { .. } => {}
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

use compiler::gpu_helpers::nodeslib::{LibraryEntryId, NodesLibrary};
use dioxus::prelude::*;
use std::path::Path;
use std::time::Duration;
use utils::foldwatch;

/// Start a coroutine that watches `res/Nodes/` for file changes and updates the nodes library signal.
pub fn use_hot_reload_nodes(mut nodes_library: Signal<NodesLibrary>) {
    use_coroutine(move |_: UnboundedReceiver<()>| async move {
        let nodes_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
        // TODO(HotReload) proper path in release:
        //             let nodes_path = if cfg!(debug_assertions) {
        //     Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("res/Nodes")
        // } else {
        //     app.path().resolve("res/Nodes", BaseDirectory::Resource)?
        // }; // TODO(HotReload) retry if we fail to start watching

        let mut watcher = match foldwatch::Watcher::new([nodes_path.clone()], ["fs"]) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::error!("Failed to start node watcher: {error}");
                return;
            }
        }; // TODO(HotReload) retry if we fail to start watching
        // TODO(HotReload) should also watch for the .vs files, but not add them to list of nodes since they always already accompany a .fs
        // TODO(HotReload) recompile when the image used by an ISF import changes
        // TODO(HotReload) in release no need to constantly watch the nodes in Resource folder as it won't change, just watch the one in user data

        loop {
            if let Err(error) = watcher.poll() {
                tracing::error!("Node watcher poll failed: {error}");
            }
            {
                let mut library = nodes_library.write();
                let mut has_changed = false;
                watcher.for_each_event(|path: &Path, event: foldwatch::Event| {
                    has_changed = true;
                    match event {
                        foldwatch::Event::Added | foldwatch::Event::Changed => {
                            if let (Ok(id), Ok(content)) = (
                                get_node_definition_id(path, &nodes_path),
                                get_node_content(path),
                            ) && let Err(error) = library.add_or_replace_node(&id, content)
                            {
                                tracing::warn!("Invalid node '{}': {error}", id.name);
                            }
                        }
                        foldwatch::Event::Removed => {
                            if let Ok(id) = get_node_definition_id(path, &nodes_path) {
                                library.remove_node(&id);
                            }
                        }
                    }
                });
                if !has_changed {
                    drop(library); // Release the write lock before sleeping
                }
                // If has_changed, the signal write is dropped here, triggering UI re-render
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
}

fn get_node_content(path: &Path) -> utils::Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

fn get_node_definition_id(path: &Path, nodes_root_path: &Path) -> utils::Result<LibraryEntryId> {
    // Get relative path
    let relative = path
        .strip_prefix(nodes_root_path)
        .expect("target is not inside base");

    // Split into components
    let components: Vec<&str> = relative
        .components()
        .map(|c| c.as_os_str().to_str().unwrap())
        .collect();

    if components.len() != 3 {
        return Err("Wrong nb folders".into()); // TODO(Error) nicer error
    }

    Ok(LibraryEntryId {
        tab: components[0].into(),
        category: components[1].into(),
        name: components[2].into(), // TODO(HotReload) do we need to remove the extension?
    })
}

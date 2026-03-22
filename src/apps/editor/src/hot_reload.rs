use compiler::nodeslib::{NodePath, NodesLibrary};
use dioxus_native::prelude::*;
use runtime::Runtime;
use std::path::Path;
use std::time::Duration;
use utils::foldwatch;
use variables::prelude::*;

/// Start a coroutine that watches `res/Nodes/` for file changes and updates the nodes library signal.
pub fn use_hot_reload_nodes(mut nodes_library: Signal<NodesLibrary>) {
    use_coroutine(move |_: UnboundedReceiver<()>| async move {
        let nodes_path =
            Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("res/Nodes");
        // TODO: proper path in release:
        //             let nodes_path = if cfg!(debug_assertions) {
        //     Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("res/Nodes")
        // } else {
        //     app.path().resolve("res/Nodes", BaseDirectory::Resource)?
        // }; // TODO retry if we fail to start watching

        let mut watcher = match foldwatch::Watcher::new([nodes_path.clone()], ["fs"]) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::error!("Failed to start node watcher: {error}");
                return;
            }
        }; // TODO retry if we fail to start watching
        // TODO should also watch for the .vs files, but not add them to list of nodes since they always already accompany a .fs
        // TODO recompile when the image used by an ISF import changes
        // TODO in release no need to constantly watch the nodes in Resource folder as it won't change, just watch the one in user data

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
                            if let (Ok(node_path), Ok(content)) =
                                (get_node_path(path, &nodes_path), get_node_content(path))
                            {
                                library.add_or_replace_node(&node_path, content);
                            }
                        }
                        foldwatch::Event::Removed => {
                            if let Ok(node_path) = get_node_path(path, &nodes_path) {
                                library.remove_node(&node_path);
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

/// Initialize the global Coollab variables (/Coollab/time, /Coollab/time_is_paused, /Coollab/date).
pub fn create_global_coollab_variables(runtime: &mut Runtime) {
    // TODO time var should be of type Time
    runtime.blackboard_mut().set(
        "/Coollab/time".to_owned(),
        Variable {
            name: "Time".to_owned(),
            content: Box::new(Float {
                data: FloatData(0.0),
                metadata: FloatMetadata {
                    default: 0.0,
                    identity: None,
                    min: None,
                    max: None,
                    steps: None,
                },
            }),
            version: 0, // TODO shouldn't need to specify it manually
        },
    );

    runtime.blackboard_mut().set(
        "/Coollab/time_is_paused".to_owned(),
        Variable {
            name: "Time is Paused".to_owned(),
            content: Box::new(Bool {
                data: BoolData(0),
                metadata: BoolMetadata {
                    default: false,
                    identity: None,
                },
            }),
            version: 0,
        },
    );

    runtime.blackboard_mut().set(
        "/Coollab/date".to_owned(),
        Variable {
            name: "Date".to_owned(),
            content: Box::new(Vec4 {
                data: Vec4Data::new(0.0, 0.0, 0.0, 0.0),
                metadata: Vec4Metadata::default(),
            }),
            version: 0,
        },
    );
}

fn get_node_content(path: &Path) -> utils::Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

fn get_node_path(path: &Path, nodes_root_path: &Path) -> utils::Result<NodePath> {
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
        return Err("Wrong nb folders".into()); // TODO nicer error
    }

    Ok(NodePath {
        tab: components[0].into(),
        category: components[1].into(),
        node: components[2].into(), // TODO do we need to remove the extension?
    })
}

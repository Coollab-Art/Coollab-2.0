//! Loading the node definitions we ship, and keeping the library in step with
//! the files on disk.

mod watch;

pub use watch::{StartWatchingNodeFiles, watch_node_files};

use coollab_scenes::{Library, SceneInLibrary, SceneInLibraryId, SceneLibrary};
use runtime::operations::image_file_extensions;
use isf::IsfSource;
use scene_format::{FileOnDisk, SceneFormat};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, foldwatch};
use utils::{ResultExt, user_error};

/// Where the library we ship lives (`214-Scene Formats.md`: a folder of scenes
/// of every format, organised by topic). A debug build reads them from the
/// sources, so editing one shows up live. A release build looks where the
/// packages put them first, then in the sources, for a release build run from
/// its `target/` folder. See `201-Cross-Platform Release Builds.md`.
pub fn shipped_library_folder() -> Result<PathBuf> {
    let in_sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Library");
    if cfg!(debug_assertions) {
        return Ok(in_sources);
    }
    let packaged = packaged_resources_folder()?.join("Library");
    if packaged.is_dir() {
        return Ok(packaged);
    }
    if in_sources.is_dir() {
        return Ok(in_sources);
    }
    // Only the packaged path: the sources one is the build machine's, meaningless to a user.
    Err(
        user_error!("the library files are missing from {}", packaged.display())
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

/// Watches the libraries' folders for their files, making a missing folder
/// first: the user's is created empty, so they can find where to put theirs.
/// Its first batch of events is every file there, so taking it loads the
/// whole library. Walks every folder: off the UI thread.
pub fn watch_node_folders(roots: &BTreeMap<Library, PathBuf>) -> Result<foldwatch::Watcher> {
    for root in roots.values() {
        std::fs::create_dir_all(root)
            .with_context(|| format!("could not create the library folder {}", root.display()))
            .fix("check where it goes is writable")?;
    }
    let mut extensions = vec!["fs", "vs"];
    // What an ISF IMPORTs.
    extensions.extend(image_file_extensions());
    foldwatch::Watcher::new(roots.values().map(PathBuf::as_path), extensions)
        .context("could not watch the library files")
        .fix("check the library folders exist and are readable")
}

/// The shipped library, loaded at once: what the editor loads in a task.
#[cfg(test)]
fn load_scene_library() -> SceneLibrary {
    let nodes_root = shipped_library_folder().unwrap();
    let roots = BTreeMap::from([(Library::Shipped, nodes_root.clone())]);
    let watcher = watch_node_folders(&roots).unwrap();
    let mut scene_library = SceneLibrary::new(&nodes_root);
    let (changes, watch_failure) = read_node_file_changes(&watcher, &roots);
    assert!(watch_failure.is_none(), "{watch_failure:?}");
    apply_node_file_changes(&mut scene_library, changes);
    scene_library
}

/// A library file that changed on disk, read and parsed: what the library takes
/// in [`apply_node_file_changes`].
pub enum NodeFileChange {
    /// With what loaded differently from what the file asked for.
    Upsert {
        entry: SceneInLibrary,
        warnings: Vec<Error>,
    },
    Remove(SceneInLibraryId),
    /// The file could not be read or parsed: the library keeps its last
    /// good version, and the editor shows the error on the node.
    Invalid {
        id: SceneInLibraryId,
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
    roots: &BTreeMap<Library, PathBuf>,
) -> (Vec<NodeFileChange>, Option<Error>) {
    let (events, watch_errors) = watcher.take_events();
    let watch_failure =
        Error::merged("some library files could not be watched", watch_errors).map(|error| {
            error.fix("check the node folder is readable: changes to those files are not picked up")
        });
    let mut changes = Vec::new();
    for (path, event) in node_file_events(events, roots) {
        // In whichever folder holds it: the user's may sit inside ours.
        let Some((id, root)) = roots
            .iter()
            .filter(|(_, root)| path.starts_with(root))
            .max_by_key(|(_, root)| root.components().count())
            .and_then(|(library, root)| {
                Some((SceneInLibraryId::from_path(&path, *library, root).ok()?, root))
            })
        else {
            continue;
        };
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                match SceneInLibrary::read(root, &id) {
                    Ok((entry, warnings)) => {
                        changes.push(NodeFileChange::Upsert { entry, warnings });
                    }
                    Err(error) => changes.push(NodeFileChange::Invalid {
                        id: id.clone(),
                        error: error
                            .context(format!("the library file '{}' is invalid", path.display()))
                            .fix("fix the file - the node keeps its last good version until then"),
                    }),
                }
            }
            foldwatch::Event::Removed => changes.push(NodeFileChange::Remove(id)),
        }
    }
    (changes, watch_failure)
}

/// The entries `events` change: a scene file or an image - itself an entry -
/// and the scene files reading a file that changed: the `.fs` beside a `.vs`,
/// and for an image every scene file of its library, since an IMPORTED path
/// may climb out of the node's folder.
fn node_file_events(
    events: Vec<(PathBuf, foldwatch::Event)>,
    roots: &BTreeMap<Library, PathBuf>,
) -> BTreeMap<PathBuf, foldwatch::Event> {
    let mut node_events = BTreeMap::new();
    // The libraries an image changed in: each walked once, however many of
    // its images changed.
    let mut images_changed_in = BTreeSet::new();
    for (path, event) in events {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("fs") => {
                node_events.insert(path, event);
            }
            Some("vs") => {
                let node_file = path.with_extension("fs");
                if node_file.is_file() {
                    node_events
                        .entry(node_file)
                        .or_insert(foldwatch::Event::Changed);
                }
            }
            _ => {
                images_changed_in.extend(roots.values().filter(|root| path.starts_with(root)));
                node_events.insert(path, event);
            }
        }
    }
    for root in images_changed_in {
        for node_file in node_files_in(root) {
            node_events
                .entry(node_file)
                .or_insert(foldwatch::Event::Changed);
        }
    }
    node_events
}

/// The `<tab>/<category>/<name>.fs` files of the library at `root`: the
/// scenes that may read an image. A folder that can't be read holds none:
/// the watcher reports what kept it from being watched.
// TODO(Scene) the formats should say which files they read and watch, so
// this stops knowing that ISFs IMPORT images and nothing else does.
fn node_files_in(root: &Path) -> Vec<PathBuf> {
    let children = |folder: &Path| utils::dir_entries(folder).unwrap_or_default();
    children(root)
        .iter()
        .filter(|tab| tab.is_dir())
        .flat_map(|tab| children(tab))
        .filter(|category| category.is_dir())
        .flat_map(|category| children(&category))
        .filter(|file| IsfSource::<FileOnDisk>::recognizes(file))
        .collect()
}

/// `true` if the library changed: a file whose content it already has (a
/// save that changed nothing) changes nothing.
pub fn apply_node_file_changes(
    scene_library: &mut SceneLibrary,
    changes: Vec<NodeFileChange>,
) -> bool {
    let revision_before = scene_library.revision();
    for change in changes {
        match change {
            NodeFileChange::Upsert { entry, .. } => {
                scene_library.add_or_replace_entry(entry);
            }
            NodeFileChange::Remove(id) => scene_library.remove_entry(&id),
            NodeFileChange::Invalid { .. } => {}
        }
    }
    scene_library.revision() != revision_before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Edit, NewVersion, SceneId, new_scene_id};
    use coollab_formats::NodeConfig;
    use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex, build_data_graph};

    const GENERATOR: &str = r#"/*
{ "DESCRIPTION": "generator", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// The user's library is read next to ours: its own nodes are listed, and
    /// one at the place of a shipped one replaces it in the menus.
    #[test]
    fn the_users_library_is_read_next_to_the_shipped_one() {
        let shipped = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let user_root = user.path().join("Library"); // Made by the watching.
        for (root, name) in [
            (shipped.path(), "shared.fs"),
            (shipped.path(), "shipped.fs"),
            (user_root.as_path(), "shared.fs"),
            (user_root.as_path(), "mine.fs"),
        ] {
            let folder = root.join("2D").join("Test");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), GENERATOR).unwrap();
        }
        let roots = BTreeMap::from([
            (Library::Shipped, shipped.path().to_owned()),
            (Library::User, user_root.clone()),
        ]);
        let watcher = watch_node_folders(&roots).unwrap();
        let mut scene_library = SceneLibrary::new(shipped.path()).with_user_root(&user_root);
        let (changes, failure) = read_node_file_changes(&watcher, &roots);
        assert!(failure.is_none(), "{failure:?}");
        apply_node_file_changes(&mut scene_library, changes);

        let listed: Vec<(Library, String)> = scene_library
            .entries()
            .filter(|entry| entry.id.category == "Test")
            .map(|entry| (entry.id.library, entry.id.name.clone()))
            .collect();
        assert_eq!(
            listed,
            [
                (Library::User, "mine.fs".to_owned()),
                (Library::User, "shared.fs".to_owned()),
                (Library::Shipped, "shipped.fs".to_owned()),
            ]
        );
    }

    /// Every entry of `library` placed in a fresh project, the way a command
    /// places it: a project runs its own copies, never the library's files
    /// (`211-Scenes and Library Copies.md`). Each entry's config, naming the
    /// project's scenes, with the project to compile against.
    fn placed_in_a_project(
        library: &SceneLibrary,
    ) -> (Document, Vec<(SceneInLibraryId, NodeConfig<SceneId>)>) {
        let mut document = Document::new();
        let mut placed = Vec::new();
        for entry in library.entries() {
            // A builtin has nothing to copy; its config names no scene.
            let scene = match NewVersion::of_entry(entry) {
                Some(version) => {
                    let (scene, edits) =
                        document.scene_from(&entry.id.name, version, None).unwrap();
                    for edit in edits {
                        edit.apply(&mut document).unwrap();
                    }
                    let id = new_scene_id().unwrap();
                    Edit::AddFileScene { id, scene }
                        .apply(&mut document)
                        .unwrap();
                    Some(id)
                }
                None => None,
            };
            let config = entry
                .default_config
                .map_keys(|()| scene.expect("an entry placed as a scene has one to copy"));
            placed.push((entry.id.clone(), config));
        }
        (document, placed)
    }

    /// A switcher filled the way the user fills it - shipped generators as its
    /// scenes, a shipped transition to crossfade with - must compile. Placing
    /// one alone (the test below) only proves the *empty* case.
    #[test]
    fn a_switcher_of_shipped_nodes_compiles() {
        let scene_library = load_scene_library();
        let (document, placed) = placed_in_a_project(&scene_library);
        let scene_of = |id: &SceneInLibraryId| match placed.iter().find(|(entry, _)| entry == id) {
            Some((_, NodeConfig::Plain(scene))) => *scene,
            _ => panic!("{} was not placed as a scene", id.name),
        };
        let scenes: Vec<SceneId> = scene_library
            .entries()
            .filter(|entry| entry.definition.is_generator())
            .take(2)
            .map(|entry| scene_of(&entry.id))
            .collect();
        assert_eq!(scenes.len(), 2, "we ship at least two generators");
        let transition = scene_library
            .entries()
            .find(|entry| entry.definition.is_transition())
            .map(|entry| scene_of(&entry.id))
            .expect("we ship at least one transition");

        let ui_graph = UiGraph {
            nodes: vec![UiNode {
                instance_label: "switcher".to_owned(),
                config: NodeConfig::Switcher {
                    scenes,
                    transition: Some(transition),
                },
            }],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let graph = build_data_graph(&ui_graph, document.resolved_scenes()).unwrap();
        compiler::compile(Box::new(graph)).unwrap();
    }

    /// Every node we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. Compilation ends at the desc,
    /// so this needs no GPU. A shader that only breaks at instantiation is not
    /// covered - the snapshot suite is what does that.
    #[test]
    fn every_shipped_node_compiles_when_placed_alone() {
        let scene_library = load_scene_library();
        let (document, placed) = placed_in_a_project(&scene_library);
        assert!(
            !placed.is_empty(),
            "no nodes found under {}",
            scene_library.root(Library::Shipped).unwrap().display()
        );

        let failures: Vec<String> = placed
            .iter()
            .filter_map(|(entry, config)| {
                let ui_graph = UiGraph {
                    nodes: vec![UiNode {
                        instance_label: entry.name.clone(),
                        config: config.clone(),
                    }],
                    connections: vec![],
                    root: UiNodeIndex(0),
                };
                build_data_graph(&ui_graph, document.resolved_scenes())
                    .and_then(|graph| compiler::compile(Box::new(graph)))
                    .err()
                    .map(|error| format!("{}: {error}", entry.name))
            })
            .collect();

        assert!(
            failures.is_empty(),
            "{} node(s) failed to compile:
{}",
            failures.len(),
            failures.join(
                "
"
            )
        );
    }

    /// A changed vertex shader reloads the node beside it; a changed image
    /// reloads itself and every node of its library, any of which may import
    /// it.
    #[test]
    fn a_changed_sibling_file_reloads_the_nodes_reading_it() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("2D").join("Test");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a.fs", "a.vs", "b.fs"] {
            std::fs::write(folder.join(name), GENERATOR).unwrap();
        }
        let roots = BTreeMap::from([(Library::Shipped, root.path().to_owned())]);
        let reloaded = |changed: &str| -> Vec<PathBuf> {
            let events = vec![(folder.join(changed), foldwatch::Event::Changed)];
            node_file_events(events, &roots).into_keys().collect()
        };
        assert_eq!(reloaded("a.vs"), [folder.join("a.fs")]);
        assert_eq!(
            reloaded("noise.png"),
            [
                folder.join("a.fs"),
                folder.join("b.fs"),
                folder.join("noise.png")
            ]
        );
    }
}

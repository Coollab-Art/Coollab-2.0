//! Loading the scenes we ship, and keeping the library in step with
//! the files on disk.

mod watch;

pub use watch::{StartWatchingLibraryFiles, keep_watching_library_files};

use compiler::{ModulePath, SharedModuleResolver};
use coollab_scenes::{CopySource, Format, LibraryModules, MODULES_FOLDER, USER_PACKAGE};
use coollab_scenes::{Library, LibraryChange, LibraryEntry, LibraryEntryId, SceneLibrary};
use scene_format::{
    EntryMetadata, FileFormat, FileOnDisk, ReadBy, SIDECAR_EXTENSION, entry_of_sidecar,
    read_sidecar_of,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, foldwatch};
use utils::{ResultExt, internal_error};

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
        internal_error!("the library files are missing from {}", packaged.display())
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

/// Watches the libraries' folders for their files, and the sidecars beside
/// them. Creates the user's folder, with its package of modules, `Modules/user/`, when they are
/// missing, so they can find where to put theirs; never the shipped one, which we never write to.
/// Its first batch of events is every file there, so taking it loads the
/// whole library. Walks every folder: off the UI thread.
pub fn watch_library_folders(roots: &BTreeMap<Library, PathBuf>) -> Result<foldwatch::Watcher> {
    if let Some(root) = roots.get(&Library::User) {
        utils::create_folder(&root.join(MODULES_FOLDER).join(USER_PACKAGE))
            .context("could not create the library folder")
            .fix("check where it goes is writable")?;
    }
    let mut extensions = CopySource::<FileOnDisk>::extensions();
    extensions.extend(
        CopySource::<FileOnDisk>::reads()
            .into_iter()
            .map(|(extension, _)| extension),
    );
    extensions.push(SIDECAR_EXTENSION);
    extensions.sort_unstable();
    extensions.dedup();
    foldwatch::Watcher::new(roots.values().map(PathBuf::as_path), extensions)
        .context("could not watch the library files")
        .fix("check the library folders exist and are readable")
}

/// The shipped library, loaded at once: what the editor loads in a task.
#[cfg(test)]
fn load_scene_library() -> SceneLibrary {
    let library_root = shipped_library_folder().unwrap();
    let roots = BTreeMap::from([(Library::Shipped, library_root.clone())]);
    let watcher = watch_library_folders(&roots).unwrap();
    let mut scene_library = SceneLibrary::new(&library_root).unwrap();
    let (changes, watch_failure) =
        read_library_file_changes(&watcher, &roots, scene_library.modules());
    assert!(watch_failure.is_none(), "{watch_failure:?}");
    apply_library_file_changes(&mut scene_library, changes);
    scene_library
}

/// A library file that changed on disk, read and parsed: what the library takes
/// in [`apply_library_file_changes`].
pub enum LibraryFileChange {
    /// With what loaded differently from what the file asked for.
    Upsert {
        entry: Box<LibraryEntry>,
        warnings: Vec<Error>,
    },
    Remove(LibraryEntryId),
    /// The file could not be read or parsed: the library keeps its last
    /// good version, and the editor shows the error on the UiNode. With the
    /// modules its code imports, `None` when it failed before they were known
    /// (`LibraryChange::Invalid`).
    Invalid {
        id: LibraryEntryId,
        error: Error,
        imports: Option<Vec<ModulePath>>,
    },
    /// The sidecar beside the entry's file, read again whenever it or the
    /// entry changes: `None` once removed. The entry is not read again. A
    /// sidecar that does not parse leaves the entry its last good metadata,
    /// with a status of its own.
    Sidecar {
        id: LibraryEntryId,
        sidecar: Result<Option<EntryMetadata>>,
    },
}

/// Drains the watcher's pending events, reading and parsing each file - the
/// slow half of a reload, which needs only `modules`, the library's
/// ([`SceneLibrary::modules`]), and so runs off the UI thread. Also what kept
/// the folder from being watched since the last drain, if anything did.
pub fn read_library_file_changes(
    watcher: &foldwatch::Watcher,
    roots: &BTreeMap<Library, PathBuf>,
    modules: &LibraryModules,
) -> (Vec<LibraryFileChange>, Option<Error>) {
    let (events, watch_errors) = watcher.take_events();
    let watch_failure =
        Error::merged("some library files could not be watched", watch_errors).map(|error| {
            error.fix(
                "check the library folder is readable: changes to those files are not picked up",
            )
        });
    (changes_of_events(events, roots, modules), watch_failure)
}

/// The changes `events` make to the library, each file read and parsed. The
/// modules changed are read first: the other entries' imports resolve through
/// them. The entries importing one of them are read again with them, directly
/// or through other modules ([`LibraryModules::importers_of`]), and only those:
/// a Brick whose module changed, or one invalid until now for lacking it. A
/// file that does not parse is an `Invalid` change: the library keeps its last
/// good version, and the editor reports it.
fn changes_of_events(
    events: Vec<(PathBuf, foldwatch::Event)>,
    roots: &BTreeMap<Library, PathBuf>,
    modules: &LibraryModules,
) -> Vec<LibraryFileChange> {
    let mut changes = Vec::new();
    // The entries whose sidecar changed, apart from the other events.
    let mut sidecars_of = Vec::new();
    let events: Vec<_> = (events.into_iter())
        .filter(|(path, _)| match entry_of_sidecar(path) {
            Some(entry) => {
                sidecars_of.push(entry);
                false
            }
            None => true,
        })
        .collect();
    let mut library_events = events_with_readers(events, roots);
    // Read again the entries importing a changed module: their imports resolve through it.
    add_importers_of_changed_modules(&mut library_events, roots, modules);
    // The entries whose sidecar to read again, by their file.
    let mut with_sidecar_to_read: BTreeMap<PathBuf, LibraryEntryId> = BTreeMap::new();
    // The modules first, which the others import: a module imports nothing to be read.
    let (module_events, other_events): (Vec<_>, Vec<_>) = library_events
        .into_iter()
        .partition(|(path, _)| Format::Module.recognizes(path));
    let mut modules = modules.clone();
    for (path, event) in module_events {
        let Some((id, root)) = entry_id_of(&path, roots) else {
            continue;
        };
        if event != foldwatch::Event::Removed {
            with_sidecar_to_read.insert(path.clone(), id.clone());
        }
        let change = read_change(&path, event, id, root, &SharedModuleResolver::none());
        match &change {
            LibraryFileChange::Upsert { entry, .. } => modules.insert(entry),
            LibraryFileChange::Remove(id) => {
                if let (Some(library), Ok(module)) = (id.library(), id.module_path()) {
                    modules.remove(library, &module);
                }
            }
            LibraryFileChange::Invalid { .. } | LibraryFileChange::Sidecar { .. } => {}
        }
        changes.push(change);
    }
    let modules = SharedModuleResolver::new(modules);
    for (path, event) in other_events {
        let Some((id, root)) = entry_id_of(&path, roots) else {
            continue;
        };
        if event != foldwatch::Event::Removed {
            with_sidecar_to_read.insert(path.clone(), id.clone());
        }
        changes.push(read_change(&path, event, id, root, &modules));
    }
    for entry in sidecars_of {
        if CopySource::<FileOnDisk>::format_of(&entry).is_some()
            && let Some((id, _)) = entry_id_of(&entry, roots)
        {
            with_sidecar_to_read.insert(entry, id);
        }
    }
    // After the entries, which keep the sidecar the library gave them.
    for (entry, id) in with_sidecar_to_read {
        let sidecar = read_sidecar_of(&entry).map_err(|error| {
            error.fix("fix the file - the node keeps its last good metadata until then")
        });
        changes.push(LibraryFileChange::Sidecar { id, sidecar });
    }
    changes
}

/// Adds to `library_events` a change of every entry whose imports reach a module they change,
/// directly or through other modules. Found in `modules`, those from before the batch: a Brick
/// whose new text imports a module changed in the same batch is read anyway, as its own event.
fn add_importers_of_changed_modules(
    library_events: &mut BTreeMap<PathBuf, foldwatch::Event>,
    roots: &BTreeMap<Library, PathBuf>,
    modules: &LibraryModules,
) {
    let changed_modules: Vec<ModulePath> = (library_events.keys())
        .filter(|path| Format::Module.recognizes(path))
        .filter_map(|path| entry_id_of(path, roots)?.0.module_path().ok())
        .collect();
    for importer in modules.importers_of(&changed_modules) {
        if let Some(root) = importer.library().and_then(|library| roots.get(&library))
            && let Ok(path) = importer.path_in(root)
            // A module is read without the modules it imports.
            && !Format::Module.recognizes(&path)
            && path.is_file()
        {
            (library_events.entry(path)).or_insert(foldwatch::Event::Changed);
        }
    }
}

/// The change `event` makes to the entry `id` of the library at `root`, its file at `path` read
/// again unless it is removed, its imports resolved through `modules`.
fn read_change(
    path: &Path,
    event: foldwatch::Event,
    id: LibraryEntryId,
    root: &Path,
    modules: &SharedModuleResolver,
) -> LibraryFileChange {
    match event {
        foldwatch::Event::Added | foldwatch::Event::Changed => {
            match LibraryEntry::read(root, &id, modules) {
                Ok((entry, warnings)) => LibraryFileChange::Upsert {
                    entry: Box::new(entry),
                    warnings,
                },
                Err(invalid) => LibraryFileChange::Invalid {
                    id,
                    error: (invalid.error)
                        .context(format!("the library file '{}' is invalid", path.display()))
                        .fix("fix the file - the node keeps its last good version until then"),
                    imports: invalid.imports,
                },
            }
        }
        foldwatch::Event::Removed => LibraryFileChange::Remove(id),
    }
}

/// The id of the library file at `path`, and its library's folder: in
/// whichever folder holds it, as the user's may sit inside ours.
fn entry_id_of<'a>(
    path: &Path,
    roots: &'a BTreeMap<Library, PathBuf>,
) -> Option<(LibraryEntryId, &'a PathBuf)> {
    roots
        .iter()
        .filter(|(_, root)| path.starts_with(root))
        .max_by_key(|(_, root)| root.components().count())
        .and_then(|(library, root)| {
            Some((LibraryEntryId::from_path(path, *library, root).ok()?, root))
        })
}

/// The entries `events` change: a file of a format - itself an entry - and
/// the files of a format reading a file that changed (`FileFormat::reads`):
/// the `.fs` beside a `.vs`, and for an image every `.fs` of its library,
/// since an IMPORTED path may climb out of the scene's folder.
fn events_with_readers(
    events: Vec<(PathBuf, foldwatch::Event)>,
    roots: &BTreeMap<Library, PathBuf>,
) -> BTreeMap<PathBuf, foldwatch::Event> {
    let mut library_events = BTreeMap::new();
    // The libraries a file read by any file of a format changed in, with
    // that format: each walked once, however many such files changed.
    let mut read_in = BTreeSet::new();
    // What each format's files read, by the extension of the file read.
    let reads: Vec<(Format, &str, ReadBy)> = Format::iter()
        .flat_map(|format| (format.reads().into_iter()).map(move |(read, by)| (format, read, by)))
        .collect();
    for (path, event) in events {
        if CopySource::<FileOnDisk>::format_of(&path).is_some() {
            library_events.insert(path.clone(), event);
        }
        let Some(extension) = utils::extension_lowercase(&path) else {
            continue;
        };
        for &(format, _, read_by) in reads.iter().filter(|(_, read, _)| *read == extension) {
            match read_by {
                ReadBy::TheFileBeside => {
                    for reader in format.extensions() {
                        let reader = path.with_extension(reader);
                        if reader.is_file() {
                            library_events
                                .entry(reader)
                                .or_insert(foldwatch::Event::Changed);
                        }
                    }
                }
                ReadBy::AnyFileOfItsLibrary => read_in.extend(
                    roots
                        .values()
                        .filter(|root| path.starts_with(root))
                        .map(|root| (root, format)),
                ),
            }
        }
    }
    for (root, format) in read_in {
        for library_file in library_files_in(root, format) {
            library_events
                .entry(library_file)
                .or_insert(foldwatch::Event::Changed);
        }
    }
    library_events
}

/// The files of `format` in the library at `root`, at any depth. A folder
/// that can't be read holds none: the watcher reports what kept it from
/// being watched.
fn library_files_in(root: &Path, format: Format) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file() && format.recognizes(entry.path()))
        .map(|entry| entry.into_path())
        .collect()
}

/// `true` if the library changed: a file whose content it already has (a
/// save that changed nothing) changes nothing.
pub fn apply_library_file_changes(
    scene_library: &mut SceneLibrary,
    changes: Vec<LibraryFileChange>,
) -> bool {
    let revision_before = scene_library.revision();
    // One batch: the versions are worked out once, not once per file.
    scene_library.apply(changes.into_iter().filter_map(|change| match change {
        LibraryFileChange::Upsert { entry, .. } => Some(LibraryChange::Upsert(entry)),
        LibraryFileChange::Remove(id) => Some(LibraryChange::Remove(id)),
        // One that does not parse is reported by the caller.
        LibraryFileChange::Sidecar { id, sidecar } => {
            let sidecar = sidecar.ok()?;
            Some(LibraryChange::Sidecar { id, sidecar })
        }
        // Read again once a module it imports changes.
        LibraryFileChange::Invalid { id, imports, .. } => {
            Some(LibraryChange::Invalid { id, imports })
        }
    }));
    scene_library.revision() != revision_before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, NewVersion, SceneId};
    use compiler::hir_graph::HirGraph;
    use compiler::image::flat_color_image;
    use compiler::ir::{HirConstantDyn, HirEmbeddedFile, HirParseCsv, UpdateRate};
    use compiler::particles::ParticleShape;
    use compiler::particles::{
        AttributeKey, Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation,
        ParticleRuleInstance, ParticleSources, Population, ReflectedRule, RuleInputKind,
        RuleInstance, StageKind, SystemSource, plan_particle_system,
    };
    use compiler::pin::IntoOutputPin;
    use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex, build_preview_graph};
    use coollab_formats::{Audience, PlacedScene, UiNodeKind};
    use coollab_scenes::{CopySource, SceneCopySource};
    use runtime::{NodeId, UiNodePath};
    use slots::prelude::ColorValue;
    use slots::{ElementRole, Member, SlotId, SlotType, Table, ValueType};
    use std::collections::HashSet;
    use std::sync::Arc;

    const GENERATOR: &str = r#"/*
{ "DESCRIPTION": "generator", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// A file nested in folders of the user's own is an entry, and the
    /// sidecar beside it, watched like it, gives it metadata.
    #[test]
    fn a_nested_file_and_its_sidecar_are_loaded() {
        let shipped = tempfile::tempdir().unwrap();
        let folder = shipped.path().join("Mine").join("Soft ones");
        utils::create_folder(&folder).unwrap();
        std::fs::write(folder.join("soft.fs"), GENERATOR).unwrap();
        std::fs::write(folder.join("soft.fs.clbmeta"), "{ keywords: ['smooth'] }").unwrap();
        let roots = BTreeMap::from([(Library::Shipped, shipped.path().to_owned())]);
        let watcher = watch_library_folders(&roots).unwrap();
        let mut scene_library = SceneLibrary::new(shipped.path()).unwrap();
        let (changes, failure) =
            read_library_file_changes(&watcher, &roots, scene_library.modules());
        assert!(failure.is_none(), "{failure:?}");
        assert!((changes.iter()).any(|change| matches!(change, LibraryFileChange::Sidecar { .. })));
        apply_library_file_changes(&mut scene_library, changes);
        let id = LibraryEntryId::File {
            library: Library::Shipped,
            path: "Mine/Soft ones/soft.fs".to_owned(),
        };
        assert!(
            scene_library
                .find(&id)
                .unwrap()
                .metadata()
                .keywords
                .iter()
                .eq(["smooth"])
        );
    }

    #[test]
    fn watching_makes_the_users_library_folder_but_never_the_shipped_one() {
        let parent = tempfile::tempdir().unwrap();
        let shipped = parent.path().join("shipped");
        let user = parent.path().join("user");
        let roots = BTreeMap::from([
            (Library::Shipped, shipped.clone()),
            (Library::User, user.clone()),
        ]);
        // Fails to watch the missing shipped folder: only what it made matters.
        let _ = watch_library_folders(&roots);
        assert!(user.join("Modules").join("user").is_dir());
        assert!(!shipped.exists());
    }

    /// The user's library is read next to ours: its own scenes are listed, and
    /// one at the place of a shipped one beside it - nothing shadows anything.
    #[test]
    fn the_users_library_is_read_next_to_the_shipped_one() {
        let shipped = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let user_root = user.path().join("Library");
        for (root, name) in [
            (shipped.path(), "shared.fs"),
            (shipped.path(), "shipped.fs"),
            (user_root.as_path(), "shared.fs"),
            (user_root.as_path(), "mine.fs"),
        ] {
            utils::create_folder(root).unwrap();
            std::fs::write(root.join(name), GENERATOR).unwrap();
        }
        let roots = BTreeMap::from([
            (Library::Shipped, shipped.path().to_owned()),
            (Library::User, user_root.clone()),
        ]);
        let watcher = watch_library_folders(&roots).unwrap();
        let mut scene_library = SceneLibrary::new(shipped.path())
            .unwrap()
            .with_user_root(&user_root);
        let (changes, failure) =
            read_library_file_changes(&watcher, &roots, scene_library.modules());
        assert!(failure.is_none(), "{failure:?}");
        apply_library_file_changes(&mut scene_library, changes);

        let listed: Vec<(Library, String)> = (scene_library.entries().iter())
            .filter_map(|entry| match &entry.id {
                LibraryEntryId::File { library, path } => Some((*library, path.clone())),
                LibraryEntryId::BuiltIn { .. } => None,
            })
            .collect();
        assert_eq!(
            listed,
            [
                (Library::User, "mine.fs".to_owned()),
                (Library::Shipped, "shared.fs".to_owned()),
                (Library::User, "shared.fs".to_owned()),
                (Library::Shipped, "shipped.fs".to_owned()),
            ]
        );
    }

    /// Every entry of `library` placed in a fresh project, the way a command
    /// places it: a project runs its own copies, never the library's files
    /// (`211-Scenes and Library Copies.md`), with the default functions their
    /// unwired inputs place. Each entry's copy in the project, with the
    /// project to compile against.
    fn placed_in_a_project(library: &SceneLibrary) -> (Document, Vec<(LibraryEntryId, SceneId)>) {
        let mut document = Document::new();
        let mut placed = Vec::new();
        // A module is imported, never placed.
        for entry in
            (library.entries().iter()).filter(|entry| entry.source().entry_kind().is_some())
        {
            let version = NewVersion::of_entry(entry);
            let (id, edits) = document
                .add_edits(entry.id.display_name(), version, library)
                .unwrap();
            for edit in edits {
                edit.apply(&mut document).unwrap();
            }
            placed.push((entry.id.clone(), id));
        }
        (document, placed)
    }

    /// Every scene we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. Compilation ends at the
    /// executable, so this needs no GPU. A shader that only breaks at
    /// instantiation is not covered - the snapshot suite is what does that.
    /// Not the built-in scenes only tests place, which do not ship
    /// (`Audience::Tests`): a stand-in among them does not compile. Nor the
    /// particle rules, which compile only inside a particle scene, nor the
    /// modules, which nothing places.
    #[test]
    fn every_shipped_node_compiles_when_placed_alone() {
        let scene_library = load_scene_library();
        let skipped: Vec<LibraryEntryId> = (scene_library.entries().iter())
            .filter(|entry| match entry.source() {
                CopySource::Scene(SceneCopySource::BuiltIn(source)) => {
                    source.scene().unwrap().audience == Audience::Tests
                }
                CopySource::ParticleRule(_) | CopySource::Module(_) => true,
                CopySource::Scene(
                    SceneCopySource::Isf(_)
                    | SceneCopySource::Image(_)
                    | SceneCopySource::Table(_)
                    | SceneCopySource::Brick(_),
                ) => false,
            })
            .map(|entry| entry.id.clone())
            .collect();
        let (document, placed) = placed_in_a_project(&scene_library);
        assert!(
            !placed.is_empty(),
            "no nodes found under {}",
            scene_library.root(Library::Shipped).unwrap().display()
        );

        let scenes = document.compilable_scenes().clone();
        let failures: Vec<String> = compile_tasks()
            .run_and_wait("compile every shipped node", |task| async move {
                let mut failures = Vec::new();
                for (entry, scene) in placed {
                    if skipped.contains(&entry) {
                        continue;
                    }
                    // Only what is wired into it binds a generic scene, and
                    // only a pick a function slot: the built-in ones' own
                    // tests place them on a Table, their functions picked.
                    if scenes.interface(scene).is_some_and(|interface| {
                        interface.is_generic() || !interface.functions.is_empty()
                    }) {
                        continue;
                    }
                    let ui_graph = UiGraph {
                        // The graph placing it: any does.
                        scene: SceneId::from_raw(0),
                        nodes: vec![UiNode {
                            instance_label: entry.display_name().to_owned(),
                            id: NodeId::new(0, 0),
                            kind: UiNodeKind::Scene(PlacedScene::new(scene)),
                            update_rate: UpdateRate::EveryFrame,
                            split_inputs: Default::default(),
                            input_default: None,
                            enabled: true,
                            compile_time_values: Default::default(),
                            filter: Default::default(),
                        }],
                        connections: vec![],
                    };
                    let built = build_preview_graph(&ui_graph, UiNodeIndex(0), &scenes);
                    let compiled = match built {
                        Ok((graph, _)) => compiler::compile_root(Box::new(graph), &task).await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = compiled {
                        failures.push(format!("{entry}: {error}"));
                    }
                }
                Ok(failures)
            })
            .unwrap();

        assert!(
            failures.is_empty(),
            "{} node(s) failed to compile:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// Every rule of the `Particles` tab is filed under the kind of its first stage, works in
    /// both dimensions, plans in a 3D system, no extent of its 3D defaults flat - a 2D `size`
    /// would give a 3D box no depth, killing or flattening everything - and compiles in a 2D
    /// system of its own: a pool of its own when it spawns, beside Spawn at Rate when it kills - a
    /// population refuses a kill - a population's rule otherwise.
    // TODO(Particles) a system in 3D too, once a pass binds a 3D vector (the renderer overhaul).
    #[test]
    fn every_shipped_particle_rule_compiles_in_the_dimensions_it_works_in() {
        let scene_library = load_scene_library();
        // Beside the renderers, built in.
        let rules: Vec<&LibraryEntry> = (scene_library.entries().iter())
            .filter(|entry| entry.rule().is_some())
            .collect();
        assert!(
            !rules.is_empty(),
            "no particle rules found under {}",
            scene_library.root(Library::Shipped).unwrap().display()
        );
        let reflected = |entry: &LibraryEntry| entry.rule().cloned().unwrap();
        for entry in &rules {
            let name = entry.id.display_name();
            let rule = reflected(entry);
            assert_eq!(
                rule.dimensions().collect::<Vec<_>>(),
                [Dimension::Two, Dimension::Three],
                "{name}"
            );
            let source = SystemSource {
                dimension: Dimension::Three,
                shape: ParticleShape::Disk,
                rules: vec![RuleInstance {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 1)),
                    rule: &rule,
                    undriven: HashSet::new(),
                    filter: Default::default(),
                }],
                // A pool of its own when it spawns, a population otherwise.
                populations: (!rule.is_spawner())
                    .then(|| Population {
                        id: UiNodePath::of_ui_node(NodeId::new(0, 0)),
                        seeded: vec![AttributeKey::Role(ElementRole::Position)],
                    })
                    .into_iter()
                    .collect(),
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            // A population refuses a kill.
            if rule.stage(StageKind::Kill).is_none() {
                plan_particle_system(&source).unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            for input in rule.inputs(Dimension::Three).unwrap() {
                let is_extent = input.contract.id.as_str().ends_with("size");
                if let (true, Some(default)) = (is_extent, &input.default)
                    && let Some(components) = default.float_components()
                {
                    assert!(
                        components.iter().all(|component| *component != 0.0),
                        "{name}: the 3D default of `{}` is flat",
                        input.contract.id
                    );
                }
            }
        }
        let spawn_at_rate = (rules.iter())
            .find(|entry| entry.id.display_name() == "Spawn at Rate")
            .map(|entry| reflected(entry))
            .unwrap();
        let systems: Vec<(String, Vec<Arc<ReflectedRule>>)> = (rules.iter())
            .map(|entry| {
                let rule = reflected(entry);
                let mut system_rules = vec![rule.clone()];
                if rule.stage(StageKind::Kill).is_some() {
                    system_rules.push(spawn_at_rate.clone());
                }
                (entry.id.to_string(), system_rules)
            })
            .collect();

        let failures: Vec<String> = compile_tasks()
            .run_and_wait("compile every shipped particle rule", |task| async move {
                let mut failures = Vec::new();
                for (name, system_rules) in systems {
                    let compiled = match system_alone(system_rules) {
                        Ok(graph) => compiler::compile_unit(Box::new(graph), &task)
                            .await
                            .map(|_| ()),
                        Err(error) => Err(error),
                    };
                    if let Err(error) = compiled {
                        failures.push(format!("{name}: {error}"));
                    }
                }
                Ok(failures)
            })
            .unwrap();
        assert!(
            failures.is_empty(),
            "{} rule(s) failed to compile:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// A 2D system of `rules`, each value input at its default, each image black, its particle
    /// Table out: a pool when one of them spawns, a population of two particles otherwise.
    fn system_alone(rules: Vec<Arc<ReflectedRule>>) -> utils::Result<HirGraph> {
        let mut graph = HirGraph::new();
        let spawns = (rules.iter()).any(|rule| rule.is_spawner());
        let instances: Vec<ParticleRuleInstance> = (rules.into_iter().zip(1..))
            .map(|(rule, counter)| ParticleRuleInstance {
                id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
                rule,
                undriven: HashSet::new(),
                filter: Default::default(),
            })
            .collect();
        let table = Table::new(
            vec![Member::deducing_role(
                SlotId::new("position")?,
                SlotType::column_of(ValueType::Vector2),
            )],
            Vec::new(),
        )?;
        let population = (!spawns).then(|| ParticlePopulation {
            id: UiNodePath::of_ui_node(NodeId::new(0, 0)),
            table: table.clone(),
        });
        let sources = ParticleSources {
            rules: instances.clone(),
            populations: population.into_iter().collect(),
            ..ParticleSources::default()
        };
        let mut system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules)?;
        if !spawns {
            let mut parse = HirParseCsv::new(table)?;
            parse
                .bytes
                .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                    b"position_x,position_y\n0,0\n0.5,0.5\n".to_vec(),
                ))));
            system.population()?.connect(graph.add_node(parse))?;
        }
        for instance in &instances {
            let inputs = (instance.rule.inputs(Dimension::Two)).unwrap_or_default();
            for input in inputs.iter().filter(|input| !input.contract.compile_time) {
                let value = match RuleInputKind::of(input) {
                    RuleInputKind::Value => {
                        graph.add_node(HirConstantDyn::new(input.default.clone().unwrap()))
                    }
                    RuleInputKind::Image => {
                        let size = graph.render_size();
                        flat_color_image(&mut graph, size, ColorValue::BLACK).into_output_pin()
                    }
                };
                system
                    .rule_input(&instance.id, &input.contract.id)?
                    .connect(value)?;
            }
        }
        let particles = graph.add_node(system).output_pin_named("particles")?;
        graph.set_output(particles);
        Ok(graph)
    }

    /// Workers with the stack naga needs, as the app has.
    fn compile_tasks() -> tasks::Tasks {
        tasks::Tasks::new(tasks::Config {
            worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
            ..tasks::Config::default()
        })
        .unwrap()
    }

    /// A Brick of the user's library importing a module of the shipped one.
    const TINTED: &str = r#"
```json5
{
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
}
```

```wgsl
import coollab::colors::base;
fn main(p: vec2f) -> vec4f { return base() * p.x; }
```
"#;

    /// A Brick of the user's library importing a module of the shipped one through another.
    const SHADED: &str = r#"
```json5
{
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
}
```

```wgsl
import coollab::shades::shade;
fn main(p: vec2f) -> vec4f { return shade(p.x); }
```
"#;

    /// A Brick of the user's library importing nothing.
    const PLAIN: &str = r#"
```json5
{
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f { return vec4f(p.x); }
```
"#;

    /// The shipped library's folder, of modules of the package `coollab`, and the user's, of
    /// Bricks, with the library holding them.
    struct Libraries {
        shipped: tempfile::TempDir,
        user: tempfile::TempDir,
        roots: BTreeMap<Library, PathBuf>,
        scene_library: SceneLibrary,
    }

    impl Libraries {
        /// Holding the modules and the Bricks, each `(file name, text)`, read in one batch: with
        /// what [`Self::read_and_apply`] gave.
        fn new(
            modules: &[(&str, &str)],
            bricks: &[(&str, &str)],
        ) -> (Self, BTreeMap<LibraryEntryId, Option<Error>>) {
            let shipped = tempfile::tempdir().unwrap();
            let user = tempfile::tempdir().unwrap();
            utils::create_folder(&shipped.path().join("Modules").join("coollab")).unwrap();
            let roots = BTreeMap::from([
                (Library::Shipped, shipped.path().to_owned()),
                (Library::User, user.path().to_owned()),
            ]);
            let scene_library = SceneLibrary::new(shipped.path())
                .unwrap()
                .with_user_root(user.path());
            let mut libraries = Self {
                shipped,
                user,
                roots,
                scene_library,
            };
            let mut events = Vec::new();
            for (name, text) in modules {
                events.push(libraries.write_module(name, text));
            }
            for (name, text) in bricks {
                let path = libraries.user.path().join(name);
                std::fs::write(&path, text).unwrap();
                events.push((path, foldwatch::Event::Added));
            }
            let read = libraries.read_and_apply(events);
            (libraries, read)
        }

        /// Writes the module `name` of the package `coollab`: the event the watcher reports.
        fn write_module(&self, name: &str, text: &str) -> (PathBuf, foldwatch::Event) {
            let path = self.shipped.path().join("Modules/coollab").join(name);
            let event = if path.exists() {
                foldwatch::Event::Changed
            } else {
                foldwatch::Event::Added
            };
            std::fs::write(&path, text).unwrap();
            (path, event)
        }

        /// Applies the changes `events` make: each entry read, with the error that refused it.
        fn read_and_apply(
            &mut self,
            events: Vec<(PathBuf, foldwatch::Event)>,
        ) -> BTreeMap<LibraryEntryId, Option<Error>> {
            let changes = changes_of_events(events, &self.roots, self.scene_library.modules());
            let read = (changes.iter())
                .filter_map(|change| match change {
                    LibraryFileChange::Upsert { entry, .. } => Some((entry.id.clone(), None)),
                    LibraryFileChange::Invalid { id, error, .. } => {
                        Some((id.clone(), Some(error.clone())))
                    }
                    LibraryFileChange::Remove(_) | LibraryFileChange::Sidecar { .. } => None,
                })
                .collect();
            apply_library_file_changes(&mut self.scene_library, changes);
            read
        }
    }

    fn user_brick(name: &str) -> LibraryEntryId {
        LibraryEntryId::File {
            library: Library::User,
            path: name.to_owned(),
        }
    }

    /// Bricks and the modules they import, read in one batch whichever comes first on disk: the
    /// modules are read first. Editing a module, of another library than the Bricks', reads again
    /// the Bricks importing it, directly or through another module, giving them new versions,
    /// and no other.
    #[test]
    fn a_brick_loads_with_the_module_it_imports_and_follows_its_edits() {
        let shades = r"import coollab::colors::base;
fn shade(x: f32) -> vec4f { return base() * x; }";
        let (mut libraries, read) = Libraries::new(
            &[
                ("colors.wgsl", "fn base() -> vec4f { return vec4f(1.0); }"),
                ("shades.wgsl", shades),
            ],
            &[
                ("Tinted.clbbrick", TINTED),
                ("Shaded.clbbrick", SHADED),
                ("Plain.clbbrick", PLAIN),
            ],
        );
        if let Some(error) = read.values().flatten().next() {
            panic!("{error}");
        }
        let importers = [user_brick("Tinted.clbbrick"), user_brick("Shaded.clbbrick")];
        let version = |libraries: &Libraries, id: &LibraryEntryId| {
            libraries.scene_library.find(id).unwrap().version_hash()
        };
        let versions = importers.clone().map(|id| version(&libraries, &id));

        let edited =
            libraries.write_module("colors.wgsl", "fn base() -> vec4f { return vec4f(0.5); }");
        let read = libraries.read_and_apply(vec![edited]);
        let colors = LibraryEntryId::File {
            library: Library::Shipped,
            path: "Modules/coollab/colors.wgsl".to_owned(),
        };
        assert_eq!(
            read.into_keys().collect::<BTreeSet<_>>(),
            BTreeSet::from([colors, importers[0].clone(), importers[1].clone()])
        );
        for (id, before) in importers.iter().zip(versions) {
            assert_ne!(version(&libraries, id), before, "{id}");
        }
    }

    /// A Brick refused for lacking the module it imports is read again once the module is added,
    /// and loads.
    #[test]
    fn a_brick_lacking_its_module_loads_once_the_module_is_added() {
        let (mut libraries, read) = Libraries::new(&[], &[("Tinted.clbbrick", TINTED)]);
        let tinted = user_brick("Tinted.clbbrick");
        assert!(matches!(read.get(&tinted), Some(Some(_))), "{read:?}");
        assert!(libraries.scene_library.find(&tinted).is_none());

        let added =
            libraries.write_module("colors.wgsl", "fn base() -> vec4f { return vec4f(1.0); }");
        let read = libraries.read_and_apply(vec![added]);
        assert!(matches!(read.get(&tinted), Some(None)), "{read:?}");
        assert!(libraries.scene_library.find(&tinted).is_some());
    }

    /// A changed vertex shader reloads the scene beside it; a changed image
    /// reloads itself and every scene of its library, any of which may import
    /// it.
    #[test]
    fn a_changed_sibling_file_reloads_the_nodes_reading_it() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("2D").join("Test");
        utils::create_folder(&folder).unwrap();
        for name in ["a.fs", "a.vs", "b.fs"] {
            std::fs::write(folder.join(name), GENERATOR).unwrap();
        }
        let roots = BTreeMap::from([(Library::Shipped, root.path().to_owned())]);
        let reloaded = |changed: &str| -> Vec<PathBuf> {
            let events = vec![(folder.join(changed), foldwatch::Event::Changed)];
            events_with_readers(events, &roots).into_keys().collect()
        };
        assert_eq!(reloaded("a.vs"), [folder.join("a.fs")]);
        // A format's own file: a particle rule's, which no other reads.
        assert_eq!(
            reloaded("gravity.clbparticlerule"),
            [folder.join("gravity.clbparticlerule")]
        );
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

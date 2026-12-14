//! Reading the files of a batch of a library's file events: which entries they change - their own,
//! the readers of a file they read, the importers of a module - each read and parsed. The slow
//! half of a reload, which needs only a snapshot of the library and so runs off its thread.

use crate::{
    CopySource, EntryLocation, Format, ImportIndex, LibraryChange, LibraryEntry, LibraryModules,
};
use compiler::{ModulePath, SharedModuleResolver};
use scene_format::{EntryDeclaration, FileOnDisk, ReadBy, entry_of_sidecar, read_sidecar_of};
use slots::Package;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Error, Result, foldwatch};

/// A library file that changed on disk, read and parsed: what the library takes
/// ([`Self::into_library_change`]).
pub enum LibraryFileChange {
    /// With what loaded differently from what the file asked for.
    Upsert {
        entry: Box<LibraryEntry>,
        warnings: Vec<Error>,
    },
    Remove(EntryLocation),
    /// The file could not be read or parsed: the library keeps its last good version, beside the
    /// error ([`crate::SceneLibrary::load_error`]). With the modules its code imports, `None`
    /// when it failed before they were known ([`LibraryChange::Invalid`]).
    Invalid {
        location: EntryLocation,
        error: Error,
        imports: Option<Vec<ModulePath>>,
    },
    /// A library file whose path is not valid UTF-8, so the library never sees it, nor lists it
    /// as a file that does not load.
    Misnamed {
        path: PathBuf,
        /// `None` once it is removed.
        error: Option<Error>,
    },
    /// The sidecar beside the entry's file, read again whenever it or the
    /// entry changes: `None` once removed. The entry is not read again. A
    /// sidecar that does not parse leaves the entry its last good metadata,
    /// with a status of its own.
    Sidecar {
        location: EntryLocation,
        sidecar: Result<Option<EntryDeclaration>>,
    },
}

impl LibraryFileChange {
    /// What is wrong with the file it changed: why it does not load, or the warnings it loaded
    /// with; `None` once it loads cleanly or is removed.
    pub fn problem(&self) -> Option<Error> {
        match self {
            LibraryFileChange::Upsert { entry, warnings } => Error::merged(
                format!(
                    "the library file '{}' loaded with warnings",
                    entry.location()
                ),
                warnings.clone(),
            ),
            LibraryFileChange::Remove(_) => None,
            LibraryFileChange::Invalid { error, .. } => Some(error.clone()),
            LibraryFileChange::Misnamed { error, .. } => error.clone(),
            LibraryFileChange::Sidecar { sidecar, .. } => sidecar.as_ref().err().cloned(),
        }
    }

    /// The change it makes to the library; `None` for a sidecar that does not parse, which the
    /// caller reports.
    pub fn into_library_change(self) -> Option<LibraryChange> {
        match self {
            LibraryFileChange::Upsert { entry, .. } => Some(LibraryChange::Upsert(entry)),
            LibraryFileChange::Remove(location) => Some(LibraryChange::Remove(location)),
            LibraryFileChange::Sidecar { location, sidecar } => {
                let sidecar = sidecar.ok()?;
                Some(LibraryChange::Sidecar { location, sidecar })
            }
            // Read again once a module it imports changes.
            LibraryFileChange::Invalid {
                location,
                error,
                imports,
            } => Some(LibraryChange::Invalid {
                location,
                error,
                imports,
            }),
            LibraryFileChange::Misnamed { .. } => None,
        }
    }
}

/// The changes `events` make to the libraries at `roots`, each file read and parsed, the imports
/// resolved through `modules` and the importers of a module found in `imports` - the library's
/// ([`crate::SceneLibrary::modules`], [`crate::SceneLibrary::import_index`]). The modules changed
/// are read first: the other entries' imports resolve through them. The entries importing one of
/// them that failed to load are read again with them, directly or through other modules
/// ([`ImportIndex::invalid_importers_of`]): a Brick lacking a module, until it is added. The
/// others' versions move with the module's, which the library works out. A file that does not
/// parse is an `Invalid` change: the library keeps its last good version, and the editor reports
/// it. The sidecars read are those of the files `events` names.
pub fn read_file_changes(
    events: Vec<(PathBuf, foldwatch::Event)>,
    roots: &BTreeMap<Package, PathBuf>,
    modules: &Arc<LibraryModules>,
    imports: &ImportIndex,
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
    // The files the watcher reported, apart from those read again with them.
    let reported: BTreeSet<PathBuf> = events.iter().map(|(path, _)| path.clone()).collect();
    // The entries whose sidecar to read again, by their file.
    let mut with_sidecar_to_read: BTreeMap<PathBuf, EntryLocation> = BTreeMap::new();
    let mut misnamed = Vec::new();
    // Each file's entry, its sidecar read again when the watcher reported it, unless it is
    // removed.
    let mut located = |(path, event): (PathBuf, foldwatch::Event)| {
        let (location, root) = match location_of(&path, roots)? {
            Ok(located) => located,
            Err(error) => {
                let error = (event != foldwatch::Event::Removed).then_some(error);
                misnamed.push(LibraryFileChange::Misnamed { path, error });
                return None;
            }
        };
        if event != foldwatch::Event::Removed && reported.contains(&path) {
            with_sidecar_to_read.insert(path.clone(), location.clone());
        }
        Some((path, event, location, root))
    };
    // The modules first, which the others import: a module imports nothing to be read.
    let (module_events, mut other_events): (BTreeMap<_, _>, BTreeMap<_, _>) =
        (events_with_readers(events, roots).into_iter())
            .partition(|(path, _)| Format::Module.recognizes(path));
    let module_events: Vec<_> = module_events.into_iter().filter_map(&mut located).collect();
    // Read again the entries importing a changed module that failed to load: it may make them
    // load. Found in `imports`, those from before the batch: a Brick whose new text imports a
    // module changed in the same batch is read anyway, as its own event.
    let changed_modules: Vec<ModulePath> = (module_events.iter())
        .filter_map(|(_, _, location, _)| location.module_path().ok())
        .collect();
    for importer in imports.invalid_importers_of(&changed_modules) {
        // A module is read without the modules it imports.
        if !importer.is_module()
            && let Some(root) = roots.get(&importer.package())
            && let Ok(path) = importer.path_in(root)
        {
            (other_events.entry(path)).or_insert(foldwatch::Event::Changed);
        }
    }
    // Copied only when a module changes: the library holds the snapshot too. Every module read
    // is in it, as in the library's (`SceneLibrary::module_entry`).
    let mut modules = Arc::clone(modules);
    for (path, event, location, root) in module_events {
        let change = read_change(&path, event, location, root, &SharedModuleResolver::none());
        match &change {
            LibraryFileChange::Upsert { entry, .. } => Arc::make_mut(&mut modules).insert(entry),
            LibraryFileChange::Remove(location) => {
                if let Ok(module) = location.module_path() {
                    Arc::make_mut(&mut modules).remove(&module, location.module_dimension());
                }
            }
            LibraryFileChange::Invalid { .. }
            | LibraryFileChange::Sidecar { .. }
            | LibraryFileChange::Misnamed { .. } => {}
        }
        changes.push(change);
    }
    let modules = SharedModuleResolver::new(modules);
    for (path, event, location, root) in other_events.into_iter().filter_map(&mut located) {
        changes.push(read_change(&path, event, location, root, &modules));
    }
    changes.extend(misnamed);
    for entry in sidecars_of {
        if CopySource::<FileOnDisk>::format_of(&entry).is_some()
            && let Some(Ok((location, _))) = location_of(&entry, roots)
        {
            with_sidecar_to_read.insert(entry, location);
        }
    }
    // After the entries, which keep the sidecar the library gave them.
    for (entry, location) in with_sidecar_to_read {
        let sidecar = read_sidecar_of(&entry)
            .and_then(|sidecar| {
                let declared_id = sidecar.as_ref().and_then(|sidecar| sidecar.id.as_ref());
                LibraryEntry::derive_id(&location, declared_id)?;
                Ok(sidecar)
            })
            .map_err(|error| {
                error.fix("fix the file - the node keeps its last good metadata until then")
            });
        changes.push(LibraryFileChange::Sidecar { location, sidecar });
    }
    changes
}

/// The change `event` makes to the entry at `location` of the library at `root`, its file at
/// `path` read again unless it is removed, its imports resolved through `modules`.
fn read_change(
    path: &Path,
    event: foldwatch::Event,
    location: EntryLocation,
    root: &Path,
    modules: &SharedModuleResolver,
) -> LibraryFileChange {
    match event {
        foldwatch::Event::Added | foldwatch::Event::Changed => {
            match LibraryEntry::read(root, &location, modules) {
                Ok((entry, warnings)) => LibraryFileChange::Upsert {
                    entry: Box::new(entry),
                    warnings,
                },
                Err(invalid) => LibraryFileChange::Invalid {
                    location,
                    error: (invalid.error)
                        .context(format!("the library file '{}' is invalid", path.display()))
                        .fix("fix the file - the node keeps its last good version until then"),
                    imports: invalid.imports,
                },
            }
        }
        foldwatch::Event::Removed => LibraryFileChange::Remove(location),
    }
}

/// Where the library file at `path` is, and its library's folder: in whichever folder holds it,
/// as the user's may sit inside ours. `None` outside them, an error when its path names no entry.
fn location_of<'a>(
    path: &Path,
    roots: &'a BTreeMap<Package, PathBuf>,
) -> Option<Result<(EntryLocation, &'a PathBuf)>> {
    roots
        .iter()
        .filter(|(_, root)| path.starts_with(root))
        .max_by_key(|(_, root)| root.components().count())
        .map(|(library, root)| {
            EntryLocation::from_path(path, *library, root).map(|location| (location, root))
        })
}

/// The entries `events` change: a file of a format - itself an entry - and
/// the files of a format reading a file that changed (`FileFormat::reads`):
/// the `.fs` beside a `.vs`, and for an image every `.fs` of its library,
/// since an IMPORTED path may climb out of the scene's folder.
fn events_with_readers(
    events: Vec<(PathBuf, foldwatch::Event)>,
    roots: &BTreeMap<Package, PathBuf>,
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
                    for reader in readers_beside(&path, format) {
                        library_events
                            .entry(reader)
                            .or_insert(foldwatch::Event::Changed);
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

/// Whether a file of a format we read reads `path` from beside it
/// (`ReadBy::TheFileBeside`): the `.fs` beside an ISF's `.vs`.
pub fn is_read_by_the_file_beside(path: &Path) -> bool {
    let Some(extension) = utils::extension_lowercase(path) else {
        return false;
    };
    Format::iter().any(|format| {
        format
            .reads()
            .into_iter()
            .any(|(read, by)| read == extension && by == ReadBy::TheFileBeside)
            && readers_beside(path, format).next().is_some()
    })
}

/// The files of `format` beside `path`, of its name.
fn readers_beside(path: &Path, format: Format) -> impl Iterator<Item = PathBuf> {
    (format.extensions().into_iter())
        .map(|reader| path.with_extension(reader))
        .filter(|reader| reader.is_file())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneLibrary;

    const GENERATOR: &str = r#"/*
{ "DESCRIPTION": "generator", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// A Brick of the user's library importing a module of the shipped one.
    const TINTED: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}],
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
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}],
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
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}],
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
        roots: BTreeMap<Package, PathBuf>,
        scene_library: SceneLibrary,
    }

    impl Libraries {
        /// Holding the modules and the Bricks, each `(file name, text)`, read in one batch: with
        /// what [`Self::read_and_apply`] gave.
        fn new(
            modules: &[(&str, &str)],
            bricks: &[(&str, &str)],
        ) -> (Self, BTreeMap<EntryLocation, Option<Error>>) {
            let shipped = tempfile::tempdir().unwrap();
            let user = tempfile::tempdir().unwrap();
            utils::create_folder(&shipped.path().join("Modules")).unwrap();
            let roots = BTreeMap::from([
                (Package::Coollab, shipped.path().to_owned()),
                (Package::User, user.path().to_owned()),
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
            let path = self.shipped.path().join("Modules").join(name);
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
        ) -> BTreeMap<EntryLocation, Option<Error>> {
            let library = &self.scene_library;
            let changes = read_file_changes(
                events,
                &self.roots,
                library.modules(),
                library.import_index(),
            );
            let read = (changes.iter())
                .filter_map(|change| match change {
                    LibraryFileChange::Upsert { entry, .. } => {
                        Some((entry.location().clone(), None))
                    }
                    LibraryFileChange::Invalid {
                        location, error, ..
                    } => Some((location.clone(), Some(error.clone()))),
                    LibraryFileChange::Remove(_)
                    | LibraryFileChange::Sidecar { .. }
                    | LibraryFileChange::Misnamed { .. } => None,
                })
                .collect();
            (self.scene_library).apply(
                changes
                    .into_iter()
                    .filter_map(LibraryFileChange::into_library_change),
            );
            read
        }
    }

    fn user_brick(name: &str) -> EntryLocation {
        EntryLocation::File {
            package: Package::User,
            path: name.to_owned(),
        }
    }

    /// Bricks and the modules they import, read in one batch whichever comes first on disk: the
    /// modules are read first. Editing a module, of another library than the Bricks', gives the
    /// Bricks importing it, directly or through another module, new versions, reading none of
    /// them again: they loaded already.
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
        let version = |libraries: &Libraries, location: &EntryLocation| {
            libraries
                .scene_library
                .entry_at(location)
                .unwrap()
                .version_hash()
        };
        let versions = importers.clone().map(|id| version(&libraries, &id));

        let edited =
            libraries.write_module("colors.wgsl", "fn base() -> vec4f { return vec4f(0.5); }");
        let read = libraries.read_and_apply(vec![edited]);
        let colors = EntryLocation::File {
            package: Package::Coollab,
            path: "Modules/colors.wgsl".to_owned(),
        };
        assert_eq!(
            read.into_keys().collect::<BTreeSet<_>>(),
            BTreeSet::from([colors])
        );
        for (id, before) in importers.iter().zip(versions) {
            assert_ne!(version(&libraries, id), before, "{id}");
        }
    }

    /// A module is named by its path: its sidecar declaring an id is refused.
    #[test]
    fn a_module_s_sidecar_declaring_an_id_is_refused() {
        let (libraries, _) =
            Libraries::new(&[("colors.wgsl", "fn base() -> f32 { return 1.0; }")], &[]);
        let sidecar = libraries
            .shipped
            .path()
            .join("Modules")
            .join("colors.wgsl.clbmeta");
        std::fs::write(&sidecar, "{ id: 'Colors' }").unwrap();
        let library = &libraries.scene_library;
        let changes = read_file_changes(
            vec![(sidecar, foldwatch::Event::Added)],
            &libraries.roots,
            library.modules(),
            library.import_index(),
        );
        assert!(matches!(
            changes.as_slice(),
            [LibraryFileChange::Sidecar {
                sidecar: Err(_),
                ..
            }]
        ));
    }

    /// A Brick refused for lacking the module it imports is read again once the module is added,
    /// and loads.
    #[test]
    fn a_brick_lacking_its_module_loads_once_the_module_is_added() {
        let (mut libraries, read) = Libraries::new(&[], &[("Tinted.clbbrick", TINTED)]);
        let tinted = user_brick("Tinted.clbbrick");
        assert!(matches!(read.get(&tinted), Some(Some(_))), "{read:?}");
        assert!(libraries.scene_library.entry_at(&tinted).is_none());

        let added =
            libraries.write_module("colors.wgsl", "fn base() -> vec4f { return vec4f(1.0); }");
        let read = libraries.read_and_apply(vec![added]);
        assert!(matches!(read.get(&tinted), Some(None)), "{read:?}");
        assert!(libraries.scene_library.entry_at(&tinted).is_some());
    }

    /// A Brick that does not load is known to the library with its error, beside its last good
    /// version, until it is fixed or removed.
    #[test]
    fn the_library_keeps_why_a_file_does_not_load_until_it_is_fixed_or_removed() {
        let (mut libraries, _) = Libraries::new(&[], &[("Plain.clbbrick", PLAIN)]);
        let plain = user_brick("Plain.clbbrick");
        let path = libraries.user.path().join("Plain.clbbrick");
        let revision = libraries.scene_library.revision();

        std::fs::write(&path, "not a brick").unwrap();
        libraries.read_and_apply(vec![(path.clone(), foldwatch::Event::Changed)]);
        let library = &libraries.scene_library;
        assert!(library.load_error(&plain).is_some());
        assert!(library.entry_at(&plain).is_some(), "its last good version");
        assert_ne!(
            library.revision(),
            revision,
            "the menus list it differently"
        );

        std::fs::write(&path, PLAIN).unwrap();
        libraries.read_and_apply(vec![(path.clone(), foldwatch::Event::Changed)]);
        assert!(libraries.scene_library.load_error(&plain).is_none());

        std::fs::write(&path, "not a brick").unwrap();
        libraries.read_and_apply(vec![(path.clone(), foldwatch::Event::Changed)]);
        std::fs::remove_file(&path).unwrap();
        libraries.read_and_apply(vec![(path, foldwatch::Event::Removed)]);
        assert_eq!(libraries.scene_library.load_errors().count(), 0);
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
        let roots = BTreeMap::from([(Package::Coollab, root.path().to_owned())]);
        let reloaded = |changed: &str| -> Vec<PathBuf> {
            let events = vec![(folder.join(changed), foldwatch::Event::Changed)];
            events_with_readers(events, &roots).into_keys().collect()
        };
        assert_eq!(reloaded("a.vs"), [folder.join("a.fs")]);
        // A format's own file: a Brick's, which no other reads.
        assert_eq!(
            reloaded("gravity.clbbrick"),
            [folder.join("gravity.clbbrick")]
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

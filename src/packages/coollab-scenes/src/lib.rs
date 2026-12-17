//! The library of entries the user can place - scenes, and the particle
//! rules, which no scene is - and of the modules their code imports: those
//! built in, those we ship and the user's own. An entry holds its source,
//! with the files it reads found on disk and hashed - what a project copies
//! of it, so the project never depends on where the library is
//! (`211-Scenes and Library Copies.md`) - its interface, the pins the menus
//! show, and its metadata. Reading it is cheap for a scene: an ISF's header
//! is parsed, no GLSL, no naga; a scene compiles once a project holds its
//! copy and a graph placing it is built. A rule is reflected, its WGSL
//! validated, and a Brick's code verified, its imports resolved through the
//! library's modules (`modules`). See `214-Scene Formats.md` and
//! `224-Scenes as Called Functions.md`.
//!
//! Each library is a package, and an entry is identified by its package and
//! its id there (`slots::LibraryEntryId`, `coollab::Disk`), never by where its
//! file is ([`EntryLocation`]).
//!
//! [`CopySource`] is the closed set of formats Coollab reads files of - a
//! scene's ([`SceneCopySource`]; a Brick playing simulation roles is also a
//! rule) or a module's - and the built-in one, scenes defined in Rust. Each
//! format declares the extensions of its files and the files they read
//! ([`Format::extensions`], [`Format::reads`]), which the editor watches,
//! with the sidecars beside them; `read_file_changes` reads what a batch of
//! their changes reaches.

mod entry;
mod entry_location;
#[cfg(not(target_arch = "wasm32"))]
mod file_changes;
mod groups;
mod import_index;
mod modules;
mod source;
mod spots;
mod versions;

pub use entry::{InvalidEntry, LibraryEntry};
pub use entry_location::EntryLocation;
#[cfg(not(target_arch = "wasm32"))]
pub use file_changes::{LibraryFileChange, is_read_by_the_file_beside, read_file_changes};
pub use groups::{Group, group_of, grouped_name};
pub use import_index::ImportIndex;
pub use modules::{LibraryModules, MODULES_FOLDER};
pub use source::{CopySource, Format, LoadableScene, ParsedSource, SceneCopySource};
pub use spots::{
    Category, EntrySpot, GroupBox, IntrinsicRow, MENU_CATEGORIES, MainTab, ParticleBox,
    SecondaryTab, SpotPlace, TypeColumn, entry_spots, intrinsic_ui_node_spot, pack_spot,
    rule_spots, scene_spots,
};
pub use versions::VersionsBefore;

use compiler::ModulePath;
use coollab_formats::built_in_scenes;
use scene_format::EntryDeclaration;
use slots::{LibraryEntryId, Package};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, producers_first, user_error};
use versions::{Versions, combined_version, version_of_module_files};

/// The entries of the libraries' folders - the ones we ship, and the user's -
/// and the built-in scenes, each found by its id ([`Self::find`]), the ids of
/// one package each identifying one entry: two entries of one id are both
/// refused, until one of them is given another ([`Self::verify_ids`],
/// `313-Entry Ids and Packages.md`).
/// Hot-reloaded by the editor as files change.
///
/// Nothing shadows anything: a user's entry of the id of a shipped one is
/// listed beside it, in another package (`311-Packages and Namesakes.md`).
/// Where the menus show an entry is derived from its pins and its metadata,
/// never from its folder.
#[derive(Debug, Clone)]
pub struct SceneLibrary {
    /// Every entry read, by where it was read from: those sharing an id included, which no id
    /// finds.
    entries: BTreeMap<EntryLocation, LibraryEntry>,
    /// Where the entry of each id was read from: derived from `entries`, an id two entries share
    /// left out.
    ids: BTreeMap<LibraryEntryId, EntryLocation>,
    /// The ids two entries or more share, with where each was read from: derived from `entries`.
    shared_ids: BTreeMap<LibraryEntryId, Vec<EntryLocation>>,
    /// The texts of the module entries, which the others' code imports from: rebuilt whenever a
    /// module is added, replaced or removed, so code read off the thread owning the library takes
    /// a snapshot of it. Every module read, whether or not another entry shares its id: an import
    /// names a module by its path ([`LibraryModules`]).
    modules: Arc<LibraryModules>,
    /// Where the module of each path was read from - the two files of one written once per
    /// dimension: derived from `entries`, as `modules` is.
    module_locations: BTreeMap<ModulePath, Vec<EntryLocation>>,
    /// What each entry's code imports - an invalid one's too, whose file failed to load, read
    /// again once one of them changes: a Brick lacking a module, until it is added. Kept as
    /// entries change; shared like `modules`, with code finding the importers of a changed module
    /// off the thread owning the library.
    imports: Arc<ImportIndex>,
    /// Why each file that does not load failed, by where it is: beside its last good version in
    /// `entries`, if it ever loaded.
    load_errors: BTreeMap<EntryLocation, Error>,
    /// Where each library's files live. Needed to read an entry, and held
    /// here so that nothing further down the chain has to be told about it.
    roots: BTreeMap<Package, PathBuf>,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
    load: LibraryLoad,
}

/// Whether a library's folders have been read once ([`SceneLibrary::finish_loading`]): until
/// then, an entry may be missing only because its file is not read yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryLoad {
    /// Only the built-in scenes, and what was added by hand.
    Loading,
    Loaded,
}

/// One change to a library ([`SceneLibrary::apply`]), to the entry read from a location.
pub enum LibraryChange {
    Upsert(Box<LibraryEntry>),
    Remove(EntryLocation),
    /// Refused when its id cannot be declared ([`LibraryEntry::derive_id`]), as reading it does
    /// (`read_file_changes`).
    Sidecar {
        location: EntryLocation,
        sidecar: Option<EntryDeclaration>,
    },
    /// The entry's file failed to load: the library keeps its last good version, if any, and the
    /// error ([`SceneLibrary::load_error`]).
    Invalid {
        location: EntryLocation,
        error: Error,
        /// The modules its code now imports ([`InvalidEntry::imports`]), whose changes read it
        /// again, in place of what it imported before ([`ImportIndex`]). `None` when it failed
        /// before they were known: what it imported before is forgotten.
        imports: Option<Vec<ModulePath>>,
    },
}

impl SceneLibrary {
    /// With the built-in scenes, the shipped ones to be read from
    /// `shipped_root`; the user's library has no folder until
    /// [`Self::with_user_root`].
    pub fn new(shipped_root: impl Into<PathBuf>) -> Result<Self> {
        let mut library = Self {
            entries: BTreeMap::new(),
            ids: BTreeMap::new(),
            shared_ids: BTreeMap::new(),
            modules: Arc::default(),
            module_locations: BTreeMap::new(),
            imports: Arc::default(),
            load_errors: BTreeMap::new(),
            roots: BTreeMap::from([(Package::Coollab, shipped_root.into())]),
            revision: 0,
            load: LibraryLoad::Loading,
        };
        let built_in = (built_in_scenes().iter())
            .map(|scene| {
                Ok(LibraryChange::Upsert(Box::new(LibraryEntry::built_in(
                    scene,
                )?)))
            })
            .collect::<Result<Vec<_>>>()?;
        library.apply(built_in);
        Ok(library)
    }

    pub fn with_user_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.roots.insert(Package::User, root.into());
        self
    }

    /// Each library's folder.
    pub fn roots(&self) -> &BTreeMap<Package, PathBuf> {
        &self.roots
    }

    pub fn root(&self, package: Package) -> Option<&Path> {
        self.roots.get(&package).map(PathBuf::as_path)
    }

    /// The modules of its libraries: what an entry read off the thread owning
    /// the library resolves its imports through ([`LibraryEntry::read`]).
    pub fn modules(&self) -> &Arc<LibraryModules> {
        &self.modules
    }

    /// Who imports which module: where code reading a batch of changes off the thread owning the
    /// library finds the entries a changed module reaches.
    pub fn import_index(&self) -> &Arc<ImportIndex> {
        &self.imports
    }

    /// Parses `fragment` as an ISF and inserts or updates the entry at `location`:
    /// what [`LibraryEntry::read_isf_beside`] then [`Self::add_or_replace_entry`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns what loaded differently than the file asked for.
    pub fn add_or_replace_isf(
        &mut self,
        location: &EntryLocation,
        fragment: String,
    ) -> Result<Vec<Error>> {
        let package = location.package();
        let root = (self.root(package))
            .with_internal_context(|| format!("no folder for the package `{}`", package.name()))?;
        let (entry, warnings) = LibraryEntry::read_isf_beside(root, location, &fragment)?;
        self.add_or_replace_entry(entry);
        Ok(warnings)
    }

    /// Inserts or replaces the entry read from `entry`'s location, which keeps the sidecar
    /// the library gave the entry it replaces. An entry of the source the
    /// library already has - an editor saving a file it did not change -
    /// changes nothing, not even the revision: the sidecar is the only part
    /// of an entry outside its version, and the versions of the modules it
    /// imports are the library's to follow.
    pub fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
        self.apply([LibraryChange::Upsert(Box::new(entry))]);
    }

    /// Gives the entry read from `location` the sidecar read beside its file, `None` once
    /// it is removed: its pins, its source and its version stay; its id changes when the sidecar
    /// declares another. An entry the library lacks, or a sidecar it already has, changes
    /// nothing, not even the revision.
    pub fn set_sidecar(&mut self, location: &EntryLocation, sidecar: Option<EntryDeclaration>) {
        self.apply([LibraryChange::Sidecar {
            location: location.clone(),
            sidecar,
        }]);
    }

    /// Removing an entry the library lacks changes nothing, not even the
    /// revision.
    pub fn remove_entry(&mut self, location: &EntryLocation) {
        self.apply([LibraryChange::Remove(location.clone())]);
    }

    /// Makes each of `changes`, in order, as [`Self::add_or_replace_entry`],
    /// [`Self::set_sidecar`] and [`Self::remove_entry`] do, working out the
    /// ids, the modules and the versions they change once for all of them. The revision also moves
    /// when the files that do not load, or their errors, change ([`Self::load_errors`]). Returns
    /// the versions it moved, as they were.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = LibraryChange>) -> VersionsBefore {
        // Taken before the first change that changes something.
        let mut before: Option<Versions> = None;
        let mut is_module_changed = false;
        let mut is_load_errors_changed = false;
        for change in changes {
            match change {
                LibraryChange::Upsert(entry) => {
                    self.record_imports(&entry.location, entry.imports(), false);
                    is_load_errors_changed |= self.load_errors.remove(&entry.location).is_some();
                    let is_same = (self.entries.get(&entry.location))
                        .is_some_and(|known| known.source_hash == entry.source_hash);
                    if is_same {
                        continue;
                    }
                    before.get_or_insert_with(|| self.versions());
                    is_module_changed |= entry.module_path.is_some();
                    self.upsert(*entry);
                }
                LibraryChange::Remove(location) => {
                    is_load_errors_changed |= self.load_errors.remove(&location).is_some();
                    if !self.imports.imports_of(&location).is_empty() {
                        Arc::make_mut(&mut self.imports).forget(&location);
                    }
                    if !self.entries.contains_key(&location) {
                        continue;
                    }
                    before.get_or_insert_with(|| self.versions());
                    is_module_changed |= location.is_module();
                    self.entries.remove(&location);
                }
                LibraryChange::Sidecar { location, sidecar } => {
                    let is_new =
                        (self.entries.get(&location)).is_some_and(|entry| entry.sidecar != sidecar);
                    if !is_new {
                        continue;
                    }
                    before.get_or_insert_with(|| self.versions());
                    if let Some(entry) = self.entries.get_mut(&location) {
                        // Refused when it was read (`read_file_changes`) for an id it cannot
                        // declare.
                        let accepted = entry.set_sidecar(sidecar);
                        debug_assert!(accepted.is_ok(), "{accepted:?}");
                    }
                }
                // What it imported before is forgotten when it failed before its imports were
                // known.
                LibraryChange::Invalid {
                    location,
                    error,
                    imports,
                } => {
                    self.record_imports(&location, &imports.unwrap_or_default(), true);
                    if (self.load_errors.get(&location))
                        .is_none_or(|known| !known.same_text(&error))
                    {
                        is_load_errors_changed = true;
                        self.load_errors.insert(location, error);
                    }
                }
            }
        }
        if before.is_some() || is_load_errors_changed {
            self.revision += 1;
        }
        let Some(before) = before else {
            return VersionsBefore::default();
        };
        self.derive_ids_modules_and_versions(is_module_changed);
        before.moved_to(self.versions())
    }

    /// Records in the import index that the entry at `location` imports `imports`, and whether
    /// its file failed to load; copies the index only when that is news.
    fn record_imports(&mut self, location: &EntryLocation, imports: &[ModulePath], invalid: bool) {
        if !self.imports.is_recorded(location, imports, invalid) {
            Arc::make_mut(&mut self.imports).set(location, imports.to_vec(), invalid);
        }
    }

    /// Each entry's version by its id, and each module's by its path.
    fn versions(&self) -> Versions {
        let version =
            |location: &EntryLocation| self.entries.get(location).map(|entry| entry.version_hash);
        Versions {
            entries: (self.ids.iter())
                .filter_map(|(id, location)| Some((id.clone(), version(location)?)))
                .collect(),
            modules: (self.module_locations.keys())
                .filter_map(|path| Some((path.clone(), self.module_version(path)?)))
                .collect(),
        }
    }

    /// [`Self::add_or_replace_entry`] of an entry of another source than the one it replaces,
    /// leaving the ids, the modules and the versions to derive.
    fn upsert(&mut self, mut entry: LibraryEntry) {
        let sidecar = (self.entries.get(&entry.location)).and_then(|known| known.sidecar.clone());
        if let Some(sidecar) = sidecar {
            // Accepted for the entry it replaces, at the same location.
            let accepted = entry.set_sidecar(Some(sidecar));
            debug_assert!(accepted.is_ok(), "{accepted:?}");
        }
        self.entries.insert(entry.location.clone(), entry);
    }

    /// Works out the entry each id identifies, the ids two entries share, the modules of the
    /// libraries again when `is_module_changed`, and the version of each entry: its source's,
    /// combined with the versions of the modules it imports, theirs included. Hashes only: cheap
    /// enough for each batch of changes.
    fn derive_ids_modules_and_versions(&mut self, is_module_changed: bool) {
        let mut by_id: BTreeMap<LibraryEntryId, Vec<EntryLocation>> = BTreeMap::new();
        for (location, entry) in &self.entries {
            (by_id.entry(entry.id.clone()).or_default()).push(location.clone());
        }
        let (shared, unique): (BTreeMap<_, _>, BTreeMap<_, _>) =
            (by_id.into_iter()).partition(|(_, locations)| locations.len() > 1);
        self.shared_ids = shared;
        self.ids = (unique.into_iter())
            .filter_map(|(id, mut locations)| Some((id, locations.pop()?)))
            .collect();
        if is_module_changed {
            self.modules = Arc::new(LibraryModules::of(self.entries.values()));
            let mut module_locations: BTreeMap<ModulePath, Vec<EntryLocation>> = BTreeMap::new();
            for entry in self.entries.values() {
                if let Some(path) = &entry.module_path {
                    (module_locations.entry(path.clone()).or_default())
                        .push(entry.location.clone());
                }
            }
            self.module_locations = module_locations;
        }
        let module_versions = self.module_versions();
        for entry in self.entries.values_mut() {
            let imported = (entry.imports.iter())
                .map(|path| module_versions.get(path).copied())
                .collect();
            entry.version_hash = combined_version(entry.source_hash, imported);
        }
    }

    /// The version of each module the libraries hold, each after those it imports; one importing
    /// itself, through others, misses its own version there - its importers' compiles name the
    /// cycle.
    fn module_versions(&self) -> HashMap<ModulePath, u64> {
        let imports_of = |path: &ModulePath| {
            (self.module_entries(path))
                .flat_map(|module| module.imports.iter())
                .collect()
        };
        let (order, _) = producers_first(self.module_locations.keys(), imports_of);
        let mut versions = HashMap::new();
        for path in order {
            let files = (self.module_entries(path)).map(|module| {
                let imported = (module.imports.iter())
                    .map(|imported| versions.get(imported).copied())
                    .collect();
                combined_version(module.source_hash, imported)
            });
            if let Some(version) = version_of_module_files(files) {
                versions.insert(path.clone(), version);
            }
        }
        versions
    }

    /// Changes whenever an entry is added, replaced or removed, or its
    /// metadata changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn load_state(&self) -> LibraryLoad {
        self.load
    }

    /// Records that its folders have been read once: an entry missing now is not there.
    pub fn finish_loading(&mut self) {
        self.load = LibraryLoad::Loaded;
    }

    /// The entry of the id `id`; `None` when none has it (removed, or given another id by a
    /// hot-reload), or when two entries share it ([`Self::verify_ids`]).
    pub fn find(&self, id: &LibraryEntryId) -> Option<&LibraryEntry> {
        self.entries.get(self.ids.get(id)?)
    }

    /// The entry read from `location`, whether or not its id identifies it.
    pub fn entry_at(&self, location: &EntryLocation) -> Option<&LibraryEntry> {
        self.entries.get(location)
    }

    /// Why the file at `location` does not load; `None` when it does, or when the library has no
    /// file there. Its last good version, if any, is still its entry ([`Self::entry_at`]).
    pub fn load_error(&self, location: &EntryLocation) -> Option<&Error> {
        self.load_errors.get(location)
    }

    /// Every file that does not load, with why, sorted by where it is.
    pub fn load_errors(&self) -> impl Iterator<Item = (&EntryLocation, &Error)> {
        self.load_errors.iter()
    }

    /// Every entry its id identifies, sorted by id - not those sharing their id with another
    /// ([`Self::verify_ids`]); modules included, which the menus leave out.
    pub fn listed_entries(&self) -> impl Iterator<Item = &LibraryEntry> {
        (self.ids.values()).filter_map(|location| self.entries.get(location))
    }

    /// The module entries at `path`: the one an import of `path` resolves to, or the two files of
    /// one written once per dimension, whether or not another entry shares their id
    /// ([`Self::modules`]). Empty when no library holds it.
    pub fn module_entries(&self, path: &ModulePath) -> impl Iterator<Item = &LibraryEntry> {
        (self.module_locations.get(path).into_iter().flatten())
            .filter_map(|location| self.entries.get(location))
    }

    /// The version of the module at `path`, its files' together for one written once per
    /// dimension, so that an edit to either is a new version of its importers; `None` when no
    /// library holds it.
    pub fn module_version(&self, path: &ModulePath) -> Option<u64> {
        version_of_module_files(self.module_entries(path).map(LibraryEntry::version_hash))
    }

    /// The version of code outside the library - a file of the user's - whose source hashes to
    /// `source_hash` and which imports `imports`: as an entry's ([`LibraryEntry::version_hash`]),
    /// combined with the versions of the modules this library resolves them to.
    pub fn version_hash_importing(&self, source_hash: u64, imports: &[ModulePath]) -> u64 {
        VersionsBefore::default().version_hash_importing(source_hash, imports, self)
    }

    /// Errs naming the files of each id two entries share in one package: each of them refused,
    /// no reference finding any, until all but one are given another id.
    pub fn verify_ids(&self) -> Result<()> {
        let refused: Vec<Error> = (self.shared_ids.iter())
            .map(|(id, locations)| {
                let files: Vec<String> = (locations.iter())
                    .map(|location| self.described(location))
                    .collect();
                user_error!("{} entries are `{id}`: {}", files.len(), files.join(" and "))
                    .fix("give all of them but one another id, declared as `id` in it or in its `.clbmeta` sidecar: none of them is listed until then")
            })
            .collect();
        match Error::merged("some library entries share their id", refused) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// What an error names the entry at `location` as: its file's path, or the built-in scene.
    fn described(&self, location: &EntryLocation) -> String {
        match location {
            EntryLocation::BuiltIn { id } => format!("the built-in scene `{id}`"),
            EntryLocation::File { package, .. } => match self.root(*package) {
                Some(root) => (location.path_in(root)).map_or_else(
                    |_| location.to_string(),
                    |path| format!("'{}'", path.display()),
                ),
                None => format!("'{location}'"),
            },
        }
    }
}

#[cfg(test)]
mod tests;

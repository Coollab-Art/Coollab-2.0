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
//! scene's ([`SceneCopySource`]), a particle rule's or a module's - and the
//! built-in one, scenes defined in Rust. Each format declares the extensions
//! of its files and the files they read ([`Format::extensions`],
//! [`Format::reads`]), which the editor watches, with the sidecars beside
//! them; `read_file_changes` reads what a batch of their changes reaches.

mod entry_location;
#[cfg(not(target_arch = "wasm32"))]
mod file_changes;
mod import_index;
mod modules;
mod source;
mod spots;

pub use entry_location::EntryLocation;
#[cfg(not(target_arch = "wasm32"))]
pub use file_changes::{LibraryFileChange, read_file_changes};
pub use import_index::ImportIndex;
pub use modules::{LibraryModules, MODULES_FOLDER};
pub use source::{CopySource, Format, LoadableScene, ParsedSource, SceneCopySource};
pub use spots::{
    EntrySpot, GroupBox, IntrinsicRow, MainTab, ParticleBox, SecondaryTab, SpotPlace, TypeColumn,
    entry_spots, intrinsic_ui_node_spot, pack_spot, rule_spots, scene_spots,
};

use compiler::particles::ReflectedRule;
use compiler::{ModulePath, SharedModuleResolver};
use coollab_formats::{BrickText, BuiltInScene, ModuleText, ParticleRuleText, built_in_scenes};
use isf::IsfSource;
use scene_format::{EntryDeclaration, EntryMetadata, FileFormat, FileOnDisk};
use slots::{EntryId, Interface, LibraryEntryId, Package};
use source::hash_serialized;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, producers_first, user_error};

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
    /// Where the module of each path was read from: derived from `entries`, as `modules` is.
    module_locations: BTreeMap<ModulePath, EntryLocation>,
    /// What each entry's code imports - an invalid one's too, whose file failed to load, read
    /// again once one of them changes: a Brick lacking a module, until it is added. Kept as
    /// entries change; shared like `modules`, with code finding the importers of a changed module
    /// off the thread owning the library.
    imports: Arc<ImportIndex>,
    /// Where each library's files live. Needed to read an entry, and held
    /// here so that nothing further down the chain has to be told about it.
    roots: BTreeMap<Package, PathBuf>,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
}

/// A scene, a particle rule or a module read from a library: what a project
/// copies of it, its pins, which the menus show, and its metadata.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    /// Where it was read from: only what maps its file's events to it.
    location: EntryLocation,
    /// What identifies it: worked out from its location and its declaration
    /// ([`Self::derive_id`]) whenever they change.
    id: LibraryEntryId,
    /// Always loads: an entry whose interface does not is rejected.
    interface: Arc<Interface>,
    /// What the library read it from: what a project copies.
    source: CopySource<FileOnDisk>,
    /// A particle rule's reflection, made once as it is read, beside its
    /// interface: what the nodes menu tells of placing it.
    rule: Option<Arc<ReflectedRule>>,
    /// `source`'s, hashed once as it is read, off the thread that owns the
    /// library. The metadata is not in it: editing a sidecar makes no new
    /// version.
    source_hash: u64,
    /// The modules its code imports, which its version includes.
    imports: Vec<ModulePath>,
    /// Its path as a module, for a module entry.
    module_path: Option<ModulePath>,
    /// `source_hash`, combined with the versions of the modules it imports, transitively: worked
    /// out by the library, which knows them ([`SceneLibrary::derive_ids_modules_and_versions`]).
    version_hash: u64,
    /// What its file declares of itself, from the last time it was read.
    declared: EntryDeclaration,
    /// Its sidecar's, given by the library ([`SceneLibrary::set_sidecar`])
    /// and kept when the entry is read again.
    sidecar: Option<EntryDeclaration>,
    /// `declared` merged with `sidecar`, and where the menus list it, worked
    /// out again whenever the sidecar changes ([`Self::set_sidecar`]).
    declaration: EntryDeclaration,
    spots: Vec<EntrySpot>,
}

impl LibraryEntry {
    /// The entry of the file at `location` in the library at `root`, read with
    /// the files beside it it reads, without its sidecar; an error if its
    /// interface does not load, a Brick's imports resolved through `modules`,
    /// the library's ([`SceneLibrary::modules`]), with the modules it imports
    /// once known ([`InvalidEntry`]). Also what loaded differently than the
    /// file asked for.
    pub fn read(
        root: &Path,
        location: &EntryLocation,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let source = (location.path_in(root))
            .and_then(|path| CopySource::read(&path))
            .map_err(InvalidEntry::before_its_imports)?;
        Self::from_source(location, source, modules)
    }

    /// [`Self::read`] for a caller holding the fragment's text.
    pub fn read_isf_beside(
        root: &Path,
        location: &EntryLocation,
        fragment: &str,
    ) -> Result<(Self, Vec<Error>)> {
        let path = location.path_in(root)?;
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(internal_error!("'{}' names no file", path.display()));
        };
        let source = IsfSource::read_beside(folder, &name.to_string_lossy(), fragment)?;
        Ok(Self::from_source(
            location,
            CopySource::Scene(SceneCopySource::Isf(source)),
            &SharedModuleResolver::none(),
        )?)
    }

    /// The particle rule `text` at `location`, as reading its file gives it, for a caller holding
    /// the text; an error if it does not load.
    pub fn of_particle_rule(location: &EntryLocation, text: &str) -> Result<(Self, Vec<Error>)> {
        let source = CopySource::ParticleRule(ParticleRuleText {
            text: text.to_owned(),
        });
        Ok(Self::from_source(
            location,
            source,
            &SharedModuleResolver::none(),
        )?)
    }

    /// The Brick `text` at `location`, as reading its file gives it, for a
    /// caller holding the text, its imports resolved through `modules`; an
    /// error if it does not load, with its imports once known.
    pub fn of_brick(
        location: &EntryLocation,
        text: &str,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let source = CopySource::Scene(SceneCopySource::Brick(BrickText {
            text: text.to_owned(),
        }));
        Self::from_source(location, source, modules)
    }

    /// The module `text` at `location`, as reading its file gives it, for a
    /// caller holding the text; an error if `location` is outside `Modules/`.
    pub fn of_module(location: &EntryLocation, text: &str) -> Result<Self> {
        let source = CopySource::Module(ModuleText {
            text: Arc::from(text),
        });
        let (entry, _) = Self::from_source(location, source, &SharedModuleResolver::none())?;
        Ok(entry)
    }

    /// The entry listing the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Result<Self> {
        let (entry, _) = Self::from_source(
            &EntryLocation::built_in(scene),
            CopySource::Scene(SceneCopySource::BuiltIn(scene.source())),
            &SharedModuleResolver::none(),
        )
        .map_err(Error::from)
        .with_internal_context(|| format!("listing the built-in scene '{}'", scene.id))?;
        Ok(entry)
    }

    /// The entry at `location` holding `source`, its code parsed once, with no sidecar; an error
    /// if its interface does not load, or if `location` is outside `Modules/` for a module.
    fn from_source(
        location: &EntryLocation,
        source: CopySource<FileOnDisk>,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let module_path = match &source {
            CopySource::Module(_) => {
                Some((location.module_path()).map_err(InvalidEntry::before_its_imports)?)
            }
            CopySource::Scene(_) | CopySource::ParticleRule(_) => None,
        };
        let parsed = source.parsed().map_err(InvalidEntry::before_its_imports)?;
        let imports = (parsed.imported_modules()).map_err(InvalidEntry::before_its_imports)?;
        let invalid = |error: Error| InvalidEntry {
            error,
            imports: Some(imports.clone()),
        };
        let (interface, warnings, rule) = match &source {
            CopySource::ParticleRule(text) => {
                let (rule, interface) = text.reflect_with_interface().map_err(invalid)?;
                (interface, Vec::new(), Some(Arc::new(rule)))
            }
            CopySource::Scene(_) | CopySource::Module(_) => {
                let (interface, warnings) = parsed.interface(modules).map_err(invalid)?;
                (interface, warnings, None)
            }
        };
        let declared = parsed.declaration().map_err(invalid)?;
        let id = Self::derive_id(location, declared.id.as_ref()).map_err(invalid)?;
        let spots = entry_spots(rule.as_deref(), &interface, &declared.metadata);
        let source_hash = source.version_hash();
        let entry = Self {
            id,
            location: location.clone(),
            interface: Arc::new(interface),
            source_hash,
            imports,
            module_path,
            version_hash: source_hash,
            declaration: declared.clone(),
            declared,
            sidecar: None,
            spots,
            source,
            rule,
        };
        Ok((entry, warnings))
    }

    /// What identifies the entry at `location` declaring `declared_id`, in its file or its
    /// sidecar: a module's path under `Modules/`, since an import names it by its path
    /// ([`EntryLocation::module_path`]) - a module declaring an id is refused; else its declared
    /// id, else its file's name without the extension.
    pub fn derive_id(
        location: &EntryLocation,
        declared_id: Option<&EntryId>,
    ) -> Result<LibraryEntryId> {
        let package = location.package();
        if location.is_module() {
            if let Some(id) = declared_id {
                return Err(
                    user_error!("the module '{location}' declares the id `{id}`").fix(format!(
                        "remove its `id`: a module is named by its path under `{MODULES_FOLDER}/`, which its importers name"
                    )),
                );
            }
            let path = location.module_path()?;
            let ids = (path.segments().iter().skip(1))
                .map(EntryId::new)
                .collect::<Result<Vec<_>>>()?;
            return (LibraryEntryId::of_module(package, ids))
                .with_internal_context(|| format!("the module '{location}' has an empty path"));
        }
        let id = match declared_id {
            Some(id) => id.clone(),
            None => {
                let stem = (location.file_stem())
                    .with_internal_context(|| format!("'{location}' declares no id"))?;
                EntryId::new(stem)
                    .with_context(|| format!("the name of '{location}'"))
                    .fix("rename the file, or declare an `id` in it or in its `.clbmeta` sidecar")?
            }
        };
        Ok(LibraryEntryId::new(package, id))
    }

    pub fn id(&self) -> &LibraryEntryId {
        &self.id
    }

    pub fn location(&self) -> &EntryLocation {
        &self.location
    }

    /// What a menu lists it as: the name it declares, else its
    /// file's name without the extension, else its id.
    pub fn display_name(&self) -> &str {
        (self.declaration.name.as_deref())
            .or_else(|| self.location.file_stem())
            .or_else(|| self.id.path().last().map(EntryId::as_str))
            .unwrap_or_default()
    }

    /// The rule it holds, reflected; `None` for a scene.
    pub fn rule(&self) -> Option<&Arc<ReflectedRule>> {
        self.rule.as_ref()
    }

    pub fn interface(&self) -> &Arc<Interface> {
        &self.interface
    }

    /// What a project copies of it.
    pub fn source(&self) -> &CopySource<FileOnDisk> {
        &self.source
    }

    /// What tells a version of it from another: its source's
    /// [`CopySource::version_hash`], combined with the versions of the
    /// modules it imports, theirs included, so an edit to one of them is a
    /// new version of every entry importing it (`312-Project Copy Dependencies.md`).
    pub fn version_hash(&self) -> u64 {
        self.version_hash
    }

    /// The modules its code imports.
    pub fn imports(&self) -> &[ModulePath] {
        &self.imports
    }

    /// What its file says of itself, merged with its sidecar: what a project keeps of it.
    pub fn metadata(&self) -> &EntryMetadata {
        &self.declaration.metadata
    }

    /// Where the menus list it.
    pub fn spots(&self) -> &[EntrySpot] {
        &self.spots
    }

    /// Gives it `sidecar`, and works out its declaration, its id and its spots again; an error,
    /// changing nothing, for an id it cannot declare ([`Self::derive_id`]).
    fn set_sidecar(&mut self, sidecar: Option<EntryDeclaration>) -> Result<()> {
        let declaration = self.declared.merged_with(sidecar.as_ref());
        self.id = Self::derive_id(&self.location, declaration.id.as_ref())?;
        self.spots = entry_spots(self.rule.as_deref(), &self.interface, &declaration.metadata);
        self.declaration = declaration;
        self.sidecar = sidecar;
        Ok(())
    }

    /// For a module entry: its path as a module, and its text.
    pub fn module(&self) -> Option<(&ModulePath, &Arc<str>)> {
        let (CopySource::Module(module), Some(path)) = (&self.source, &self.module_path) else {
            return None;
        };
        Some((path, &module.text))
    }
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
    /// modules its code now imports ([`InvalidEntry::imports`]), whose changes read it again, in
    /// place of what it imported before ([`ImportIndex`]). `None` when it failed before they were
    /// known: what it imported before is forgotten.
    Invalid {
        location: EntryLocation,
        imports: Option<Vec<ModulePath>>,
    },
}

/// Why an entry failed to load ([`LibraryEntry::read`]), and the modules its code imports: what
/// [`LibraryChange::Invalid`] keeps.
#[derive(Debug, Clone)]
pub struct InvalidEntry {
    pub error: Error,
    /// `None` when it failed before they were known: its file unread, its code not parsed.
    pub imports: Option<Vec<ModulePath>>,
}

impl InvalidEntry {
    /// One failing for `error` before its imports were known.
    fn before_its_imports(error: Error) -> Self {
        Self {
            error,
            imports: None,
        }
    }
}

impl From<InvalidEntry> for Error {
    fn from(invalid: InvalidEntry) -> Self {
        invalid.error
    }
}

/// The versions a batch of changes moved ([`SceneLibrary::apply`]), as they were just before it:
/// each entry's and each module's whose version changed, `None` for one the library lacked - one
/// whose id changed, or a module added. Empty for a batch changing no version: a sidecar
/// changing only the metadata.
#[derive(Debug, Default)]
pub struct VersionsBefore {
    entries: BTreeMap<LibraryEntryId, Option<u64>>,
    modules: BTreeMap<ModulePath, Option<u64>>,
}

impl VersionsBefore {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.modules.is_empty()
    }

    /// The version the entry of `id` had just before the batch: `library`'s, after it, unless
    /// the batch moved it.
    pub fn entry_version(&self, id: &LibraryEntryId, library: &SceneLibrary) -> Option<u64> {
        match self.entries.get(id) {
            Some(before) => *before,
            None => library.find(id).map(LibraryEntry::version_hash),
        }
    }

    /// [`SceneLibrary::version_hash_importing`], as it was just before the batch.
    pub fn version_hash_importing(
        &self,
        source_hash: u64,
        imports: &[ModulePath],
        library: &SceneLibrary,
    ) -> u64 {
        let imported = (imports.iter())
            .map(|path| match self.modules.get(path) {
                Some(before) => *before,
                None => library.module_entry(path).map(LibraryEntry::version_hash),
            })
            .collect();
        combined_version(source_hash, imported)
    }
}

/// Each entry's version by its id, and each module's by its path: what a batch compares.
struct Versions {
    entries: BTreeMap<LibraryEntryId, u64>,
    modules: BTreeMap<ModulePath, u64>,
}

impl Versions {
    /// What moved from `self` to `now`, as it was in `self`.
    fn moved_to(self, now: Versions) -> VersionsBefore {
        VersionsBefore {
            entries: moved(self.entries, now.entries),
            modules: moved(self.modules, now.modules),
        }
    }
}

/// The keys of `before` and `after` whose values differ, each with its value in `before`.
fn moved<Key: Ord>(
    before: BTreeMap<Key, u64>,
    mut after: BTreeMap<Key, u64>,
) -> BTreeMap<Key, Option<u64>> {
    let mut moved = BTreeMap::new();
    for (key, version) in before {
        if after.remove(&key) != Some(version) {
            moved.insert(key, Some(version));
        }
    }
    moved.extend(after.into_keys().map(|key| (key, None)));
    moved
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
            roots: BTreeMap::from([(Package::Coollab, shipped_root.into())]),
            revision: 0,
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
    /// ids, the modules and the versions they change once for all of them. An
    /// invalid entry changes neither its version nor the revision. Returns the versions it moved,
    /// as they were.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = LibraryChange>) -> VersionsBefore {
        // Taken before the first change that changes something.
        let mut before: Option<Versions> = None;
        let mut is_module_changed = false;
        for change in changes {
            match change {
                LibraryChange::Upsert(entry) => {
                    self.record_imports(&entry.location, entry.imports(), false);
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
                LibraryChange::Invalid { location, imports } => {
                    self.record_imports(&location, &imports.unwrap_or_default(), true);
                }
            }
        }
        let Some(before) = before else {
            return VersionsBefore::default();
        };
        self.revision += 1;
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
            modules: (self.module_locations.iter())
                .filter_map(|(path, location)| Some((path.clone(), version(location)?)))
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
            self.module_locations = (self.entries.values())
                .filter_map(|entry| Some((entry.module_path.clone()?, entry.location.clone())))
                .collect();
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
            (self.module_entry(path))
                .map(|module| module.imports.iter().collect())
                .unwrap_or_default()
        };
        let (order, _) = producers_first(self.module_locations.keys(), imports_of);
        let mut versions = HashMap::new();
        for path in order {
            let Some(module) = self.module_entry(path) else {
                continue;
            };
            let imported = (module.imports.iter())
                .map(|imported| versions.get(imported).copied())
                .collect();
            versions.insert(path.clone(), combined_version(module.source_hash, imported));
        }
        versions
    }

    /// Changes whenever an entry is added, replaced or removed, or its
    /// metadata changes.
    pub fn revision(&self) -> u64 {
        self.revision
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

    /// Every entry its id identifies, sorted by id - not those sharing their id with another
    /// ([`Self::verify_ids`]); modules included, which the menus leave out.
    pub fn listed_entries(&self) -> impl Iterator<Item = &LibraryEntry> {
        (self.ids.values()).filter_map(|location| self.entries.get(location))
    }

    /// The module entry at `path`: the one an import of `path` resolves to, whether or not
    /// another entry shares its id ([`Self::modules`]). `None` when no library holds it.
    pub fn module_entry(&self, path: &ModulePath) -> Option<&LibraryEntry> {
        self.entries.get(self.module_locations.get(path)?)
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

/// `source_hash`, alone for code importing nothing, else with the versions of the modules it
/// imports, `None` for one missing.
fn combined_version(source_hash: u64, imported: Vec<Option<u64>>) -> u64 {
    if imported.is_empty() {
        source_hash
    } else {
        hash_serialized(&(source_hash, imported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::ModuleResolver;
    use runtime::operations::prelude::DataType;
    use scene_format::read_sidecar_of;
    use std::collections::BTreeSet;

    const GENERATOR_ISF: &str = r#"/*
{
  "DESCRIPTION": "test",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// Declares an audio input, for which the compiler declares no pin, and an
    /// image one, which it does.
    const POST_PROCESS_ISF: &str = r#"/*
{
  "DESCRIPTION": "modifier",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "sound", "TYPE": "audio" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = vec4(0.0); }
"#;

    /// The file at `path` in the shipped library.
    fn shipped(path: &str) -> EntryLocation {
        EntryLocation::File {
            package: Package::Coollab,
            path: path.into(),
        }
    }

    /// The file at `path` in the user's library.
    fn user(path: &str) -> EntryLocation {
        EntryLocation::File {
            package: Package::User,
            path: path.into(),
        }
    }

    fn id(reference: &str) -> LibraryEntryId {
        reference.parse().unwrap()
    }

    fn library() -> SceneLibrary {
        SceneLibrary::new("nodes").unwrap()
    }

    /// A Brick computing a number.
    const NUMBER_BRICK: &str = r#"
```json5
{outputs: [{id: "main", type: {value_type: "Number"}}]}
```

```wgsl
fn main() -> f32 { return 1.0; }
```
"#;

    fn add_brick_text(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) {
        let (entry, _) =
            LibraryEntry::of_brick(location, text, &SharedModuleResolver::none()).unwrap();
        lib.add_or_replace_entry(entry);
    }

    /// Two entries of one id in one package are both refused, whatever their formats and
    /// folders, a built-in scene included, until one of them goes.
    #[test]
    fn two_entries_of_one_id_are_refused_both() {
        let mut lib = library();
        add_brick_text(&mut lib, &shipped("Bricks/Disk.clbbrick"), NUMBER_BRICK);
        assert!(lib.find(&id("coollab::Disk")).is_some());
        assert!(lib.verify_ids().is_ok());
        lib.add_or_replace_isf(&shipped("ISF/Disk.fs"), GENERATOR_ISF.into())
            .unwrap();
        assert!(lib.find(&id("coollab::Disk")).is_none());
        assert!(lib.verify_ids().is_err());
        assert!(
            lib.listed_entries()
                .all(|entry| entry.id() != &id("coollab::Disk"))
        );
        lib.remove_entry(&shipped("ISF/Disk.fs"));
        assert!(lib.find(&id("coollab::Disk")).is_some());
        assert!(lib.verify_ids().is_ok());

        let sort = id("coollab::table.sort");
        assert!(lib.find(&sort).is_some());
        add_brick_text(
            &mut lib,
            &shipped("Bricks/Sort.clbbrick"),
            &NUMBER_BRICK.replace("{outputs", "{id: 'table.sort', outputs"),
        );
        assert!(
            lib.find(&sort).is_none(),
            "a built-in scene's id is refused too"
        );
        assert!(lib.verify_ids().is_err());
    }

    /// An entry declaring its id is found by it wherever its file is, renamed or moved: an id
    /// declared by its file or by its sidecar.
    #[test]
    fn an_entry_is_found_by_its_declared_id_after_its_file_moves() {
        let mut lib = library();
        let brick = NUMBER_BRICK.replace("{outputs", "{id: 'Round', outputs");
        add_brick_text(&mut lib, &shipped("Bricks/Disk.clbbrick"), &brick);
        assert!(lib.find(&id("coollab::Disk")).is_none());
        let version = lib.find(&id("coollab::Round")).unwrap().version_hash();
        lib.remove_entry(&shipped("Bricks/Disk.clbbrick"));
        add_brick_text(&mut lib, &shipped("Shapes/Circle.clbbrick"), &brick);
        assert_eq!(
            lib.find(&id("coollab::Round")).unwrap().version_hash(),
            version
        );

        let isf = shipped("ISF/soft.fs");
        lib.add_or_replace_isf(&isf, GENERATOR_ISF.into()).unwrap();
        assert!(lib.find(&id("coollab::soft")).is_some());
        let sidecar = EntryDeclaration {
            id: Some(EntryId::new("Soft Blur").unwrap()),
            ..EntryDeclaration::default()
        };
        lib.set_sidecar(&isf, Some(sidecar));
        assert!(lib.find(&id("coollab::soft")).is_none());
        assert_eq!(
            lib.find(&id("coollab::Soft Blur")).unwrap().location(),
            &isf
        );
    }

    /// An entry is identified by the id it declares, else by its file's name without the
    /// extension, at any depth; a module by its path under `Modules/`, which reads back as it is
    /// written, an id it declares refused.
    #[test]
    fn an_id_is_the_declared_one_else_the_file_name_and_a_module_s_its_path() {
        let location = shipped("ISF/Blurs/Soft Blur.fs");
        let derived = |location: &EntryLocation, declared: Option<&str>| {
            let declared = declared.map(|id| EntryId::new(id).unwrap());
            LibraryEntry::derive_id(location, declared.as_ref())
        };
        assert_eq!(derived(&location, None).unwrap(), id("coollab::Soft Blur"));
        assert_eq!(
            derived(&location, Some("Blur")).unwrap(),
            id("coollab::Blur")
        );
        let module = shipped("Modules/noise/value.wgsl");
        let module_id = derived(&module, None).unwrap();
        assert_eq!(module_id.to_string(), "coollab::noise::value");
        assert_eq!(
            module_id.to_string().parse::<LibraryEntryId>().unwrap(),
            module_id
        );
        assert!(derived(&module, Some("Noise")).is_err());
    }

    /// A batch answers the versions it moved as they were just before it: an edited module's
    /// importer's, an added entry's as absent; one moving nothing answers none.
    #[test]
    fn a_batch_answers_the_versions_it_moved() {
        let (mut lib, brick) = library_of_modules();
        let tinted = lib.entry_at(&brick).unwrap().id().clone();
        let before = lib.find(&tinted).unwrap().version_hash();
        let edited =
            LibraryEntry::of_module(&shipped("Modules/base.wgsl"), &BASE.replace("0.25", "0.75"))
                .unwrap();
        let moved = lib.apply([LibraryChange::Upsert(Box::new(edited.clone()))]);
        assert_eq!(moved.entry_version(&tinted, &lib), Some(before));
        assert_ne!(lib.find(&tinted).unwrap().version_hash(), before);

        let (generator, _) =
            LibraryEntry::read_isf_beside(Path::new("nodes"), &shipped("node.fs"), GENERATOR_ISF)
                .unwrap();
        let moved = lib.apply([LibraryChange::Upsert(Box::new(generator))]);
        assert_eq!(moved.entry_version(&id("coollab::node"), &lib), None);
        assert!(
            lib.apply([LibraryChange::Upsert(Box::new(edited))])
                .is_empty()
        );
    }

    /// A `name` is what the menus show, else the file's name: never part of the version.
    #[test]
    fn a_name_changes_the_display_name_and_not_the_version() {
        let mut lib = library();
        let isf = shipped("ISF/soft.fs");
        lib.add_or_replace_isf(&isf, GENERATOR_ISF.into()).unwrap();
        let entry = lib.entry_at(&isf).unwrap();
        assert_eq!(entry.display_name(), "soft");
        let version = entry.version_hash();
        lib.set_sidecar(
            &isf,
            Some(EntryDeclaration {
                name: Some("Soft Blur".to_owned()),
                ..EntryDeclaration::default()
            }),
        );
        let entry = lib.entry_at(&isf).unwrap();
        assert_eq!(entry.display_name(), "Soft Blur");
        assert_eq!(entry.id(), &id("coollab::soft"));
        assert_eq!(entry.version_hash(), version);
    }

    /// An entry's inputs *are* the slots its format declares, so an input the
    /// format gives no slot to is simply absent - there is no second list
    /// filtering it out.
    #[test]
    fn an_entrys_inputs_are_its_interfaces() {
        let mut lib = library();
        let location = shipped("post.fs");
        lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
            .unwrap();

        let inputs = &lib.find(&id("coollab::post")).unwrap().interface().inputs;
        let ids: Vec<&str> = inputs
            .iter()
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(ids, vec!["input_image", "render_size"]);
        assert_eq!(
            Some(&inputs[0].contract.slot_type()),
            DataType::COLOR_IMAGE.as_slot()
        );
    }

    #[test]
    fn add_then_find_returns_the_entry() {
        let mut lib = library();
        let location = shipped("generator.fs");
        lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
            .unwrap();
        assert_eq!(
            lib.find(&id("coollab::generator")).unwrap().location(),
            &location
        );
        assert_eq!(
            (lib.listed_entries())
                .filter(|entry| entry.location() == &location)
                .count(),
            1
        );
    }

    #[test]
    fn replacing_an_entry_replaces_its_scene() {
        let mut lib = library();
        let location = shipped("node.fs");
        lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
            .unwrap();
        // Its render size alone.
        assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 1);

        lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 2);
        assert_eq!(
            (lib.listed_entries())
                .filter(|entry| entry.location() == &location)
                .count(),
            1,
            "replaced, not duplicated"
        );
    }

    /// A shader saved mid-edit must be rejected rather than listed as an
    /// entry with no pins, which the editor would draw and the user would wire up.
    #[test]
    fn an_entry_that_does_not_parse_is_rejected() {
        let mut lib = library();
        let location = shipped("broken.fs");
        assert!(
            lib.add_or_replace_isf(&location, "not an ISF".into())
                .is_err()
        );
        assert!(lib.entry_at(&location).is_none());
    }

    /// A reload parses off the UI thread and inserts on it: inserting what
    /// the library already has - a save that changed nothing - must not
    /// change the revision, which would recompile the preview.
    #[test]
    fn inserting_an_entry_of_the_same_content_changes_nothing() {
        let mut lib = library();
        let location = shipped("node.fs");
        lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
            .unwrap();
        let revision = lib.revision();

        let root = lib.root(Package::Coollab).unwrap();
        let (same, _) = LibraryEntry::read_isf_beside(root, &location, GENERATOR_ISF).unwrap();
        lib.add_or_replace_entry(same);
        assert_eq!(lib.revision(), revision);

        let root = lib.root(Package::Coollab).unwrap();
        let (changed, _) =
            LibraryEntry::read_isf_beside(root, &location, POST_PROCESS_ISF).unwrap();
        lib.add_or_replace_entry(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 2);
    }

    #[test]
    fn remove_entry_clears_from_library() {
        let mut lib = library();
        let location = shipped("node.fs");
        lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
            .unwrap();
        lib.remove_entry(&location);
        assert!(lib.entry_at(&location).is_none());
        assert!(lib.find(&id("coollab::node")).is_none());
    }

    #[test]
    fn removing_an_unknown_entry_keeps_the_revision() {
        let mut lib = library();
        lib.add_or_replace_isf(&shipped("node.fs"), GENERATOR_ISF.into())
            .unwrap();
        let revision = lib.revision();
        lib.remove_entry(&shipped("missing.fs"));
        assert_eq!(lib.revision(), revision);
    }

    /// A library lists the built-in scenes from the start, by their labels, in the package
    /// `coollab`, and a project's copy of one reads no file.
    #[test]
    fn a_library_lists_the_built_in_scenes() {
        let lib = library();
        for scene in built_in_scenes() {
            let entry = lib.find(&scene.entry_id().unwrap()).unwrap();
            assert_eq!(entry.id().package, Package::Coollab);
            assert_eq!(entry.display_name(), scene.label);
            assert_eq!(entry.source().files_by_name().count(), 0);
        }
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        assert!(library().find(&id("coollab::missing")).is_none());
    }

    #[test]
    fn entries_are_listed_by_id() {
        let mut lib = library();
        for path in ["zebra.fs", "Blurs/box.fs", "alpha.fs"] {
            lib.add_or_replace_isf(&shipped(path), GENERATOR_ISF.into())
                .unwrap();
        }
        let files: Vec<String> = (lib.listed_entries())
            .filter(|entry| matches!(entry.location(), EntryLocation::File { .. }))
            .map(|entry| entry.id().to_string())
            .collect();
        assert_eq!(files, ["coollab::alpha", "coollab::box", "coollab::zebra"]);
    }

    fn shown(lib: &SceneLibrary) -> Vec<LibraryEntryId> {
        lib.listed_entries()
            .map(|entry| entry.id().clone())
            .collect()
    }

    /// Nothing shadows anything: the user's entry and the shipped one of one id are both
    /// listed, each in its package, whatever order they arrive in, and removing one leaves the
    /// other.
    #[test]
    fn a_user_entry_and_a_shipped_one_of_one_id_are_both_listed() {
        let shipped_location = shipped("node.fs");
        let user_location = user("node.fs");
        for user_first in [false, true] {
            let mut lib = library().with_user_root("user");
            let order = if user_first {
                [&user_location, &shipped_location]
            } else {
                [&shipped_location, &user_location]
            };
            for location in order {
                lib.add_or_replace_isf(location, GENERATOR_ISF.into())
                    .unwrap();
            }
            assert!(shown(&lib).contains(&id("user::node")));
            assert!(shown(&lib).contains(&id("coollab::node")));
            assert!(lib.verify_ids().is_ok());

            lib.remove_entry(&user_location);
            assert!(shown(&lib).contains(&id("coollab::node")));
            assert!(lib.find(&id("user::node")).is_none());
        }
    }

    /// A Brick of a parameter `p` computing a colour, its code `wgsl`.
    fn brick_of(wgsl: &str) -> String {
        format!(
            r#"
```json5
{{
    parameter: {{id: "p", type: "Position2D"}},
    outputs: [{{id: "main", type: {{value_type: "Color", with_alpha: true}}, space: "LinearSrgb", alpha: "Premultiplied"}}],
}}
```

```wgsl
{wgsl}
```
"#
        )
    }

    const TINTED: &str =
        "import coollab::colors::tinted;\nfn main(p: vec2f) -> vec4f { return tinted(p.x); }";
    const COLORS: &str =
        "import coollab::base::base;\nfn tinted(x: f32) -> vec4f { return base() * x; }";
    const BASE: &str = "fn base() -> vec4f { return vec4f(1.0, 0.5, 0.25, 1.0); }";

    fn add_module(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) {
        lib.add_or_replace_entry(LibraryEntry::of_module(location, text).unwrap());
    }

    fn add_brick(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) -> Result<()> {
        let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
        let (entry, _) = LibraryEntry::of_brick(location, text, &modules)?;
        lib.add_or_replace_entry(entry);
        Ok(())
    }

    /// The library of a Brick importing `coollab::colors`, which imports
    /// `coollab::base`.
    fn library_of_modules() -> (SceneLibrary, EntryLocation) {
        let mut lib = library();
        add_module(&mut lib, &shipped("Modules/colors.wgsl"), COLORS);
        add_module(&mut lib, &shipped("Modules/base.wgsl"), BASE);
        let brick = shipped("Tinted.clbbrick");
        add_brick(&mut lib, &brick, &brick_of(TINTED)).unwrap();
        (lib, brick)
    }

    /// A Brick's code is verified with its imports resolved through the
    /// library's modules: refused where no module is there, read where one
    /// is, and its graph compiles.
    #[test]
    fn a_brick_importing_a_library_module_compiles() {
        let mut empty = library();
        assert!(add_brick(&mut empty, &shipped("Tinted.clbbrick"), &brick_of(TINTED)).is_err());

        let (lib, brick) = library_of_modules();
        let CopySource::Scene(SceneCopySource::Brick(text)) =
            lib.entry_at(&brick).unwrap().source()
        else {
            panic!("not a Brick");
        };
        let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
        let scene_format::Linkage::Inlined(graph) =
            text.load_with("tinted", &modules).unwrap().linkage
        else {
            panic!("a Brick is inlined");
        };
        let tasks = tasks::Tasks::new(tasks::Config {
            worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
            ..tasks::Config::default()
        })
        .unwrap();
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        compiled.unwrap();
    }

    /// A module's edit is a new version of every entry importing it, through
    /// any module between them, and of nothing else.
    #[test]
    fn a_module_edit_gives_its_importers_new_versions() {
        let (mut lib, brick) = library_of_modules();
        let other = shipped("node.fs");
        lib.add_or_replace_isf(&other, GENERATOR_ISF.into())
            .unwrap();
        let version =
            |lib: &SceneLibrary, at: &EntryLocation| lib.entry_at(at).unwrap().version_hash();
        let colors = shipped("Modules/colors.wgsl");
        let before = [
            version(&lib, &brick),
            version(&lib, &colors),
            version(&lib, &other),
        ];

        add_module(
            &mut lib,
            &shipped("Modules/base.wgsl"),
            &BASE.replace("0.25", "0.75"),
        );
        assert_ne!(version(&lib, &brick), before[0]);
        assert_ne!(version(&lib, &colors), before[1]);
        assert_eq!(version(&lib, &other), before[2]);
    }

    fn module_path(path: &str) -> ModulePath {
        path.parse().unwrap()
    }

    /// The importers of a module are the entries whose imports reach it, through another module
    /// or invalid for lack of one - what it imported while invalid forgotten once it
    /// loads. An entry importing none of them is never listed.
    #[test]
    fn the_importers_of_a_module_are_the_entries_reaching_it() {
        let (mut lib, brick) = library_of_modules();
        let colors = shipped("Modules/colors.wgsl");
        add_brick(
            &mut lib,
            &shipped("Plain.clbbrick"),
            &brick_of("fn main(p: vec2f) -> vec4f { return vec4f(p.x); }"),
        )
        .unwrap();
        let lacking = shipped("Lacking.clbbrick");
        let lacking_text = brick_of(
            r"import coollab::base::base;
import coollab::extra::extra;
fn main(p: vec2f) -> vec4f { return base() * extra(); }",
        );
        let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
        let invalid = LibraryEntry::of_brick(&lacking, &lacking_text, &modules).unwrap_err();
        // A module that never loaded passes the walk on to what imports it.
        let broken = shipped("Modules/broken.wgsl");
        let through_broken = shipped("ThroughBroken.clbbrick");
        lib.apply([
            LibraryChange::Invalid {
                location: lacking.clone(),
                imports: invalid.imports,
            },
            LibraryChange::Invalid {
                location: broken.clone(),
                imports: Some(vec![module_path("coollab::base")]),
            },
            LibraryChange::Invalid {
                location: through_broken.clone(),
                imports: Some(vec![module_path("coollab::broken")]),
            },
        ]);

        let index = lib.import_index();
        assert_eq!(
            index.importers_of(&[module_path("coollab::base")]),
            BTreeSet::from([
                brick.clone(),
                colors.clone(),
                lacking.clone(),
                broken,
                through_broken
            ])
        );
        assert_eq!(
            index.importers_of(&[module_path("coollab::colors")]),
            BTreeSet::from([brick])
        );
        let extra = module_path("coollab::extra");
        assert_eq!(
            index.importers_of(std::slice::from_ref(&extra)),
            BTreeSet::from([lacking.clone()])
        );

        // Fixed by importing it no more: what it imported while invalid is forgotten.
        add_brick(&mut lib, &lacking, &brick_of(TINTED)).unwrap();
        assert!(lib.import_index().importers_of(&[extra]).is_empty());
    }

    /// A batch of changes works out the versions once all of them are made: a Brick added before
    /// the modules it imports, in one batch, has the version it has added after them.
    #[test]
    fn a_batch_derives_the_versions_of_all_its_changes() {
        let (expected, brick) = library_of_modules();
        let entry = |path: &str| expected.entry_at(&shipped(path)).unwrap().clone();
        let mut lib = library();
        lib.apply([
            LibraryChange::Upsert(Box::new(entry("Tinted.clbbrick"))),
            LibraryChange::Upsert(Box::new(entry("Modules/colors.wgsl"))),
            LibraryChange::Upsert(Box::new(entry("Modules/base.wgsl"))),
        ]);
        let version = |lib: &SceneLibrary| lib.entry_at(&brick).unwrap().version_hash();
        assert_eq!(version(&lib), version(&expected));
        assert!(lib.module_entry(&module_path("coollab::base")).is_some());
    }

    /// A module is named by its path in its library's `Modules/`, in snake_case, its package its
    /// library's: `Modules/random.wgsl` of the shipped library is `coollab::random`, which an
    /// import resolves to.
    #[test]
    fn a_module_is_named_from_its_librarys_modules_folder() {
        assert!(LibraryEntry::of_module(&shipped("Shapes/colors.wgsl"), BASE).is_err());
        assert!(LibraryEntry::of_module(&shipped("Modules/Colors.wgsl"), BASE).is_err());
        let mut lib = library().with_user_root("user");
        add_module(&mut lib, &shipped("Modules/random.wgsl"), BASE);
        add_module(&mut lib, &shipped("Modules/noise/value.wgsl"), BASE);
        add_module(&mut lib, &user("Modules/random.wgsl"), COLORS);
        for (path, text) in [
            ("coollab::random", BASE),
            ("coollab::noise::value", BASE),
            ("user::random", COLORS),
        ] {
            let resolved = lib.modules().resolve(&module_path(path)).unwrap();
            assert_eq!(resolved.map(|module| module.wgsl).as_deref(), Some(text));
            let entry = lib.module_entry(&module_path(path)).unwrap();
            assert_eq!(entry.id().to_string(), path);
        }
    }

    /// A particle rule file is an entry like a scene's, its pins its inputs
    /// and its `drive_<role>` toggles.
    #[test]
    fn a_particle_rule_file_is_an_entry() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let rule = r#"
```json5
{ inputs: [{id: "strength", type: {value_type: "Number"}, default: 1}] }
```

```wgsl
struct EvolveIn { velocity: Vec }
struct EvolveOut { velocity: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.velocity * strength()); }
```
"#;
        std::fs::write(folder.join("damp.clbparticlerule"), rule).unwrap();
        let location = shipped("damp.clbparticlerule");
        let (entry, _) =
            LibraryEntry::read(root.path(), &location, &SharedModuleResolver::none()).unwrap();
        assert_eq!(
            entry.source().entry_kind(),
            Some(coollab_formats::EntryKind::Rule)
        );
        let inputs: Vec<&str> = (entry.interface().inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(inputs, ["strength", "drive_velocity"]);
    }

    /// An edited vertex shader is a new version of its scene, so a project's
    /// copy of it offers the update.
    #[test]
    fn the_version_hash_covers_the_vertex_shader() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let location = shipped("a.fs");
        let hash = || {
            let (entry, _) =
                LibraryEntry::read_isf_beside(root.path(), &location, GENERATOR_ISF).unwrap();
            entry.version_hash()
        };
        let without = hash();
        std::fs::write(folder.join("a.vs"), "void main() {}").unwrap();
        let with = hash();
        std::fs::write(folder.join("a.vs"), "void main() { }").unwrap();
        assert_ne!(with, without);
        assert_ne!(hash(), with);
    }

    /// A sidecar adds to what an ISF says of itself, and gives an image,
    /// which says nothing, metadata of its own.
    #[test]
    fn a_sidecar_adds_to_what_the_file_declares() {
        let root = tempfile::tempdir().unwrap();
        let isf = r#"/*{ "DESCRIPTION": "Softens", "CATEGORIES": ["Blur"], "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#;
        std::fs::write(root.path().join("soft.fs"), isf).unwrap();
        std::fs::write(
            root.path().join("soft.fs.clbmeta"),
            "{ categories: ['Mine'], keywords: ['smooth'] }",
        )
        .unwrap();
        let mut lib = SceneLibrary::new(root.path()).unwrap();
        let read = |lib: &mut SceneLibrary, name: &str| {
            let (entry, _) =
                LibraryEntry::read(root.path(), &shipped(name), &SharedModuleResolver::none())
                    .unwrap();
            lib.add_or_replace_entry(entry);
            let sidecar = read_sidecar_of(&root.path().join(name)).unwrap();
            lib.set_sidecar(&shipped(name), sidecar);
            lib.entry_at(&shipped(name)).unwrap().metadata().clone()
        };
        let metadata = read(&mut lib, "soft.fs");
        assert!(metadata.categories.iter().eq(["Blur", "Mine"]));
        assert!(metadata.keywords.iter().eq(["smooth"]));
        assert_eq!(metadata.description.as_deref(), Some("Softens"));

        // Only hashed, never decoded, while it is read.
        std::fs::write(root.path().join("logo.png"), "pixels").unwrap();
        std::fs::write(
            root.path().join("logo.png.clbmeta"),
            "{ categories: ['Logos'] }",
        )
        .unwrap();
        assert!(read(&mut lib, "logo.png").categories.iter().eq(["Logos"]));
    }

    /// A sidecar is no part of what the entry is: setting it changes the
    /// metadata, and neither its version nor its pins.
    #[test]
    fn a_new_sidecar_changes_the_metadata_and_not_the_version() {
        let mut lib = library();
        let location = shipped("node.fs");
        lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
            .unwrap();
        let version = lib.entry_at(&location).unwrap().version_hash();
        let revision = lib.revision();
        let keywords =
            |lib: &SceneLibrary| lib.entry_at(&location).unwrap().metadata().keywords.clone();

        let sidecar = EntryDeclaration {
            metadata: EntryMetadata {
                keywords: BTreeSet::from(["glow".to_owned()]),
                ..EntryMetadata::default()
            },
            ..EntryDeclaration::default()
        };
        lib.set_sidecar(&location, Some(sidecar.clone()));
        assert!(keywords(&lib).iter().eq(["glow"]));
        assert_eq!(lib.entry_at(&location).unwrap().version_hash(), version);
        assert_ne!(lib.revision(), revision);

        let revision = lib.revision();
        lib.set_sidecar(&location, Some(sidecar));
        assert_eq!(lib.revision(), revision, "the same sidecar changes nothing");

        lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
            .unwrap();
        assert!(
            keywords(&lib).iter().eq(["glow"]),
            "a new version keeps the sidecar"
        );
    }
}

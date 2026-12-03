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
//! library's packages (`modules`). See `214-Scene Formats.md` and
//! `224-Scenes as Called Functions.md`.
//!
//! [`CopySource`] is the closed set of formats Coollab reads files of - a
//! scene's ([`SceneCopySource`]), a particle rule's or a module's - and the
//! built-in one, scenes defined in Rust. Each format declares the extensions
//! of its files and the files they read ([`Format::extensions`],
//! [`Format::reads`]), which the editor watches, with the sidecars beside
//! them; `read_file_changes` reads what a batch of their changes reaches.

#[cfg(not(target_arch = "wasm32"))]
mod file_changes;
mod import_index;
mod modules;
mod source;
mod spots;

#[cfg(not(target_arch = "wasm32"))]
pub use file_changes::{LibraryFileChange, read_file_changes};
pub use import_index::ImportIndex;
pub use modules::{HeldModule, LibraryModules, MODULES_FOLDER, USER_PACKAGE};
pub use source::{CopySource, Format, LoadableScene, SceneCopySource};
pub use spots::{
    EntrySpot, GroupBox, IntrinsicRow, MainTab, ParticleBox, SecondaryTab, SpotPlace, TypeColumn,
    entry_spots, intrinsic_ui_node_spot, pack_spot, rule_spots, scene_spots,
};

use compiler::particles::ReflectedRule;
use compiler::{ModulePath, SharedModuleResolver};
use coollab_formats::{BrickText, BuiltInScene, ModuleText, ParticleRuleText, built_in_scenes};
use isf::IsfSource;
use scene_format::{EntryMetadata, FileFormat, FileOnDisk};
use slots::Interface;
use source::hash_serialized;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The entries of the libraries' folders - the ones we ship, and the user's -
/// and the built-in scenes, as one flat list sorted by path. Hot-reloaded by
/// the editor as files change. Look up an entry with `find(LibraryEntryId)`.
///
/// Nothing shadows anything: a user's entry at the place of a shipped one is
/// listed beside it, and the menus tell the two apart where their names
/// collide (`311-Packages and Namesakes.md`). Where the menus show an entry is
/// derived from its pins and its metadata, never from its folder.
#[derive(Debug, Clone)]
pub struct SceneLibrary {
    /// Sorted by place ([`LibraryEntryId::place`]), then by library.
    entries: Vec<LibraryEntry>,
    /// The texts of the module entries, which the others' code imports from: rebuilt whenever a
    /// module is added, replaced or removed, so code read off the thread owning the library takes
    /// a snapshot of it.
    modules: Arc<LibraryModules>,
    /// What each entry's code imports - an invalid one's too, whose file failed to load, read
    /// again once one of them changes: a Brick lacking a module, until it is added. Kept as
    /// entries change; shared like `modules`, with code finding the importers of a changed module
    /// off the thread owning the library.
    imports: Arc<ImportIndex>,
    /// Where each library's files live. Needed to read an entry, and held
    /// here so that nothing further down the chain has to be told about it.
    roots: BTreeMap<Library, PathBuf>,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
}

/// A scene, a particle rule or a module at its place in a library: what a
/// project copies of it, its pins, which the menus show, and its metadata.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub id: LibraryEntryId,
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
    /// out by the library, which knows them ([`SceneLibrary::derive_version_hashes`]).
    version_hash: u64,
    /// What its file says of itself, from the last time it was read.
    declared: EntryMetadata,
    /// Its sidecar's, given by the library ([`SceneLibrary::set_sidecar`])
    /// and kept when the entry is read again.
    sidecar: Option<EntryMetadata>,
    /// `declared` merged with `sidecar`, and where the menus list it, worked
    /// out again whenever the sidecar changes ([`Self::set_sidecar`]).
    metadata: EntryMetadata,
    spots: Vec<EntrySpot>,
}

impl LibraryEntry {
    /// The entry of the file at `path` in the library at `root`, read with
    /// the files beside it it reads, without its sidecar; an error if its
    /// interface does not load, a Brick's imports resolved through `modules`,
    /// the library's ([`SceneLibrary::modules`]), with the modules it imports
    /// once known ([`InvalidEntry`]). Also what loaded differently than the
    /// file asked for.
    pub fn read(
        root: &Path,
        id: &LibraryEntryId,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let source = (id.path_in(root))
            .and_then(|path| CopySource::read(&path))
            .map_err(InvalidEntry::before_its_imports)?;
        Self::from_source(id, source, modules)
    }

    /// [`Self::read`] for a caller holding the fragment's text.
    pub fn read_isf_beside(
        root: &Path,
        id: &LibraryEntryId,
        fragment: &str,
    ) -> Result<(Self, Vec<Error>)> {
        let path = id.path_in(root)?;
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(internal_error!("'{}' names no file", path.display()));
        };
        let source = IsfSource::read_beside(folder, &name.to_string_lossy(), fragment)?;
        Ok(Self::from_source(
            id,
            CopySource::Scene(SceneCopySource::Isf(source)),
            &SharedModuleResolver::none(),
        )?)
    }

    /// The particle rule `text` at `id`, as reading its file gives it, for a
    /// caller holding the text; an error if it does not load.
    pub fn of_particle_rule(id: &LibraryEntryId, text: &str) -> Result<(Self, Vec<Error>)> {
        let source = CopySource::ParticleRule(ParticleRuleText {
            text: text.to_owned(),
        });
        Ok(Self::from_source(
            id,
            source,
            &SharedModuleResolver::none(),
        )?)
    }

    /// The Brick `text` at `id`, as reading its file gives it, for a caller
    /// holding the text, its imports resolved through `modules`; an error if
    /// it does not load, with its imports once known.
    pub fn of_brick(
        id: &LibraryEntryId,
        text: &str,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let source = CopySource::Scene(SceneCopySource::Brick(BrickText {
            text: text.to_owned(),
        }));
        Self::from_source(id, source, modules)
    }

    /// The module `text` at `id`, as reading its file gives it, for a caller
    /// holding the text; an error if `id` is in no package.
    pub fn of_module(id: &LibraryEntryId, text: &str) -> Result<Self> {
        let source = CopySource::Module(ModuleText {
            text: Arc::from(text),
        });
        let (entry, _) = Self::from_source(id, source, &SharedModuleResolver::none())?;
        Ok(entry)
    }

    /// The entry listing the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Result<Self> {
        let id = LibraryEntryId::built_in(scene);
        let (entry, _) = Self::from_source(
            &id,
            CopySource::Scene(SceneCopySource::BuiltIn(scene.source())),
            &SharedModuleResolver::none(),
        )
        .map_err(Error::from)
        .with_internal_context(|| format!("listing the built-in scene '{}'", scene.id))?;
        Ok(entry)
    }

    /// The entry at `id` holding `source`, with no sidecar; an error if its
    /// interface does not load, or if `id` is in no package for a module.
    fn from_source(
        id: &LibraryEntryId,
        source: CopySource<FileOnDisk>,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let module_path = match &source {
            CopySource::Module(_) => {
                Some(id.module_path().map_err(InvalidEntry::before_its_imports)?)
            }
            CopySource::Scene(_) | CopySource::ParticleRule(_) => None,
        };
        let imports = (source.imported_modules()).map_err(InvalidEntry::before_its_imports)?;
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
                let (interface, warnings) = source.interface(modules).map_err(invalid)?;
                (interface, warnings, None)
            }
        };
        let declared = source.declared_metadata().map_err(invalid)?;
        let spots = entry_spots(rule.as_deref(), &interface, &declared);
        let source_hash = source.version_hash();
        let entry = Self {
            id: id.clone(),
            interface: Arc::new(interface),
            source_hash,
            imports,
            module_path,
            version_hash: source_hash,
            metadata: declared.clone(),
            declared,
            sidecar: None,
            spots,
            source,
            rule,
        };
        Ok((entry, warnings))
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

    /// What its file says of itself, merged with its sidecar.
    pub fn metadata(&self) -> &EntryMetadata {
        &self.metadata
    }

    /// Where the menus list it.
    pub fn spots(&self) -> &[EntrySpot] {
        &self.spots
    }

    /// Gives it `sidecar`, and works out its metadata and its spots again.
    fn set_sidecar(&mut self, sidecar: Option<EntryMetadata>) {
        self.sidecar = sidecar;
        self.metadata = self.declared.merged_with(self.sidecar.as_ref());
        self.spots = entry_spots(self.rule.as_deref(), &self.interface, &self.metadata);
    }

    /// For a module entry: its library, its path as a module, and its text.
    pub fn module(&self) -> Option<(Library, &ModulePath, &Arc<str>)> {
        let (CopySource::Module(module), Some(path), Some(library)) =
            (&self.source, &self.module_path, self.id.library())
        else {
            return None;
        };
        Some((library, path, &module.text))
    }
}

/// Where an entry sits in the library's list, whichever library it is from
/// ([`LibraryEntryId::place`]).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Place<'a> {
    BuiltIn(&'a str),
    File(&'a str),
}

/// The folders entries are read from.
#[derive(
    Debug,
    Clone,
    Copy,
    Hash,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub enum Library {
    /// The library we ship. First: of two packages of one name, its own is
    /// kept ([`LibraryModules::provided`]).
    Shipped,
    /// The user's own folder.
    User,
}

/// Names an entry of a library: which library, and where in it. Stable for as
/// long as the file is not moved; a project's copy of the entry keeps working
/// when it is, only losing the link to it
/// (`211-Scenes and Library Copies.md`).
#[derive(
    Debug,
    Clone,
    Hash,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LibraryEntryId {
    /// A file of a library's folder.
    File {
        library: Library,
        /// Relative to the library's folder, with `/` between the folders and
        /// its extension: `Blurs/gaussian.fs`.
        path: String,
    },
    /// A scene defined in Rust (`coollab_formats::built_in_scenes`), in no
    /// folder, by its id.
    BuiltIn { id: String },
}

/// Its path in its library, a built-in scene's id.
impl std::fmt::Display for LibraryEntryId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File { path, .. } => formatter.write_str(path),
            Self::BuiltIn { id } => formatter.write_str(id),
        }
    }
}

impl LibraryEntryId {
    /// Where the library lists the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Self {
        Self::BuiltIn {
            id: scene.id.to_owned(),
        }
    }

    /// What a menu lists it as: its file's name without the extension, a
    /// built-in scene's label - its id for one this build lacks, which a
    /// project saved by another may name.
    pub fn display_name(&self) -> &str {
        match self {
            Self::BuiltIn { id } => (built_in_scenes().iter())
                .find(|scene| scene.id == id)
                .map_or(id.as_str(), |scene| scene.label),
            Self::File { path, .. } => Path::new(path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(path),
        }
    }

    /// What a scene names it by as the function an unwired input places
    /// (`slots::InputSlot::default_function`): its path without its
    /// extension, `Shapes/Disk`, whichever library it is in; `None` for a
    /// built-in scene.
    pub fn library_path(&self) -> Option<&str> {
        match self {
            Self::File { path, .. } => Some(
                Path::new(path)
                    .extension()
                    .and_then(|extension| path.strip_suffix(extension.to_str()?))
                    .and_then(|stem| stem.strip_suffix('.'))
                    .unwrap_or(path),
            ),
            Self::BuiltIn { .. } => None,
        }
    }

    /// The library holding its file; `None` for a built-in scene.
    pub fn library(&self) -> Option<Library> {
        match self {
            Self::File { library, .. } => Some(*library),
            Self::BuiltIn { .. } => None,
        }
    }

    /// Its path as a module: its file's under `Modules/`, the package its
    /// first folder (`Modules/coollab/noise/value.wgsl` is
    /// `coollab::noise::value`). A user error for a file in no package's
    /// folder, or of a name an import cannot spell.
    pub fn module_path(&self) -> Result<ModulePath> {
        let in_no_package = || {
            user_error!("the module '{self}' is in no package").fix(format!(
                "move it into a package's folder: `{MODULES_FOLDER}/{USER_PACKAGE}/`"
            ))
        };
        let Self::File { path, .. } = self else {
            return Err(internal_error!(
                "the built-in scene '{self}' read as a module"
            ));
        };
        let in_modules = (path.strip_prefix(MODULES_FOLDER))
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(in_no_package)?;
        let mut segments: Vec<String> = in_modules.split('/').map(str::to_owned).collect();
        if segments.len() < 2 {
            return Err(in_no_package());
        }
        if let Some(file) = segments.last_mut()
            && let Some(stem) = Path::new(file.as_str())
                .file_stem()
                .and_then(|stem| stem.to_str())
        {
            *file = stem.to_owned();
        }
        ModulePath::new(segments).with_context(|| format!("the module '{self}'"))
    }

    /// Its path as a module ([`Self::module_path`]) for a module's file; `None` for another
    /// entry, and for a module in no package.
    pub fn as_module(&self) -> Option<ModulePath> {
        let Self::File { path, .. } = self else {
            return None;
        };
        if !Format::Module.recognizes(Path::new(path)) {
            return None;
        }
        self.module_path().ok()
    }

    /// Where it sits in the library's list, whichever library it is from: a
    /// user's file beside a shipped one of the same place, and a built-in
    /// scene never where a file does.
    fn place(&self) -> Place<'_> {
        match self {
            Self::File { path, .. } => Place::File(path),
            Self::BuiltIn { id } => Place::BuiltIn(id),
        }
    }

    /// Where it is in the library's list: by place, then by library.
    fn sort_key(&self) -> (Place<'_>, Option<Library>) {
        (self.place(), self.library())
    }

    /// Where its file is in the library at `root`; an internal error for a
    /// built-in scene, which no file holds.
    pub fn path_in(&self, root: &Path) -> Result<PathBuf> {
        match self {
            Self::File { path, .. } => Ok(root.join(path)),
            Self::BuiltIn { id } => Err(internal_error!(
                "the built-in scene '{id}' is read from no folder"
            )),
        }
    }

    /// The file at `path`, of any depth inside `root`.
    pub fn from_path(path: &Path, library: Library, root: &Path) -> Result<Self> {
        let relative = path.strip_prefix(root).with_internal_context(|| {
            format!(
                "the scene file '{}' is not inside the library folder '{}'",
                path.display(),
                root.display()
            )
        })?;
        let components = relative
            .components()
            .map(|component| {
                component
                    .as_os_str()
                    .to_str()
                    .with_context(|| {
                        format!("the library path '{}' is not valid UTF-8", path.display())
                    })
                    .fix("rename it with plain characters")
            })
            .collect::<Result<Vec<&str>>>()?;
        Ok(LibraryEntryId::File {
            library,
            path: components.join("/"),
        })
    }
}

/// One change to a library ([`SceneLibrary::apply`]).
pub enum LibraryChange {
    Upsert(Box<LibraryEntry>),
    Remove(LibraryEntryId),
    Sidecar {
        id: LibraryEntryId,
        sidecar: Option<EntryMetadata>,
    },
    /// The entry's file failed to load: the library keeps its last good version, if any, and the
    /// modules its code now imports ([`InvalidEntry::imports`]), whose changes read it again, in
    /// place of what it imported before ([`ImportIndex`]). `None` when it failed before they were
    /// known: what it imported before is forgotten.
    Invalid {
        id: LibraryEntryId,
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

impl SceneLibrary {
    /// With the built-in scenes, the shipped ones to be read from
    /// `shipped_root`; the user's library has no folder until
    /// [`Self::with_user_root`].
    pub fn new(shipped_root: impl Into<PathBuf>) -> Result<Self> {
        let mut library = Self {
            entries: vec![],
            modules: Arc::default(),
            imports: Arc::default(),
            roots: BTreeMap::from([(Library::Shipped, shipped_root.into())]),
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
        self.roots.insert(Library::User, root.into());
        self
    }

    /// Each library's folder.
    pub fn roots(&self) -> &BTreeMap<Library, PathBuf> {
        &self.roots
    }

    pub fn root(&self, library: Library) -> Option<&Path> {
        self.roots.get(&library).map(PathBuf::as_path)
    }

    /// The modules of its packages: what an entry read off the thread owning
    /// the library resolves its imports through ([`LibraryEntry::read`]).
    pub fn modules(&self) -> &Arc<LibraryModules> {
        &self.modules
    }

    /// Who imports which module: where code reading a batch of changes off the thread owning the
    /// library finds the entries a changed module reaches.
    pub fn import_index(&self) -> &Arc<ImportIndex> {
        &self.imports
    }

    /// Parses `fragment` as an ISF and inserts or updates the entry at `id`:
    /// what [`LibraryEntry::read_isf_beside`] then [`Self::add_or_replace_entry`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns what loaded differently than the file asked for.
    pub fn add_or_replace_isf(
        &mut self,
        id: &LibraryEntryId,
        fragment: String,
    ) -> Result<Vec<Error>> {
        let LibraryEntryId::File { library, .. } = id else {
            return Err(internal_error!(
                "adding the built-in scene {id:?} as an ISF"
            ));
        };
        let root = self
            .root(*library)
            .with_internal_context(|| format!("no folder for the {library:?} library"))?;
        let (entry, warnings) = LibraryEntry::read_isf_beside(root, id, &fragment)?;
        self.add_or_replace_entry(entry);
        Ok(warnings)
    }

    /// Inserts or replaces the entry at `entry.id`, which keeps the sidecar
    /// the library gave the entry it replaces. An entry of the source the
    /// library already has - an editor saving a file it did not change -
    /// changes nothing, not even the revision: the sidecar is the only part
    /// of an entry outside its version, and the versions of the modules it
    /// imports are the library's to follow.
    pub fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
        self.apply([LibraryChange::Upsert(Box::new(entry))]);
    }

    /// Gives the entry at `id` the sidecar read beside its file, `None` once
    /// it is removed: its pins, its source and its version stay. An entry the
    /// library lacks, or a sidecar it already has, changes nothing, not even
    /// the revision.
    pub fn set_sidecar(&mut self, id: &LibraryEntryId, sidecar: Option<EntryMetadata>) {
        self.apply([LibraryChange::Sidecar {
            id: id.clone(),
            sidecar,
        }]);
    }

    /// Removing an entry the library lacks changes nothing, not even the
    /// revision.
    pub fn remove_entry(&mut self, id: &LibraryEntryId) {
        self.apply([LibraryChange::Remove(id.clone())]);
    }

    /// Makes each of `changes`, in order, as [`Self::add_or_replace_entry`],
    /// [`Self::set_sidecar`] and [`Self::remove_entry`] do, working out the
    /// modules and the versions they change once for all of them. An invalid
    /// entry changes neither its version nor the revision.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = LibraryChange>) {
        let mut are_modules_or_versions_moved = false;
        for change in changes {
            match change {
                LibraryChange::Upsert(entry) => {
                    if self.imports.imports_of(&entry.id) != entry.imports() {
                        Arc::make_mut(&mut self.imports).set(&entry.id, entry.imports().to_vec());
                    }
                    are_modules_or_versions_moved |= self.upsert(*entry);
                }
                LibraryChange::Remove(id) => {
                    if !self.imports.imports_of(&id).is_empty() {
                        Arc::make_mut(&mut self.imports).forget(&id);
                    }
                    are_modules_or_versions_moved |= self.remove(&id);
                }
                LibraryChange::Sidecar { id, sidecar } => {
                    if let Some(entry) = self.find_mut(&id)
                        && entry.sidecar != sidecar
                    {
                        entry.set_sidecar(sidecar);
                        self.revision += 1;
                    }
                }
                // What it imported before is forgotten when it failed before its imports were
                // known.
                LibraryChange::Invalid { id, imports } => {
                    let imports = imports.unwrap_or_default();
                    if self.imports.imports_of(&id) != imports.as_slice() {
                        Arc::make_mut(&mut self.imports).set(&id, imports);
                    }
                }
            }
        }
        if are_modules_or_versions_moved {
            self.derive_modules_and_versions();
        }
    }

    /// [`Self::add_or_replace_entry`], leaving the modules and the versions to derive. Whether it
    /// changed the library.
    fn upsert(&mut self, mut entry: LibraryEntry) -> bool {
        if let Some(known) = self.find(&entry.id) {
            if known.source_hash == entry.source_hash {
                return false;
            }
            entry.set_sidecar(known.sidecar.clone());
        }
        self.revision += 1;
        match self.position_of(&entry.id) {
            Ok(position) => self.entries[position] = entry,
            Err(position) => self.entries.insert(position, entry),
        }
        true
    }

    /// [`Self::remove_entry`], leaving the modules and the versions to derive. Whether it changed
    /// the library.
    fn remove(&mut self, id: &LibraryEntryId) -> bool {
        let Ok(position) = self.position_of(id) else {
            return false;
        };
        self.revision += 1;
        self.entries.remove(position);
        true
    }

    /// Where `id` is in `entries`; `Err` where it would be inserted.
    fn position_of(&self, id: &LibraryEntryId) -> std::result::Result<usize, usize> {
        (self.entries).binary_search_by(|entry| entry.id.sort_key().cmp(&id.sort_key()))
    }

    /// Works out the modules of the packages again, and the version of each entry: its source's,
    /// combined with the versions of the modules it imports - those its packages' providers hold
    /// ([`LibraryModules`]) - theirs included. Hashes only: cheap enough for each batch of
    /// changes.
    fn derive_modules_and_versions(&mut self) {
        self.modules = Arc::new(LibraryModules::of(&self.entries));
        let mut module_versions = HashMap::new();
        let versions: Vec<u64> = (self.entries.iter())
            .map(|entry| {
                let imported = (entry.imports.iter())
                    .map(|path| self.module_version(path, &mut module_versions, &mut Vec::new()))
                    .collect();
                combined_version(entry.source_hash, imported)
            })
            .collect();
        for (entry, version) in self.entries.iter_mut().zip(versions) {
            entry.version_hash = version;
        }
    }

    /// The version of the module at `path`, memoized in `versions`; `None` for a module no
    /// package provides, or one importing itself through `importers` - its importers' compiles
    /// name the cycle.
    fn module_version(
        &self,
        path: &ModulePath,
        versions: &mut HashMap<ModulePath, u64>,
        importers: &mut Vec<ModulePath>,
    ) -> Option<u64> {
        if let Some(version) = versions.get(path) {
            return Some(*version);
        }
        let module = self.module_entry(path)?;
        if importers.contains(path) {
            return None;
        }
        importers.push(path.clone());
        let imported = (module.imports.iter())
            .map(|imported| self.module_version(imported, versions, importers))
            .collect();
        importers.pop();
        let version = combined_version(module.source_hash, imported);
        versions.insert(path.clone(), version);
        Some(version)
    }

    /// Changes whenever an entry is added, replaced or removed, or its
    /// metadata changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `None` when no entry has that id (e.g. removed or renamed by a
    /// hot-reload).
    pub fn find(&self, id: &LibraryEntryId) -> Option<&LibraryEntry> {
        (self.position_of(id).ok()).map(|position| &self.entries[position])
    }

    fn find_mut(&mut self, id: &LibraryEntryId) -> Option<&mut LibraryEntry> {
        let position = self.position_of(id).ok()?;
        self.entries.get_mut(position)
    }

    /// Every entry, sorted by place, a user's beside a shipped one at the same
    /// place; modules included, which the menus leave out.
    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    /// The entry at the library path `path` ([`LibraryEntryId::library_path`]) of the library
    /// `declared_in` - the one of the entry naming it - else of the shipped library, which a
    /// user's entry builds on, never the other way round. `None` when none is there; a user error
    /// naming both files when two of different extensions are in one library
    /// (`Shapes/Disk.clbbrick` and `Shapes/Disk.fs`), which a library path cannot tell apart.
    /// See `311-Packages and Namesakes.md`.
    pub fn find_by_library_path(
        &self,
        path: &str,
        declared_in: Library,
    ) -> Result<Option<&LibraryEntry>> {
        for library in [declared_in, Library::Shipped] {
            let mut found = (self.entries.iter()).filter(|entry| {
                entry.id.library() == Some(library) && entry.id.library_path() == Some(path)
            });
            let first = found.next();
            if let (Some(first), Some(second)) = (first, found.next()) {
                return Err(user_error!(
                    "two library files are at '{path}': '{}' and '{}'",
                    first.id,
                    second.id
                )
                .fix("rename one of them: what names a library file leaves its extension out"));
            }
            if first.is_some() {
                return Ok(first);
            }
        }
        Ok(None)
    }

    /// The module entry at `path` that its package's provider holds ([`LibraryModules`]): the one
    /// an import of `path` resolves to. `None` when no library provides it.
    pub fn module_entry(&self, path: &ModulePath) -> Option<&LibraryEntry> {
        self.find(&self.modules.provided(path)?.entry)
    }

    /// The version of code outside the library - a file of the user's - whose source hashes to
    /// `source_hash` and which imports `imports`: as an entry's ([`LibraryEntry::version_hash`]),
    /// combined with the versions of the modules this library resolves them to.
    pub fn version_hash_importing(&self, source_hash: u64, imports: &[ModulePath]) -> u64 {
        let imported = (imports.iter())
            .map(|path| self.module_entry(path).map(LibraryEntry::version_hash))
            .collect();
        combined_version(source_hash, imported)
    }

    /// Errs naming the folders of each package two libraries hold, each refused but the first:
    /// the shipped library's is kept, which every shipped entry may import from, and the user's
    /// modules of that name are not loaded.
    pub fn verify_packages(&self) -> Result<()> {
        let refused: Vec<Error> = (self.modules.packages_held_twice().into_iter())
            .map(|(package, libraries)| {
                let folders: Vec<String> = (libraries.iter())
                    .map(|library| match self.root(*library) {
                        Some(root) => (root.join(MODULES_FOLDER).join(&package))
                            .display()
                            .to_string(),
                        None => format!("{library:?}/{MODULES_FOLDER}/{package}"),
                    })
                    .collect();
                let (kept, refused) = folders
                    .split_first()
                    .map_or(("", &[][..]), |(kept, refused)| (kept.as_str(), refused));
                user_error!(
                    "two packages are named `{package}`: '{kept}' and '{}'",
                    refused.join("' and '")
                )
                .fix(format!(
                    "rename '{}': its modules are not loaded while '{kept}' has its name",
                    refused.join("' and '")
                ))
            })
            .collect();
        match Error::merged("some packages of modules are refused", refused) {
            Some(error) => Err(error),
            None => Ok(()),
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
    use std::path::PathBuf;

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

    fn entry_id(path: &str) -> LibraryEntryId {
        LibraryEntryId::File {
            library: Library::Shipped,
            path: path.into(),
        }
    }

    fn library() -> SceneLibrary {
        SceneLibrary::new("nodes").unwrap()
    }

    /// A library path leaves the extension out, so two files differing only by theirs are
    /// refused where one is looked up by it.
    #[test]
    fn two_files_at_one_library_path_are_refused() {
        let mut lib = library();
        let brick = r#"
```json5
{outputs: [{id: "main", type: {value_type: "Number"}}]}
```

```wgsl
fn main() -> f32 { return 1.0; }
```
"#;
        lib.add_or_replace_entry(
            LibraryEntry::of_brick(
                &entry_id("Shapes/Disk.clbbrick"),
                brick,
                &SharedModuleResolver::none(),
            )
            .unwrap()
            .0,
        );
        assert!(
            lib.find_by_library_path("Shapes/Disk", Library::Shipped)
                .unwrap()
                .is_some()
        );
        lib.add_or_replace_isf(&entry_id("Shapes/Disk.fs"), GENERATOR_ISF.into())
            .unwrap();
        assert!(
            lib.find_by_library_path("Shapes/Disk", Library::Shipped)
                .is_err()
        );
    }

    /// An entry's inputs *are* the slots its format declares, so an input the
    /// format gives no slot to is simply absent - there is no second list
    /// filtering it out.
    #[test]
    fn an_entrys_inputs_are_its_interfaces() {
        let mut lib = library();
        let id = entry_id("post.fs");
        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();

        let inputs = &lib.find(&id).unwrap().interface().inputs;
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
        let id = entry_id("generator.fs");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        assert_eq!(lib.find(&id).unwrap().id, id);
        assert_eq!(
            lib.entries().iter().filter(|entry| entry.id == id).count(),
            1
        );
    }

    #[test]
    fn replacing_an_entry_replaces_its_scene() {
        let mut lib = library();
        let id = entry_id("node.fs");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        // Its render size alone.
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 1);

        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 2);
        assert_eq!(
            lib.entries().iter().filter(|entry| entry.id == id).count(),
            1,
            "replaced, not duplicated"
        );
    }

    /// A shader saved mid-edit must be rejected rather than listed as an
    /// entry with no pins, which the editor would draw and the user would wire up.
    #[test]
    fn an_entry_that_does_not_parse_is_rejected() {
        let mut lib = library();
        let id = entry_id("broken.fs");
        assert!(lib.add_or_replace_isf(&id, "not an ISF".into()).is_err());
        assert!(lib.find(&id).is_none());
    }

    /// A reload parses off the UI thread and inserts on it: inserting what
    /// the library already has - a save that changed nothing - must not
    /// change the revision, which would recompile the preview.
    #[test]
    fn inserting_an_entry_of_the_same_content_changes_nothing() {
        let mut lib = library();
        let id = entry_id("node.fs");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        let revision = lib.revision();

        let (same, _) =
            LibraryEntry::read_isf_beside(lib.root(Library::Shipped).unwrap(), &id, GENERATOR_ISF)
                .unwrap();
        lib.add_or_replace_entry(same);
        assert_eq!(lib.revision(), revision);

        let (changed, _) = LibraryEntry::read_isf_beside(
            lib.root(Library::Shipped).unwrap(),
            &id,
            POST_PROCESS_ISF,
        )
        .unwrap();
        lib.add_or_replace_entry(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 2);
    }

    #[test]
    fn remove_entry_clears_from_library() {
        let mut lib = library();
        let id = entry_id("node.fs");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        lib.remove_entry(&id);
        assert!(lib.find(&id).is_none());
    }

    #[test]
    fn removing_an_unknown_entry_keeps_the_revision() {
        let mut lib = library();
        lib.add_or_replace_isf(&entry_id("node.fs"), GENERATOR_ISF.into())
            .unwrap();
        let revision = lib.revision();
        lib.remove_entry(&entry_id("missing.fs"));
        assert_eq!(lib.revision(), revision);
    }

    /// A library lists the built-in scenes from the start, by their labels,
    /// and a project's copy of one reads no file.
    #[test]
    fn a_library_lists_the_built_in_scenes() {
        let lib = library();
        for scene in built_in_scenes() {
            let entry = lib.find(&LibraryEntryId::built_in(scene)).unwrap();
            assert_eq!(entry.id.display_name(), scene.label);
            assert_eq!(entry.source().files_by_name().count(), 0);
        }
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        assert!(library().find(&entry_id("missing.fs")).is_none());
    }

    #[test]
    fn entries_are_kept_sorted_by_path() {
        let mut lib = library();
        for path in ["zebra.fs", "Blurs/box.fs", "alpha.fs"] {
            lib.add_or_replace_isf(&entry_id(path), GENERATOR_ISF.into())
                .unwrap();
        }
        let paths: Vec<&str> = (lib.entries().iter())
            .filter_map(|entry| match &entry.id {
                LibraryEntryId::File { path, .. } => Some(path.as_str()),
                LibraryEntryId::BuiltIn { .. } => None,
            })
            .collect();
        assert_eq!(paths, ["Blurs/box.fs", "alpha.fs", "zebra.fs"]);
    }

    fn shown(lib: &SceneLibrary) -> Vec<LibraryEntryId> {
        lib.entries().iter().map(|entry| entry.id.clone()).collect()
    }

    fn user_entry_id(path: &str) -> LibraryEntryId {
        LibraryEntryId::File {
            library: Library::User,
            path: path.into(),
        }
    }

    /// Nothing shadows anything: the user's entry and the shipped one at one
    /// place are both listed, whatever order they arrive in, and removing one
    /// leaves the other.
    #[test]
    fn a_user_entry_and_a_shipped_one_at_one_place_are_both_listed() {
        let shipped = entry_id("node.fs");
        let user = user_entry_id("node.fs");
        for user_first in [false, true] {
            let mut lib = library().with_user_root("user");
            let order = if user_first {
                [&user, &shipped]
            } else {
                [&shipped, &user]
            };
            for id in order {
                lib.add_or_replace_isf(id, GENERATOR_ISF.into()).unwrap();
            }
            assert!(shown(&lib).contains(&user));
            assert!(shown(&lib).contains(&shipped));

            lib.remove_entry(&user);
            assert!(shown(&lib).contains(&shipped));
            assert!(lib.find(&user).is_none());
        }
    }

    /// A default function's library path names an entry of the library of
    /// the entry declaring it, else a shipped one: a user's Disk never
    /// replaces the one a shipped Brick places.
    #[test]
    fn a_library_path_resolves_in_the_declaring_library_then_the_shipped_one() {
        let mut lib = library().with_user_root("user");
        lib.add_or_replace_isf(&entry_id("Shapes/Disk.fs"), GENERATOR_ISF.into())
            .unwrap();
        let found = |lib: &SceneLibrary, library| {
            (lib.find_by_library_path("Shapes/Disk", library).unwrap())
                .map(|entry| entry.id.clone())
        };
        assert_eq!(found(&lib, Library::User), Some(entry_id("Shapes/Disk.fs")));
        lib.add_or_replace_isf(&user_entry_id("Shapes/Disk.fs"), GENERATOR_ISF.into())
            .unwrap();
        assert_eq!(
            found(&lib, Library::User),
            Some(user_entry_id("Shapes/Disk.fs"))
        );
        assert_eq!(
            found(&lib, Library::Shipped),
            Some(entry_id("Shapes/Disk.fs"))
        );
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

    fn add_module(lib: &mut SceneLibrary, id: &LibraryEntryId, text: &str) {
        lib.add_or_replace_entry(LibraryEntry::of_module(id, text).unwrap());
    }

    fn add_brick(lib: &mut SceneLibrary, id: &LibraryEntryId, text: &str) -> Result<()> {
        let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
        let (entry, _) = LibraryEntry::of_brick(id, text, &modules)?;
        lib.add_or_replace_entry(entry);
        Ok(())
    }

    /// The library of a Brick importing `coollab::colors`, which imports
    /// `coollab::base`.
    fn library_of_modules() -> (SceneLibrary, LibraryEntryId) {
        let mut lib = library();
        add_module(&mut lib, &entry_id("Modules/coollab/colors.wgsl"), COLORS);
        add_module(&mut lib, &entry_id("Modules/coollab/base.wgsl"), BASE);
        let brick = entry_id("Tinted.clbbrick");
        add_brick(&mut lib, &brick, &brick_of(TINTED)).unwrap();
        (lib, brick)
    }

    /// A Brick's code is verified with its imports resolved through the
    /// library's packages: refused where no module is there, read where one
    /// is, and its graph compiles.
    #[test]
    fn a_brick_importing_a_library_module_compiles() {
        let mut empty = library();
        assert!(add_brick(&mut empty, &entry_id("Tinted.clbbrick"), &brick_of(TINTED)).is_err());

        let (lib, brick) = library_of_modules();
        let CopySource::Scene(SceneCopySource::Brick(text)) = lib.find(&brick).unwrap().source()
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
        let other = entry_id("node.fs");
        lib.add_or_replace_isf(&other, GENERATOR_ISF.into())
            .unwrap();
        let version =
            |lib: &SceneLibrary, id: &LibraryEntryId| lib.find(id).unwrap().version_hash();
        let colors = entry_id("Modules/coollab/colors.wgsl");
        let before = [
            version(&lib, &brick),
            version(&lib, &colors),
            version(&lib, &other),
        ];

        add_module(
            &mut lib,
            &entry_id("Modules/coollab/base.wgsl"),
            &BASE.replace("0.25", "0.75"),
        );
        assert_ne!(version(&lib, &brick), before[0]);
        assert_ne!(version(&lib, &colors), before[1]);
        assert_eq!(version(&lib, &other), before[2]);
    }

    fn module_path(path: &str) -> ModulePath {
        ModulePath::new(path.split("::").map(str::to_owned).collect()).unwrap()
    }

    /// The importers of a module are the entries whose imports reach it, through another module
    /// or invalid for lack of one - what it imported while invalid forgotten once it
    /// loads. An entry importing none of them is never listed.
    #[test]
    fn the_importers_of_a_module_are_the_entries_reaching_it() {
        let (mut lib, brick) = library_of_modules();
        let colors = entry_id("Modules/coollab/colors.wgsl");
        add_brick(
            &mut lib,
            &entry_id("Plain.clbbrick"),
            &brick_of("fn main(p: vec2f) -> vec4f { return vec4f(p.x); }"),
        )
        .unwrap();
        let lacking = entry_id("Lacking.clbbrick");
        let lacking_text = brick_of(
            r"import coollab::base::base;
import coollab::extra::extra;
fn main(p: vec2f) -> vec4f { return base() * extra(); }",
        );
        let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
        let invalid = LibraryEntry::of_brick(&lacking, &lacking_text, &modules).unwrap_err();
        // A module that never loaded passes the walk on to what imports it.
        let broken = entry_id("Modules/coollab/broken.wgsl");
        let through_broken = entry_id("ThroughBroken.clbbrick");
        lib.apply([
            LibraryChange::Invalid {
                id: lacking.clone(),
                imports: invalid.imports,
            },
            LibraryChange::Invalid {
                id: broken.clone(),
                imports: Some(vec![module_path("coollab::base")]),
            },
            LibraryChange::Invalid {
                id: through_broken.clone(),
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
        let entry = |id: &str| expected.find(&entry_id(id)).unwrap().clone();
        let mut lib = library();
        lib.apply([
            LibraryChange::Upsert(Box::new(entry("Tinted.clbbrick"))),
            LibraryChange::Upsert(Box::new(entry("Modules/coollab/colors.wgsl"))),
            LibraryChange::Upsert(Box::new(entry("Modules/coollab/base.wgsl"))),
        ]);
        let version = |lib: &SceneLibrary| lib.find(&brick).unwrap().version_hash();
        assert_eq!(version(&lib), version(&expected));
        assert!(
            lib.module_entry(&ModulePath::new(vec!["coollab".into(), "base".into()]).unwrap())
                .is_some()
        );
    }

    /// A module is named by its path in its package's folder, in snake_case.
    #[test]
    fn a_module_outside_a_package_is_refused() {
        assert!(LibraryEntry::of_module(&entry_id("Shapes/colors.wgsl"), BASE).is_err());
        assert!(LibraryEntry::of_module(&entry_id("Modules/colors.wgsl"), BASE).is_err());
        assert!(LibraryEntry::of_module(&entry_id("Modules/Coollab/colors.wgsl"), BASE).is_err());
        let nested =
            LibraryEntry::of_module(&entry_id("Modules/coollab/noise/value.wgsl"), BASE).unwrap();
        assert_eq!(
            nested.module_path.unwrap().to_string(),
            "coollab::noise::value"
        );
    }

    /// Two libraries holding a package of one name: the user's is refused,
    /// whatever order they arrive in, its modules resolving to none, and the
    /// shipped one kept; removing the user's mends it.
    #[test]
    fn two_packages_of_one_name_are_refused() {
        let shipped = entry_id("Modules/coollab/base.wgsl");
        let user = user_entry_id("Modules/coollab/base.wgsl");
        let users_only = user_entry_id("Modules/coollab/extra.wgsl");
        let user_base = BASE.replace("0.25", "0.75");
        for user_first in [false, true] {
            let mut lib = library().with_user_root("user");
            if user_first {
                add_module(&mut lib, &user, &user_base);
                add_module(&mut lib, &users_only, BASE);
            }
            add_module(&mut lib, &shipped, BASE);
            if !user_first {
                add_module(&mut lib, &user, &user_base);
                add_module(&mut lib, &users_only, BASE);
            }
            assert!(lib.verify_packages().is_err());
            let resolved = |path: &str| {
                let path = ModulePath::new(path.split("::").map(str::to_owned).collect()).unwrap();
                (lib.modules().resolve(&path).unwrap()).map(|module| module.wgsl)
            };
            assert_eq!(resolved("coollab::base").as_deref(), Some(BASE));
            assert_eq!(resolved("coollab::extra"), None);

            lib.remove_entry(&user);
            lib.remove_entry(&users_only);
            assert!(lib.verify_packages().is_ok());
        }
    }

    /// An id is its file's path in its library, at any depth, and its name
    /// the file's stem.
    #[test]
    fn an_id_is_the_path_at_the_root_or_nested() {
        let root = PathBuf::from("/tmp/nodes");
        for (path, expected) in [
            ("/tmp/nodes/coco.fs", "coco.fs"),
            (
                "/tmp/nodes/Blurs/Soft ones/coco.fs",
                "Blurs/Soft ones/coco.fs",
            ),
        ] {
            let id = LibraryEntryId::from_path(Path::new(path), Library::Shipped, &root).unwrap();
            assert_eq!(id, entry_id(expected));
            assert_eq!(id.display_name(), "coco");
            assert_eq!(id.path_in(&root).unwrap(), PathBuf::from(path));
        }
    }

    #[test]
    fn entry_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(LibraryEntryId::from_path(&path, Library::Shipped, &root).is_err());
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
        let id = entry_id("damp.clbparticlerule");
        let (entry, _) =
            LibraryEntry::read(root.path(), &id, &SharedModuleResolver::none()).unwrap();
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
        let id = entry_id("a.fs");
        let hash = || {
            let (entry, _) =
                LibraryEntry::read_isf_beside(root.path(), &id, GENERATOR_ISF).unwrap();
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
                LibraryEntry::read(root.path(), &entry_id(name), &SharedModuleResolver::none())
                    .unwrap();
            lib.add_or_replace_entry(entry);
            let sidecar = read_sidecar_of(&root.path().join(name)).unwrap();
            lib.set_sidecar(&entry_id(name), sidecar);
            lib.find(&entry_id(name)).unwrap().metadata().clone()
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
        let id = entry_id("node.fs");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        let version = lib.find(&id).unwrap().version_hash();
        let revision = lib.revision();

        let sidecar = EntryMetadata {
            keywords: BTreeSet::from(["glow".to_owned()]),
            ..EntryMetadata::default()
        };
        lib.set_sidecar(&id, Some(sidecar.clone()));
        assert!(
            lib.find(&id)
                .unwrap()
                .metadata()
                .keywords
                .iter()
                .eq(["glow"])
        );
        assert_eq!(lib.find(&id).unwrap().version_hash(), version);
        assert_ne!(lib.revision(), revision);

        let revision = lib.revision();
        lib.set_sidecar(&id, Some(sidecar));
        assert_eq!(lib.revision(), revision, "the same sidecar changes nothing");

        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert!(
            lib.find(&id)
                .unwrap()
                .metadata()
                .keywords
                .iter()
                .eq(["glow"]),
            "a new version keeps the sidecar"
        );
    }
}

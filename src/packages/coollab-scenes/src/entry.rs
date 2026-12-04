use crate::{CopySource, EntryLocation, EntrySpot, MODULES_FOLDER, SceneCopySource, entry_spots};
use compiler::particles::ParticleRule;
use compiler::{ModulePath, SharedModuleResolver};
use coollab_formats::{
    BrickText, BuiltInScene, EntryToPlace, ModuleText, RuleReflectionToPlace, UiNodeInterface,
};
use isf::IsfSource;
use scene_format::{EntryDeclaration, EntryMetadata, FileFormat, FileOnDisk};
use slots::{EntryId, Interface, LibraryEntryId};
use std::path::Path;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// A scene (a Brick playing simulation roles is also a rule) or a module read from a library: what
/// a project copies of it, its pins, which the menus show, and its metadata.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    /// Where it was read from: only what maps its file's events to it.
    pub(crate) location: EntryLocation,
    /// What identifies it: worked out from its location and its declaration
    /// ([`Self::derive_id`]) whenever they change.
    pub(crate) id: LibraryEntryId,
    /// Always loads: an entry whose interface does not is rejected.
    interface: Arc<Interface>,
    /// What the library read it from: what a project copies.
    source: CopySource<FileOnDisk>,
    /// A rule: what it declares, and its code reflected in each dimension, made once as it is
    /// read, beside its interface - what the nodes menu tells of placing it in a particle scene.
    rule: Option<Arc<ParticleRule>>,
    /// `source`'s, hashed once as it is read, off the thread that owns the
    /// library. The metadata is not in it: editing a sidecar makes no new
    /// version.
    pub(crate) source_hash: u64,
    /// The modules its code imports, which its version includes.
    pub(crate) imports: Vec<ModulePath>,
    /// Its path as a module, for a module entry.
    pub(crate) module_path: Option<ModulePath>,
    /// `source_hash`, combined with the versions of the modules it imports, transitively: worked
    /// out by the library, which knows them ([`crate::SceneLibrary::derive_ids_modules_and_versions`]).
    pub(crate) version_hash: u64,
    /// What its file declares of itself, from the last time it was read.
    declared: EntryDeclaration,
    /// Its sidecar's, given by the library ([`crate::SceneLibrary::set_sidecar`])
    /// and kept when the entry is read again.
    pub(crate) sidecar: Option<EntryDeclaration>,
    /// `declared` merged with `sidecar`, and where the menus list it, worked
    /// out again whenever the sidecar changes ([`Self::set_sidecar`]).
    declaration: EntryDeclaration,
    spots: Vec<EntrySpot>,
}

impl LibraryEntry {
    /// The entry of the file at `location` in the library at `root`, read with
    /// the files beside it it reads, without its sidecar; an error if its
    /// interface does not load, a Brick's imports resolved through `modules`,
    /// the library's ([`crate::SceneLibrary::modules`]), with the modules it imports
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

    /// The Brick `text` at `location`, as reading its file gives it, for a
    /// caller holding the text, its imports resolved through `modules`; an
    /// error if it does not load, with its imports once known.
    pub fn of_brick(
        location: &EntryLocation,
        text: &str,
        modules: &SharedModuleResolver,
    ) -> std::result::Result<(Self, Vec<Error>), InvalidEntry> {
        let source = CopySource::Scene(SceneCopySource::Brick(BrickText::new(text.to_owned())));
        Self::from_source(location, source, modules)
    }

    /// The module `text` at `location`, as reading its file gives it, for a
    /// caller holding the text; an error if `location` is outside `Modules/`.
    pub fn of_module(location: &EntryLocation, text: &str) -> Result<Self> {
        let source = CopySource::Module(ModuleText {
            text: Arc::from(text),
            dimension: location.written_for_dimension(),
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
            CopySource::Scene(_) => None,
        };
        let parsed = source.parsed().map_err(InvalidEntry::before_its_imports)?;
        let imports = (parsed.imported_modules()).map_err(InvalidEntry::before_its_imports)?;
        let invalid = |error: Error| InvalidEntry {
            error,
            imports: Some(imports.clone()),
        };
        let (interface, warnings, rule) = parsed.interface_and_rule(modules).map_err(invalid)?;
        let rule = rule.map(Arc::new);
        let declared = parsed.declaration().map_err(invalid)?;
        let id = Self::derive_id(location, declared.id.as_ref()).map_err(invalid)?;
        let spots = entry_spots(
            rule.as_deref().map(|rule| rule.declaration.as_ref()),
            &interface,
            &declared.metadata,
        );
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
            // The two files of a module written per dimension are entries apart.
            let file_of_a_dimension = (location.written_for_dimension())
                .and_then(|_| location.file_stem())
                .map(EntryId::new);
            let ids = (path.segments().iter().skip(1))
                .map(EntryId::new)
                .chain(file_of_a_dimension)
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

    /// The rule it is, reflected; `None` for a scene playing no simulation role.
    pub fn rule(&self) -> Option<&Arc<ParticleRule>> {
        self.rule.as_ref()
    }

    /// What placing it needs to know of it; an internal error for a module, which nothing
    /// places.
    pub fn to_place(&self) -> Result<EntryToPlace<'_>> {
        if self.source.is_module() {
            return Err(internal_error!(
                "placing the module '{}', which nothing places",
                self.id()
            ));
        }
        Ok(EntryToPlace {
            interface: UiNodeInterface::Ready(self.interface.clone()),
            rule: (self.rule.as_ref()).map(|rule| RuleReflectionToPlace::Reflected(Ok(rule))),
        })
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
    pub(crate) fn set_sidecar(&mut self, sidecar: Option<EntryDeclaration>) -> Result<()> {
        let declaration = self.declared.merged_with(sidecar.as_ref());
        self.id = Self::derive_id(&self.location, declaration.id.as_ref())?;
        self.spots = entry_spots(
            self.rule.as_deref().map(|rule| rule.declaration.as_ref()),
            &self.interface,
            &declaration.metadata,
        );
        self.declaration = declaration;
        self.sidecar = sidecar;
        Ok(())
    }

    /// For a module entry: its path as a module, and its text.
    pub fn module(&self) -> Option<(&ModulePath, &ModuleText)> {
        let (CopySource::Module(module), Some(path)) = (&self.source, &self.module_path) else {
            return None;
        };
        Some((path, module))
    }
}

/// Why an entry failed to load ([`LibraryEntry::read`]), and the modules its code imports: what
/// [`crate::LibraryChange::Invalid`] keeps.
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

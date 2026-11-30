//! The library of entries the user can place - scenes, and the particle
//! rules, which no scene is: those built in, those we ship and the user's
//! own. An entry holds its source, with the files it reads found on disk and
//! hashed - what a project copies of it, so the project never depends on
//! where the library is (`211-Scenes and Library Copies.md`) - its
//! interface, the pins the menus show, and its metadata. Reading it is cheap
//! for a scene: an ISF's header is parsed, no GLSL, no naga; a scene compiles
//! once a project holds its copy and a graph placing it is built. A rule is
//! reflected, its WGSL validated. See `214-Scene Formats.md` and
//! `224-Scenes as Called Functions.md`.
//!
//! [`CopySource`] is the closed set of formats Coollab reads files of - a
//! scene's ([`SceneCopySource`]), or a particle rule's - and the built-in
//! one, scenes defined in Rust. Each format declares the extensions of its
//! files and the files they read ([`Format::extensions`], [`Format::reads`]),
//! which the editor watches, with the sidecars beside them.

mod source;
mod spots;

pub use source::{CopySource, Format, SceneCopySource};
pub use spots::{
    EntrySpot, GroupBox, IntrinsicRow, MainTab, ParticleBox, SecondaryTab, SpotPlace, TypeColumn,
    entry_spots, intrinsic_ui_node_spot, pack_spot, rule_spots, scene_spots,
};

use compiler::particles::ReflectedRule;
use coollab_formats::{BrickText, BuiltInScene, ParticleRuleText, built_in_scenes};
use isf::IsfSource;
use scene_format::{EntryMetadata, FileFormat, FileOnDisk};
use slots::Interface;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The entries of the libraries' folders - the ones we ship, and the user's -
/// and the built-in scenes, as one flat list sorted by path. Hot-reloaded by
/// the editor as files change. Look up an entry with `find(LibraryEntryId)`.
///
/// The list merges the libraries, and never says which an entry comes from:
/// an entry of the user's library shadows a shipped one at the same path,
/// which stays findable by its id. Where the menus show an entry is derived
/// from its pins and its metadata, never from its folder.
#[derive(Debug, Clone)]
pub struct SceneLibrary {
    /// Sorted by place ([`LibraryEntryId::place`]), one per place.
    entries: Vec<LibraryEntry>,
    /// The shipped entries a user entry hides from `entries`.
    shadowed: Vec<LibraryEntry>,
    /// Where each library's files live. Needed to read an entry, and held
    /// here so that nothing further down the chain has to be told about it.
    roots: BTreeMap<Library, PathBuf>,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
}

/// A scene or a particle rule at its place in a library: what a project
/// copies of it, its pins, which the menus show, and its metadata.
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
    /// interface does not load. Also what loaded differently than the file
    /// asked for.
    pub fn read(root: &Path, id: &LibraryEntryId) -> Result<(Self, Vec<Error>)> {
        Self::from_source(id, CopySource::read(&id.path_in(root)?)?)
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
        Self::from_source(id, CopySource::Scene(SceneCopySource::Isf(source)))
    }

    /// The particle rule `text` at `id`, as reading its file gives it, for a
    /// caller holding the text; an error if it does not load.
    pub fn of_particle_rule(id: &LibraryEntryId, text: &str) -> Result<(Self, Vec<Error>)> {
        let source = CopySource::ParticleRule(ParticleRuleText {
            text: text.to_owned(),
        });
        Self::from_source(id, source)
    }

    /// The Brick `text` at `id`, as reading its file gives it, for a caller
    /// holding the text; an error if it does not load.
    pub fn of_brick(id: &LibraryEntryId, text: &str) -> Result<(Self, Vec<Error>)> {
        let source = CopySource::Scene(SceneCopySource::Brick(BrickText {
            text: text.to_owned(),
        }));
        Self::from_source(id, source)
    }

    /// The entry listing the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Result<Self> {
        let id = LibraryEntryId::built_in(scene);
        let (entry, _) = Self::from_source(
            &id,
            CopySource::Scene(SceneCopySource::BuiltIn(scene.source())),
        )
        .with_internal_context(|| format!("listing the built-in scene '{}'", scene.id))?;
        Ok(entry)
    }

    /// The entry at `id` holding `source`, with no sidecar; an error if its
    /// interface does not load.
    fn from_source(
        id: &LibraryEntryId,
        source: CopySource<FileOnDisk>,
    ) -> Result<(Self, Vec<Error>)> {
        let (interface, warnings, rule) = match &source {
            CopySource::ParticleRule(text) => {
                let (rule, interface) = text.reflect_with_interface()?;
                (interface, Vec::new(), Some(Arc::new(rule)))
            }
            CopySource::Scene(_) => {
                let (interface, warnings) = source.interface()?;
                (interface, warnings, None)
            }
        };
        let declared = source.declared_metadata()?;
        let spots = entry_spots(rule.as_deref(), &interface, &declared);
        let entry = Self {
            id: id.clone(),
            interface: Arc::new(interface),
            version_hash: source.version_hash(),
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

    /// Its source's [`CopySource::version_hash`].
    pub fn version_hash(&self) -> u64 {
        self.version_hash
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
    /// The library we ship.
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

    /// Where it sits in the library's list, whichever library it is from: a
    /// user's file shadows a shipped one of the same place, and a built-in
    /// scene never sits where a file does.
    fn place(&self) -> Place<'_> {
        match self {
            Self::File { path, .. } => Place::File(path),
            Self::BuiltIn { id } => Place::BuiltIn(id),
        }
    }

    fn is_user(&self) -> bool {
        matches!(
            self,
            Self::File {
                library: Library::User,
                ..
            }
        )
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

impl SceneLibrary {
    /// With the built-in scenes, the shipped ones to be read from
    /// `shipped_root`; the user's library has no folder until
    /// [`Self::with_user_root`].
    pub fn new(shipped_root: impl Into<PathBuf>) -> Result<Self> {
        let mut library = Self {
            entries: vec![],
            shadowed: vec![],
            roots: BTreeMap::from([(Library::Shipped, shipped_root.into())]),
            revision: 0,
        };
        for scene in built_in_scenes() {
            library.add_or_replace_entry(LibraryEntry::built_in(scene)?);
        }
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
    /// the library gave the entry it replaces. An entry of the version the
    /// library already has - an editor saving a file it did not change -
    /// changes nothing, not even the revision: the sidecar is the only part
    /// of an entry outside its version.
    pub fn add_or_replace_entry(&mut self, mut entry: LibraryEntry) {
        if let Some(known) = self.find(&entry.id) {
            if known.version_hash == entry.version_hash {
                return;
            }
            entry.set_sidecar(known.sidecar.clone());
        }
        self.revision += 1;
        if let Some(shadowed) = self
            .shadowed
            .iter_mut()
            .find(|shadowed| shadowed.id == entry.id)
        {
            *shadowed = entry;
            return;
        }
        match self.position_of(&entry.id) {
            Ok(position) => {
                let shown = &self.entries[position].id;
                // A user entry hides a shipped one; a shipped one stays
                // hidden behind the user's.
                if shown.is_user() && !entry.id.is_user() {
                    self.shadowed.push(entry);
                } else if *shown == entry.id {
                    self.entries[position] = entry;
                } else {
                    let hidden = std::mem::replace(&mut self.entries[position], entry);
                    self.shadowed.push(hidden);
                }
            }
            Err(position) => self.entries.insert(position, entry),
        }
    }

    /// Gives the entry at `id` the sidecar read beside its file, `None` once
    /// it is removed: its pins, its source and its version stay. An entry the
    /// library lacks, or a sidecar it already has, changes nothing, not even
    /// the revision.
    pub fn set_sidecar(&mut self, id: &LibraryEntryId, sidecar: Option<EntryMetadata>) {
        let Some(entry) = self.find_mut(id) else {
            return;
        };
        if entry.sidecar != sidecar {
            entry.set_sidecar(sidecar);
            self.revision += 1;
        }
    }

    /// A shipped entry the removed one hid shows again. Removing an entry the
    /// library lacks changes nothing, not even the revision.
    pub fn remove_entry(&mut self, id: &LibraryEntryId) {
        if let Some(position) = self.shadowed.iter().position(|shadowed| shadowed.id == *id) {
            self.shadowed.remove(position);
            self.revision += 1;
            return;
        }
        let Some(position) = self.shown_position(id) else {
            return;
        };
        self.revision += 1;
        match (self.shadowed.iter()).position(|shadowed| shadowed.id.place() == id.place()) {
            Some(hidden) => self.entries[position] = self.shadowed.remove(hidden),
            None => {
                self.entries.remove(position);
            }
        }
    }

    /// Where the entry shown at `id`'s place is in `entries`, whichever
    /// library it is from; `Err` where one would be inserted.
    fn position_of(&self, id: &LibraryEntryId) -> std::result::Result<usize, usize> {
        (self.entries).binary_search_by(|entry| entry.id.place().cmp(&id.place()))
    }

    /// Where `id` itself is shown in `entries`; `None` when it is not, or
    /// another library's entry is shown at its place.
    fn shown_position(&self, id: &LibraryEntryId) -> Option<usize> {
        (self.position_of(id).ok()).filter(|position| self.entries[*position].id == *id)
    }

    /// Changes whenever an entry is added, replaced or removed, or its
    /// metadata changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Shown or shadowed; `None` when no entry has that id (e.g. removed or
    /// renamed by a hot-reload).
    pub fn find(&self, id: &LibraryEntryId) -> Option<&LibraryEntry> {
        (self.shown_position(id))
            .map(|position| &self.entries[position])
            .or_else(|| self.shadowed.iter().find(|shadowed| shadowed.id == *id))
    }

    fn find_mut(&mut self, id: &LibraryEntryId) -> Option<&mut LibraryEntry> {
        match self.shown_position(id) {
            Some(position) => self.entries.get_mut(position),
            None => self.shadowed.iter_mut().find(|shadowed| shadowed.id == *id),
        }
    }

    /// The entries shown, sorted by place: a shadowed one is not among them.
    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    /// The entry shown at the library path `path` ([`LibraryEntryId::library_path`]): the
    /// user's, where it shadows a shipped one. `None` when none is there; a user error naming
    /// both files when two of different extensions are (`Shapes/Disk.clbbrick` and
    /// `Shapes/Disk.fs`), which a library path cannot tell apart.
    pub fn find_by_library_path(&self, path: &str) -> Result<Option<&LibraryEntry>> {
        let mut found = (self.entries.iter()).filter(|entry| entry.id.library_path() == Some(path));
        let first = found.next();
        if let (Some(first), Some(second)) = (first, found.next()) {
            return Err(user_error!(
                "two library files are at '{path}': '{}' and '{}'",
                first.id,
                second.id
            )
            .fix("rename one of them: what names a library file leaves its extension out"));
        }
        Ok(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
{outputs: [{id: "main", type: {kind: "Number"}}]}
```

```wgsl
fn main() -> f32 { return 1.0; }
```
"#;
        lib.add_or_replace_entry(
            LibraryEntry::of_brick(&entry_id("Shapes/Disk.clbbrick"), brick)
                .unwrap()
                .0,
        );
        assert!(lib.find_by_library_path("Shapes/Disk").unwrap().is_some());
        lib.add_or_replace_isf(&entry_id("Shapes/Disk.fs"), GENERATOR_ISF.into())
            .unwrap();
        assert!(lib.find_by_library_path("Shapes/Disk").is_err());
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

    /// The user's entry hides the shipped one at the same place, which stays
    /// findable - a project's copy still names it - and shows again once the
    /// user's goes, whatever order the two arrive in.
    #[test]
    fn a_user_entry_shadows_a_shipped_one_at_the_same_place() {
        let shipped = entry_id("node.fs");
        let user = LibraryEntryId::File {
            library: Library::User,
            path: "node.fs".into(),
        };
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
            assert!(!shown(&lib).contains(&shipped));
            assert!(lib.find(&shipped).is_some());

            lib.remove_entry(&user);
            assert!(shown(&lib).contains(&shipped));
            assert!(lib.find(&user).is_none());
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
{ inputs: [{id: "strength", type: {kind: "Number"}, default: 1}] }
```

```wgsl
struct EvolveIn { velocity: Vec }
struct EvolveOut { velocity: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.velocity * strength()); }
```
"#;
        std::fs::write(folder.join("damp.clbparticlerule"), rule).unwrap();
        let id = entry_id("damp.clbparticlerule");
        let (entry, _) = LibraryEntry::read(root.path(), &id).unwrap();
        assert_eq!(
            entry.source().entry_kind(),
            coollab_formats::EntryKind::Rule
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
            let (entry, _) = LibraryEntry::read(root.path(), &entry_id(name)).unwrap();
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

//! The project's copies of library entries. Placing a node from the library
//! copies its entry into the project first, so a project keeps working
//! whatever happens to the library, and only changes when the user accepts a
//! newer version. A copy is a scene of the project, which no scene tab lists:
//! it is reached through the nodes that use it. See `211-Scenes and Library
//! Copies.md`.

use super::SceneId;
use compiler_frontend::scene_library::{
    Catalog, Library, LibraryEntry, LibraryEntryId, NodeDefinition, SceneLibrary,
};
use loro::LoroDoc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, internal_error};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryCopy {
    /// The entry's name when it was copied.
    pub name: String,
    pub source: String,
    pub origin: Origin,
}

/// Where a copy comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub entry: LibraryEntryId,
    /// Of `source`, which was the entry's when it was copied: the entry's own
    /// hash differing means the library has another version. A string in the
    /// document, which holds no unsigned 64-bit number.
    #[serde(with = "hash_as_string")]
    pub content_hash: u64,
}

impl LibraryCopy {
    /// `None` for a builtin, which is no file to copy.
    pub fn of(entry: &LibraryEntry) -> Option<Self> {
        Some(Self {
            name: entry.definition.name.clone(),
            source: entry.definition.source()?.to_owned(),
            origin: Origin {
                entry: entry.id.clone(),
                content_hash: entry.definition.content_hash()?,
            },
        })
    }

    /// The library's version of the entry, when it differs from this copy:
    /// what accepting an update would bring. `None` too when the entry is
    /// gone - the copy keeps working, and there is nothing to update to.
    pub fn update_in<'a>(&self, library: &'a SceneLibrary) -> Option<&'a LibraryEntry> {
        library
            .find(&self.origin.entry)
            .filter(|entry| entry.definition.content_hash() != Some(self.origin.content_hash))
    }

    /// Parses the copy's source, as the library would its file. Its relative
    /// paths resolve against its entry's library folder.
    // TODO(Assets) the files an ISF reads by a relative path, copied into the
    // project with it (`208-Project Assets.md`).
    pub fn parse(&self, roots: &BTreeMap<Library, PathBuf>) -> Result<NodeDefinition> {
        let root = roots
            .get(&self.origin.entry.library)
            .map_or(Path::new("."), PathBuf::as_path);
        let (entry, _warnings) = LibraryEntry::parse(root, &self.origin.entry, &self.source)?;
        Ok(entry.definition)
    }
}

/// The definitions a project's nodes name, through its copies: what its
/// graphs are instantiated and compiled with.
pub struct ProjectCatalog<'a> {
    pub(super) copies: &'a BTreeMap<SceneId, LibraryCopy>,
    /// By content hash: copies of one source share one.
    pub(super) definitions: &'a BTreeMap<u64, Result<NodeDefinition>>,
}

impl Catalog for ProjectCatalog<'_> {
    type Key = SceneId;

    fn definition(&self, scene: &SceneId) -> Result<&NodeDefinition> {
        let copy = self.copies.get(scene).with_internal_context(|| {
            format!("a node runs scene {scene}, which the project lacks")
        })?;
        match self.definitions.get(&copy.origin.content_hash) {
            Some(Ok(definition)) => Ok(definition),
            Some(Err(error)) => Err(error.clone()),
            None => Err(internal_error!(
                "the copy of '{}' was never parsed",
                copy.name
            )),
        }
    }
}

impl ProjectCatalog<'_> {
    pub fn copy(&self, scene: SceneId) -> Option<&LibraryCopy> {
        self.copies.get(&scene)
    }

    /// The name of the copy at `scene`, as nodes and cards show it.
    pub fn name(&self, scene: SceneId) -> &str {
        self.copy(scene)
            .map_or("(missing)", |copy| copy.name.as_str())
    }
}

/// Every library copy `loro` holds, parsed: what opening a project does off
/// the UI thread. A copy that does not parse any more is kept as its error,
/// shown on the nodes using it.
pub fn parse_copies(
    loro: &LoroDoc,
    roots: &BTreeMap<Library, PathBuf>,
) -> Result<BTreeMap<u64, Result<NodeDefinition>>> {
    let (_, copies) = super::store::scenes(loro)?;
    let mut definitions = BTreeMap::new();
    for copy in copies.values() {
        definitions
            .entry(copy.origin.content_hash)
            .or_insert_with(|| copy.parse(roots).map_err(|error| unparsable(copy, error)));
    }
    Ok(definitions)
}

/// The error a copy that does not parse any more is reported with.
pub(super) fn unparsable(copy: &LibraryCopy, error: Error) -> Error {
    error
        .context(format!(
            "the project's copy of '{}' does not load",
            copy.name
        ))
        .fix("update it from the library, if the library has a version that loads")
}

mod hash_as_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(hash: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hash.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

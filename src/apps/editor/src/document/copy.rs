//! The project's copies of library entries. Placing a node from the library
//! copies its entry into the project first, so a project keeps working
//! whatever happens to the library, and only changes when the user accepts a
//! newer version. A copy is a scene of the project, which no scene tab lists:
//! it is reached through the nodes that use it. An ISF's copy holds its
//! vertex shader too, and names its IMPORTED images as assets of the project,
//! so nothing it reads stays in the library. See `211-Scenes and Library
//! Copies.md` and `208-Project Assets.md`.

use super::{Asset, AssetFile, AssetId, Document, Edit, ImageScene, SceneId};
use compiler_frontend::isf_source::{ImportedFile, IsfSource};
use compiler_frontend::scene_library::{
    Catalog, DefinitionSource, LibraryEntry, LibraryEntryId, NodeDefinition, SceneLibrary,
};
use loro::LoroDoc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use utils::{Error, OptionExt, Result, internal_error};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IsfScene {
    /// The entry's name when it was copied.
    pub name: String,
    pub source: String,
    pub vertex_shader: Option<String>,
    /// The asset each IMPORTED `PATH` loads.
    pub imported: BTreeMap<String, AssetId>,
    pub origin: Origin,
}

/// Where a scene that was not authored comes from, and what it held then:
/// its origin holding something else is an update to offer.
///
/// The hashes are strings in the document, which holds no unsigned 64-bit
/// number. Told apart by their fields: a document written before files could
/// be imported holds the library form alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Origin {
    /// Placed from a library: one of the copies no list shows.
    Library {
        entry: LibraryEntryId,
        #[serde(with = "hash_as_string")]
        #[schemars(with = "String")]
        content_hash: u64,
    },
    /// Imported from a file of the user's.
    File {
        path: PathBuf,
        #[serde(with = "hash_as_string")]
        #[schemars(with = "String")]
        content_hash: u64,
    },
}

impl Origin {
    /// `None` for a builtin, which is never copied.
    pub fn of(entry: &LibraryEntry) -> Option<Self> {
        Some(Self::Library {
            entry: entry.id.clone(),
            content_hash: entry.definition.content_hash()?,
        })
    }

    /// Of what the scene held when it came in.
    pub fn content_hash(&self) -> u64 {
        match self {
            Origin::Library { content_hash, .. } | Origin::File { content_hash, .. } => {
                *content_hash
            }
        }
    }

    /// The library entry it was placed from, if it was.
    pub fn entry(&self) -> Option<&LibraryEntryId> {
        match self {
            Origin::Library { entry, .. } => Some(entry),
            Origin::File { .. } => None,
        }
    }
}

impl IsfScene {
    /// Parses the copy as the library would its file, its images read from
    /// the project's `assets`.
    pub fn parse(&self, assets: &BTreeMap<AssetId, Asset>) -> Result<NodeDefinition> {
        let imported = self
            .imported
            .iter()
            .map(|(name, id)| {
                let asset = assets.get(id).with_context(|| {
                    format!(
                        "the image '{name}' of '{}' is not in the project",
                        self.name
                    )
                })?;
                let file = ImportedFile {
                    path: asset.path(*id),
                    content_hash: asset.content_hash.with_internal_context(|| {
                        format!("the image '{name}' of '{}' is a link", self.name)
                    })?,
                };
                Ok((name.clone(), file))
            })
            .collect::<Result<_>>()?;
        let source = IsfSource {
            text: self.source.clone(),
            vertex_shader: self.vertex_shader.clone(),
            imported,
        };
        let (definition, _warnings) = NodeDefinition::isf(&self.name, source)?;
        Ok(definition)
    }
}

impl Document {
    /// The project's copy of `entry`, and the edits its IMPORTED images need
    /// before it is added. An image shares the project's asset of the same
    /// bytes. When the copy updates the one at `previous`, an image that
    /// changed overwrites the asset it had when no other scene uses that one,
    /// and gets one of its own otherwise. Edits never touch files: the
    /// asset's file is copied from the library's afterwards
    /// (`project::CopyAssetFiles`). `None` for what is no ISF.
    pub fn copy_of(
        &self,
        entry: &LibraryEntry,
        previous: Option<SceneId>,
    ) -> Result<Option<(IsfScene, Vec<Edit>)>> {
        let (Some(origin), Some(DefinitionSource::Isf(source))) =
            (Origin::of(entry), entry.definition.source())
        else {
            return Ok(None);
        };
        let (copy, edits) = self.isf_scene_of(&entry.definition.name, source, origin, previous)?;
        Ok(Some((copy, edits)))
    }

    /// The scene of the ISF `source`, named `name`, and the edits its IMPORTED
    /// images need before it is added - each held as [`Self::asset_for`]
    /// says, replacing the one the scene at `previous` held for its `PATH`.
    pub fn isf_scene_of(
        &self,
        name: &str,
        source: &IsfSource,
        origin: Origin,
        previous: Option<SceneId>,
    ) -> Result<(IsfScene, Vec<Edit>)> {
        let previous_imported = previous
            .and_then(|scene| self.isfs.get(&scene))
            .map(|copy| &copy.imported);
        let mut edits = Vec::new();
        let mut imported = BTreeMap::new();
        for (path, file) in &source.imported {
            let previous_asset = previous_imported.and_then(|imported| imported.get(path).copied());
            let id = self.asset_for(file, previous_asset, previous, &mut edits)?;
            imported.insert(path.clone(), id);
        }
        let scene = IsfScene {
            name: name.to_owned(),
            source: source.text.clone(),
            vertex_shader: source.vertex_shader.clone(),
            imported,
            origin,
        };
        Ok((scene, edits))
    }

    /// The asset that holds `file` for the scene at `scene`, where it held
    /// `previous`: kept when it holds the same bytes, overwritten when no
    /// other scene uses it, otherwise the project's asset of the same bytes,
    /// or a new one. Pushes the edits that needs.
    fn asset_for(
        &self,
        file: &ImportedFile,
        previous: Option<AssetId>,
        scene: Option<SceneId>,
        edits: &mut Vec<Edit>,
    ) -> Result<AssetId> {
        let previous = previous.and_then(|id| Some((id, self.assets.get(&id)?)));
        match previous {
            Some((id, asset)) if asset.content_hash == Some(file.content_hash) => return Ok(id),
            Some((id, asset)) if !self.asset_used_elsewhere(id, scene) => {
                edits.push(Edit::UpdateAsset {
                    id,
                    asset: Asset {
                        origin: Some(file.path.clone()),
                        content_hash: Some(file.content_hash),
                        revision: asset.revision + 1,
                        ..asset.clone()
                    },
                });
                return Ok(id);
            }
            _ => {}
        }
        if let Some(id) = self.asset_holding(file.content_hash) {
            return Ok(id);
        }
        let id = AssetId::new()?;
        edits.push(Edit::AddAsset {
            id,
            asset: stored_copy_of(file),
        });
        Ok(id)
    }

    /// The project's copy of the image `entry`, and the edit its asset needs
    /// before it is added - none when the project already stores its bytes.
    /// `None` for what is no image.
    pub fn image_copy_of(&self, entry: &LibraryEntry) -> Result<Option<(ImageScene, Vec<Edit>)>> {
        let (Some(origin), Some(DefinitionSource::Image(file))) =
            (Origin::of(entry), entry.definition.source())
        else {
            return Ok(None);
        };
        let mut edits = Vec::new();
        let asset = self.asset_for(file, None, None, &mut edits)?;
        let scene = ImageScene {
            name: entry.definition.name.clone(),
            asset,
            origin: Some(origin),
        };
        Ok(Some((scene, edits)))
    }

    /// The library's version of what the scene at `scene` was placed from,
    /// when it differs from the scene's: what accepting an update brings.
    pub fn update_in<'a>(
        &self,
        scene: SceneId,
        library: &'a SceneLibrary,
    ) -> Option<&'a LibraryEntry> {
        let origin = match (self.isfs.get(&scene), self.images.get(&scene)) {
            (Some(isf), _) => &isf.origin,
            (None, Some(image)) => image.origin.as_ref()?,
            (None, None) => return None,
        };
        library
            .find(origin.entry()?)
            .filter(|entry| entry.definition.content_hash() != Some(origin.content_hash()))
    }

    /// The edits that bring the scene at `scene` to `entry`, the library's
    /// newer version of it. An image overwrites its asset when no other scene
    /// uses it, and gets its own otherwise; an ISF's images do the same
    /// ([`Self::copy_of`]).
    pub fn update_edits(&self, scene: SceneId, entry: &LibraryEntry) -> Result<Vec<Edit>> {
        if let Some(image) = self.images.get(&scene) {
            let (Some(origin), Some(DefinitionSource::Image(file))) =
                (Origin::of(entry), entry.definition.source())
            else {
                return Err(internal_error!(
                    "updating the image {} to {}, which is no image",
                    image.name,
                    entry.id.name
                ));
            };
            let mut edits = Vec::new();
            let asset = self.asset_for(file, Some(image.asset), Some(scene), &mut edits)?;
            edits.push(Edit::UpdateImage {
                id: scene,
                scene: ImageScene {
                    asset,
                    origin: Some(origin),
                    ..image.clone()
                },
            });
            return Ok(edits);
        }
        let (copy, mut edits) = self
            .copy_of(entry, Some(scene))?
            .with_internal_context(|| format!("the library's {} has no source", entry.id.name))?;
        edits.push(Edit::UpdateIsf { id: scene, copy });
        Ok(edits)
    }

    /// The edits that bring the ISF imported at `scene` to `source`, what its
    /// file holds now.
    pub fn isf_file_update_edits(&self, scene: SceneId, source: &IsfSource) -> Result<Vec<Edit>> {
        let isf = self
            .isfs
            .get(&scene)
            .with_internal_context(|| format!("updating ISF {scene}, which is not there"))?;
        let Origin::File { path, .. } = &isf.origin else {
            return Err(internal_error!(
                "updating {} from a file, but it came from a library",
                isf.name
            ));
        };
        let origin = Origin::File {
            path: path.clone(),
            content_hash: source.content_hash(),
        };
        let (copy, mut edits) = self.isf_scene_of(&isf.name, source, origin, Some(scene))?;
        edits.push(Edit::UpdateIsf { id: scene, copy });
        Ok(edits)
    }

    /// The edits that bring the image imported at `scene` to what its file
    /// holds now, `content_hash`: its asset overwritten, or a new one when
    /// another scene uses it.
    pub fn image_file_update_edits(&self, scene: SceneId, content_hash: u64) -> Result<Vec<Edit>> {
        let image = self
            .images
            .get(&scene)
            .with_internal_context(|| format!("updating image {scene}, which is not there"))?;
        let path = self
            .assets
            .get(&image.asset)
            .and_then(|asset| asset.origin.clone())
            .with_internal_context(|| {
                format!("updating {}, which came from no file", image.name)
            })?;
        let file = ImportedFile { path, content_hash };
        let mut edits = Vec::new();
        let asset = self.asset_for(&file, Some(image.asset), Some(scene), &mut edits)?;
        if asset != image.asset {
            edits.push(Edit::UpdateImage {
                id: scene,
                scene: ImageScene {
                    asset,
                    ..image.clone()
                },
            });
        }
        Ok(edits)
    }

    /// A stored asset whose file holds `content_hash`, to share it.
    pub fn asset_holding(&self, content_hash: u64) -> Option<AssetId> {
        self.assets
            .iter()
            .find(|(_, asset)| {
                asset.content_hash == Some(content_hash)
                    && matches!(asset.file, AssetFile::Stored { .. })
            })
            .map(|(id, _)| *id)
    }

    /// Whether a scene other than `scene` uses the asset.
    fn asset_used_elsewhere(&self, asset: AssetId, scene: Option<SceneId>) -> bool {
        let by_copy = self.isfs.iter().any(|(id, copy)| {
            Some(*id) != scene && copy.imported.values().any(|used| *used == asset)
        });
        let by_image = self
            .images
            .iter()
            .any(|(id, image)| Some(*id) != scene && image.asset == asset);
        by_copy || by_image
    }
}

/// An asset stored in the project, to be copied from `file`.
fn stored_copy_of(file: &ImportedFile) -> Asset {
    let extension = file
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_owned();
    Asset {
        file: AssetFile::Stored { extension },
        origin: Some(file.path.clone()),
        content_hash: Some(file.content_hash),
        revision: 0,
    }
}

/// The definitions a project's nodes name, through its copies and its
/// images: what its graphs are instantiated and compiled with.
pub struct ProjectCatalog<'a> {
    pub(super) isfs: &'a BTreeMap<SceneId, IsfScene>,
    /// By content hash: copies of one source share one.
    pub(super) definitions: &'a BTreeMap<u64, Result<NodeDefinition>>,
    pub(super) images: &'a BTreeMap<SceneId, ImageScene>,
    pub(super) image_definitions: &'a BTreeMap<SceneId, NodeDefinition>,
}

impl Catalog for ProjectCatalog<'_> {
    type Key = SceneId;

    fn definition(&self, scene: &SceneId) -> Result<&NodeDefinition> {
        if let Some(definition) = self.image_definitions.get(scene) {
            return Ok(definition);
        }
        let copy = self.isfs.get(scene).with_internal_context(|| {
            format!("a node runs scene {scene}, which the project lacks")
        })?;
        match self.definitions.get(&copy.origin.content_hash()) {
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
    pub fn copy(&self, scene: SceneId) -> Option<&IsfScene> {
        self.isfs.get(&scene)
    }

    /// The scenes the user brought into the project, not those placed from a
    /// library: what the Project lists. Each with what a node running it
    /// runs, sorted by name.
    pub fn imported(&self) -> Vec<(SceneId, &str, &NodeDefinition)> {
        let isfs = self.isfs.iter().filter_map(|(id, isf)| {
            let Origin::File { content_hash, .. } = &isf.origin else {
                return None;
            };
            let definition = self.definitions.get(content_hash)?.as_ref().ok()?;
            Some((*id, isf.name.as_str(), definition))
        });
        let images = self
            .images
            .iter()
            .filter(|(_, image)| image.origin.is_none())
            .filter_map(|(id, image)| {
                Some((*id, image.name.as_str(), self.image_definitions.get(id)?))
            });
        let mut imported: Vec<_> = isfs.chain(images).collect();
        imported.sort_by(|(_, a, _), (_, b, _)| a.cmp(b));
        imported
    }

    /// The name of the scene a node runs, as nodes and cards show it.
    pub fn name(&self, scene: SceneId) -> &str {
        match (self.copy(scene), self.images.get(&scene)) {
            (Some(copy), _) => &copy.name,
            (None, Some(image)) => &image.name,
            (None, None) => "(missing)",
        }
    }
}

/// Every library copy `loro` holds, parsed: what opening a project does off
/// the UI thread. A copy that does not parse any more is kept as its error,
/// shown on the nodes using it.
pub fn parse_isfs(loro: &LoroDoc) -> Result<BTreeMap<u64, Result<NodeDefinition>>> {
    let isfs = super::store::scenes(loro)?.isfs;
    let assets = super::store::assets(loro)?;
    let mut definitions = BTreeMap::new();
    for copy in isfs.values() {
        definitions
            .entry(copy.origin.content_hash())
            .or_insert_with(|| copy.parse(&assets).map_err(|error| unparsable(copy, error)));
    }
    Ok(definitions)
}

/// The error a copy that does not parse any more is reported with.
pub(super) fn unparsable(copy: &IsfScene, error: Error) -> Error {
    error
        .context(format!(
            "the project's copy of '{}' does not load",
            copy.name
        ))
        .fix("update it from the library, if the library has a version that loads")
}

pub(super) mod hash_as_string {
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

/// [`hash_as_string`] for an optional hash.
pub(super) mod optional_hash_as_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(hash: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
        match hash {
            Some(hash) => serializer.serialize_some(&hash.to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|hash| hash.parse().map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::def_id;
    use std::path::Path;

    const TEXTURED: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#;

    /// The library's `name`, importing `noise.png`, which holds `image`.
    fn entry(root: &Path, name: &str, image: &str) -> LibraryEntry {
        let id = def_id(name);
        let folder = root.join(&id.tab).join(&id.category);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("noise.png"), image).unwrap();
        LibraryEntry::parse(root, &id, TEXTURED).unwrap().0
    }

    /// Adds the copy of `entry`, or updates the one at `previous` to it.
    fn copy(document: &mut Document, entry: &LibraryEntry, previous: Option<SceneId>) -> SceneId {
        let (copy, edits) = document.copy_of(entry, previous).unwrap().unwrap();
        for edit in edits {
            edit.apply(document).unwrap();
        }
        let id = previous.unwrap_or_else(|| SceneId::new().unwrap());
        match previous {
            Some(_) => Edit::UpdateIsf { id, copy },
            None => Edit::AddIsf { id, copy },
        }
        .apply(document)
        .unwrap();
        id
    }

    fn imported(document: &Document, scene: SceneId) -> AssetId {
        document.isfs[&scene].imported["noise.png"]
    }

    /// Updating one of two ISFs sharing an image to a new version of it
    /// leaves the other's alone.
    #[test]
    fn isfs_share_an_image_until_one_changes_it() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::new();
        let first = copy(&mut document, &entry(root.path(), "a.fs", "old"), None);
        let second = copy(&mut document, &entry(root.path(), "b.fs", "old"), None);
        assert_eq!(imported(&document, first), imported(&document, second));
        assert_eq!(document.assets.len(), 1);

        let changed = entry(root.path(), "a.fs", "new");
        copy(&mut document, &changed, Some(first));
        assert_ne!(imported(&document, first), imported(&document, second));
        assert_eq!(document.assets.len(), 2);
    }

    /// An image nothing else uses is overwritten by its update, not kept as
    /// another version.
    #[test]
    fn an_unshared_image_is_overwritten_by_an_update() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::new();
        let scene = copy(&mut document, &entry(root.path(), "a.fs", "old"), None);
        let asset = imported(&document, scene);
        let before = document.assets[&asset].clone();

        copy(
            &mut document,
            &entry(root.path(), "a.fs", "new"),
            Some(scene),
        );
        assert_eq!(imported(&document, scene), asset);
        let after = &document.assets[&asset];
        assert_ne!(after.content_hash, before.content_hash);
        assert!(after.revision > before.revision);
    }
}

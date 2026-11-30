//! Scenes brought into the project from elsewhere: a library entry placed, a
//! file of the user's imported, either's newer version. The project holds its
//! own copy, so it keeps working whatever happens to where it came from, and
//! only changes when the user accepts a newer version - or follows it. The
//! files a scene reads become assets, held by one rule ([`AssetPlan::asset_for`]),
//! copied in afterwards (`project::BringInAssetFiles`): edits never touch files.
//! See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::scene::default_functions_of;
use super::{
    Asset, AssetFile, AssetId, Document, Edit, NewVersion, Origin, PortableScene, SceneId,
    new_scene_id,
};
use coollab_scenes::{Library, LibraryEntry, SceneLibrary};
use scene_format::FileOnDisk;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result};

/// The assets one update holds its files in, and the edits that brings,
/// which the document does not hold yet: consulted first, so two files of
/// one scene never overwrite one asset twice, and two of the same bytes
/// share one.
#[derive(Default)]
pub struct AssetPlan {
    /// The asset each hash of bytes will be held by.
    by_content_hash: BTreeMap<u64, AssetId>,
    /// The assets an edit overwrites already.
    overwritten: BTreeSet<AssetId>,
    edits: Vec<Edit>,
}

impl AssetPlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_edits(self) -> Vec<Edit> {
        self.edits
    }

    /// The asset that holds `file`'s bytes for `scene`: reused, overwritten
    /// or new, so one plan never overwrites an asset twice; records the edits
    /// it needs. A file whose bytes are not known is never the same as
    /// another.
    pub fn asset_for(
        &mut self,
        document: &Document,
        file: &FileOnDisk,
        previous_asset: Option<AssetId>,
        scene: Option<SceneId>,
    ) -> Result<AssetId> {
        if let Some(id) = file
            .content_hash
            .and_then(|content_hash| self.by_content_hash.get(&content_hash))
        {
            return Ok(*id);
        }
        let reused = self
            .reuse_previous(document, file, previous_asset, scene)
            .or_else(|| {
                file.content_hash
                    .and_then(|content_hash| document.asset_holding(content_hash))
                    .filter(|id| !self.overwritten.contains(id))
            });
        let id = match reused {
            Some(id) => id,
            None => {
                let id = AssetId::new()?;
                self.edits.push(Edit::AddAsset {
                    id,
                    asset: stored_asset(document, file, 0),
                });
                id
            }
        };
        if let Some(content_hash) = file.content_hash {
            self.by_content_hash.entry(content_hash).or_insert(id);
        }
        Ok(id)
    }

    /// The asset the scene held this file in, kept when it holds the same
    /// bytes, or overwritten when no other scene uses it; `None` when
    /// neither fits.
    fn reuse_previous(
        &mut self,
        document: &Document,
        file: &FileOnDisk,
        previous_asset: Option<AssetId>,
        scene: Option<SceneId>,
    ) -> Option<AssetId> {
        let id = previous_asset?;
        let asset = document.assets.get(&id)?;
        if self.overwritten.contains(&id) {
            return None;
        }
        if file.content_hash.is_some() && asset.content_hash == file.content_hash {
            return Some(id);
        }
        if document.asset_used_elsewhere(id, scene) {
            return None;
        }
        self.edits.push(Edit::UpdateAsset {
            id,
            asset: stored_asset(document, file, asset.revision + 1),
        });
        self.overwritten.insert(id);
        Some(id)
    }
}

/// An asset stored in the project, copied in from `file`.
fn stored_asset(document: &Document, file: &FileOnDisk, revision: u64) -> Asset {
    Asset {
        file: AssetFile::stored_like(&file.path),
        copy_from: Some(file.path.clone()),
        content_hash: file.content_hash,
        revision,
        refreshed_by: document.own_name(),
    }
}

impl Document {
    /// The scene of `version`, named `name`, and the edits its files need
    /// before it is added - each held as [`AssetPlan::asset_for`] says,
    /// replacing the one the scene at `previous_scene` held under the same
    /// name.
    pub fn scene_from(
        &self,
        name: &str,
        version: NewVersion,
        previous_scene: Option<SceneId>,
    ) -> Result<(PortableScene, Vec<Edit>)> {
        let previous_files = previous_scene
            .and_then(|scene| self.scenes.get(&scene))
            .and_then(|scene| scene.copy_source())
            .map(|source| source.files_by_name().collect::<Vec<_>>())
            .unwrap_or_default();
        let mut plan = AssetPlan::new();
        let source = version.source.try_map_files(|file_name, file| {
            let previous_asset = previous_files
                .iter()
                .find(|(name, _)| *name == file_name)
                .map(|(_, asset)| **asset);
            plan.asset_for(self, file, previous_asset, previous_scene)
        })?;
        let scene = PortableScene {
            name: name.to_owned(),
            origin: Some(version.origin),
            metadata: version.metadata,
            source,
        };
        Ok((scene, plan.into_edits()))
    }

    /// A new id, and the edits that add the scene of `version` under it,
    /// named `name` unless a scene already is ([`Document::unused_copy_name`]),
    /// with its files - and with the default functions it may place
    /// ([`Self::default_function_edits`]).
    pub fn add_edits(
        &self,
        name: &str,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<(SceneId, Vec<Edit>)> {
        let name = self.unused_copy_name(name);
        let defaults = self.default_function_edits(
            &version.default_functions,
            version.origin.library(),
            library,
            &[&name],
        )?;
        let (scene, mut edits) = self.scene_from(&name, version, None)?;
        let id = new_scene_id()?;
        edits.push(Edit::AddCopy { id, scene });
        edits.extend(defaults);
        Ok((id, edits))
    }

    /// The edits adding a copy of each library entry a UiNode may run as a default function
    /// placed by an unwired input, of those at `paths` and theirs, that the project holds no
    /// copy of yet ([`Self::default_functions_to_copy`]), each named unlike the project's scenes
    /// and `beside`: what adding or updating a scene copies along, so no way of bringing a
    /// scene in can forget them (`309-Default Functions.md`).
    fn default_function_edits(
        &self,
        paths: &[String],
        declared_in: Library,
        library: &SceneLibrary,
        beside: &[&str],
    ) -> Result<Vec<Edit>> {
        let mut taken: Vec<String> = beside.iter().map(|name| (*name).to_owned()).collect();
        let mut edits = Vec::new();
        for default in self.default_functions_to_copy(paths, declared_in, library)? {
            let name = self.unused_copy_name_beside(default.id.display_name(), &taken);
            let (scene, files) = self.scene_from(&name, NewVersion::of_entry(default), None)?;
            edits.extend(files);
            edits.push(Edit::AddCopy {
                id: new_scene_id()?,
                scene,
            });
            taken.push(name);
        }
        Ok(edits)
    }

    /// The scene of this origin the project already holds, to share it rather
    /// than copy again.
    pub fn existing_copy(&self, origin: &Origin) -> Option<SceneId> {
        self.copies_and_tables()
            .find(|(_, scene)| scene.origin() == Some(origin))
            .map(|(id, _)| id)
    }

    /// The library entries a UiNode may run as the default functions at `paths`, theirs
    /// included, of which the project holds no copy yet: what placing it copies with it, at the
    /// library's version, once per project. Each is a library copy, so no list shows it; a path
    /// the library has no entry at is left out, for the compile to name.
    fn default_functions_to_copy<'library>(
        &self,
        paths: &[String],
        declared_in: Library,
        library: &'library SceneLibrary,
    ) -> Result<Vec<&'library LibraryEntry>> {
        let mut to_copy = Vec::new();
        let mut seen = BTreeSet::new();
        let mut paths: Vec<(String, Library)> = (paths.iter())
            .map(|path| (path.clone(), declared_in))
            .collect();
        while let Some((path, declared_in)) = paths.pop() {
            if self.entries.scenes.default_function(&path).is_some() || !seen.insert(path.clone()) {
                continue;
            }
            let Some(entry) = library.find_by_library_path(&path, declared_in)? else {
                continue;
            };
            let its_library = entry.id.library().unwrap_or(Library::Shipped);
            paths.extend(
                (default_functions_of(entry.interface()).into_iter())
                    .map(|path| (path, its_library)),
            );
            to_copy.push(entry);
        }
        Ok(to_copy)
    }

    /// The edit that brings the copy `existing` of `version`'s origin
    /// ([`Self::existing_copy`]), reused rather than copied again, to describe
    /// its origin as `version` does: a sidecar edited since made no new
    /// version, so nothing told the copy. `None` when it already does.
    pub fn reuse_edit(&self, existing: SceneId, version: NewVersion) -> Option<Edit> {
        let described = self.scenes.get(&existing).map(|copy| &copy.metadata);
        (described != Some(&version.metadata)).then_some(Edit::SetMetadata {
            scene: existing,
            metadata: version.metadata,
        })
    }

    /// The library's version of what the scene at `scene` was placed from,
    /// when it differs from the scene's: what accepting an update brings.
    pub fn library_update(&self, scene: SceneId, library: &SceneLibrary) -> Option<NewVersion> {
        let origin = self.scenes.get(&scene)?.origin()?;
        let entry = library.find(origin.entry()?)?;
        // The entry is the one the scene names, so only the versions can differ.
        (entry.version_hash() != origin.version_hash()).then(|| NewVersion::of_entry(entry))
    }

    /// The edits that bring the scene at `scene` to `version`, the newer
    /// version of what it came from. Its files are held as
    /// [`AssetPlan::asset_for`] says; the default functions its new version may place are
    /// copied along ([`Self::default_function_edits`]).
    pub fn update_edits(
        &self,
        scene: SceneId,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<Vec<Edit>> {
        let name = self
            .scenes
            .get(&scene)
            .with_internal_context(|| format!("updating scene {scene}, which is not there"))?
            .name()
            .to_owned();
        let defaults = self.default_function_edits(
            &version.default_functions,
            version.origin.library(),
            library,
            &[],
        )?;
        let (updated, mut edits) = self.scene_from(&name, version, Some(scene))?;
        edits.push(Edit::UpdateCopy {
            id: scene,
            origin: updated.origin,
            metadata: updated.metadata,
            source: updated.source,
        });
        edits.extend(defaults);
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
        self.scenes
            .iter()
            .any(|(id, held)| Some(*id) != scene && held.assets().contains(&asset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::entry_id;
    use coollab_scenes::{CopySource, LibraryEntry, SceneCopySource};
    use std::path::Path;

    const TEXTURED: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#;

    /// Imports two images, `noise.png` and `grain.png`.
    const TWO_TEXTURES: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" }, "grain": { "PATH": "grain.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)) + IMG_NORM_PIXEL(grain, vec2(0.5)); }"#;

    /// The library's `name`, of ISF `source`, beside each `(file, bytes)` of
    /// `images`.
    fn entry(root: &Path, name: &str, source: &str, images: &[(&str, &str)]) -> LibraryEntry {
        let id = entry_id(name);
        let folder = root.to_owned();
        utils::create_folder(&folder).unwrap();
        for (file, bytes) in images {
            std::fs::write(folder.join(file), bytes).unwrap();
        }
        LibraryEntry::read_isf_beside(root, &id, source).unwrap().0
    }

    /// Adds the copy of `entry`, or updates the one at `previous` to it.
    fn copy(document: &mut Document, entry: &LibraryEntry, previous: Option<SceneId>) -> SceneId {
        let version = NewVersion::of_entry(entry);
        let library = SceneLibrary::new("nodes").unwrap();
        let (id, edits) = match previous {
            Some(scene) => (
                scene,
                document.update_edits(scene, version, &library).unwrap(),
            ),
            None => document
                .add_edits(entry.id.display_name(), version, &library)
                .unwrap(),
        };
        for edit in edits {
            edit.apply(document).unwrap();
        }
        id
    }

    fn imported(document: &Document, scene: SceneId, path: &str) -> AssetId {
        let Some(CopySource::Scene(SceneCopySource::Isf(isf))) =
            document.scene(scene).unwrap().copy_source()
        else {
            panic!("no ISF");
        };
        isf.files[path]
    }

    /// Two files of one scene holding the same bytes share an asset, and an
    /// update that gives them different bytes keeps each on its own: one asset
    /// is never overwritten twice by one update.
    #[test]
    fn two_files_of_one_scene_share_an_asset_until_their_bytes_differ() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::new();
        let scene = copy(
            &mut document,
            &entry(
                root.path(),
                "a.fs",
                TWO_TEXTURES,
                &[("noise.png", "same"), ("grain.png", "same")],
            ),
            None,
        );
        assert_eq!(
            imported(&document, scene, "noise.png"),
            imported(&document, scene, "grain.png")
        );
        assert_eq!(document.assets.len(), 1);

        copy(
            &mut document,
            &entry(
                root.path(),
                "a.fs",
                TWO_TEXTURES,
                &[("noise.png", "noise"), ("grain.png", "grain")],
            ),
            Some(scene),
        );
        let noise = imported(&document, scene, "noise.png");
        let grain = imported(&document, scene, "grain.png");
        assert_ne!(noise, grain);
        assert_ne!(
            document.assets[&noise].content_hash,
            document.assets[&grain].content_hash
        );
    }

    /// Updating one of two ISFs sharing an image to a new version of it
    /// leaves the other's alone.
    #[test]
    fn isfs_share_an_image_until_one_changes_it() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::new();
        let first = copy(
            &mut document,
            &entry(root.path(), "a.fs", TEXTURED, &[("noise.png", "old")]),
            None,
        );
        let second = copy(
            &mut document,
            &entry(root.path(), "b.fs", TEXTURED, &[("noise.png", "old")]),
            None,
        );
        assert_eq!(
            imported(&document, first, "noise.png"),
            imported(&document, second, "noise.png")
        );
        assert_eq!(document.assets.len(), 1);

        let changed = entry(root.path(), "a.fs", TEXTURED, &[("noise.png", "new")]);
        copy(&mut document, &changed, Some(first));
        assert_ne!(
            imported(&document, first, "noise.png"),
            imported(&document, second, "noise.png")
        );
        assert_eq!(document.assets.len(), 2);
    }

    /// An image nothing else uses is overwritten by its update, not kept as
    /// another version.
    #[test]
    fn an_unshared_image_is_overwritten_by_an_update() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::new();
        let scene = copy(
            &mut document,
            &entry(root.path(), "a.fs", TEXTURED, &[("noise.png", "old")]),
            None,
        );
        let asset = imported(&document, scene, "noise.png");
        let before = document.assets[&asset].clone();

        copy(
            &mut document,
            &entry(root.path(), "a.fs", TEXTURED, &[("noise.png", "new")]),
            Some(scene),
        );
        assert_eq!(imported(&document, scene, "noise.png"), asset);
        let after = &document.assets[&asset];
        assert_ne!(after.content_hash, before.content_hash);
        assert!(after.revision > before.revision);
    }
}

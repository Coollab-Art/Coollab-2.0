//! Scenes brought into the project from elsewhere: a library entry placed, a
//! file of the user's imported, either's newer version. The project holds its
//! own copy, so it keeps working whatever happens to where it came from, and
//! only changes when the user accepts a newer version - or follows it. The
//! files a scene reads become assets, held by one rule ([`Document::asset_for`]),
//! copied in afterwards (`project::CopyAssetFiles`): edits never touch files.
//! See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{
    Asset, AssetFile, AssetId, Document, Edit, NewVersion, Origin, PortableScene, SceneId,
};
use coollab_scenes::SceneLibrary;
use scene_format::FileOnDisk;
use utils::{OptionExt, Result};

impl Document {
    /// The scene of `version`, named `name`, and the edits its files need
    /// before it is added - each held as [`Self::asset_for`] says, replacing
    /// the one the scene at `previous` held under the same name.
    pub fn scene_from(
        &self,
        name: &str,
        version: NewVersion,
        previous: Option<SceneId>,
    ) -> Result<(PortableScene, Vec<Edit>)> {
        let previous_files = previous
            .and_then(|scene| self.scenes.get(&scene))
            .and_then(|scene| scene.file_source())
            .map(|source| source.files_by_name())
            .unwrap_or_default();
        let mut edits = Vec::new();
        let source = version.source.try_map_files(|file_name, file| {
            let previous_asset = previous_files
                .iter()
                .find(|(name, _)| *name == file_name)
                .map(|(_, asset)| **asset);
            self.asset_for(file, previous_asset, previous, &mut edits)
        })?;
        let scene = PortableScene {
            name: name.to_owned(),
            origin: Some(version.origin),
            source,
        };
        Ok((scene, edits))
    }

    /// The asset that holds `file` for the scene at `scene`, where it held
    /// `previous`: kept when it holds the same bytes, overwritten when no
    /// other scene uses it, otherwise the project's asset of the same bytes,
    /// or a new one copied from `file`. A file whose bytes are not known is
    /// never the same as another. Pushes the edits that needs.
    pub fn asset_for(
        &self,
        file: &FileOnDisk,
        previous: Option<AssetId>,
        scene: Option<SceneId>,
        edits: &mut Vec<Edit>,
    ) -> Result<AssetId> {
        let stored = |revision| Asset {
            file: AssetFile::stored_like(&file.path),
            copy_from: Some(file.path.clone()),
            content_hash: file.content_hash,
            revision,
            refreshed_by: self.own_name(),
        };
        let previous = previous.and_then(|id| Some((id, self.assets.get(&id)?)));
        match previous {
            Some((id, asset)) if file.content_hash.is_some() && asset.content_hash == file.content_hash => {
                return Ok(id);
            }
            Some((id, asset)) if !self.asset_used_elsewhere(id, scene) => {
                edits.push(Edit::UpdateAsset {
                    id,
                    asset: stored(asset.revision + 1),
                });
                return Ok(id);
            }
            _ => {}
        }
        if let Some(id) = file
            .content_hash
            .and_then(|content_hash| self.asset_holding(content_hash))
        {
            return Ok(id);
        }
        let id = AssetId::new()?;
        edits.push(Edit::AddAsset {
            id,
            asset: stored(0),
        });
        Ok(id)
    }

    /// The scene of this origin the project already holds, to share it rather
    /// than copy again.
    pub fn existing_copy(&self, origin: &Origin) -> Option<SceneId> {
        self.file_scenes()
            .find(|(_, scene)| scene.origin() == Some(origin))
            .map(|(id, _)| id)
    }

    /// The library's version of what the scene at `scene` was placed from,
    /// when it differs from the scene's: what accepting an update brings.
    pub fn library_update(&self, scene: SceneId, library: &SceneLibrary) -> Option<NewVersion> {
        let origin = self.scenes.get(&scene)?.origin()?;
        let entry = library.find(origin.entry()?)?;
        let version = NewVersion::of_entry(entry);
        (version.origin != *origin).then_some(version)
    }

    /// The edits that bring the scene at `scene` to `version`, the newer
    /// version of what it came from. Its files are held as
    /// [`Self::asset_for`] says.
    pub fn update_edits(&self, scene: SceneId, version: NewVersion) -> Result<Vec<Edit>> {
        let name = self
            .scenes
            .get(&scene)
            .with_internal_context(|| format!("updating scene {scene}, which is not there"))?
            .name()
            .to_owned();
        let (updated, mut edits) = self.scene_from(&name, version, Some(scene))?;
        edits.push(Edit::UpdateFileScene {
            id: scene,
            origin: updated.origin,
            source: updated.source,
        });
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
    use crate::document::test_support::def_id;
    use crate::document::new_scene_id;
    use coollab_scenes::{FileSource, SceneInLibrary};
    use std::path::Path;

    const TEXTURED: &str = r#"/*{ "INPUTS": [], "IMPORTED": { "noise": { "PATH": "noise.png" } } }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(noise, vec2(0.5)); }"#;

    /// The library's `name`, importing `noise.png`, which holds `image`.
    fn entry(root: &Path, name: &str, image: &str) -> SceneInLibrary {
        let id = def_id(name);
        let folder = root.join(&id.tab).join(&id.category);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("noise.png"), image).unwrap();
        SceneInLibrary::parse(root, &id, TEXTURED).unwrap().0
    }

    /// Adds the copy of `entry`, or updates the one at `previous` to it.
    fn copy(document: &mut Document, entry: &SceneInLibrary, previous: Option<SceneId>) -> SceneId {
        let version = NewVersion::of_entry(entry);
        let id = previous.unwrap_or_else(|| new_scene_id().unwrap());
        let edits = match previous {
            Some(scene) => document.update_edits(scene, version).unwrap(),
            None => {
                let (scene, mut edits) =
                    document.scene_from(&entry.id.name, version, None).unwrap();
                edits.push(Edit::AddFileScene { id, scene });
                edits
            }
        };
        for edit in edits {
            edit.apply(document).unwrap();
        }
        id
    }

    fn imported(document: &Document, scene: SceneId) -> AssetId {
        let Some(FileSource::Isf(isf)) = document.scene(scene).unwrap().file_source() else {
            panic!("no ISF");
        };
        isf.files["noise.png"]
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

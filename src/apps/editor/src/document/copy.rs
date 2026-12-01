//! Scenes brought into the project from elsewhere: a library entry placed, a
//! file of the user's imported, either's newer version. The project holds its
//! own copy, so it keeps working whatever happens to where it came from, and
//! only changes when the user accepts a newer version - or follows it. The
//! files a scene reads become assets, held by one rule ([`AssetPlan::asset_for`]),
//! copied in afterwards (`project::BringInAssetFiles`): edits never touch files.
//! See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{
    Asset, AssetFile, AssetId, Dependencies, Document, Edit, NewVersion, NodeId, Origin,
    PortableScene, SceneId, new_scene_id,
};
use coollab_scenes::{CopySource, LibraryEntry, SceneLibrary};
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

/// The copies one change brings into the project besides the one it adds or updates: the
/// library entries its default functions and imports resolve to, those theirs resolve to, each
/// copied once, at the library's version, unless the project holds a copy of that version already.
struct DependencyPlan<'library> {
    library: &'library SceneLibrary,
    /// The copy made of each origin, so a dependency two copies share is copied once, and an import
    /// cycle ends.
    copied: Vec<(Origin, SceneId)>,
    /// The names of the copies the change adds, each unlike the others.
    taken: Vec<String>,
    edits: Vec<Edit>,
}

impl<'library> DependencyPlan<'library> {
    fn new(library: &'library SceneLibrary, taken: Vec<String>) -> Self {
        Self {
            library,
            copied: Vec::new(),
            taken,
            edits: Vec::new(),
        }
    }
}

/// What splitting an outdated copy from one UiNode's entries makes
/// ([`Document::update_only_edits`]).
struct Split {
    /// The copy standing in for each entry met, `None` for one staying as it is.
    renamed: BTreeMap<SceneId, Option<SceneId>>,
    /// Those adding the outdated copy's new version first: the copies they add are named unlike
    /// each other.
    edits: Vec<Edit>,
}

impl Split {
    /// The copy standing in for `id`: itself, unless it is split.
    fn renamed(&self, id: SceneId) -> SceneId {
        (self.renamed.get(&id).copied().flatten()).unwrap_or(id)
    }
}

impl Document {
    /// The scene of `version`, named `name`, depending on `dependencies`, and the edits its
    /// files need before it is added - each held as [`AssetPlan::asset_for`] says, replacing the
    /// one the scene at `previous_scene` held under the same name.
    pub fn scene_from(
        &self,
        name: &str,
        version: NewVersion,
        dependencies: Dependencies,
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
            dependencies,
            follows_origin: false,
        };
        Ok((scene, plan.into_edits()))
    }

    /// A new id, and the edits that add the scene of `version` under it,
    /// named `name` unless a scene already is ([`Document::unused_copy_name`]),
    /// with its files - and with the copies its default functions and imports resolve to
    /// ([`Self::dependencies_of`]).
    pub fn add_edits(
        &self,
        name: &str,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<(SceneId, Vec<Edit>)> {
        let name = self.unused_copy_name(name);
        let mut plan = DependencyPlan::new(library, vec![name.clone()]);
        let dependencies = self.dependencies_of(&version, &mut plan)?;
        let id = new_scene_id()?;
        let (scene, mut edits) = self.scene_from(&name, version, dependencies, None)?;
        edits.push(Edit::AddCopy { id, scene });
        edits.extend(plan.edits);
        Ok((id, edits))
    }

    /// The project's copy of `version`, and the edits it needs: one it holds already whose
    /// dependencies resolve as the library resolves them now, and which does not follow its
    /// origin ([`Self::copy_with`]), shared - its metadata brought in line
    /// ([`Self::reuse_edit`]) - else a new one ([`Self::add_edits`]).
    pub fn copy_edits(
        &self,
        name: &str,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<(SceneId, Vec<Edit>)> {
        let mut plan = DependencyPlan::new(library, Vec::new());
        let dependencies = self.dependencies_of(&version, &mut plan)?;
        // A dependency the plan copies is new, so no copy holding one is.
        if let Some(existing) = self.copy_with(&version.origin, &dependencies, false) {
            return Ok((
                existing,
                self.reuse_edit(existing, version).into_iter().collect(),
            ));
        }
        self.add_edits(name, version, library)
    }

    /// The copies the default functions and the imports of `version` resolve to: for each, the
    /// library entry placing it chooses - a default by its library path, in the library of the
    /// entry naming it first, then the shipped one ([`SceneLibrary::find_by_library_path`]); a
    /// module by its path, in the library providing its package - copied into the project
    /// ([`Self::copy_of_entry`]). One the library has no entry for is left out, for the compile
    /// to name. See `309-Default Functions.md`.
    fn dependencies_of(
        &self,
        version: &NewVersion,
        plan: &mut DependencyPlan,
    ) -> Result<Dependencies> {
        let mut dependencies = Dependencies::default();
        for path in &version.default_functions {
            let found = plan
                .library
                .find_by_library_path(path, version.origin.library())?;
            if let Some(entry) = found {
                let copy = self.copy_of_entry(entry, plan)?;
                dependencies.default_functions.insert(path.clone(), copy);
            }
        }
        for module in &version.imports {
            if let Some(entry) = plan.library.module_entry(module) {
                let copy = self.copy_of_entry(entry, plan)?;
                dependencies.modules.insert(module.clone(), copy);
            }
        }
        Ok(dependencies)
    }

    /// The project's copy of the library entry `entry` at its current version, hidden as every
    /// library copy is: one it holds already, or one `plan` copies, with what it depends on.
    fn copy_of_entry(&self, entry: &LibraryEntry, plan: &mut DependencyPlan) -> Result<SceneId> {
        let version = NewVersion::of_entry(entry);
        if let Some((_, id)) = (plan.copied.iter()).find(|(origin, _)| *origin == version.origin) {
            return Ok(*id);
        }
        // Known before its own dependencies are resolved: a module importing one importing it
        // ends there.
        let id = new_scene_id()?;
        plan.copied.push((version.origin.clone(), id));
        let dependencies = self.dependencies_of(&version, plan)?;
        if let Some(existing) = self.copy_with(&version.origin, &dependencies, false) {
            // The copies of a cycle through it name it by the id it would have had.
            for (origin, copied) in &mut plan.copied {
                if *origin == version.origin {
                    *copied = existing;
                }
            }
            for edit in &mut plan.edits {
                if let Edit::AddCopy { scene, .. } = edit {
                    let dependencies = std::mem::take(&mut scene.dependencies);
                    scene.dependencies = dependencies.renamed(|dependency| {
                        if dependency == id {
                            existing
                        } else {
                            dependency
                        }
                    });
                }
            }
            return Ok(existing);
        }
        let name = self.unused_copy_name_beside(entry.id.display_name(), &plan.taken);
        let (scene, files) = self.scene_from(&name, version, dependencies, None)?;
        plan.edits.extend(files);
        plan.edits.push(Edit::AddCopy { id, scene });
        plan.taken.push(name);
        Ok(id)
    }

    /// The copy of `origin` the project already holds depending on `dependencies`, following its
    /// origin as `follows_origin` says, to share it rather than copy again. Its origin alone does
    /// not say what a copy runs: a copy split from another keeps its origin, and depends on other
    /// copies. Nor whether it changes by itself: a UiNode following its origin never shares its
    /// copy with one that does not, so "only this one" stays its own.
    fn copy_with(
        &self,
        origin: &Origin,
        dependencies: &Dependencies,
        follows_origin: bool,
    ) -> Option<SceneId> {
        self.copies_and_tables()
            .find(|(_, scene)| {
                scene.origin() == Some(origin)
                    && scene.dependencies() == dependencies
                    && scene.follows_origin() == follows_origin
            })
            .map(|(id, _)| id)
    }

    /// [`Self::copy_with`], for a copy as it travels, its dependencies named here: the copy
    /// pasting it shares.
    pub fn copy_like(&self, scene: &PortableScene) -> Option<SceneId> {
        self.copy_with(
            scene.origin.as_ref()?,
            &scene.dependencies,
            scene.follows_origin,
        )
    }

    /// The edit that brings the copy `existing` of `version`'s origin
    /// ([`Self::copy_with`]), reused rather than copied again, to describe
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
    /// when it differs from the scene's: what accepting an update brings. `None` for a module's
    /// copy: a module's new version is a new version of each entry importing it, which the user
    /// takes with that entry, never naming the module.
    pub fn library_update(&self, scene: SceneId, library: &SceneLibrary) -> Option<NewVersion> {
        let copy = self.scenes.get(&scene)?;
        if matches!(copy.copy_source(), Some(CopySource::Module(_))) {
            return None;
        }
        let origin = copy.origin()?;
        let entry = library.find(origin.entry()?)?;
        // The entry is the one the scene names, so only the versions can differ.
        (entry.version_hash() != origin.version_hash()).then(|| NewVersion::of_entry(entry))
    }

    /// The edits that bring the scene at `scene` to `version`, the newer
    /// version of what it came from, for every UiNode running it. Its files are held as
    /// [`AssetPlan::asset_for`] says; its default functions and imports resolve to copies of
    /// the library's versions ([`Self::dependencies_of`]): the copies it depended on stay as they
    /// are, for whatever else depends on them.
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
        let mut plan = DependencyPlan::new(library, Vec::new());
        let dependencies = self.dependencies_of(&version, &mut plan)?;
        let (updated, mut edits) = self.scene_from(&name, version, dependencies, Some(scene))?;
        edits.push(Edit::UpdateCopy {
            id: scene,
            origin: updated.origin,
            metadata: updated.metadata,
            source: updated.source,
            dependencies: updated.dependencies,
        });
        edits.extend(plan.edits);
        Ok(edits)
    }

    /// The edits that bring the UiNode `node` alone to `version`, the newer version of the copy
    /// `outdated` it runs ([`Self::entries_used_by`]), every other UiNode running it left as it
    /// is: a new copy of `version`, and a copy of each entry between the UiNode and `outdated` -
    /// a Brick whose default it is - depending on it instead, which the UiNode then runs. The
    /// project entry splits, as two ISFs share an image until one updates it.
    pub fn update_only_edits(
        &self,
        node: NodeId,
        outdated: SceneId,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<Vec<Edit>> {
        let kind = (self.node(node))
            .with_internal_context(|| format!("updating node {node}, which is not there"))?
            .payload
            .kind()
            .clone();
        let mut split = self.split_from(outdated, version, library)?;
        for entry in kind.entries() {
            self.split_toward(entry, &mut split)?;
        }
        let kind = kind.with_scenes_renamed(|id| split.renamed(id));
        let mut edits = split.edits;
        edits.push(Edit::SetKind { id: node, kind });
        Ok(edits)
    }

    /// The edits that leave the UiNode `node` placing copies no other UiNode runs
    /// ([`Self::copies_shared_by`]): each another runs split into one of its own, outdated or
    /// not, however it came to be shared. Each follows its origin when `follows`, and each
    /// following already keeps following.
    pub fn own_copies_edits(&self, node: NodeId, follows: bool) -> Result<Vec<Edit>> {
        let kind = (self.node(node))
            .with_internal_context(|| format!("splitting node {node}, which is not there"))?
            .payload
            .kind()
            .clone();
        let shared = self.copies_shared_by(node);
        let mut edits = Vec::new();
        let mut renamed = BTreeMap::new();
        let mut taken = Vec::new();
        for entry in kind.entries() {
            let Some(copy) = self.scenes.get(&entry) else {
                continue;
            };
            let Some(source) = copy.copy_source() else {
                continue;
            };
            if renamed.contains_key(&entry) {
                continue;
            }
            if shared.contains(&entry) {
                let name = self.unused_copy_name_beside(copy.name(), &taken);
                taken.push(name.clone());
                let id = new_scene_id()?;
                let scene = PortableScene {
                    name,
                    origin: copy.origin.clone(),
                    metadata: copy.metadata.clone(),
                    source: source.clone(),
                    dependencies: copy.dependencies.clone(),
                    follows_origin: follows || copy.follows_origin,
                };
                edits.push(Edit::AddCopy { id, scene });
                renamed.insert(entry, id);
            } else if follows && !copy.follows_origin {
                edits.push(Edit::SetFollowsOrigin {
                    scene: entry,
                    follows: true,
                });
            }
        }
        if !renamed.is_empty() {
            let kind = kind.with_scenes_renamed(|id| renamed.get(&id).copied().unwrap_or(id));
            edits.push(Edit::SetKind { id: node, kind });
        }
        Ok(edits)
    }

    /// The edits that bring the copy `follower`, which follows its origin, to `version`, the
    /// newer version of the copy `outdated` it runs - itself, or one it depends on: `follower`
    /// updated in place, or depending instead on a copy of `version`, through a copy of each
    /// entry between them. A copy it depends on is never changed, since a copy that does not
    /// follow may depend on it too: a hidden dependency follows its follower by being resolved
    /// anew (`208-Project Assets.md`: nothing changes by itself).
    pub fn follow_edits(
        &self,
        follower: SceneId,
        outdated: SceneId,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<Vec<Edit>> {
        if follower == outdated {
            return self.update_edits(follower, version, library);
        }
        let copy = (self.scenes.get(&follower))
            .with_internal_context(|| format!("following scene {follower}, which is not there"))?;
        let source = (copy.copy_source())
            .with_internal_context(|| format!("following scene {follower}, which is no copy"))?;
        let mut split = self.split_from(outdated, version, library)?;
        for dependency in copy.dependencies.ids() {
            self.split_toward(dependency, &mut split)?;
        }
        let dependencies = (copy.dependencies.clone()).renamed(|id| split.renamed(id));
        let mut edits = split.edits;
        edits.push(Edit::UpdateCopy {
            id: follower,
            origin: copy.origin.clone(),
            metadata: copy.metadata.clone(),
            source: source.clone(),
            dependencies,
        });
        Ok(edits)
    }

    /// The split of the copy `outdated` from what runs it: the copy of `version`, its newer
    /// version, standing in for it.
    fn split_from(
        &self,
        outdated: SceneId,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<Split> {
        let name = (self.scene(outdated))
            .with_internal_context(|| format!("updating scene {outdated}, which is not there"))?
            .name()
            .to_owned();
        let (updated, edits) = self.copy_edits(&name, version, library)?;
        Ok(Split {
            renamed: BTreeMap::from([(outdated, Some(updated))]),
            edits,
        })
    }

    /// The copy standing in for `entry` once the outdated copy is split from it: a copy of it
    /// whose dependencies lead to the new one, made once; `None` when none of them leads to
    /// the outdated one, and it stays as it is. `split` knows the outdated copy's new one.
    fn split_toward(&self, entry: SceneId, split: &mut Split) -> Result<Option<SceneId>> {
        if let Some(known) = split.renamed.get(&entry) {
            return Ok(*known);
        }
        // Until it is known: a cycle of imports ends here.
        split.renamed.insert(entry, None);
        let Some(copy) = self.scenes.get(&entry) else {
            return Ok(None);
        };
        let mut renamed_dependencies = BTreeMap::new();
        for dependency in copy.dependencies.ids() {
            if let Some(renamed) = self.split_toward(dependency, split)? {
                renamed_dependencies.insert(dependency, renamed);
            }
        }
        if renamed_dependencies.is_empty() {
            return Ok(None);
        }
        let dependencies = (copy.dependencies.clone())
            .renamed(|id| renamed_dependencies.get(&id).copied().unwrap_or(id));
        // One split the same way before: two UiNodes updated alone share it.
        if let Some(existing) = (copy.origin.as_ref())
            .and_then(|origin| self.copy_with(origin, &dependencies, copy.follows_origin))
        {
            split.renamed.insert(entry, Some(existing));
            return Ok(Some(existing));
        }
        let source = (copy.copy_source())
            .with_internal_context(|| format!("splitting scene {entry}, which is no copy"))?;
        let taken: Vec<String> = (split.edits.iter())
            .filter_map(|edit| match edit {
                Edit::AddCopy { scene, .. } => Some(scene.name.clone()),
                _ => None,
            })
            .collect();
        let scene = PortableScene {
            name: self.unused_copy_name_beside(copy.name(), &taken),
            origin: copy.origin.clone(),
            metadata: copy.metadata.clone(),
            source: source.clone(),
            dependencies,
            follows_origin: copy.follows_origin,
        };
        let id = new_scene_id()?;
        split.edits.push(Edit::AddCopy { id, scene });
        split.renamed.insert(entry, Some(id));
        Ok(Some(id))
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
    use coollab_scenes::SceneCopySource;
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

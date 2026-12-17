//! Scenes brought into the project from elsewhere: a library entry placed, a
//! file of the user's imported, either's newer version. The project holds its
//! own copy, so it keeps working whatever happens to where it came from, and
//! only changes when the user accepts a newer version - or by itself, when the
//! file's own text changes, or the library while the project is open. The
//! files a scene reads become assets, held by one rule ([`AssetPlan::asset_for`]),
//! copied in afterwards (`project::BringInAssetFiles`): edits never touch files.
//! See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::scene::default_functions_of;
use super::{
    Asset, AssetFile, AssetId, AssetUser, Dependencies, Document, Edit, NewVersion, NodeId, Origin,
    PortableScene, SceneId, UiNodeKind, new_scene_id,
};
use compiler::ModulePath;
use coollab_formats::layer_function_inputs;
use coollab_scenes::{CopySource, LibraryEntry, SceneLibrary};
use scene_format::FileOnDisk;
use slots::LibraryEntryId;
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
                    asset: Asset::stored(&file.path, file.content_hash, 0, document.own_name()),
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
            asset: Asset::stored(
                &file.path,
                file.content_hash,
                asset.revision + 1,
                document.own_name(),
            ),
        });
        self.overwritten.insert(id);
        Some(id)
    }
}

/// The copies one change brings into the project besides those it adds or updates: the library
/// entries their default functions and imports resolve to, those theirs resolve to, each copied
/// once, at the library's version, unless the project holds a copy of that version already - and
/// the assets all of them hold their files in.
struct DependencyPlan<'library> {
    library: &'library SceneLibrary,
    /// The copy made of each origin, so a dependency two copies share is copied once, and an import
    /// cycle ends.
    copied: Vec<(Origin, SceneId)>,
    /// The names of the copies the change adds, each unlike the others.
    taken: Vec<String>,
    /// Shared by every copy of the change, so two of them never overwrite one asset twice.
    assets: AssetPlan,
    /// The copies it adds.
    edits: Vec<Edit>,
}

impl<'library> DependencyPlan<'library> {
    fn new(library: &'library SceneLibrary, taken: Vec<String>) -> Self {
        Self {
            library,
            copied: Vec::new(),
            taken,
            assets: AssetPlan::new(),
            edits: Vec::new(),
        }
    }

    /// The edits of the change making `own`: the assets first, which the copies hold their files
    /// in.
    fn into_edits(self, own: Vec<Edit>) -> Vec<Edit> {
        let mut edits = self.assets.into_edits();
        edits.extend(own);
        edits.extend(self.edits);
        edits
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
    /// The scene of `version`, named `name`, depending on `dependencies`, its files held as
    /// `assets` says ([`AssetPlan::asset_for`]), replacing the one the scene at `previous_scene`
    /// held under the same name.
    fn planned_scene(
        &self,
        name: &str,
        version: NewVersion,
        dependencies: Dependencies,
        previous_scene: Option<SceneId>,
        assets: &mut AssetPlan,
    ) -> Result<PortableScene> {
        let previous_files = previous_scene
            .and_then(|scene| self.scenes.get(&scene))
            .and_then(|scene| scene.copy_source())
            .map(|source| source.files_by_name().collect::<Vec<_>>())
            .unwrap_or_default();
        let source = version.source.try_map_files(|file_name, file| {
            let previous_asset = previous_files
                .iter()
                .find(|(name, _)| *name == file_name)
                .map(|(_, asset)| **asset);
            assets.asset_for(self, file, previous_asset, previous_scene)
        })?;
        Ok(PortableScene {
            name: name.to_owned(),
            origin: Some(version.origin),
            metadata: version.metadata,
            source,
            dependencies,
        })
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
        let dependencies =
            self.dependencies_of(&version.default_functions, &version.imports, &mut plan)?;
        let id = new_scene_id()?;
        let scene = self.planned_scene(&name, version, dependencies, None, &mut plan.assets)?;
        Ok((id, plan.into_edits(vec![Edit::AddCopy { id, scene }])))
    }

    /// The project's copy of `version`, and the edits it needs: one it holds already whose
    /// dependencies resolve as the library resolves them now ([`Self::copy_with`]), shared - its
    /// metadata brought in line ([`Self::reuse_edit`]) - else a new one ([`Self::add_edits`]).
    pub fn copy_edits(
        &self,
        name: &str,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<(SceneId, Vec<Edit>)> {
        let mut plan = DependencyPlan::new(library, Vec::new());
        let dependencies =
            self.dependencies_of(&version.default_functions, &version.imports, &mut plan)?;
        // A dependency the plan copies is new, so no copy holding one is.
        if let Some(existing) = self.copy_with(&version.origin, &dependencies) {
            return Ok((
                existing,
                self.reuse_edit(existing, version).into_iter().collect(),
            ));
        }
        self.add_edits(name, version, library)
    }

    /// The copies the `default_functions` and the `imports` of a version resolve to: for each,
    /// the library entry placing it chooses - a default by its id ([`SceneLibrary::find`]), a
    /// module by its path - copied into the project ([`Self::copy_of_entry`]). One the library has
    /// no entry for is left out, for the compile to name. See `309-Default Functions.md`.
    fn dependencies_of(
        &self,
        default_functions: &[LibraryEntryId],
        imports: &[ModulePath],
        plan: &mut DependencyPlan,
    ) -> Result<Dependencies> {
        let mut dependencies = Dependencies::default();
        for reference in default_functions {
            if let Some(entry) = plan.library.find(reference) {
                let copy = self.copy_of_entry(entry, plan)?;
                dependencies
                    .owned_entry_copies
                    .insert(reference.clone(), copy);
            }
        }
        for module in imports {
            let mut copies = Vec::new();
            for entry in plan.library.module_entries(module) {
                copies.push(self.copy_of_entry(entry, plan)?);
            }
            if !copies.is_empty() {
                dependencies.modules.insert(module.clone(), copies);
            }
        }
        Ok(dependencies)
    }

    /// The edits giving each authored scene the copies the default functions of its image Inputs
    /// resolve to - those the UiNodes placing it place, and each Input shown on its own -, and the
    /// scenes its bridged wires go through, and each Switcher holding a layer those of a layer's
    /// transition and blend: each it resolves already kept, the others copied from `library`
    /// ([`Self::dependencies_of`]), one it no longer names dropped. None for a scene resolving
    /// them already. See `309-Default Functions.md`.
    pub(super) fn owned_entry_copy_edits(&self, library: &SceneLibrary) -> Result<Vec<Edit>> {
        let mut plan = DependencyPlan::new(library, Vec::new());
        let mut resolving = Vec::new();
        let graphs = self.authored_scenes().map(|(scene, entry, source)| {
            // What its bridged wires route through, too.
            let mut named: BTreeSet<LibraryEntryId> = (source.bridged_wires().into_iter())
                .flat_map(|wire| wire.bridge.steps().iter().map(|step| step.entry()))
                .collect();
            for (_, node) in source.graph().nodes() {
                // One that cannot be an input (of a Bundle) names none: its UiNode says why.
                if let UiNodeKind::Input(input) = node.payload.node.kind()
                    && let Ok(Some(function)) = input.stand_in_function()
                {
                    named.extend(function.entries().cloned());
                }
            }
            (scene, entry, named)
        });
        let switchers = self.switchers().map(|(scene, entry, source)| {
            let named: BTreeSet<LibraryEntryId> = (layer_function_inputs().into_iter())
                .filter(|_| !source.layers().is_empty())
                .flat_map(|input| input.default.entries().cloned().collect::<Vec<_>>())
                .collect();
            (scene, entry, named)
        });
        for (scene, entry, named) in graphs.chain(switchers) {
            let held = &entry.dependencies.owned_entry_copies;
            let mut owned_entry_copies: BTreeMap<LibraryEntryId, SceneId> = (named.iter())
                .filter_map(|named| Some((named.clone(), *held.get(named)?)))
                .filter(|(_, copy)| self.scenes.contains_key(copy))
                .collect();
            let missing: Vec<LibraryEntryId> = (named.into_iter())
                .filter(|named| !owned_entry_copies.contains_key(named))
                .collect();
            let copied = self.dependencies_of(&missing, &[], &mut plan)?;
            owned_entry_copies.extend(copied.owned_entry_copies);
            if owned_entry_copies == *held {
                continue;
            }
            resolving.push(Edit::SetDependencies {
                scene,
                dependencies: Dependencies {
                    owned_entry_copies,
                    modules: entry.dependencies.modules.clone(),
                },
            });
        }
        // After the copies they name.
        let mut edits = plan.into_edits(Vec::new());
        edits.extend(resolving);
        Ok(edits)
    }

    /// The project's copy of the library entry `entry` at its current version, hidden as every
    /// library copy is: one it holds already, or one `plan` copies, with what it depends on. Its
    /// source is copied only for a copy the plan adds.
    fn copy_of_entry(&self, entry: &LibraryEntry, plan: &mut DependencyPlan) -> Result<SceneId> {
        let origin = Origin::of_entry(entry);
        if let Some((_, id)) = (plan.copied.iter()).find(|(copied, _)| *copied == origin) {
            return Ok(*id);
        }
        // Known before its own dependencies are resolved: a module importing one importing it
        // ends there.
        let id = new_scene_id()?;
        plan.copied.push((origin.clone(), id));
        let default_functions = default_functions_of(entry.interface());
        let dependencies = self.dependencies_of(&default_functions, entry.imports(), plan)?;
        if let Some(existing) = self.copy_with(&origin, &dependencies) {
            // The copies of a cycle through it name it by the id it would have had.
            for (copied_origin, copied) in &mut plan.copied {
                if *copied_origin == origin {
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
        let name = self.unused_copy_name_beside(entry.display_name(), &plan.taken);
        let version = NewVersion::of_entry(entry);
        let scene = self.planned_scene(&name, version, dependencies, None, &mut plan.assets)?;
        plan.edits.push(Edit::AddCopy { id, scene });
        plan.taken.push(name);
        Ok(id)
    }

    /// The copy of `origin` the project already holds depending on `dependencies`, to share it
    /// rather than copy again. Its origin alone does not say what a copy runs: a copy split from
    /// another keeps its origin, and depends on other copies.
    fn copy_with(&self, origin: &Origin, dependencies: &Dependencies) -> Option<SceneId> {
        self.copies_and_tables()
            .find(|(_, scene)| {
                scene.origin() == Some(origin) && scene.dependencies() == dependencies
            })
            .map(|(id, _)| id)
    }

    /// [`Self::copy_with`], for a copy as it travels, its dependencies named here: the copy
    /// pasting it shares.
    pub fn copy_like(&self, scene: &PortableScene) -> Option<SceneId> {
        self.copy_with(scene.origin.as_ref()?, &scene.dependencies)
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

    /// The origin of the library's version of what the scene at `scene` was placed from, when it
    /// differs from the scene's: what accepting an update brings ([`NewVersion::of_entry`]).
    /// `None` for a module's copy: a module's new version is a new version of each entry importing
    /// it, which the user takes with that entry, never naming the module.
    pub fn library_update(&self, scene: SceneId, library: &SceneLibrary) -> Option<Origin> {
        let copy = self.scenes.get(&scene)?;
        if matches!(copy.copy_source(), Some(CopySource::Module(_))) {
            return None;
        }
        let origin = copy.origin()?;
        let entry = library.find(origin.entry()?)?;
        // The entry is the one the scene names, so only the versions can differ.
        (entry.version_hash() != origin.version_hash()).then(|| Origin::of_entry(entry))
    }

    /// The edits that bring each scene of `updates` to its version, the newer version of what it
    /// came from, for every UiNode running it. Their files are held as [`AssetPlan::asset_for`]
    /// says; their default functions and imports resolve to copies of the library's versions
    /// ([`Self::dependencies_of`]) - to a scene of `updates` for one updated with them, whatever
    /// their order: the copies they depended on stay as they are, for whatever else depends on
    /// them.
    pub fn update_edits(
        &self,
        updates: Vec<(SceneId, NewVersion)>,
        library: &SceneLibrary,
    ) -> Result<Vec<Edit>> {
        let mut plan = DependencyPlan::new(library, Vec::new());
        plan.copied = (updates.iter())
            .map(|(scene, version)| (version.origin.clone(), *scene))
            .collect();
        let mut updated = Vec::new();
        for (scene, version) in updates {
            let name = self
                .scenes
                .get(&scene)
                .with_internal_context(|| format!("updating scene {scene}, which is not there"))?
                .name()
                .to_owned();
            let dependencies =
                self.dependencies_of(&version.default_functions, &version.imports, &mut plan)?;
            let copy =
                self.planned_scene(&name, version, dependencies, Some(scene), &mut plan.assets)?;
            updated.push(Edit::UpdateCopy {
                id: scene,
                origin: copy.origin,
                metadata: copy.metadata,
                source: copy.source,
                dependencies: copy.dependencies,
            });
        }
        Ok(plan.into_edits(updated))
    }

    /// The edits that bring the UiNode `node` alone to `version`, the newer version of the copy
    /// `outdated` it runs ([`Self::entries_used_by`]), every other UiNode running it left as it
    /// is: a new copy of `version`, and a copy of each entry between the UiNode and `outdated` -
    /// a Brick whose default it is - depending on it instead, which the UiNode then runs, and
    /// what it holds too ([`Self::placements_inside`]). The project entry splits, as two ISFs share an
    /// image until one updates it.
    pub fn update_only_edits(
        &self,
        node: NodeId,
        outdated: SceneId,
        version: NewVersion,
        library: &SceneLibrary,
    ) -> Result<Vec<Edit>> {
        let kinds = (std::iter::once(node).chain(self.placements_inside(node)))
            .map(|id| {
                let kind = (self.stored_kind(id))
                    .with_internal_context(|| format!("updating node {id}, which is not there"))?;
                Ok((id, kind))
            })
            .collect::<Result<Vec<_>>>()?;
        let name = (self.scene(outdated))
            .with_internal_context(|| format!("updating scene {outdated}, which is not there"))?
            .name()
            .to_owned();
        // The copy of `version` stands in for the outdated one.
        let (updated, edits) = self.copy_edits(&name, version, library)?;
        let mut split = Split {
            renamed: BTreeMap::from([(outdated, Some(updated))]),
            edits,
        };
        for (_, kind) in &kinds {
            if let Some(entry) = kind.placed_entry() {
                self.split_toward(entry, &mut split)?;
            }
        }
        let mut edits = Vec::new();
        for (id, kind) in kinds {
            let renamed = kind.clone().with_scenes_renamed(|id| split.renamed(id));
            if renamed != kind {
                edits.push(Edit::SetKind { id, kind: renamed });
            }
        }
        split.edits.extend(edits);
        Ok(split.edits)
    }

    /// Whether `update`, the origin of a newer version of the copy `scene` of a user's file,
    /// holds other text or file bytes than the copy: `false` when only the versions of the library
    /// modules it imports differ, and for a scene that is no copy of a file.
    pub fn is_own_source_changed(&self, scene: SceneId, update: &Origin) -> bool {
        let held = self.scenes.get(&scene).and_then(|copy| copy.origin());
        match (held, update) {
            (
                Some(Origin::File {
                    source_hash: held, ..
                }),
                Origin::File {
                    source_hash: new, ..
                },
            ) => held != new,
            _ => false,
        }
    }

    /// Those of `updates` a change of the library hot reloads: the copies which ran nothing
    /// outdated just before the change - their own origin and every copy they depend on,
    /// transitively, `was_current` then. A copy kept on an older version of itself or of a
    /// dependency ("Update only this one") is left to the update offered on it
    /// (`314-Library Hot Reload.md`).
    pub fn copies_to_hot_reload(
        &self,
        updates: &BTreeMap<SceneId, Origin>,
        was_current: impl Fn(&Origin) -> bool,
    ) -> Vec<(SceneId, Origin)> {
        let mut is_current: BTreeMap<SceneId, bool> = BTreeMap::new();
        let mut is_copy_current = |id: SceneId| {
            *is_current.entry(id).or_insert_with(|| {
                let origin = self.scenes.get(&id).and_then(|copy| copy.origin());
                origin.is_some_and(&was_current)
            })
        };
        (updates.iter())
            .filter(|(id, _)| {
                (self.with_dependencies([**id]).into_iter()).all(&mut is_copy_current)
            })
            .map(|(id, update)| (*id, update.clone()))
            .collect()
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
        if let Some(existing) =
            (copy.origin.as_ref()).and_then(|origin| self.copy_with(origin, &dependencies))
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

    /// Whether something other than `scene` uses the asset: another scene, or the audio source.
    fn asset_used_elsewhere(&self, asset: AssetId, scene: Option<SceneId>) -> bool {
        self.asset_users(asset)
            .any(|user| scene.is_none_or(|scene| user != AssetUser::Scene(scene)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::location;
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
        let at = location(name);
        let folder = root.to_owned();
        utils::create_folder(&folder).unwrap();
        for (file, bytes) in images {
            std::fs::write(folder.join(file), bytes).unwrap();
        }
        LibraryEntry::read_isf_beside(root, &at, source).unwrap().0
    }

    /// Adds the copy of `entry`, or updates the one at `previous` to it.
    fn copy(document: &mut Document, entry: &LibraryEntry, previous: Option<SceneId>) -> SceneId {
        let version = NewVersion::of_entry(entry);
        let library = SceneLibrary::new("nodes").unwrap();
        let (id, edits) = match previous {
            Some(scene) => (
                scene,
                document
                    .update_edits(vec![(scene, version)], &library)
                    .unwrap(),
            ),
            None => document
                .add_edits(entry.display_name(), version, &library)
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

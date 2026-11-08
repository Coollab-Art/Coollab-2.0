//! The `CallableScene` of each scene read from a file, which the nodes
//! placing it call: derived from the scene's source and the assets it reads,
//! never stored. Derived again when either changes, so an image relinked
//! under an ISF is read anew, and the scene compiles again the next time a
//! graph placing it is built.

use super::store::StoredScene;
use super::{Asset, AssetId, SceneId};
use coollab_scenes::FileSource;
use scene_format::{CallableScene, CallableScenes, FileOnDisk};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{Result, internal_error};

/// Of what a scene's `CallableScene` is derived from: its name, its source,
/// and of each asset it reads what the derived scene reads - where its file
/// is, its bytes' hash and its revision, bumped by a new file or a relink.
/// Not where the file is copied in from, nor who refreshed it: finishing a
/// copy changes neither what the scene reads nor its compile.
/// Compared within a session only, so a hasher that is not stable across
/// Rust versions is fine.
fn source_hash(name: &str, source: &FileSource<AssetId>, assets: &BTreeMap<AssetId, Asset>) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    name.hash(&mut hasher);
    source.hash(&mut hasher);
    for (_, id) in source.files_by_name() {
        assets
            .get(id)
            .map(|asset| (asset.path(*id), asset.content_hash, asset.revision))
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// The scene a node calls, its files located on disk from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF: its compile waits for a graph placing it. A scene that does
/// not load says so on the nodes placing it.
fn derive_scene(
    name: &str,
    source: &FileSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
    source_hash: u64,
) -> CallableScene {
    let loaded = locate_on_disk(name, source, assets).and_then(|on_disk| {
        let scene = CallableScene::from_source(name, source_hash, on_disk);
        scene.signature()?;
        Ok(scene)
    });
    loaded.unwrap_or_else(|error| {
        let error = error
            .context(format!("the scene '{name}' does not load"))
            .fix("update it from where it came from, if that has a version that loads");
        CallableScene::unloadable(name, source_hash, error)
    })
}

/// `source`, each of its files located at the project's asset.
fn locate_on_disk(
    name: &str,
    source: &FileSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<FileSource<FileOnDisk>> {
    source.try_map_files(|file_name, id| {
        let asset = assets.get(id).ok_or_else(|| {
            internal_error!("the file '{file_name}' of '{name}' is not in the project")
        })?;
        Ok(FileOnDisk {
            path: asset.path(*id),
            content_hash: asset.content_hash,
        })
    })
}

/// Brings `callable_scenes` in line with the scenes read from files among
/// `stored`, each derived against `assets` again when what it is derived
/// from moved: the ids whose scene changed, gone ones included, for the
/// nodes placing them to read their pins anew.
pub(super) fn refresh_callable_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let mut changed = remove_gone_scenes(callable_scenes, stored);
    for (id, scene) in stored {
        let Some(source) = scene.source.file_source() else {
            continue;
        };
        let source_hash = source_hash(&scene.name, source, assets);
        if callable_scenes
            .get(*id)
            .is_ok_and(|known| known.source_hash() == source_hash)
        {
            continue;
        }
        // TODO(Editor) show the scene's warnings (`CallableScene::warnings`,
        // an ISF of an unsupported version read as V2) on the nodes placing
        // it, as the library shows an entry's.
        callable_scenes.insert(*id, derive_scene(&scene.name, source, assets, source_hash));
        changed.insert(*id);
    }
    changed
}

/// Removes from `callable_scenes` the scenes `stored` no longer holds as
/// read from a file, and returns their ids.
fn remove_gone_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
) -> BTreeSet<SceneId> {
    let gone: BTreeSet<SceneId> = callable_scenes
        .ids()
        .filter(|id| {
            stored
                .get(id)
                .and_then(|scene| scene.source.file_source())
                .is_none()
        })
        .collect();
    for id in &gone {
        callable_scenes.remove(*id);
    }
    gone
}

/// Every scene read from a file `loro` holds, derived: what opening a
/// project does off the UI thread, so the first projection finds them all up
/// to date.
pub fn derive_callable_scenes(loro: &loro::LoroDoc) -> Result<CallableScenes> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut callable_scenes = CallableScenes::new();
    refresh_callable_scenes(&mut callable_scenes, &scenes, &assets);
    Ok(callable_scenes)
}

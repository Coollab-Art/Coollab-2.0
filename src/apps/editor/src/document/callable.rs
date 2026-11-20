//! The `CallableScene` of each scene read from a file, built in, or an
//! authored table, which the UiNodes placing it call: derived from the scene's source and the
//! assets it reads - a table's columns, never its cells - never stored.
//! Derived again when either changes, so an image relinked under an ISF is
//! read anew, and the scene compiles again the next time a graph placing it
//! is built.

use super::store::StoredScene;
use super::{Asset, AssetId, SceneId, SceneSource};
use coollab_scenes::FormatSource;
use runtime::TableId;
use scene_format::{CallableScene, CallableScenes, FileOnDisk};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use utils::{Result, internal_error, session_hash_with};

/// A hash of what a scene's `CallableScene` is derived from: its name, its source,
/// and of each asset it reads what the derived scene reads - where its file
/// is, its bytes' hash and its revision, bumped by a new file or a relink.
/// Not where the file is copied in from, nor who refreshed it: finishing a
/// copy changes neither what the scene reads nor its compile.
fn source_hash(
    name: &str,
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> u64 {
    session_hash_with(|hasher| {
        name.hash(hasher);
        source.hash(hasher);
        for (_, id) in source.files_by_name() {
            assets
                .get(id)
                .map(|asset| (asset.path(*id), asset.content_hash, asset.revision))
                .hash(hasher);
        }
    })
}

/// The scene a UiNode calls, its files located on disk from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF: its compile waits for a graph placing it. A scene that does
/// not load says so on the UiNodes placing it.
fn derive_scene(
    id: SceneId,
    name: &str,
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
    source_hash: u64,
) -> CallableScene {
    let loaded = locate_on_disk(name, source, assets).and_then(|on_disk| {
        let scene = CallableScene::from_source(id, name, source_hash, on_disk);
        scene.interface()?;
        Ok(scene)
    });
    loaded.unwrap_or_else(|error| {
        let error = error
            .context(format!("the scene '{name}' does not load"))
            .fix("update it from where it came from, if that has a version that loads");
        CallableScene::unloadable(id, name, source_hash, error)
    })
}

/// `source`, each of its files located at the project's asset.
fn locate_on_disk(
    name: &str,
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<FormatSource<FileOnDisk>> {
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

/// Brings `callable_scenes` in line with the scenes read from files, built
/// in, or authored tables among `stored`, each derived against `assets`
/// again when what it is derived from moved: the ids whose scene changed,
/// gone ones included, for the UiNodes placing them to read their pins anew.
pub(super) fn refresh_callable_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let mut changed = remove_gone_scenes(callable_scenes, stored);
    for (id, scene) in stored {
        let source = match &scene.source {
            SceneSource::Format(source) => Cow::Borrowed(source),
            SceneSource::AuthoredTable(table) => {
                Cow::Owned(FormatSource::Table(table.source(table_id(*id))))
            }
            SceneSource::Graph(_) => continue,
        };
        let source = source.as_ref();
        let source_hash = source_hash(&scene.name, source, assets);
        if callable_scenes
            .get(*id)
            .is_ok_and(|known| known.source_hash() == source_hash)
        {
            continue;
        }
        callable_scenes.insert(derive_scene(*id, &scene.name, source, assets, source_hash));
        changed.insert(*id);
    }
    changed
}

/// Removes from `callable_scenes` the scenes `stored` no longer holds as
/// read from a file, built in, or a table, and returns their ids. A built-in
/// scene goes only with the project's scene naming it.
fn remove_gone_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
) -> BTreeSet<SceneId> {
    let gone: BTreeSet<SceneId> = callable_scenes
        .ids()
        .filter(|id| {
            stored
                .get(id)
                .is_none_or(|scene| scene.graph_source().is_some())
        })
        .collect();
    for id in &gone {
        callable_scenes.remove(*id);
    }
    gone
}

/// Every scene read from a file, built in or an authored table `loro`
/// holds, derived: what opening a project does off the UI thread, so the
/// first projection finds them all up to date.
pub fn derive_callable_scenes(loro: &loro::LoroDoc) -> Result<CallableScenes> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut callable_scenes = CallableScenes::new();
    refresh_callable_scenes(&mut callable_scenes, &scenes, &assets);
    Ok(callable_scenes)
}

/// The id the tables store knows the authored table `scene` by.
pub fn table_id(scene: SceneId) -> TableId {
    TableId::from_raw(scene.raw())
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Edit, PortableScene, new_scene_id};
    use coollab_formats::BuiltInSource;
    use coollab_scenes::FormatSource;

    /// A project saved by a newer build names a built-in scene this one
    /// lacks: it still opens, the scene does not load, and says so on the
    /// UiNodes placing it.
    #[test]
    fn a_built_in_scene_this_build_lacks_does_not_load() {
        let mut document = Document::new();
        let id = new_scene_id().unwrap();
        let scene = PortableScene {
            name: "From the future".to_owned(),
            origin: None,
            source: FormatSource::BuiltIn(BuiltInSource {
                id: "table.from_the_future".to_owned(),
            }),
        };
        Edit::AddFormatScene { id, scene }
            .apply(&mut document)
            .unwrap();
        let scene = document.callable_scenes().get(id).unwrap();
        assert!(scene.interface().is_err());
        assert!(document.interface(id).is_none());
    }
}

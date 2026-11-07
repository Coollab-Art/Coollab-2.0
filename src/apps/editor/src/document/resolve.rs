//! What the nodes running a scene read from a file run: its definition,
//! derived from the scene's content and the assets it reads - never stored.
//! Derived again when either changes, so an image relinked under an ISF is
//! read anew.

use super::store::StoredScene;
use super::{Asset, AssetId, SceneId};
use coollab_scenes::Content;
use scene_format::{NodeDefinition, ResolvedFile, ResolvedScene, ResolvedScenes, SceneFormat};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{Error, Result, internal_error};

/// Of what a scene's definition is derived from: its name, what it holds, and
/// the assets it reads - a revision bumped by a new file, a relink. Compared
/// within a session only, so a hasher that is not stable across Rust
/// versions is fine.
fn definition_key(
    name: &str,
    content: &Content,
    files: &BTreeMap<String, AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    name.hash(&mut hasher);
    content.hash(&mut hasher);
    for (file_name, id) in files {
        file_name.hash(&mut hasher);
        assets.get(id).hash(&mut hasher);
    }
    hasher.finish()
}

/// What a node running the scene runs, its files read from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF.
fn derive_definition(
    name: &str,
    content: &Content,
    files: &BTreeMap<String, AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<NodeDefinition> {
    let paths = files
        .iter()
        .map(|(file_name, id)| {
            let asset = assets.get(id).ok_or_else(|| {
                internal_error!("the file '{file_name}' of '{name}' is not in the project")
            })?;
            Ok::<_, Error>((
                file_name.clone(),
                ResolvedFile {
                    path: asset.path(*id),
                    content_hash: asset.content_hash,
                },
            ))
        })
        .collect::<Result<_>>()?;
    let (definition, _warnings) = content.definition(name, &paths)?;
    Ok(definition)
}

/// Brings `resolved` in line with the scenes read from files among `stored`,
/// each resolved against `assets` again when what it is derived from moved:
/// the ids whose definition changed, gone ones included, for the nodes running
/// them to be instantiated anew.
pub(super) fn refresh_resolved(
    resolved: &mut ResolvedScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let mut changed: BTreeSet<SceneId> = resolved
        .ids()
        .filter(|id| {
            stored
                .get(id)
                .and_then(|scene| scene.content.file_content())
                .is_none()
        })
        .collect();
    for id in &changed {
        resolved.remove(*id);
    }
    for (id, scene) in stored {
        let Some(content) = scene.content.file_content() else {
            continue;
        };
        let key = definition_key(&scene.name, content, &scene.files, assets);
        if resolved.get(*id).is_some_and(|known| known.key == key) {
            continue;
        }
        let name = &scene.name;
        let definition = derive_definition(name, content, &scene.files, assets).map_err(|error| {
            error
                .context(format!("the scene '{name}' does not load"))
                .fix("update it from where it came from, if that has a version that loads")
        });
        resolved.insert(
            *id,
            ResolvedScene {
                name: name.clone(),
                definition,
                key,
            },
        );
        changed.insert(*id);
    }
    changed
}

/// Every scene read from a file `loro` holds, resolved: what opening a
/// project does off the UI thread, so the first projection finds them all up
/// to date.
pub fn resolve_scenes(loro: &loro::LoroDoc) -> Result<ResolvedScenes> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut resolved = ResolvedScenes::new();
    refresh_resolved(&mut resolved, &scenes, &assets);
    Ok(resolved)
}

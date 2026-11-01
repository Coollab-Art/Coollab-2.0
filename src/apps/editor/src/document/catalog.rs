//! What the nodes running a leaf scene run: its definition, derived from the
//! scene and the assets it reads - never stored. Derived again when either
//! changes, so an image relinked under an ISF is read anew.

use super::{Asset, AssetId, Leaf, SceneId};
use compiler::isf::IsfFiles;
use compiler_frontend::scene_library::{Catalog, NodeDefinition};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use utils::{Error, OptionExt, Result, internal_error};

/// A leaf scene's definition, and what it was derived from.
pub struct SceneDefinition {
    /// The scene's name, as nodes and cards show it.
    pub name: String,
    /// Of the scene and the assets it reads ([`definition_key`]): it moving
    /// is what derives the definition again.
    pub key: u64,
    /// The error of a scene that does not load, shown on the nodes using it.
    pub definition: Result<NodeDefinition>,
}

/// What the nodes of a project are instantiated and compiled with.
pub struct ProjectCatalog<'a> {
    pub(super) definitions: &'a BTreeMap<SceneId, SceneDefinition>,
}

impl Catalog for ProjectCatalog<'_> {
    type Key = SceneId;

    fn definition(&self, scene: &SceneId) -> Result<&NodeDefinition> {
        let derived = self.definitions.get(scene).with_internal_context(|| {
            format!("a node runs scene {scene}, which the project lacks")
        })?;
        derived.definition.as_ref().map_err(Error::clone)
    }
}

impl ProjectCatalog<'_> {
    /// The name of the scene a node runs, as nodes and cards show it.
    pub fn name(&self, scene: SceneId) -> &str {
        self.definitions
            .get(&scene)
            .map_or("(missing)", |derived| derived.name.as_str())
    }
}

/// Of what a leaf's definition is derived from: its name, what it holds, and
/// the assets it reads - a revision bumped by a new file, a relink. Compared
/// within a session only, so a hasher that is not stable across Rust
/// versions is fine.
pub(super) fn definition_key(
    name: &str,
    leaf: &Leaf,
    assets: &BTreeMap<AssetId, Asset>,
) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    name.hash(&mut hasher);
    leaf.hash(&mut hasher);
    for id in leaf.assets() {
        assets.get(&id).hash(&mut hasher);
    }
    hasher.finish()
}

/// What a node running the leaf runs, its files read from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF.
pub(super) fn derive_definition(
    name: &str,
    leaf: &Leaf,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<NodeDefinition> {
    let path_of = |id: AssetId, what: &str| {
        let asset = assets.get(&id).ok_or_else(|| {
            internal_error!("{what} of '{name}' is not in the project")
        })?;
        Ok::<_, Error>(asset.path(id))
    };
    let definition = match leaf {
        Leaf::Isf(isf) => {
            let imported = isf
                .imported
                .iter()
                .map(|(path, id)| Ok((path.clone(), path_of(*id, &format!("the image '{path}'"))?)))
                .collect::<Result<_>>()?;
            let files = IsfFiles {
                vertex_shader: isf.vertex_shader.clone(),
                imported,
            };
            let (definition, _warnings) = NodeDefinition::isf_text(name, &isf.source, files)?;
            definition
        }
        Leaf::Image(image) => NodeDefinition::image(name, path_of(image.asset, "the image")?),
    };
    Ok(definition)
}

/// The leaf at `scene`, derived: with the error it reports when it does not
/// load.
pub(super) fn scene_definition(
    name: &str,
    leaf: &Leaf,
    assets: &BTreeMap<AssetId, Asset>,
) -> SceneDefinition {
    SceneDefinition {
        name: name.to_owned(),
        key: definition_key(name, leaf, assets),
        definition: derive_definition(name, leaf, assets).map_err(|error| {
            error
                .context(format!("the scene '{name}' does not load"))
                .fix("update it from where it came from, if that has a version that loads")
        }),
    }
}

/// Every leaf scene `loro` holds, derived: what opening a project does off
/// the UI thread, so the first projection finds them all up to date.
pub fn derive_definitions(loro: &loro::LoroDoc) -> Result<BTreeMap<SceneId, SceneDefinition>> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    Ok(scenes
        .into_iter()
        .filter_map(|(id, stored)| {
            let leaf = stored.leaf()?;
            Some((id, scene_definition(&stored.name, leaf, &assets)))
        })
        .collect())
}

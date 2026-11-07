use crate::{NodeDefinition, SceneId};
use std::collections::BTreeMap;
use utils::{Error, OptionExt, Result};

/// A scene as a graph naming it sees it: its name, and what a node running it
/// runs - or why it does not load, shown on those nodes.
#[derive(Debug)]
pub struct ResolvedScene {
    pub name: String,
    pub definition: Result<NodeDefinition>,
    /// Of what it was resolved from, as its holder hashes it: the holder
    /// resolves it again when that moves.
    pub key: u64,
}

/// The scenes a project's graphs are compiled against, by the ids they name
/// them by: plain data a holder derives from its scenes and their files, and
/// hands to whatever instantiates or compiles a graph. A graph names only the
/// scenes of its own project - placing a library scene copies it
/// (`211-Scenes and Library Copies.md`) - so there is one holder, and no
/// lookup to abstract over. See `214-Scene Formats.md`.
#[derive(Debug, Default)]
pub struct ResolvedScenes {
    scenes: BTreeMap<SceneId, ResolvedScene>,
}

impl ResolvedScenes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: SceneId, scene: ResolvedScene) {
        self.scenes.insert(id, scene);
    }

    pub fn remove(&mut self, id: SceneId) -> Option<ResolvedScene> {
        self.scenes.remove(&id)
    }

    pub fn contains(&self, id: SceneId) -> bool {
        self.scenes.contains_key(&id)
    }

    pub fn get(&self, id: SceneId) -> Option<&ResolvedScene> {
        self.scenes.get(&id)
    }

    pub fn ids(&self) -> impl Iterator<Item = SceneId> + '_ {
        self.scenes.keys().copied()
    }

    /// Every resolved scene's key, by id.
    pub fn keys(&self) -> impl Iterator<Item = (SceneId, u64)> + '_ {
        self.scenes.iter().map(|(id, scene)| (*id, scene.key))
    }

    /// What a node running `id` runs, or an error saying why it does not.
    pub fn definition(&self, id: SceneId) -> Result<&NodeDefinition> {
        let scene = self
            .scenes
            .get(&id)
            .with_internal_context(|| format!("a node runs scene {id}, which the project lacks"))?;
        scene.definition.as_ref().map_err(Error::clone)
    }

    /// The name of the scene `id`, as nodes and cards show it.
    pub fn name(&self, id: SceneId) -> &str {
        self.scenes
            .get(&id)
            .map_or("(missing)", |scene| scene.name.as_str())
    }
}

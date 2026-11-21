//! The particle scene: a UiGraph of the graph scene's shape, and its
//! dimension. Its Rule UiNodes, each placing a particle rule of the
//! project, and its population ("Particles from Table") make one particle
//! system; every other UiNode is an ordinary one, read by the rules, or a
//! renderer, drawing the system's particles, its Table input implicit. It
//! has no Output UiNode: it outputs its particle Table, and its renderer's
//! image when it has one. Every particle scene takes its minimum rate,
//! defaulting to the highest its rules ask for. See `particles.rs` in
//! `ui_graph` for its lowering, and `279-Particle Scene.md`.

use crate::RuleId;
use crate::ui_graph::{
    ParticleSceneParts, UiGraph, build_particle_scene_graph, particle_scene_interface,
};
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::particles::{Dimension, ReflectedRule};
use scene_format::{CallableScenes, SceneFormat};
use slots::Interface;
use std::collections::BTreeMap;
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, Result};

/// The particle rules a project holds, reflected - or why one does not
/// load - by the id of their entry: what the Rule UiNodes of its particle
/// scenes place.
pub type ParticleRules = BTreeMap<RuleId, Result<Arc<ReflectedRule>>>;

/// A particle scene, the scenes its UiNodes run and the rules they place,
/// as they were when it was derived: whoever derives it derives it again when
/// one of those changes. Not a file: it lives in its project's document.
#[derive(Debug, Clone)]
pub struct ParticleScene {
    graph: UiGraph,
    dimension: Dimension,
    scenes: CallableScenes,
    rules: ParticleRules,
    /// Read once: what its graph is built against.
    interface: Result<Interface>,
}

impl ParticleScene {
    pub fn new(
        graph: UiGraph,
        dimension: Dimension,
        scenes: CallableScenes,
        rules: ParticleRules,
    ) -> Self {
        let interface = particle_scene_interface(ParticleSceneParts {
            ui_graph: &graph,
            scenes: &scenes,
            rules: &rules,
            dimension,
        });
        Self {
            graph,
            dimension,
            scenes,
            rules,
            interface,
        }
    }

    fn parts(&self) -> ParticleSceneParts<'_> {
        ParticleSceneParts {
            ui_graph: &self.graph,
            scenes: &self.scenes,
            rules: &self.rules,
            dimension: self.dimension,
        }
    }
}

impl SceneFormat for ParticleScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((self.interface.clone()?, Vec::new()))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let interface = self.interface.as_ref().map_err(Error::clone)?;
        build_particle_scene_graph(self.parts(), interface, bound)
    }
}

//! A particle scene's UiGraph lowered (`ParticleScene`): its Rule UiNodes,
//! its population and its Table spawners into one `DtnParticleSystem`, with
//! those of each particle scene placed in it, a pack, inlined (`Pack`),
//! every UiNode they read through the graph lowering, and its renderers - a
//! pack's too - fed the system's particle Table - or a filtered renderer, its
//! Table of the particles passing its filter - their renderer input left
//! unwired and filled implicitly, their images added; or with no renderer
//! placed, the sprite renderer at its defaults, which no UiNode places.

mod interface;
mod lowering;
mod resolution;
mod role;
mod system_ui_nodes;
#[cfg(test)]
mod tests;

pub(crate) use interface::{pack_pins, particle_scene_interface};
pub use lowering::build_particle_preview_graph;
pub(crate) use lowering::build_particle_scene_graph;
pub use resolution::{
    ParticleHint, TurnOff, overridden_columns, resolve_particle_conflicts, turn_off_in,
};
pub(crate) use role::particle_sources;
pub use role::{
    ParticleRole, makes_no_particles, particle_role, renderer_table_input,
    shows_only_with_its_particle_scene,
};
pub(crate) use system_ui_nodes::ParticleSystemUiNodes;

use crate::UiNodeKind;
use crate::particle_scene::{ParticleRules, ParticleScene, ParticleScenes};
use crate::ui_graph::{UiGraph, UiNode};
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use scene_format::CallableScenes;
use slots::SlotId;
use utils::Error;

/// The id of every particle scene's input of its minimum rate.
// TODO(Particles) its value overridden in the particle scene's own preview, and mapped to MIDI
// there: an implicit input has no Input UiNode to set or map it on, so only a graph placing the
// scene sets it.
pub const MIN_RATE_INPUT: &str = "min_rate";

/// The id of a particle scene's output of its renderers' images, added, which
/// every particle scene gives: it costs nothing while unread, since a call
/// runs only what the outputs read need.
const IMAGE_OUTPUT: &str = "image";

/// The id of a particle system's output of its particle Table.
const PARTICLES_OUTPUT: &str = "particles";

/// The spelling of the id of a pack's compile-time toggle bringing its renderers into its host.
pub const INCLUDE_RENDERERS: &str = "include_renderers";

/// The id of a pack's compile-time toggle bringing its renderers into its host.
pub fn include_renderers_id() -> SlotId {
    SlotId::normalized_from(INCLUDE_RENDERERS)
}

/// A particle scene, as its lowering reads it.
#[derive(Clone, Copy)]
pub struct ParticleSceneParts<'a> {
    pub ui_graph: &'a UiGraph,
    pub scenes: &'a CallableScenes,
    pub rules: &'a ParticleRules,
    /// The particle scenes its UiNodes place, each a pack.
    pub packs: &'a ParticleScenes,
    pub dimension: Dimension,
    /// Its system's: what its rules read as `PARTICLE_SHAPE_IS_BOX`, and what its particle
    /// Table carries for its renderers to draw. A pack's own is its host's.
    pub shape: ParticleShape,
}

impl<'a> ParticleSceneParts<'a> {
    /// What a UiNode of `kind` is to its system.
    pub fn role_of(&self, kind: &UiNodeKind) -> ParticleRole<&'a ParticleScene> {
        particle_role(kind, self.scenes, self.rules, self.packs)
    }
}

/// What adds the UiNode to an error: its label, and its id, which locates it.
fn at_node(node: &UiNode) -> impl Fn(Error) -> Error + '_ {
    move |error: Error| {
        error
            .context(format!("the node '{}'", node.instance_label))
            .attach(node.id)
    }
}

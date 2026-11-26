//! Particle systems: rules written as WGSL functions over one particle, reflected and analysed
//! here, planned into a system (`plan_particle_system`) whose kernels are composed from them, run
//! by [`DtnParticleSystem`] - a fixed population, one particle per row of a Table, or a pool its
//! spawners give birth to (`pool.rs`), its neighbour rules reading each other through the grids it
//! builds each step (`grid.rs`) - and drawn by [`DtnParticleSprites`]. The compiler never
//! sees a rule file: a format reads one into a [`ParticleRuleSource`]. See
//! `274-Particle Rule Files.md`.

mod bindings;
mod derived;
mod dimension;
mod drawn;
mod filter;
mod generated;
mod grid;
mod kernels;
mod pool;
mod reflect;
mod roles;
mod shape;
mod sprites;
mod system;
mod system_plan;
mod taint;
#[cfg(test)]
mod tests;

#[cfg(test)]
use runtime::{NodeId, UiNodePath};

pub use derived::{Derived, SizePart};
pub use dimension::{Dimension, PerDimension};
pub use filter::ParticleFilter;
pub use generated::RuleInputKind;
pub use reflect::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, ReflectedRule, Stage, StageKind,
    StageStruct, WriteMode, compile_time_toggle, drive_toggle, drive_toggle_id, reflect_rule,
    toggle_is_off,
};
pub use roles::{
    AtBirth, attribute_encoding_of, attribute_wgsl_type, force_encoding, role_at_birth,
    role_default_wgsl, role_encoding,
};
pub use shape::{DtyParticleShape, ParticleShape};
pub use sprites::{DtnParticleSprites, DtySpriteShape, SpriteShape};
pub use system::{
    ColumnOverride, DtnParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, highest_min_rate,
};
pub use system_plan::{
    Attribute, AttributeKey, Birth, Composition, Conflict, ConflictAt, GridKind, GridPlan, Mode,
    ParticleSystemPlan, PerGrid, Population, RuleInstance, SpawnSource, Storage, SystemSource,
    TableSpawner, Writer, find_conflicts, plan_particle_system,
};

use crate::data_graph::DataGraph;
use crate::ir::{DtnConstant, DtnCountFromInteger};
use crate::pin::OutputPin;
use runtime::operations::prelude::DtyCount;
use serde::Deserialize;
use slots::prelude::{FrequencyValue, IntegerValue};
use slots::{InputSlot, SlotId};
use std::num::NonZeroU32;

/// A particle rule as its format read it.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its stage functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: String,
    /// The inputs its author declares, in order, as each dimension reads them: they differ only
    /// in the kind of an input whose type follows the dimension (a direction, a vector).
    pub inputs: PerDimension<Vec<InputSlot>>,
    pub attributes: Vec<DeclaredAttribute>,
    /// The attributes its writes multiply, then those they add to; every other write sets.
    pub multiply: Vec<SlotId>,
    pub add: Vec<SlotId>,
    /// Whether its `constrain` must hold at the end of a step.
    pub hard: bool,
    /// The rate below which it misbehaves (a collider tunnelled through, a stiff spring
    /// exploding): a system steps at least this often.
    pub min_rate: Option<FrequencyValue>,
    /// The structures it reads besides its own particle.
    pub needs: Vec<Need>,
    /// How many times a step runs the constraints of a system holding it, for a rule whose own
    /// physics converges only over several passes (a pile of colliding particles): the system
    /// takes the highest any of its rules asks. Only for a rule defining `constrain`.
    pub iterations: Option<NonZeroU32>,
}

/// The most [`ParticleRuleSource::iterations`] a rule may ask: each is a pass over the particles
/// in every step of a system reading neighbours in its constraints, a pass of its own in the
/// compiled graph, which this bounds the growth of (`300-Particle Constraints and Collision.md`).
pub const MAX_ITERATIONS: u32 = 16;

/// A structure a rule reads besides its own particle, which its system builds each step and
/// shares between the rules needing it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Need {
    /// The other particles within `reach`, each of which its `interact` stage is called with,
    /// the results summed.
    Neighbors { reach: NeighborReach },
}

/// A custom attribute as its rule declares it: its type is that of the fields naming it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredAttribute {
    pub id: SlotId,
    /// Also a column of the system's output Table, `<instance>.<id>`.
    #[serde(default)]
    pub public: bool,
}

/// A count of `value`, for a pin taking a count Data rather than an integer (a pass's binding):
/// 0 for what a kernel appends through.
fn constant_count(graph: &mut DataGraph, value: i64) -> OutputPin<DtyCount> {
    let mut count = DtnCountFromInteger::new("a particle system's count");
    count
        .integer
        .connect(graph.add_node(DtnConstant::new(IntegerValue(value))));
    graph.add_node(count)
}

/// The path of the UiNode `NodeId::new(site, counter)` of the scene compiled.
#[cfg(test)]
pub(crate) fn ui_node_path(site: u64, counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(NodeId::new(site, counter))
}

/// A Number input `radius`, as a rule file declares it: the radius of a neighbour rule's
/// [`neighbors_within_radius`].
#[cfg(test)]
pub(crate) const RADIUS_INPUT: &str =
    r#"{"id": "radius", "type": {"kind": "Number"}, "default": 0.1}"#;

/// The inputs of a rule declaring [`RADIUS_INPUT`] alone.
#[cfg(test)]
pub(crate) fn radius_inputs() -> PerDimension<Vec<InputSlot>> {
    let declared: Vec<slots::DeclaredInput> =
        serde_json::from_str(&format!("[{RADIUS_INPUT}]")).unwrap();
    PerDimension::same(slots::declared_input_slots(&declared).unwrap())
}

/// What a rule needing the neighbours it touches `needs`.
#[cfg(test)]
pub(crate) fn touching_neighbors() -> Need {
    Need::Neighbors {
        reach: NeighborReach::Touching,
    }
}

/// What a neighbour rule `needs`: its neighbours within its input `radius`.
#[cfg(test)]
pub(crate) fn neighbors_within_radius() -> Vec<Need> {
    vec![Need::Neighbors {
        reach: NeighborReach::Radius(SlotId::new("radius").unwrap()),
    }]
}

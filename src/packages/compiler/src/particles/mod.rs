//! Particle systems: rules written as WGSL functions over one particle, reflected and analysed
//! here, planned into a system (`plan_particle_system`) whose kernels are composed from them, run
//! by [`DtnParticleSystem`] - a fixed population, one particle per row of a Table, or a pool its
//! spawners give birth to (`pool.rs`) - and drawn by [`DtnParticleSprites`]. The compiler never
//! sees a rule file: a format reads one into a [`ParticleRuleSource`]. See
//! `274-Particle Rule Files.md`.

mod generated;
mod kernels;
mod pool;
mod reflect;
mod roles;
mod sprites;
mod system;
mod system_plan;
mod taint;
#[cfg(test)]
mod tests;

pub use reflect::{
    CustomAttribute, Field, ReflectedRule, Stage, StageKind, StageStruct, WriteMode, reflect_rule,
};
pub use roles::{
    Dimension, PerDimension, attribute_encoding_of, attribute_wgsl_type, force_encoding,
    role_default_wgsl, role_encoding,
};
pub use sprites::DtnParticleSprites;
pub use system::{
    DtnParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance, highest_min_rate,
};
pub use system_plan::{
    Attribute, AttributeKey, Birth, Composition, Conflict, ConflictAt, InitReach, Mode,
    ParticleSystemPlan, Population, RuleInstance, SpawnSource, Storage, SystemSource, Writer,
    find_conflicts, plan_particle_system,
};

use serde::Deserialize;
use slots::prelude::FrequencyValue;
use slots::{InputSlot, SlotId};
use utils::Result;

/// A particle rule as its format read it.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its stage functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: String,
    /// The inputs its author declares, in order, as each dimension reads them: they differ only
    /// in the kind of an input whose type follows the dimension (a position, a direction), and
    /// where one has no kind in a dimension, the rule does not compile in it.
    pub inputs: PerDimension<Result<Vec<InputSlot>>>,
    pub attributes: Vec<DeclaredAttribute>,
    /// The attributes its writes multiply, then those they add to; every other write sets.
    pub multiply: Vec<SlotId>,
    pub add: Vec<SlotId>,
    /// Whether its `constrain` must hold at the end of a tick.
    pub hard: bool,
    /// The rate below which it misbehaves (a collider tunnelled through, a stiff spring
    /// exploding): a system steps at least this often.
    pub min_rate: Option<FrequencyValue>,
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

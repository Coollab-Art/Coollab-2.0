//! Particle systems: rules written as WGSL functions over one particle, reflected and analysed
//! here, planned into a system (`plan_particle_system`) whose kernels are composed from them, run
//! by [`HirParticleSystem`] - a fixed population, one particle per row of a Table, or a pool its
//! spawners give birth to (`pool.rs`), its neighbour rules reading each other through the grids it
//! builds each step (`grid.rs`) - and drawn by [`HirParticleSprites`]. The compiler never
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
    role_default_wgsl, role_encoding, role_encoding_in_rule,
};
pub use shape::{DtyParticleShape, ParticleShape};
pub use sprites::{DtySpriteShape, HirParticleSprites, SpriteShape};
pub use system::{
    ColumnOverride, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, highest_min_rate,
};
pub use system_plan::{
    Attribute, AttributeKey, Birth, Composition, Conflict, ConflictAt, GridKind, GridPlan, Mode,
    ParticleSystemPlan, PerGrid, Population, RuleInstance, SpawnSource, Storage, SystemSource,
    TableSpawner, Writer, find_conflicts, plan_particle_system,
};

use crate::hir_graph::HirGraph;
use crate::ir::{HirConstant, HirCountFromInteger};
use crate::pin::OutputPin;
use runtime::operations::prelude::DtyCount;
use serde::Deserialize;
use slots::prelude::{FrequencyValue, IntegerValue};
use slots::{
    AlphaEncoding, AngleUnit, DeclaredEncoding, DeclaredSpace, ElementRole, InputSlot, SlotId,
};
use std::num::NonZeroU32;

/// A particle rule as its format read it.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its stage functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: String,
    /// The inputs its author declares, in order, as each dimension reads them: they differ only
    /// in the ValueType of an input whose type follows the dimension (a direction, a vector).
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

/// An attribute as its rule declares it: one of its own, a custom attribute, whose type is that of
/// the fields naming it; or a role it reads or writes whose encoding has a choice beyond what its
/// WGSL type says, in the encoding its code reads and writes it - `color` in a space and an alpha,
/// a 2D `rotation` in a unit - which its system converts from and into the role's storage
/// (`role_encoding`) around each call of it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredAttribute {
    pub id: SlotId,
    /// Also a column of the system's output Table, `<instance>.<id>`. A custom attribute's only.
    #[serde(default)]
    pub public: bool,
    #[serde(default)]
    pub space: Option<DeclaredSpace>,
    #[serde(default)]
    pub alpha: Option<AlphaEncoding>,
    #[serde(default)]
    pub unit: Option<AngleUnit>,
}

impl DeclaredAttribute {
    /// A custom attribute of `id`, declaring no encoding: of a ValueType with no choice.
    pub fn custom(id: SlotId, public: bool) -> Self {
        Self {
            id,
            public,
            space: None,
            alpha: None,
            unit: None,
        }
    }

    /// The role it declares the encoding of; `None` for a custom attribute.
    pub fn role(&self) -> Option<ElementRole> {
        match Field::built_in_named(self.id.as_str()) {
            Some(Field::Role(role)) => Some(role),
            Some(Field::Force | Field::Derived(_) | Field::SizePart(_) | Field::Custom(_))
            | None => None,
        }
    }

    pub fn declared_encoding(&self) -> DeclaredEncoding {
        DeclaredEncoding {
            space: self.space,
            alpha: self.alpha,
            unit: self.unit,
        }
    }

    /// Whether it declares an encoding.
    pub fn declares_an_encoding(&self) -> bool {
        self.declared_encoding() != DeclaredEncoding::default()
    }
}

/// A count of `value`, for a pin taking a count Data rather than an integer (a pass's binding):
/// 0 for what a kernel appends through.
fn constant_count(graph: &mut HirGraph, value: i64) -> OutputPin<DtyCount> {
    let mut count = HirCountFromInteger::new("a particle system's count");
    count
        .integer
        .connect(graph.add_node(HirConstant::new(IntegerValue(value))));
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
    r#"{"id": "radius", "type": {"value_type": "Number"}, "default": 0.1}"#;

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

/// The roles a test rule of `wgsl` reads or writes in an encoding it must declare, declared in
/// their storage's: `color` linear and straight, a 2D `rotation` in radians, when a field names
/// them.
#[cfg(test)]
pub(crate) fn declared_roles_of(wgsl: &str) -> Vec<DeclaredAttribute> {
    let names = |field: &str| wgsl.contains(&format!("{field}: "));
    let mut declared = Vec::new();
    if names("color") {
        declared.push(DeclaredAttribute {
            space: Some(DeclaredSpace::Color(slots::ColorSpace::LinearSrgb)),
            alpha: Some(AlphaEncoding::Straight),
            ..DeclaredAttribute::custom(ElementRole::Color.slot_id(), false)
        });
    }
    if names("rotation") {
        declared.push(DeclaredAttribute {
            unit: Some(AngleUnit::Radians),
            ..DeclaredAttribute::custom(ElementRole::Rotation.slot_id(), false)
        });
    }
    declared
}

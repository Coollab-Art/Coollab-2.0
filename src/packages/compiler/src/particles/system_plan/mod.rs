//! Everything a particle system's kernels and its editor need decided, without generating any
//! code: its mode, its attributes and how each is stored, the order its rules run in, how several
//! writes to one attribute compose, and which writes conflict.

mod order;
#[cfg(test)]
mod tests;

use super::ParticleShape;
use super::is_filtered;
use super::rule_functions::RuleFunction;
use super::{
    CustomAttribute, Derived, Dimension, Field, NeighborReach, ParticleFilter, ReflectedRule,
    RuleDeclaration, SimulationRole, SizePart, Stage, StageMember,
};
use order::{RuleAccess, order_by_reads_and_writes};
use runtime::UiNodePath;
use runtime::operations::prelude::StateId;
use slots::{Compose, ElementRole, Encoding, SlotId};
use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, internal_error, user_error};

/// What a system is made of.
pub struct SystemSource<'a> {
    pub dimension: Dimension,
    /// Passed to its rules' parameters playing `particle_shape`.
    pub shape: ParticleShape,
    pub rules: Vec<RuleInstance<'a>>,
    /// The "Particles from Table" UiNodes seeding a fixed population: at most one.
    pub populations: Vec<Population>,
    /// The "Spawn from Table" UiNodes, each a spawner of one particle per row of its Table.
    pub table_spawners: Vec<TableSpawner>,
    /// Attributes read from outside the rules: a renderer's. The plan adds the output Table's
    /// reads itself (every written role and public custom attribute).
    pub external_reads: Vec<AttributeKey>,
    /// The function wired into each rule input taking one, which the kernels compose: known only
    /// once the system expands, none in what plans it.
    pub functions: Vec<RuleFunction>,
}

/// A rule placed in a system, by the UiNode placing it.
pub struct RuleInstance<'a> {
    pub id: UiNodePath,
    pub declaration: &'a RuleDeclaration,
    /// Its code reflected in the system's dimension.
    pub reflected: &'a ReflectedRule,
    /// The roles whose `drive_<role>` toggle is off: their writes are dropped before anything
    /// else.
    pub undriven: HashSet<ElementRole>,
    /// The particles its stages run on: a source filter on its `init` picks the births it
    /// joins, at no cost; on any other stage, the filter is tested on each particle. Its
    /// spawning stages run unfiltered (`is_filtered`).
    pub filter: ParticleFilter,
    /// Its value inputs a function is lifted into: called at the particle's position, which the
    /// stages reading them therefore read.
    pub lifted_inputs: HashSet<SlotId>,
}

impl RuleInstance<'_> {
    /// It as its declaration says.
    pub fn declared(&self) -> DeclaredInstance<'_> {
        DeclaredInstance {
            id: &self.id,
            declaration: self.declaration,
            undriven: &self.undriven,
            filter: &self.filter,
        }
    }
}

/// A rule placed in a system as its declaration says, its code not read: what decides who writes
/// what, so the system's compositions and its conflicts ([`find_conflicts`]).
#[derive(Clone, Copy)]
pub struct DeclaredInstance<'a> {
    pub id: &'a UiNodePath,
    pub declaration: &'a RuleDeclaration,
    /// [`RuleInstance::undriven`].
    pub undriven: &'a HashSet<ElementRole>,
    /// [`RuleInstance::filter`].
    pub filter: &'a ParticleFilter,
}

/// What a system's conflicts are found from: its rules as they declare themselves, by id, its
/// populations and its Table spawners.
pub struct DeclaredSystem<'a> {
    pub rules: Vec<DeclaredInstance<'a>>,
    pub populations: &'a [Population],
    pub table_spawners: &'a [TableSpawner],
}

impl<'a> DeclaredSystem<'a> {
    /// `rules`, sorted by id, with `populations` and `table_spawners`.
    pub fn new(
        rules: Vec<DeclaredInstance<'a>>,
        populations: &'a [Population],
        table_spawners: &'a [TableSpawner],
    ) -> Self {
        Self {
            rules: sorted_by_id(rules, |rule| rule.id),
            populations,
            table_spawners,
        }
    }
}

impl SystemSource<'_> {
    /// It as its rules declare themselves.
    pub fn declared(&self) -> DeclaredSystem<'_> {
        DeclaredSystem::new(
            self.rules.iter().map(RuleInstance::declared).collect(),
            &self.populations,
            &self.table_spawners,
        )
    }
}

pub struct Population {
    pub id: UiNodePath,
    /// The attributes its Table's columns playing a role seed (`AttributeKey::given_by_column`).
    // TODO(Particles) the role-less columns it passes through, by id, once the output Table
    // forwards them.
    pub seeded: Vec<AttributeKey>,
}

/// A spawner of one particle per row of its Table, each column playing a role giving the
/// particle its starting value of that attribute.
pub struct TableSpawner {
    pub id: UiNodePath,
    /// The attributes its Table's columns playing a role give its particles at their birth
    /// (`AttributeKey::given_by_column`).
    pub given: Vec<AttributeKey>,
    /// Its Table's role-less columns each particle it gives birth to copies from its row
    /// (`AttributeKey::Column`), each in the encoding the GPU reads it in.
    pub copied_columns: Vec<(SlotId, Encoding)>,
}

/// What creates particles: the population, a spawner rule (one defining `emit_count`), or a
/// Table spawner.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SpawnSource {
    Population(UiNodePath),
    SpawnerRule(UiNodePath),
    TableSpawner(UiNodePath),
}

impl SpawnSource {
    pub fn id(&self) -> &UiNodePath {
        match self {
            SpawnSource::Population(id)
            | SpawnSource::SpawnerRule(id)
            | SpawnSource::TableSpawner(id) => id,
        }
    }
}

/// A particle attribute: a role, shared by every rule, a rule instance's custom attribute, a
/// role-less column of a Table spawner's Table, a particle's hidden source, one of the two parts
/// of its `size`, or an attribute derived from two others.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum AttributeKey {
    /// Never `size`, which is [`Derived::Size`]: what the particle Table's column playing the role
    /// holds ([`Self::of_table_role`]).
    Role(ElementRole),
    Custom(UiNodePath, SlotId),
    /// A role-less column of the Tables of the Table spawners copying one of this name
    /// (`TableSpawner::copied_columns`): each particle they give birth to copies it from its
    /// row - a particle is a snapshot of its row - a particle of another source holding zero. A
    /// column of the output Table, by its name (`283-Spawn from Table and Deaths Table.md`).
    Column(SlotId),
    /// The source a particle was born of, as [`source_hash`] gives it, written at its birth: kept
    /// only when a filter tests it (`ParticleFilter::sources`), on a stage other than `init` or
    /// on a renderer. Folded in a fixed population, whose one source is its population.
    Source,
    SizePart(SizePart),
    /// Computed from its parts wherever it is read. Stored only as a column of the particle
    /// Table, written by the kernels writing one of its parts.
    Derived(Derived),
}

impl AttributeKey {
    /// The attribute a Table's column playing `role` gives a particle at its birth: a `size`
    /// column its `base_size`, which its `size` is computed from.
    pub fn given_by_column(role: ElementRole) -> Self {
        match role {
            ElementRole::Size => AttributeKey::SizePart(SizePart::BaseSize),
            ElementRole::Position
            | ElementRole::Rotation
            | ElementRole::Color
            | ElementRole::Velocity
            | ElementRole::Age
            | ElementRole::Lifetime
            | ElementRole::Opacity
            | ElementRole::Id => AttributeKey::Role(role),
        }
    }

    /// The attribute the particle Table's column playing `role` holds: [`Self::table_role`]'s
    /// inverse.
    pub fn of_table_role(role: ElementRole) -> Self {
        match role {
            ElementRole::Size => AttributeKey::Derived(Derived::Size),
            ElementRole::Position
            | ElementRole::Rotation
            | ElementRole::Color
            | ElementRole::Velocity
            | ElementRole::Age
            | ElementRole::Lifetime
            | ElementRole::Opacity
            | ElementRole::Id => AttributeKey::Role(role),
        }
    }

    /// The role of the particle Table's column holding it: [`Self::of_table_role`]'s inverse.
    /// `None` for an attribute no such column holds.
    pub fn table_role(&self) -> Option<ElementRole> {
        match self {
            AttributeKey::Role(role) => Some(*role),
            AttributeKey::Derived(derived) => derived.table_role(),
            AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::SizePart(_) => None,
        }
    }

    /// The role whose `drive_<role>` toggle turns a rule's writes of it on and off; `None` for an
    /// attribute no toggle drives.
    pub fn driven_by(&self) -> Option<ElementRole> {
        match self {
            AttributeKey::Role(role) => Some(*role),
            AttributeKey::SizePart(part) => Some(part.driven_by()),
            AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::Derived(_) => None,
        }
    }

    /// What it stands for in the attributes it is read through: a derived attribute its parts,
    /// any other itself.
    pub fn read_through(&self) -> Vec<AttributeKey> {
        match self {
            AttributeKey::Derived(derived) => derived.parts().to_vec(),
            AttributeKey::Role(_)
            | AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::SizePart(_) => vec![self.clone()],
        }
    }

    /// The id of the state of its slots named `purpose`: its own, never its place among the
    /// others', so a recompile adding an attribute keeps every other state
    /// (`283-Spawn from Table and Deaths Table.md`).
    pub fn state_id(&self, purpose: &str) -> StateId {
        let key = match self {
            AttributeKey::Role(role) => format!("role {}", role.slot_id()),
            AttributeKey::Custom(rule, id) => format!("custom {rule} {id}"),
            AttributeKey::Column(id) => format!("column {id}"),
            AttributeKey::Source => "source".to_owned(),
            AttributeKey::SizePart(part) => format!("size part {}", part.name()),
            AttributeKey::Derived(derived) => format!("derived {}", derived.name()),
        };
        StateId::named(&format!("{purpose} {key}"))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Storage {
    /// Read, never written: folded to its default in the readers' code, with no buffer.
    Folded,
    /// Written only at birth, read-only in the update kernel.
    ReadOnly,
    /// Updated in place: each particle writes its own slot alone. Its neighbours read it from the
    /// grid's copy (`GridPlan::reads`).
    ReadWrite,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Attribute {
    pub key: AttributeKey,
    pub encoding: Encoding,
    pub storage: Storage,
}

/// What writes an attribute: a column of the Table of a population or a Table spawner - its
/// starting value - or a rule's stage. Each by its system's id, or read at the UiNodes of the scene
/// compiled (`Writer<AuthoredId>`, [`Conflict::map_ids`]).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Writer<Id = UiNodePath> {
    Column(Id),
    Rule(Id, SimulationRole),
}

impl<Id> Writer<Id> {
    pub fn id(&self) -> &Id {
        match self {
            Writer::Column(id) | Writer::Rule(id, _) => id,
        }
    }

    pub fn map_id<To>(&self, map: impl FnOnce(&Id) -> To) -> Writer<To> {
        match self {
            Writer::Column(id) => Writer::Column(map(id)),
            Writer::Rule(id, kind) => Writer::Rule(map(id), *kind),
        }
    }
}

/// How one stage's writes to one attribute compose: the Set, then every Multiply, then every Add.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Composition {
    pub set: Option<Writer>,
    pub multiply: Vec<UiNodePath>,
    pub add: Vec<UiNodePath>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// One particle per row of the population's Table, in its order.
    Fixed,
    /// Spawners and kill rules, over a pool of slots.
    Pool,
}

/// What happens when a source gives birth.
#[derive(Clone, PartialEq, Debug)]
pub struct Birth {
    pub source: SpawnSource,
    /// After the source's own write.
    pub init_order: Vec<UiNodePath>,
    pub compositions: BTreeMap<AttributeKey, Composition>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParticleSystemPlan {
    pub mode: Mode,
    pub attributes: Vec<Attribute>,
    /// By source.
    pub births: Vec<Birth>,
    /// Summed, by instance id.
    pub forces: Vec<UiNodePath>,
    /// What the `force` stages write besides `force` (a rule's own phase).
    pub force_compositions: BTreeMap<AttributeKey, Composition>,
    /// Whether the built-in integration runs: something writes `force` or `velocity`, or a
    /// constraint writes `position`.
    pub integrate: bool,
    /// Whether the step derives the velocity from what the constraints moved, as position-based
    /// dynamics does: a constraint writes `position`. A constraint never writes `velocity` itself
    /// (`ValueRole::verify_written_by` refuses it): that would count a push twice
    /// (`346-Particle Velocity Derived from Constraints.md`).
    pub derive_velocity: bool,
    /// Whether the built-in aging runs, after the integration: `age` grows by the step's
    /// duration. Something reads `age`: a rule - its `normalized_age` included - the output Table
    /// of a system some rule sets its starting age in, or the built-in death.
    pub advance_age: bool,
    /// Whether the built-in death runs, with the kill rules: a particle dies once its age reaches
    /// its lifetime. In every pool; never in a fixed population, whose rows are its Table's for
    /// good - there a lifetime only tells the over-life rules how far into it a particle is
    /// (`274-Particle Rule Files.md`).
    pub dies_of_age: bool,
    /// Soft ones first, then hard ones - those taking their neighbours' sum before the others,
    /// so a boundary has the last word whatever the order the rules were placed in - each
    /// composing on the previous one's result.
    pub constraints: Vec<UiNodePath>,
    /// The hard constraints reading no neighbour and moving the position, in the order of
    /// `constraints`, also run on the positions a step starts from, before the integration,
    /// writing only the position: a particle starting out of bounds is put back without the move
    /// becoming a speed (pre-stabilization, in position-based dynamics). A soft one is not: run
    /// twice, it would pull twice as hard.
    pub start_constraints: Vec<UiNodePath>,
    pub evolve_order: Vec<UiNodePath>,
    pub evolve_compositions: BTreeMap<AttributeKey, Composition>,
    /// By instance id.
    pub kills: Vec<UiNodePath>,
    /// The grid of the rules whose `force` reads their neighbours, built each step after the
    /// births: they read the state the step starts from, in the one update kernel. And the grid
    /// of the rules whose `constraint` reads their neighbours, built each step on the positions
    /// the integration predicted, as position-based dynamics needs: the update is cut after the
    /// integration, and the constraints run in kernels of their own (`kernels::UpdatePart`). A
    /// system with both grids builds two a step.
    pub grids: PerGrid<Option<GridPlan>>,
    /// How many times a step runs the constraints: the most any rule asks, at least once
    /// (`ParticleRuleSource::iterations`).
    pub iterations: NonZeroU32,
}

/// A grid of the particles a step builds, and the neighbour rules reading through it, in one
/// traversal for them all.
#[derive(Clone, PartialEq, Debug)]
pub struct GridPlan {
    /// By instance id.
    pub rules: Vec<UiNodePath>,
    /// Whether one of them reaches the neighbours it touches (`NeighborReach::Touching`): its
    /// cell is then at least as large as the largest extent alive.
    pub touching: bool,
    /// The attributes the traversal reads of a neighbour, folded ones aside: `position`, which
    /// places it in the grid and measures how far it is, what the rules' `interact` stages read,
    /// and for a rule needing the neighbours it touches, the parts of `size`, which reach that
    /// far. The grid copies each in its order, which the traversal reads instead of the
    /// attribute, so the update writes the attribute in place while neighbours read it as the
    /// grid found it.
    pub reads: Vec<AttributeKey>,
}

/// Which of a system's grids: the forces', built on the state a step starts from, or the
/// constraints', on the positions its integration predicted.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridKind {
    Force,
    Constraint,
}

impl GridKind {
    /// The grid of the neighbour rules whose sum `sum_taker` takes. An internal error for a stage
    /// taking no sum.
    pub fn of_sum_taker(sum_taker: SimulationRole) -> Result<Self> {
        match sum_taker {
            SimulationRole::Force => Ok(GridKind::Force),
            SimulationRole::Constraint => Ok(GridKind::Constraint),
            SimulationRole::Spawn
            | SimulationRole::EmitCount
            | SimulationRole::Ended
            | SimulationRole::Init
            | SimulationRole::Interact
            | SimulationRole::Evolve
            | SimulationRole::Kill => {
                Err(internal_error!("a neighbour sum taken by `{}`", sum_taker))
            }
        }
    }
}

/// One `T` for each grid kind.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct PerGrid<T> {
    pub force: T,
    pub constraint: T,
}

impl<T> PerGrid<T> {
    pub fn get(&self, kind: GridKind) -> &T {
        match kind {
            GridKind::Force => &self.force,
            GridKind::Constraint => &self.constraint,
        }
    }

    pub fn get_mut(&mut self, kind: GridKind) -> &mut T {
        match kind {
            GridKind::Force => &mut self.force,
            GridKind::Constraint => &mut self.constraint,
        }
    }

    pub fn map<To>(self, mut transform: impl FnMut(T) -> To) -> PerGrid<To> {
        PerGrid {
            force: transform(self.force),
            constraint: transform(self.constraint),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        [&self.force, &self.constraint].into_iter()
    }
}

impl ParticleSystemPlan {
    /// Its attribute `key`, however it is stored. An internal error for an attribute it does not
    /// keep.
    pub fn attribute(&self, key: &AttributeKey) -> Result<&Attribute> {
        (self.attributes.iter())
            .find(|attribute| attribute.key == *key)
            .with_internal_context(|| format!("the attribute {key:?}, unkept"))
    }

    /// Its attribute `key` when it keeps it in a buffer; `None` when it folds it, or keeps no such
    /// attribute.
    pub fn stored(&self, key: &AttributeKey) -> Option<&Attribute> {
        (self.attributes.iter())
            .find(|attribute| attribute.key == *key && attribute.storage != Storage::Folded)
    }

    /// The particle Table's columns playing a role, in the roles' order, each with the stored
    /// attribute holding it ([`Self::table_column`]).
    pub fn table_columns(&self) -> Vec<(ElementRole, &Attribute)> {
        (ElementRole::iter())
            .filter_map(|role| Some((role, self.table_column(role)?)))
            .collect()
    }

    /// The stored attribute holding the particle Table's column playing `role`
    /// (`AttributeKey::of_table_role`), or for a derived attribute folded while it equals one of
    /// its parts, that part (`Derived::equal_while_folded`): `base_size`'s buffer is the `size`
    /// column, never copied. `None` when the Table has no such column.
    pub fn table_column(&self, role: ElementRole) -> Option<&Attribute> {
        let key = AttributeKey::of_table_role(role);
        if let Some(attribute) = self.stored(&key) {
            return Some(attribute);
        }
        let AttributeKey::Derived(derived) = key else {
            return None;
        };
        let (equal, _) = derived.equal_while_folded()?;
        self.stored(&equal)
    }

    /// The role-less columns of the Table spawners' Tables its particles copy at birth
    /// (`AttributeKey::Column`), each with its encoding: the output Table's columns after the
    /// roles', and what a filter's condition may name besides them.
    pub fn copied_columns(&self) -> Vec<(SlotId, Encoding)> {
        (self.attributes.iter())
            .filter_map(|attribute| match &attribute.key {
                AttributeKey::Column(id) => Some((id.clone(), attribute.encoding)),
                AttributeKey::Role(_)
                | AttributeKey::Custom(..)
                | AttributeKey::Source
                | AttributeKey::SizePart(_)
                | AttributeKey::Derived(_) => None,
            })
            .collect()
    }
}

/// Where two Sets meet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ConflictAt {
    Birth(SpawnSource),
    Force,
    Evolve,
}

/// Two writes the system cannot compose, for the editor to resolve (the most recent change wins).
/// Each by its system's id, or read at the UiNodes of the scene compiled (`Conflict<AuthoredId>`,
/// [`Conflict::map_ids`]).
#[derive(Clone, PartialEq, Debug)]
pub enum Conflict<Id = UiNodePath> {
    /// Two rules' Sets of one attribute for the same particles. A column of a population's or a
    /// Table spawner's Table is none: it is the attribute's starting value, which a rule's Set
    /// writes over.
    TwoSets {
        attribute: AttributeKey,
        at: ConflictAt,
        writers: Vec<Writer<Id>>,
    },
    /// A fixed population keeps row k of its Table as particle k: nothing else creates or kills.
    WithPopulation {
        population: Id,
        /// What creates or kills particles: a rule, or a Table spawner.
        ui_node: Id,
    },
    TwoPopulations(Vec<Id>),
}

impl<Id> Conflict<Id> {
    /// The ids in it, in order.
    pub fn ids(&self) -> Vec<&Id> {
        match self {
            Conflict::TwoSets { writers, .. } => writers.iter().map(Writer::id).collect(),
            Conflict::WithPopulation {
                population,
                ui_node,
            } => vec![population, ui_node],
            Conflict::TwoPopulations(populations) => populations.iter().collect(),
        }
    }

    /// It, each id mapped by `map`.
    pub fn map_ids<To>(&self, map: impl Fn(&Id) -> To) -> Conflict<To> {
        match self {
            Conflict::TwoSets {
                attribute,
                at,
                writers,
            } => Conflict::TwoSets {
                attribute: attribute.clone(),
                at: at.clone(),
                writers: (writers.iter()).map(|writer| writer.map_id(&map)).collect(),
            },
            Conflict::WithPopulation {
                population,
                ui_node,
            } => Conflict::WithPopulation {
                population: map(population),
                ui_node: map(ui_node),
            },
            Conflict::TwoPopulations(populations) => {
                Conflict::TwoPopulations(populations.iter().map(map).collect())
            }
        }
    }
}

/// The conflicts left in `source`; none for a system to compile. Read from what its rules declare,
/// never their code: a rule's conflicts are known before it is reflected. Only Init separates
/// writers by their filters' sources (`285-Particle Filters and Several Renderers.md`).
pub fn find_conflicts(source: &DeclaredSystem) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    if source.populations.len() > 1 {
        conflicts.push(Conflict::TwoPopulations(
            source
                .populations
                .iter()
                .map(|population| population.id.clone())
                .collect(),
        ));
    }
    if let Some(population) = source.populations.first() {
        for rule in &source.rules {
            if rule.declaration.is_spawner() || rule.declaration.plays(SimulationRole::Kill) {
                conflicts.push(Conflict::WithPopulation {
                    population: population.id.clone(),
                    ui_node: rule.id.clone(),
                });
            }
        }
        for spawner in source.table_spawners {
            conflicts.push(Conflict::WithPopulation {
                population: population.id.clone(),
                ui_node: spawner.id.clone(),
            });
        }
    }
    let mut two_sets = |compositions: BTreeMap<AttributeKey, PendingComposition>,
                        at: ConflictAt| {
        for (attribute, composition) in compositions {
            if composition.set_writers.len() > 1 {
                conflicts.push(Conflict::TwoSets {
                    attribute,
                    at: at.clone(),
                    writers: composition.set_writers,
                });
            }
        }
    };
    for birth in births(source) {
        two_sets(birth.compositions, ConflictAt::Birth(birth.source));
    }
    two_sets(
        update_compositions(source, SimulationRole::Force),
        ConflictAt::Force,
    );
    two_sets(
        update_compositions(source, SimulationRole::Evolve),
        ConflictAt::Evolve,
    );
    conflicts
}

/// A conflict left is an internal error: its author asks for them first
/// (`HirParticleSystem::conflicts`) - the editor resolves each change's, and reports as the user's
/// error what it does not: what two sessions' edits merge into. A user error on a rule that does
/// not work in the system's dimension, and on a pool with no spawner, in which nothing would ever
/// live.
pub fn plan_particle_system(source: &SystemSource) -> Result<ParticleSystemPlan> {
    let mode = if source.populations.is_empty() {
        Mode::Pool
    } else {
        Mode::Fixed
    };
    if mode == Mode::Pool
        && source.table_spawners.is_empty()
        && !(source.rules.iter()).any(|rule| rule.declaration.is_spawner())
    {
        return Err(
            user_error!("the particle system has neither a population nor a spawner")
                .fix("add a spawner, or a Table of particles"),
        );
    }
    let declared = source.declared();
    let conflicts = find_conflicts(&declared);
    if !conflicts.is_empty() {
        return Err(internal_error!(
            "the particle system still has conflicts: {conflicts:?}"
        ));
    }
    let forces = ids_defining(source, SimulationRole::Force);
    let derive_velocity =
        (rules_defining(source, SimulationRole::Constraint).into_iter()).any(|rule| {
            stage_writes(rule, SimulationRole::Constraint)
                .contains(&AttributeKey::Role(ElementRole::Position))
        });
    let integrate = !forces.is_empty()
        || derive_velocity
        || (source.rules.iter())
            .any(|rule| writes(rule).contains(&AttributeKey::Role(ElementRole::Velocity)));
    let dies_of_age = mode == Mode::Pool;
    let (attributes, neighbor_reads) = attributes(
        source,
        mode,
        integrate,
        !forces.is_empty() || derive_velocity,
    )?;
    let grid = |kind: GridKind, reads: Vec<AttributeKey>| -> Result<Option<GridPlan>> {
        let mut rules = Vec::new();
        let mut touching = false;
        for rule in rules_defining(source, SimulationRole::Interact) {
            let Some(neighbors) = &rule.reflected.neighbors else {
                continue;
            };
            if GridKind::of_sum_taker(neighbors.sum_taker)? == kind {
                rules.push(rule.id.clone());
                touching |= neighbors.reach == NeighborReach::Touching;
            }
        }
        Ok((!rules.is_empty()).then_some(GridPlan {
            rules,
            touching,
            reads,
        }))
    };
    let grids = PerGrid {
        force: grid(GridKind::Force, neighbor_reads.force)?,
        constraint: grid(GridKind::Constraint, neighbor_reads.constraint)?,
    };
    let iterations = (rules_defining(source, SimulationRole::Constraint).into_iter())
        .filter_map(|rule| rule.declaration.constraint.iterations)
        .max()
        .unwrap_or(NonZeroU32::MIN);
    let advance_age =
        (attributes.iter()).any(|attribute| attribute.key == AttributeKey::Role(ElementRole::Age));
    let kept: HashSet<&AttributeKey> = attributes.iter().map(|attribute| &attribute.key).collect();
    let finish = |compositions: BTreeMap<AttributeKey, PendingComposition>| {
        (compositions.into_iter())
            .filter(|(attribute, _)| kept.contains(attribute))
            .map(|(attribute, pending)| (attribute, pending.into_composition()))
            .collect()
    };

    let births = births(&declared)
        .into_iter()
        .map(|birth| {
            let inits: Vec<&RuleInstance> = sorted(&source.rules)
                .into_iter()
                .filter(|rule| reaches(rule.declared(), &birth.source))
                .collect();
            Ok(Birth {
                source: birth.source,
                init_order: order_by_reads_and_writes(&accesses(
                    source,
                    &inits,
                    SimulationRole::Init,
                )?)?,
                compositions: finish(birth.compositions),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let (constraints, start_constraints) = {
        let (hard, soft): (Vec<_>, Vec<_>) = rules_defining(source, SimulationRole::Constraint)
            .into_iter()
            .partition(|rule| rule.declaration.constraint.hard);
        let (on_neighbors, boundaries): (Vec<_>, Vec<_>) = hard.into_iter().partition(|rule| {
            (rule.reflected.neighbors.as_ref())
                .is_some_and(|neighbors| neighbors.sum_taker == SimulationRole::Constraint)
        });
        let order = |group: &[&RuleInstance]| {
            order_by_reads_and_writes(&accesses(source, group, SimulationRole::Constraint)?)
        };
        let moving_position: HashSet<&UiNodePath> = (boundaries.iter())
            .filter(|rule| {
                stage_writes(rule, SimulationRole::Constraint)
                    .contains(&AttributeKey::Role(ElementRole::Position))
            })
            .map(|rule| &rule.id)
            .collect();
        let boundaries = order(&boundaries)?;
        let start_constraints = (boundaries.iter())
            .filter(|id| moving_position.contains(id))
            .cloned()
            .collect();
        let mut constraints = order(&soft)?;
        constraints.extend(order(&on_neighbors)?);
        constraints.extend(boundaries);
        (constraints, start_constraints)
    };
    let evolving = rules_defining(source, SimulationRole::Evolve);
    let plan = ParticleSystemPlan {
        mode,
        births,
        force_compositions: finish(update_compositions(&declared, SimulationRole::Force)),
        forces,
        integrate,
        derive_velocity,
        advance_age,
        dies_of_age,
        constraints,
        start_constraints,
        evolve_order: order_by_reads_and_writes(&accesses(
            source,
            &evolving,
            SimulationRole::Evolve,
        )?)?,
        evolve_compositions: finish(update_compositions(&declared, SimulationRole::Evolve)),
        kills: ids_defining(source, SimulationRole::Kill),
        grids,
        iterations,
        attributes,
    };
    let neighbor_rule = (plan.grids.iter())
        .flatten()
        .find_map(|grid| grid.rules.first());
    if let Some(rule) = neighbor_rule
        && plan
            .stored(&AttributeKey::Role(ElementRole::Position))
            .is_none()
    {
        return Err(user_error!(
            "a rule reads its neighbours, but every particle stays at the origin"
        )
        .fix("give the particles a position: a Table's column, an Init rule, a velocity")
        .attach(rule.clone()));
    }
    Ok(plan)
}

/// The attributes the system keeps, each with how it is stored, and what the force grid's and the
/// constraint grid's traversals read of a neighbour (`GridPlan::reads`). An attribute nobody
/// reads is left out: only a private custom attribute can be, since the output Table reads every
/// written role, public attribute and Table spawner's role-less column.
/// `age`, read, is updated: the built-in aging advances it.
fn attributes(
    source: &SystemSource,
    mode: Mode,
    integrate: bool,
    step_writes_velocity: bool,
) -> Result<(Vec<Attribute>, PerGrid<Vec<AttributeKey>>)> {
    let dies_of_age = mode == Mode::Pool;
    let mut born: HashSet<AttributeKey> = HashSet::from([AttributeKey::Role(ElementRole::Id)]);
    let mut updated = HashSet::new();
    let mut read: HashSet<AttributeKey> = source.external_reads.iter().cloned().collect();
    let tables = (source
        .populations
        .iter()
        .map(|population| &population.seeded))
    .chain(source.table_spawners.iter().map(|spawner| &spawner.given));
    for given in tables {
        born.extend(given.iter().cloned());
    }
    let columns = copied_columns_of(&source.table_spawners);
    born.extend((columns.iter()).map(|(id, _)| AttributeKey::Column(id.clone())));
    // What each grid's traversal reads of other particles: their position, which places them in
    // the grid and measures how far they are, what the `interact` stages read, and for touching
    // neighbours their size, which reaches that far.
    let mut read_from_neighbors: PerGrid<HashSet<AttributeKey>> = PerGrid::default();
    for rule in &source.rules {
        for stage in &rule.reflected.stages {
            if let (SimulationRole::Interact, Some(neighbors)) =
                (stage.kind, &rule.reflected.neighbors)
            {
                let grid =
                    read_from_neighbors.get_mut(GridKind::of_sum_taker(neighbors.sum_taker)?);
                grid.insert(AttributeKey::Role(ElementRole::Position));
                grid.extend(
                    input_reads(rule, stage)
                        .iter()
                        .flat_map(AttributeKey::read_through),
                );
                if neighbors.reach == NeighborReach::Touching {
                    grid.extend(AttributeKey::Derived(Derived::Size).read_through());
                }
            }
            read.extend(stage_reads(source, rule, stage.kind)?);
            let written = stage_writes(rule, stage.kind);
            match stage.kind {
                SimulationRole::Spawn | SimulationRole::Init => born.extend(written),
                SimulationRole::Force | SimulationRole::Constraint | SimulationRole::Evolve => {
                    updated.extend(written);
                }
                SimulationRole::EmitCount
                | SimulationRole::Ended
                | SimulationRole::Interact
                | SimulationRole::Kill => {}
            }
        }
    }
    read.extend(read_from_neighbors.force.iter().cloned());
    read.extend(read_from_neighbors.constraint.iter().cloned());
    if integrate {
        updated.insert(AttributeKey::Role(ElementRole::Position));
        read.insert(AttributeKey::Role(ElementRole::Position));
        read.insert(AttributeKey::Role(ElementRole::Velocity));
        if step_writes_velocity {
            updated.insert(AttributeKey::Role(ElementRole::Velocity));
        }
    }
    if dies_of_age {
        read.insert(AttributeKey::Role(ElementRole::Age));
        read.insert(AttributeKey::Role(ElementRole::Lifetime));
    }
    // Given at birth by each spawning kernel; a fixed population's one source is folded.
    if mode == Mode::Pool && read.contains(&AttributeKey::Source) {
        born.insert(AttributeKey::Source);
    }
    // A derived attribute stored - `size`, the particle Table's - changes where one of its parts
    // does, and its parts are kept wherever it is read.
    for derived in Derived::iter().filter(|derived| derived.table_role().is_some()) {
        let parts = derived.parts();
        if parts.iter().any(|part| born.contains(part)) {
            born.insert(AttributeKey::Derived(derived));
        }
        if parts.iter().any(|part| updated.contains(part)) {
            updated.insert(AttributeKey::Derived(derived));
        }
    }
    for key in born.iter().chain(&updated) {
        let is_public = match key {
            AttributeKey::Role(_) | AttributeKey::Column(_) | AttributeKey::Derived(_) => true,
            AttributeKey::Custom(id, attribute) => custom_attribute(source, id, attribute)
                .is_some_and(|declaration| declaration.public),
            AttributeKey::Source | AttributeKey::SizePart(_) => false,
        };
        if is_public {
            read.insert(key.clone());
        }
    }
    let read_derived: Vec<AttributeKey> = (read.iter())
        .filter(|key| matches!(key, AttributeKey::Derived(_)))
        .flat_map(AttributeKey::read_through)
        .collect();
    read.extend(read_derived);

    let age = AttributeKey::Role(ElementRole::Age);
    if read.contains(&age) {
        updated.insert(age);
    }
    // A derived attribute equal to one of its parts, its other folding at its default, is never
    // stored: its column is that part's buffer (`ParticleSystemPlan::table_column`).
    let is_written = |key: &AttributeKey| born.contains(key) || updated.contains(key);
    let equals_a_part = |key: &AttributeKey| match key {
        AttributeKey::Derived(derived) => derived
            .equal_while_folded()
            .is_some_and(|(_, folded)| !is_written(&folded)),
        AttributeKey::Role(_)
        | AttributeKey::Custom(..)
        | AttributeKey::Column(_)
        | AttributeKey::Source
        | AttributeKey::SizePart(_) => false,
    };
    let mut keys: Vec<AttributeKey> = read.iter().cloned().collect();
    keys.sort();
    let attributes = (keys.into_iter())
        .map(|key| {
            let storage = match (
                updated.contains(&key),
                born.contains(&key),
                equals_a_part(&key),
            ) {
                (_, _, true) | (false, false, false) => Storage::Folded,
                (true, _, false) => Storage::ReadWrite,
                (false, true, false) => Storage::ReadOnly,
            };
            let encoding = encoding_of(source, &key)
                .with_internal_context(|| format!("the attribute {key:?} has no encoding"))?;
            Ok(Attribute {
                key,
                encoding,
                storage,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let neighbor_reads = read_from_neighbors.map(|read_from_neighbors| {
        (attributes.iter())
            .filter(|attribute| {
                read_from_neighbors.contains(&attribute.key) && attribute.storage != Storage::Folded
            })
            .map(|attribute| attribute.key.clone())
            .collect()
    });
    Ok((attributes, neighbor_reads))
}

fn encoding_of(source: &SystemSource, key: &AttributeKey) -> Option<Encoding> {
    match key {
        AttributeKey::Role(role) => Some(role.stored_encoding(source.dimension)),
        AttributeKey::Custom(id, attribute) => {
            Some(custom_attribute(source, id, attribute)?.encoding)
        }
        AttributeKey::Column(id) => (copied_columns_of(&source.table_spawners).into_iter())
            .find(|(copied, _)| copied == id)
            .map(|(_, encoding)| encoding),
        AttributeKey::Source => Some(Encoding::Integer),
        AttributeKey::SizePart(part) => Some(part.encoding(source.dimension)),
        AttributeKey::Derived(derived) => Some(derived.encoding(source.dimension)),
    }
}

/// The role-less columns `table_spawners` copy into their particles, each once - the spawners
/// copying a column of one name share its attribute, in the encoding of the first - in the
/// spawners' order: the output Table's, and what a filter's condition may name besides the roles
/// ([`ParticleSystemPlan::copied_columns`] once planned).
pub fn copied_columns_of(table_spawners: &[TableSpawner]) -> Vec<(SlotId, Encoding)> {
    let mut columns: Vec<(SlotId, Encoding)> = Vec::new();
    for (id, encoding) in (table_spawners.iter()).flat_map(|spawner| &spawner.copied_columns) {
        if !columns.iter().any(|(taken, _)| taken == id) {
            columns.push((id.clone(), *encoding));
        }
    }
    columns
}

fn custom_attribute<'a>(
    source: &'a SystemSource,
    id: &UiNodePath,
    attribute: &SlotId,
) -> Option<&'a CustomAttribute> {
    let rule = source.rules.iter().find(|rule| rule.id == *id)?;
    (rule.reflected.attributes.iter()).find(|candidate| candidate.id == *attribute)
}

/// One attribute's writers in one stage, before conflicts are known.
#[derive(Default)]
struct PendingComposition {
    /// The Table column seeding it - a population's, or a Table spawner's: its starting value,
    /// which a rule's Set writes over and its Multiply and Add compose on - never in conflict
    /// with one.
    starting_value: Option<Writer>,
    /// The rules' Sets: two are a conflict.
    set_writers: Vec<Writer>,
    multiply: Vec<UiNodePath>,
    add: Vec<UiNodePath>,
}

impl PendingComposition {
    fn into_composition(self) -> Composition {
        Composition {
            set: self.set_writers.into_iter().next().or(self.starting_value),
            multiply: self.multiply,
            add: self.add,
        }
    }
}

struct PendingBirth {
    source: SpawnSource,
    compositions: BTreeMap<AttributeKey, PendingComposition>,
}

/// How each spawn source's births compose each attribute, as the rules declare it: the plan's
/// births ([`ParticleSystemPlan::births`]) before it leaves out the attributes nobody reads.
pub fn declared_births(
    source: &DeclaredSystem,
) -> Vec<(SpawnSource, BTreeMap<AttributeKey, Composition>)> {
    (births(source).into_iter())
        .map(|birth| {
            let compositions = (birth.compositions.into_iter())
                .map(|(attribute, pending)| (attribute, pending.into_composition()))
                .collect();
            (birth.source, compositions)
        })
        .collect()
}

/// Each spawn source's births, by source: its own write, then the Init rules reaching it.
fn births(source: &DeclaredSystem) -> Vec<PendingBirth> {
    let columns = |id: &UiNodePath, given: &[AttributeKey]| {
        let mut compositions: BTreeMap<AttributeKey, PendingComposition> = BTreeMap::new();
        for key in given {
            compositions.entry(key.clone()).or_default().starting_value =
                Some(Writer::Column(id.clone()));
        }
        compositions
    };
    let populations = (source.populations.iter()).map(|population| {
        (
            SpawnSource::Population(population.id.clone()),
            columns(&population.id, &population.seeded),
        )
    });
    let table_spawners = (source.table_spawners.iter()).map(|spawner| {
        (
            SpawnSource::TableSpawner(spawner.id.clone()),
            columns(&spawner.id, &spawner.given),
        )
    });
    let spawners = (source.rules.iter())
        .filter(|rule| rule.declaration.is_spawner())
        .map(|rule| {
            let mut compositions = BTreeMap::new();
            add_stage_writers(*rule, SimulationRole::Spawn, &mut compositions);
            (SpawnSource::SpawnerRule(rule.id.clone()), compositions)
        });
    let mut births: Vec<PendingBirth> = populations
        .chain(table_spawners)
        .chain(spawners)
        .map(|(spawn_source, mut compositions)| {
            for rule in &source.rules {
                if reaches(*rule, &spawn_source) {
                    add_stage_writers(*rule, SimulationRole::Init, &mut compositions);
                }
            }
            PendingBirth {
                source: spawn_source,
                compositions,
            }
        })
        .collect();
    births.sort_by(|a, b| a.source.cmp(&b.source));
    births
}

/// What every rule's stage `kind` writes, per attribute, for the update.
fn update_compositions(
    source: &DeclaredSystem,
    kind: SimulationRole,
) -> BTreeMap<AttributeKey, PendingComposition> {
    let mut compositions = BTreeMap::new();
    for rule in (source.rules.iter()).filter(|rule| rule.declaration.plays(kind)) {
        add_stage_writers(*rule, kind, &mut compositions);
    }
    compositions
}

fn add_stage_writers(
    rule: DeclaredInstance,
    kind: SimulationRole,
    compositions: &mut BTreeMap<AttributeKey, PendingComposition>,
) {
    for (key, member) in stage_written_members(rule, kind) {
        let composition = compositions.entry(key).or_default();
        match member.compose {
            Compose::Set => composition
                .set_writers
                .push(Writer::Rule(rule.id.clone(), kind)),
            Compose::Multiply => composition.multiply.push(rule.id.clone()),
            Compose::Add => composition.add.push(rule.id.clone()),
        }
    }
}

/// `rules` by instance id ([`sorted_by_id`]).
pub(super) fn sorted<'a, 'b>(rules: &'b [RuleInstance<'a>]) -> Vec<&'b RuleInstance<'a>> {
    sorted_by_id(rules.iter(), |rule| &rule.id)
}

/// `items` by the instance id `id_of` reads: what decides the order of a system's rules wherever
/// nothing else does.
pub(crate) fn sorted_by_id<T>(
    items: impl IntoIterator<Item = T>,
    id_of: impl Fn(&T) -> &UiNodePath,
) -> Vec<T> {
    let mut sorted: Vec<T> = items.into_iter().collect();
    sorted.sort_by(|a, b| id_of(a).cmp(id_of(b)));
    sorted
}

fn rules_defining<'a, 'b>(
    source: &'b SystemSource<'a>,
    kind: SimulationRole,
) -> Vec<&'b RuleInstance<'a>> {
    (sorted(&source.rules).into_iter())
        .filter(|rule| rule.declaration.plays(kind))
        .collect()
}

fn ids_defining(source: &SystemSource, kind: SimulationRole) -> Vec<UiNodePath> {
    (rules_defining(source, kind).into_iter())
        .map(|rule| rule.id.clone())
        .collect()
}

fn accesses(
    source: &SystemSource,
    rules: &[&RuleInstance],
    kind: SimulationRole,
) -> Result<Vec<RuleAccess>> {
    (rules.iter())
        .map(|rule| {
            Ok(RuleAccess {
                id: rule.id.clone(),
                reads: stage_reads(source, rule, kind)?.into_iter().collect(),
                writes: stage_writes(rule, kind).into_iter().collect(),
            })
        })
        .collect()
}

fn reaches(rule: DeclaredInstance, source: &SpawnSource) -> bool {
    rule.declaration.plays(SimulationRole::Init) && rule.filter.passes_source(source.id())
}

/// Every attribute `rule` writes in any stage.
fn writes(rule: &RuleInstance) -> HashSet<AttributeKey> {
    (rule.reflected.stages.iter())
        .flat_map(|stage| stage_writes(rule, stage.kind))
        .collect()
}

fn stage_writes(rule: &RuleInstance, kind: SimulationRole) -> Vec<AttributeKey> {
    (stage_written_members(rule.declared(), kind).into_iter())
        .map(|(key, _)| key)
        .collect()
}

/// What `rule` writes in its stage `kind`, as it declares it, its undriven roles dropped -
/// `base_size` and `scale` with `size`'s, each with the member writing it. `force` is no
/// attribute, and a derived attribute no stage writes.
pub(super) fn stage_written_members(
    rule: DeclaredInstance,
    kind: SimulationRole,
) -> Vec<(AttributeKey, StageMember)> {
    (rule.declaration.written_members(kind).iter())
        .filter_map(|member| Some((attribute_key(rule.id, &member.field)?, member.clone())))
        .filter(|(key, _)| {
            key.driven_by()
                .is_none_or(|role| !rule.undriven.contains(&role))
        })
        .collect()
}

/// What `rule` reads in its stage `kind`, through its input and through its filter
/// (`filter_reads`): a derived attribute as the two parts it is computed from, which the rules
/// writing them in that stage run before. A user error on a filter's condition that does not
/// compile (`ParticleFilter::verify`).
fn stage_reads(
    source: &SystemSource,
    rule: &RuleInstance,
    kind: SimulationRole,
) -> Result<Vec<AttributeKey>> {
    let Some(stage) = rule.reflected.stage(kind) else {
        return Ok(Vec::new());
    };
    let mut reads = if is_filtered(kind) {
        let sources = match kind {
            SimulationRole::Init => SourcesTested::AtBirth,
            _ => SourcesTested::PerParticle,
        };
        let columns = copied_columns_of(&source.table_spawners);
        filter_reads(&rule.filter, &columns, source.dimension, sources)
            .map_err(|error| error.attach(rule.id.clone()))?
    } else {
        Vec::new()
    };
    reads.extend(input_reads(rule, stage));
    Ok((reads.iter())
        .flat_map(AttributeKey::read_through)
        .collect())
}

/// The attributes `stage` of `rule` reads through its parameters, the particle's and an
/// `interact`'s neighbour's, a derived attribute as itself - and the position, where it reads an
/// input a function is lifted into, which is called there.
fn input_reads(rule: &RuleInstance, stage: &Stage) -> Vec<AttributeKey> {
    let mut reads = Vec::new();
    let reads_a_lift = (stage.reads.iter()).any(|slot| rule.lifted_inputs.contains(slot));
    let lifted_at = reads_a_lift.then_some(AttributeKey::Role(ElementRole::Position));
    for key in (stage.own_fields().chain(stage.other_fields()))
        .filter_map(|field| attribute_key(&rule.id, field))
        .chain(lifted_at)
    {
        if !reads.contains(&key) {
            reads.push(key);
        }
    }
    reads
}

/// Where a filter's sources are tested.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SourcesTested {
    /// On each particle, through its hidden source (`AttributeKey::Source`).
    PerParticle,
    /// By the births an Init rule joins: no particle is tested.
    AtBirth,
}

/// What `filter` tests: the attributes of the roles its condition reads, over the roles and the
/// Table spawners' `columns` in `dimension` - a derived attribute as itself - and each particle's
/// source when they are tested on it. The columns it reads are kept anyway, as the output Table's,
/// and no rule writes them. A user error on a condition that does not compile
/// (`ParticleFilter::verify`).
pub(super) fn filter_reads(
    filter: &ParticleFilter,
    columns: &[(SlotId, Encoding)],
    dimension: Dimension,
    sources: SourcesTested,
) -> Result<Vec<AttributeKey>> {
    let mut reads: Vec<AttributeKey> = (filter.condition_reads(columns, dimension)?.into_iter())
        .map(|(key, _)| key)
        .filter(|key| key.table_role().is_some())
        .collect();
    if sources == SourcesTested::PerParticle && !filter.sources.is_empty() {
        reads.push(AttributeKey::Source);
    }
    Ok(reads)
}

/// What a particle's hidden source holds for one born of the source placed by `source`
/// (`AttributeKey::Source`): its own, whatever the system's other sources, so a recompile adding
/// or removing one keeps every living particle's; stable across runs (`utils::stable_hash`).
/// Never 0, which a particle born before the attribute existed holds: of no source a filter
/// names. Never the source's index, which a recompile shifts
/// (`285-Particle Filters and Several Renderers.md`).
pub fn source_hash(source: &UiNodePath) -> u32 {
    let hash = source.stable_hash();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the two halves folded into one u32"
    )]
    let folded = (hash ^ (hash >> 32)) as u32;
    folded.max(1)
}

/// The attribute `field` of the rule placed by `rule` is; `None` for `force`, which no particle
/// keeps.
pub(super) fn attribute_key(rule: &UiNodePath, field: &Field) -> Option<AttributeKey> {
    match field {
        Field::Custom(id) => Some(AttributeKey::Custom(rule.clone(), id.clone())),
        Field::Role(_) | Field::Force | Field::Derived(_) | Field::SizePart(_) => {
            field.shared_attribute()
        }
    }
}

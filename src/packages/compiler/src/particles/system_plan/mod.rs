//! Everything a particle system's kernels and its editor need decided, without generating any
//! code: its mode, its attributes and how each is stored, the order its rules run in, how several
//! writes to one attribute compose, and which writes conflict.

mod order;
#[cfg(test)]
mod tests;

use super::{
    CustomAttribute, Dimension, Field, ReflectedRule, StageKind, WriteMode, role_encoding,
};
use order::{Step, order};
use runtime::NodeId;
use slots::{ElementRole, Encoding, SlotId};
use std::collections::{BTreeMap, HashSet};
use utils::{Result, internal_error};

/// What a system is made of.
pub struct SystemSource<'a> {
    pub dimension: Dimension,
    pub rules: Vec<RuleInstance<'a>>,
    /// The "Particles from Table" UiNodes seeding a fixed population: at most one.
    pub populations: Vec<Population>,
    /// Attributes read from outside the rules: a renderer's. The output Table's (every written
    /// role and public custom attribute) are added here.
    pub external_reads: Vec<AttributeKey>,
}

/// A rule placed in a system, by the UiNode placing it.
pub struct RuleInstance<'a> {
    pub id: NodeId,
    pub rule: &'a ReflectedRule,
    /// The roles whose `drive_<role>` toggle is off: their writes are dropped before anything
    /// else.
    pub undriven: HashSet<ElementRole>,
    /// The spawn sources its `init` reaches.
    pub reaches: SpawnSources,
}

pub struct Population {
    pub id: NodeId,
    /// The roles its Table's columns seed.
    pub roles: Vec<ElementRole>,
}

/// The spawn sources an Init rule reaches: all of them, or those a `where spawner = X` filter
/// names.
#[derive(Clone, PartialEq, Debug)]
pub enum SpawnSources {
    All,
    Only(Vec<NodeId>),
}

/// What creates particles: the population, or a spawner rule.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SpawnSource {
    Population(NodeId),
    Spawner(NodeId),
}

impl SpawnSource {
    fn id(self) -> NodeId {
        match self {
            SpawnSource::Population(id) | SpawnSource::Spawner(id) => id,
        }
    }
}

/// A particle attribute: a role, shared by every rule, or a rule instance's custom attribute.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum AttributeKey {
    Role(ElementRole),
    Custom(NodeId, SlotId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Storage {
    /// Read, never written: folded to its default in the readers' code, with no buffer.
    Folded,
    /// Written only at birth, read-only in the update kernel.
    ReadOnly,
    ReadWrite,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Attribute {
    pub key: AttributeKey,
    pub encoding: Encoding,
    pub storage: Storage,
}

/// How one stage's writes to one attribute compose: the Set, then every Multiply, then every Add.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Composition {
    pub set: Option<NodeId>,
    pub multiply: Vec<NodeId>,
    pub add: Vec<NodeId>,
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
    pub init_order: Vec<NodeId>,
    pub compositions: BTreeMap<AttributeKey, Composition>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParticleSystemPlan {
    pub mode: Mode,
    pub attributes: Vec<Attribute>,
    pub births: Vec<Birth>,
    /// Summed, in no order.
    pub forces: Vec<NodeId>,
    /// Whether the built-in integration runs: something writes `force` or `velocity`.
    pub integrate: bool,
    /// Soft ones first, then hard ones, each composing on the previous one's result.
    pub constraints: Vec<NodeId>,
    pub evolve_order: Vec<NodeId>,
    pub evolve_compositions: BTreeMap<AttributeKey, Composition>,
    pub kills: Vec<NodeId>,
}

/// Two writes the system cannot compose, for the editor to resolve (the most recent change wins).
#[derive(Clone, PartialEq, Debug)]
pub enum Conflict {
    /// Two Sets of one attribute for the same particles.
    TwoSets {
        attribute: AttributeKey,
        /// The births of this source, or `None` for the update's `evolve`.
        at_birth_of: Option<SpawnSource>,
        rules: Vec<NodeId>,
    },
    /// A fixed population keeps row k of its Table as particle k: nothing else creates or kills.
    WithPopulation {
        population: NodeId,
        rule: NodeId,
    },
    TwoPopulations(Vec<NodeId>),
}

/// The conflicts left in `source`; none for a system to compile.
pub fn find_conflicts(source: &SystemSource) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    if source.populations.len() > 1 {
        conflicts.push(Conflict::TwoPopulations(
            source
                .populations
                .iter()
                .map(|population| population.id)
                .collect(),
        ));
    }
    if let Some(population) = source.populations.first() {
        for rule in &source.rules {
            if has(rule, StageKind::Spawn) || has(rule, StageKind::Kill) {
                conflicts.push(Conflict::WithPopulation {
                    population: population.id,
                    rule: rule.id,
                });
            }
        }
    }
    for birth in births(source) {
        for (attribute, composition) in &birth.compositions {
            if composition.set_writers.len() > 1 {
                conflicts.push(Conflict::TwoSets {
                    attribute: attribute.clone(),
                    at_birth_of: Some(birth.source),
                    rules: composition.set_writers.clone(),
                });
            }
        }
    }
    for (attribute, composition) in evolve_compositions(&stage_rules(source, StageKind::Evolve)) {
        if composition.set_writers.len() > 1 {
            conflicts.push(Conflict::TwoSets {
                attribute,
                at_birth_of: None,
                rules: composition.set_writers,
            });
        }
    }
    conflicts
}

/// `source` planned. A conflict left is an internal error: the editor resolves every one before
/// compiling.
pub fn plan_particle_system(source: &SystemSource) -> Result<ParticleSystemPlan> {
    let conflicts = find_conflicts(source);
    if !conflicts.is_empty() {
        return Err(internal_error!(
            "the particle system still has conflicts: {conflicts:?}"
        ));
    }
    let births = births(source)
        .into_iter()
        .map(|birth| {
            let inits = (source.rules.iter())
                .filter(|rule| has(rule, StageKind::Init) && reaches(rule, birth.source))
                .collect::<Vec<_>>();
            Ok(Birth {
                source: birth.source,
                init_order: order(&steps(&inits, &[StageKind::Init]))?,
                compositions: (birth.compositions.into_iter())
                    .map(|(attribute, pending)| (attribute, pending.into_composition()))
                    .collect(),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let forces: Vec<NodeId> = (source.rules.iter())
        .filter(|rule| has(rule, StageKind::Force))
        .map(|rule| rule.id)
        .collect();
    let integrate = !forces.is_empty()
        || (source.rules.iter())
            .any(|rule| writes(rule).contains(&AttributeKey::Role(ElementRole::Velocity)));
    let constraints = {
        let constraining = stage_rules(source, StageKind::Constrain);
        let (hard, soft): (Vec<_>, Vec<_>) =
            constraining.into_iter().partition(|rule| rule.rule.hard);
        let mut constraints = order(&steps(&soft, &[StageKind::Constrain]))?;
        constraints.extend(order(&steps(&hard, &[StageKind::Constrain]))?);
        constraints
    };
    let evolving = stage_rules(source, StageKind::Evolve);
    let kills = (source.rules.iter())
        .filter(|rule| has(rule, StageKind::Kill))
        .map(|rule| rule.id)
        .collect();
    Ok(ParticleSystemPlan {
        mode: match source.populations.is_empty() {
            true => Mode::Pool,
            false => Mode::Fixed,
        },
        attributes: attributes(source, integrate, !forces.is_empty()),
        births,
        forces,
        integrate,
        constraints,
        evolve_order: order(&steps(&evolving, &[StageKind::Evolve]))?,
        evolve_compositions: (evolve_compositions(&evolving).into_iter())
            .map(|(attribute, pending)| (attribute, pending.into_composition()))
            .collect(),
        kills,
    })
}

/// The attributes the system keeps, each with how it is stored; one written or read by nobody,
/// or a private custom attribute nobody reads, is left out.
fn attributes(source: &SystemSource, integrate: bool, has_forces: bool) -> Vec<Attribute> {
    let mut born: HashSet<AttributeKey> = HashSet::from([AttributeKey::Role(ElementRole::Id)]);
    let mut updated = HashSet::new();
    let mut read: HashSet<AttributeKey> = source.external_reads.iter().cloned().collect();
    for population in &source.populations {
        born.extend(
            population
                .roles
                .iter()
                .map(|role| AttributeKey::Role(*role)),
        );
    }
    for rule in &source.rules {
        for stage in &rule.rule.stages {
            read.extend(stage_reads(rule, stage.kind));
            let written = stage_writes(rule, stage.kind);
            match stage.kind {
                StageKind::Spawn | StageKind::Init => born.extend(written),
                StageKind::Constrain | StageKind::Evolve => updated.extend(written),
                StageKind::EmitCount | StageKind::Force | StageKind::Kill => {}
            }
        }
    }
    if integrate {
        updated.insert(AttributeKey::Role(ElementRole::Position));
        read.insert(AttributeKey::Role(ElementRole::Position));
        read.insert(AttributeKey::Role(ElementRole::Velocity));
        if has_forces {
            updated.insert(AttributeKey::Role(ElementRole::Velocity));
        }
    }
    // The output Table reads every written role and every public custom attribute.
    for key in born.iter().chain(&updated) {
        let is_public = match key {
            AttributeKey::Role(_) => true,
            AttributeKey::Custom(id, attribute) => custom_attribute(source, *id, attribute)
                .is_some_and(|declaration| declaration.public),
        };
        if is_public {
            read.insert(key.clone());
        }
    }

    let mut keys: Vec<AttributeKey> = born.iter().chain(&updated).chain(&read).cloned().collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|key| read.contains(key))
        .filter_map(|key| {
            let storage = match (updated.contains(&key), born.contains(&key)) {
                (true, _) => Storage::ReadWrite,
                (false, true) => Storage::ReadOnly,
                (false, false) => Storage::Folded,
            };
            let encoding = encoding_of(source, &key)?;
            Some(Attribute {
                key,
                encoding,
                storage,
            })
        })
        .collect()
}

fn encoding_of(source: &SystemSource, key: &AttributeKey) -> Option<Encoding> {
    match key {
        AttributeKey::Role(role) => Some(role_encoding(*role, source.dimension)),
        AttributeKey::Custom(id, attribute) => custom_attribute(source, *id, attribute)?
            .encodings
            .iter()
            .find(|(dimension, _)| *dimension == source.dimension)
            .map(|(_, encoding)| *encoding),
    }
}

fn custom_attribute<'a>(
    source: &'a SystemSource,
    id: NodeId,
    attribute: &SlotId,
) -> Option<&'a CustomAttribute> {
    let rule = source.rules.iter().find(|rule| rule.id == id)?;
    rule.rule
        .attributes
        .iter()
        .find(|candidate| candidate.id == *attribute)
}

/// One attribute's writers in one stage, before conflicts are known.
#[derive(Default)]
struct PendingComposition {
    set_writers: Vec<NodeId>,
    multiply: Vec<NodeId>,
    add: Vec<NodeId>,
}

impl PendingComposition {
    fn add_writer(&mut self, id: NodeId, mode: WriteMode) {
        match mode {
            WriteMode::Set => self.set_writers.push(id),
            WriteMode::Multiply => self.multiply.push(id),
            WriteMode::Add => self.add.push(id),
        }
    }

    fn into_composition(self) -> Composition {
        Composition {
            set: self.set_writers.first().copied(),
            multiply: self.multiply,
            add: self.add,
        }
    }
}

struct PendingBirth {
    source: SpawnSource,
    compositions: BTreeMap<AttributeKey, PendingComposition>,
}

/// Each spawn source's births: its own write, then the Init rules reaching it.
fn births(source: &SystemSource) -> Vec<PendingBirth> {
    let sources = (source.populations.iter())
        .map(|population| SpawnSource::Population(population.id))
        .chain(
            (source.rules.iter())
                .filter(|rule| has(rule, StageKind::Spawn))
                .map(|rule| SpawnSource::Spawner(rule.id)),
        );
    sources
        .map(|spawn_source| {
            let mut compositions: BTreeMap<AttributeKey, PendingComposition> = BTreeMap::new();
            match spawn_source {
                SpawnSource::Population(id) => {
                    for population in source
                        .populations
                        .iter()
                        .filter(|population| population.id == id)
                    {
                        for role in &population.roles {
                            (compositions.entry(AttributeKey::Role(*role)).or_default())
                                .add_writer(id, WriteMode::Set);
                        }
                    }
                }
                SpawnSource::Spawner(id) => {
                    for rule in source.rules.iter().filter(|rule| rule.id == id) {
                        add_stage_writers(rule, StageKind::Spawn, &mut compositions);
                    }
                }
            }
            for rule in (source.rules.iter()).filter(|rule| reaches(rule, spawn_source)) {
                add_stage_writers(rule, StageKind::Init, &mut compositions);
            }
            PendingBirth {
                source: spawn_source,
                compositions,
            }
        })
        .collect()
}

/// The update's `evolve` writes, per attribute.
fn evolve_compositions(rules: &[&RuleInstance]) -> BTreeMap<AttributeKey, PendingComposition> {
    let mut compositions = BTreeMap::new();
    for rule in rules {
        add_stage_writers(rule, StageKind::Evolve, &mut compositions);
    }
    compositions
}

fn add_stage_writers(
    rule: &RuleInstance,
    kind: StageKind,
    compositions: &mut BTreeMap<AttributeKey, PendingComposition>,
) {
    for (key, field) in stage_written_fields(rule, kind) {
        (compositions.entry(key).or_default()).add_writer(rule.id, rule.rule.write_mode(&field));
    }
}

fn stage_rules<'a>(source: &'a SystemSource, kind: StageKind) -> Vec<&'a RuleInstance<'a>> {
    source.rules.iter().filter(|rule| has(rule, kind)).collect()
}

fn steps(rules: &[&RuleInstance], kinds: &[StageKind]) -> Vec<Step> {
    rules
        .iter()
        .map(|rule| Step {
            id: rule.id,
            reads: kinds
                .iter()
                .flat_map(|kind| stage_reads(rule, *kind))
                .collect(),
            writes: kinds
                .iter()
                .flat_map(|kind| stage_writes(rule, *kind))
                .collect(),
        })
        .collect()
}

fn has(rule: &RuleInstance, kind: StageKind) -> bool {
    rule.rule.stage(kind).is_some()
}

fn reaches(rule: &RuleInstance, source: SpawnSource) -> bool {
    has(rule, StageKind::Init)
        && match &rule.reaches {
            SpawnSources::All => true,
            SpawnSources::Only(sources) => sources.contains(&source.id()),
        }
}

/// Every attribute `rule` writes in any stage.
fn writes(rule: &RuleInstance) -> HashSet<AttributeKey> {
    (rule.rule.stages.iter())
        .flat_map(|stage| stage_writes(rule, stage.kind))
        .collect()
}

fn stage_writes(rule: &RuleInstance, kind: StageKind) -> Vec<AttributeKey> {
    stage_written_fields(rule, kind)
        .into_iter()
        .map(|(key, _)| key)
        .collect()
}

/// What `rule` writes in its stage `kind`, its undriven roles dropped; `force` is no attribute.
fn stage_written_fields(rule: &RuleInstance, kind: StageKind) -> Vec<(AttributeKey, Field)> {
    let Some(output) = rule
        .rule
        .stage(kind)
        .and_then(|stage| stage.output.as_ref())
    else {
        return Vec::new();
    };
    (output.fields.iter())
        .filter_map(|field| Some((attribute_key(rule, field)?, field.clone())))
        .filter(|(key, _)| match key {
            AttributeKey::Role(role) => !rule.undriven.contains(role),
            AttributeKey::Custom(..) => true,
        })
        .collect()
}

fn stage_reads(rule: &RuleInstance, kind: StageKind) -> Vec<AttributeKey> {
    let Some(input) = rule.rule.stage(kind).and_then(|stage| stage.input.as_ref()) else {
        return Vec::new();
    };
    (input.fields.iter())
        .filter_map(|field| attribute_key(rule, field))
        .collect()
}

fn attribute_key(rule: &RuleInstance, field: &Field) -> Option<AttributeKey> {
    match field {
        Field::Role(role) => Some(AttributeKey::Role(*role)),
        Field::Custom(id) => Some(AttributeKey::Custom(rule.id, id.clone())),
        Field::Force => None,
    }
}

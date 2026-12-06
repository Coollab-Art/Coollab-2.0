//! What makes a particle system's particles - its rules, its population, its Table spawners -
//! and their Tables read as the planner and the callee read them: the columns playing a role,
//! those each particle copies, and those the particle Table leaves out.

use super::ParticleShape;
use super::filter::is_named_like_a_wgsl_builtin;
use super::roles::{AtBirth, column_playing, role_at_birth};
use super::system_plan::{SourcesTested, copied_columns_of, filter_reads};
use super::{
    AttributeKey, DeclaredInstance, Dimension, ParticleFilter, ParticleRule, Population,
    ReflectedRule, RuleInstance, SystemSource, TableSpawner,
};
use runtime::UiNodePath;
use slots::prelude::FrequencyValue;
use slots::{ElementRole, Encoding, FloatWidth, Form, SlotId, Table, ValueType, ValueTypeFamily};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, internal_error, unsupported_error, user_error};

/// A rule placed in a system: by the UiNode placing it, its code reflected in the system's
/// dimension, with the roles whose `drive_<role>` toggle is off and the particles its stages run
/// on.
#[derive(Clone, Debug)]
pub struct ParticleRuleInstance {
    pub id: UiNodePath,
    /// Shared with its holder's, which the editor keeps: what it declares is the declaration it was
    /// reflected from.
    pub rule: Arc<ParticleRule>,
    /// `rule`'s, in the dimension of the system placing it ([`Self::new`]).
    pub reflected: Arc<ReflectedRule>,
    pub undriven: HashSet<ElementRole>,
    pub filter: ParticleFilter,
    /// Its value inputs a function is wired into, each with that function's form: read at the
    /// particle's position ([`Self::lift_into`]).
    pub lifted_inputs: HashMap<SlotId, Form>,
}

impl ParticleRuleInstance {
    /// `rule`, placed by `id` in a system of `dimension`, driving every role, filtering nothing
    /// and lifting nothing. An error where it does not compile there.
    pub fn new(id: UiNodePath, rule: Arc<ParticleRule>, dimension: Dimension) -> Result<Self> {
        Ok(Self {
            id,
            reflected: rule.reflected_in(dimension)?.clone(),
            rule,
            undriven: HashSet::new(),
            filter: ParticleFilter::default(),
            lifted_inputs: HashMap::new(),
        })
    }

    /// Lifts a function of `form` wired into its value input `slot`: read at the position of the
    /// particle a stage runs on, which those reading it therefore read. An unsupported error on a
    /// function of anything but the position, a user error on an input read beyond a particle
    /// (`ReflectedRule::read_beyond_a_particle`), where no position is there to call it at.
    pub fn lift_into(&mut self, slot: &SlotId, form: Form) -> Result<()> {
        let input = (self.reflected.inputs().iter())
            .find(|input| input.contract.id == *slot)
            .with_internal_context(|| format!("lifting a function into no input `{slot}`"))?;
        let position = ValueTypeFamily::Position.in_dimension(self.reflected.dimension);
        if !form.is_function_of(position) {
            let parameters =
                (form.parameters()).map_or_else(|| "nothing".to_owned(), ToString::to_string);
            return Err(unsupported_error!(
                "a function of {parameters} wired into the value '{}' of a particle rule",
                input.label()
            )
            .fix(format!(
                "wire a function of a single {}: the particle's position",
                position.label()
            )));
        }
        if let Some(read) = self.reflected.read_beyond_a_particle(slot) {
            return Err(user_error!(
                "a function wired into '{}', which {read} reads: no particle's position is there to call it at",
                input.label()
            )
            .fix("wire a single value into it"));
        }
        self.lifted_inputs.insert(slot.clone(), form);
        Ok(())
    }

    /// It as its declaration says.
    pub fn declared(&self) -> DeclaredInstance<'_> {
        DeclaredInstance {
            id: &self.id,
            declaration: &self.rule.declaration,
            undriven: &self.undriven,
            filter: &self.filter,
        }
    }
}

/// Where a system's minimum rate comes from: the highest `min_rate` of its rules, or that and an
/// input of its own (`HirParticleSystem::min_rate_input`), which a particle scene's `min_rate`
/// feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinRateFrom {
    /// Once a frame when none asks for a rate.
    Rules,
    /// The higher of the input and the rules' rate, taken each frame, so the input stays live
    /// and never recompiles: an input of 0 Hz asks for nothing more than the rules, and with no
    /// rule asking, steps once a frame.
    Input,
}

/// The highest of `rates`; `None` for none.
pub fn highest_min_rate<'a>(
    rates: impl IntoIterator<Item = &'a FrequencyValue>,
) -> Option<FrequencyValue> {
    (rates.into_iter())
        .cloned()
        .reduce(|highest, rate| if rate.0 > highest.0 { rate } else { highest })
}

/// The Table a fixed population's particles are the rows of, by the UiNode placing it ("Particles
/// from Table").
#[derive(Clone, Debug)]
pub struct ParticlePopulation {
    pub id: UiNodePath,
    pub table: Table,
}

/// A spawner of one particle per row of its Table, by the UiNode placing it ("Spawn from Table"):
/// each column playing a role is that attribute's starting value, which a rule's Set writes over.
#[derive(Clone, Debug)]
pub struct ParticleTableSpawner {
    pub id: UiNodePath,
    pub table: Table,
}

/// What makes a system's particles, and steps them: its rules, its population - a fixed one's -
/// and its Table spawners, each by the UiNode placing it.
#[derive(Clone, Debug, Default)]
pub struct ParticleSources {
    /// What its rules read through their parameters playing `particle_shape`.
    pub shape: ParticleShape,
    pub rules: Vec<ParticleRuleInstance>,
    /// At most one plans: two are a conflict (`Conflict::TwoPopulations`).
    pub populations: Vec<ParticlePopulation>,
    pub table_spawners: Vec<ParticleTableSpawner>,
    /// The filters of the renderers drawing some of its particles alone, each giving the Table of
    /// those (`HirParticleSystem::drawn_output`).
    pub renderer_filters: Vec<ParticleFilter>,
}

/// What makes a system's particles, its rules as they declare themselves, their code not read:
/// what its conflicts and the columns its rules write over are found from, before the rules are
/// reflected.
#[derive(Clone, Default)]
pub struct DeclaredSources<'a> {
    pub rules: Vec<DeclaredInstance<'a>>,
    pub populations: Vec<ParticlePopulation>,
    pub table_spawners: Vec<ParticleTableSpawner>,
}

impl ParticleSources {
    /// It as its rules declare themselves.
    pub fn declared(&self) -> DeclaredSources<'_> {
        DeclaredSources {
            rules: self
                .rules
                .iter()
                .map(ParticleRuleInstance::declared)
                .collect(),
            populations: self.populations.clone(),
            table_spawners: self.table_spawners.clone(),
        }
    }
}

/// What a pool's callee reads of a Table spawner.
#[derive(Debug, Clone)]
pub(super) struct PoolTableSpawner {
    pub id: UiNodePath,
    pub table: Table,
    /// Each attribute a column of its Table playing a role gives its particles at their birth
    /// (`spawned_roles`), and that column's id.
    pub given: Vec<(AttributeKey, SlotId)>,
    /// Its Table's role-less columns each particle it gives birth to copies from its row, each
    /// in the encoding the GPU reads it in.
    pub copied_columns: Vec<(SlotId, Encoding)>,
    /// Its Table's role-less columns the output Table leaves out, and why.
    pub left_out: Vec<(SlotId, NotCopied)>,
}

/// Each role a column of `table` plays, and that column's id. A user error on a column playing a
/// role it cannot hold.
pub(super) fn table_roles(
    table: &Table,
    dimension: Dimension,
) -> Result<Vec<(ElementRole, SlotId)>> {
    let mut roles = Vec::new();
    for role in ElementRole::iter() {
        if let Some((column, _)) = column_playing(table, role, dimension)? {
            roles.push((role, column.id.clone()));
        }
    }
    Ok(roles)
}

/// What the planner reads of `populations` and `table_spawners`: each population's roles, and
/// what a pool's callee reads of each Table spawner. A user error on a column whose type is not
/// its role's.
pub(super) fn read_sources(
    dimension: Dimension,
    populations: &[ParticlePopulation],
    table_spawners: &[ParticleTableSpawner],
) -> Result<(Vec<Population>, Vec<PoolTableSpawner>)> {
    let populations = (populations.iter())
        .map(|population| {
            let seeded = given_by_columns(table_roles(&population.table, dimension)?);
            Ok(population_source(population.id.clone(), &seeded))
        })
        .collect::<Result<_>>()?;
    Ok((populations, pool_table_spawners(table_spawners, dimension)?))
}

/// The Tables of the populations and the Table spawners of `sources` as the planner reads them
/// ([`read_sources`]).
pub(super) fn planner_tables(
    dimension: Dimension,
    sources: &DeclaredSources,
) -> Result<(Vec<Population>, Vec<TableSpawner>)> {
    let (populations, table_spawners) =
        read_sources(dimension, &sources.populations, &sources.table_spawners)?;
    Ok((populations, spawner_sources(&table_spawners)))
}

/// What the planner reads of each of `table_spawners`.
pub(super) fn spawner_sources(table_spawners: &[PoolTableSpawner]) -> Vec<TableSpawner> {
    (table_spawners.iter())
        .map(|spawner| TableSpawner {
            id: spawner.id.clone(),
            given: spawner.given.iter().map(|(key, _)| key.clone()).collect(),
            copied_columns: spawner.copied_columns.clone(),
        })
        .collect()
}

pub(super) fn population_source(id: UiNodePath, seeded: &[(AttributeKey, SlotId)]) -> Population {
    Population {
        id,
        seeded: seeded.iter().map(|(key, _)| key.clone()).collect(),
    }
}

/// What a pool's callee reads of each of `table_spawners`, in order. Two Tables' role-less columns
/// of one name and encoding are one attribute; of one name and two encodings, the first spawner's
/// is, the later one's left out; one named like a role or a WGSL builtin is left out too, which a
/// filter's condition could not tell apart. A user error on a column whose type is not its
/// role's.
pub(super) fn pool_table_spawners(
    table_spawners: &[ParticleTableSpawner],
    dimension: Dimension,
) -> Result<Vec<PoolTableSpawner>> {
    let mut spawners: Vec<PoolTableSpawner> = Vec::new();
    for spawner in table_spawners {
        let playing = table_roles(&spawner.table, dimension)?;
        let mut copied_columns = Vec::new();
        let mut left_out = Vec::new();
        let role_less = (spawner.table.members().iter())
            .filter(|member| !playing.iter().any(|(_, id)| *id == member.id));
        for member in role_less {
            // A table-wide value is no column, and the particle Table has none.
            let Some(column) = member.slot_type.column_type() else {
                continue;
            };
            if ElementRole::from_name(member.id.as_str()).is_some() {
                left_out.push((member.id.clone(), NotCopied::NamedLikeARole));
                continue;
            }
            if is_named_like_a_wgsl_builtin(member.id.as_str()) {
                left_out.push((member.id.clone(), NotCopied::NamedLikeABuiltin));
                continue;
            }
            let taken = (spawners.iter())
                .flat_map(|spawner| &spawner.copied_columns)
                .find(|(id, _)| *id == member.id);
            match (copied_encoding(*column.value_type()), taken) {
                (Ok(encoding), Some((_, taken))) if encoding != *taken => {
                    left_out.push((member.id.clone(), NotCopied::NameTaken(taken.value_type())));
                }
                (Ok(encoding), _) => copied_columns.push((member.id.clone(), encoding)),
                (Err(why), _) => left_out.push((member.id.clone(), why)),
            }
        }
        spawners.push(PoolTableSpawner {
            id: spawner.id.clone(),
            table: spawner.table.clone(),
            given: given_by_columns(spawned_roles(playing)),
            copied_columns,
            left_out,
        });
    }
    Ok(spawners)
}

/// Of the roles the columns of a Table spawner's Table play, those its particles start with
/// (`role_at_birth`).
pub(super) fn spawned_roles(playing: Vec<(ElementRole, SlotId)>) -> Vec<(ElementRole, SlotId)> {
    (playing.into_iter())
        .filter(|(role, _)| role_at_birth(*role) == AtBirth::FromItsRow)
        .collect()
}

/// The attribute each of the columns `playing` a role gives a particle at its birth
/// (`AttributeKey::given_by_column`), and that column's id: the one place a Table's column
/// becomes an attribute, so nothing after sees a `size` column as anything but a `base_size`.
pub(super) fn given_by_columns(playing: Vec<(ElementRole, SlotId)>) -> Vec<(AttributeKey, SlotId)> {
    (playing.into_iter())
        .map(|(role, id)| (AttributeKey::given_by_column(role), id))
        .collect()
}

/// Why the output Table leaves a role-less column of a population's or a Table spawner's Table
/// out: a population's only for [`NotCopied::NamedLikeARole`], forwarding every other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotCopied {
    /// Words, a path, an option, a date: only the CPU holds them.
    // TODO(Particles) resolved on the CPU through each particle's row id read back, once a row
    // has one (Spawn from Table's "once per row" mode): read back alone, they would lag the GPU's
    // columns under `Live`, pairing a word with another particle; the whole Table read back
    // together, or a CPU reader reading it back.
    HeldByTheCpu,
    // TODO(Particles) once a CPU Table's 64-bit integers reach a shader's `i32`.
    Integers,
    /// A number or a vector of a meaning of its own - an angle, a colour, a position: a shader's
    /// buffer binds plain numbers and vectors.
    // TODO(Particles) converted to the plain ValueType the gather reads, and back.
    OfAMeaning,
    /// A 3-component vector or a 3x3 matrix, padded in a GPU array, which no buffer stores.
    Padded,
    // TODO(Particles) a 4x4 matrix, once a particle attribute is one (`attribute_wgsl_type`).
    Matrix,
    /// An earlier Table spawner's column of its name holds another ValueType: the two would be one
    /// column of the particle Table.
    NameTaken(ValueType),
    /// Named like a role it does not play (`age`): the particle Table's column of that role
    /// holds the name.
    NamedLikeARole,
    /// Named like a WGSL keyword or builtin (`length`): a filter's condition naming it would read
    /// that instead.
    NamedLikeABuiltin,
}

impl NotCopied {
    pub(super) fn reason(self) -> String {
        match self {
            NotCopied::HeldByTheCpu => "only the CPU holds it".to_owned(),
            NotCopied::Integers => "the GPU reads no 64-bit integer yet".to_owned(),
            NotCopied::OfAMeaning => {
                "the GPU reads plain numbers and vectors only, for now".to_owned()
            }
            NotCopied::Padded => "the GPU reads no 3-component column yet".to_owned(),
            NotCopied::Matrix => "the GPU reads no matrix column yet".to_owned(),
            NotCopied::NameTaken(value_type) => format!(
                "another Table's column of this name holds {}, which the particle Table keeps",
                value_type.label()
            ),
            NotCopied::NamedLikeARole => {
                "it is named like a role it does not play: rename it, or give it that role"
                    .to_owned()
            }
            NotCopied::NamedLikeABuiltin => {
                "it is named like a WGSL keyword or function: rename it".to_owned()
            }
        }
    }
}

/// The encoding the GPU reads a role-less column of `value_type` in, when a Table spawner's
/// particles copy it at birth: a number, or a 2- or 4-component vector of them.
fn copied_encoding(value_type: ValueType) -> std::result::Result<Encoding, NotCopied> {
    match value_type {
        ValueType::Number => Ok(Encoding::Number(FloatWidth::F32)),
        ValueType::Vector2 => Ok(Encoding::Vector2(FloatWidth::F32)),
        ValueType::Vector4 => Ok(Encoding::Vector4(FloatWidth::F32)),
        ValueType::Text
        | ValueType::RichText
        | ValueType::Path
        | ValueType::Enum
        | ValueType::Date
        | ValueType::ImageEncoding
        | ValueType::Bool
        | ValueType::Event => Err(NotCopied::HeldByTheCpu),
        ValueType::Integer
        | ValueType::Index
        | ValueType::IntVector2
        | ValueType::IntVector4
        | ValueType::ImageSize => Err(NotCopied::Integers),
        ValueType::Percentage
        | ValueType::SignedPercentage
        | ValueType::Opacity
        | ValueType::Color
        | ValueType::Radiance
        | ValueType::Angle
        | ValueType::Length
        | ValueType::SignedDistance
        | ValueType::Position2D
        | ValueType::Displacement2D
        | ValueType::Direction2D
        | ValueType::Rotation2D
        | ValueType::Rotation3D
        | ValueType::Frequency
        | ValueType::Size2D
        | ValueType::TimePoint
        | ValueType::Duration
        | ValueType::Depth
        | ValueType::RelativeDepth => Err(NotCopied::OfAMeaning),
        ValueType::Vector3
        | ValueType::IntVector3
        | ValueType::Position3D
        | ValueType::Displacement3D
        | ValueType::Direction3D
        | ValueType::Matrix3 => Err(NotCopied::Padded),
        ValueType::Matrix4 => Err(NotCopied::Matrix),
    }
}

/// A user error on a renderer's filter whose condition does not compile
/// (`ParticleFilter::verify`).
pub(super) fn system_source<'a>(
    dimension: Dimension,
    shape: ParticleShape,
    rules: &'a [ParticleRuleInstance],
    populations: Vec<Population>,
    table_spawners: &[PoolTableSpawner],
    renderer_filters: &[ParticleFilter],
) -> Result<SystemSource<'a>> {
    let table_spawners = spawner_sources(table_spawners);
    let columns = copied_columns_of(&table_spawners);
    // What its filtered renderers test.
    let mut external_reads = Vec::new();
    for filter in renderer_filters {
        external_reads.extend(filter_reads(
            filter,
            &columns,
            dimension,
            SourcesTested::PerParticle,
        )?);
    }
    Ok(SystemSource {
        dimension,
        shape,
        rules: (rules.iter())
            .map(|rule| {
                if rule.reflected.dimension != dimension {
                    return Err(internal_error!(
                        "a rule reflected in {} placed in a {} system",
                        rule.reflected.dimension.label(),
                        dimension.label()
                    )
                    .attach(rule.id.clone()));
                }
                Ok(RuleInstance {
                    id: rule.id.clone(),
                    declaration: &rule.rule.declaration,
                    reflected: &rule.reflected,
                    undriven: rule.undriven.clone(),
                    filter: rule.filter.clone(),
                    lifted_inputs: rule.lifted_inputs.keys().cloned().collect(),
                })
            })
            .collect::<Result<_>>()?,
        populations,
        table_spawners,
        external_reads,
        // Resolved only once the system expands (`HirParticleSystem::expand_into`).
        functions: Vec::new(),
    })
}

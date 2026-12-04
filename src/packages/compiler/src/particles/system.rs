//! A particle system as a HirNode: its rules and its population, if any, in; its particle
//! Table out.

use super::drawn::{
    DrawnSources, drawn_columns, drawn_contract, drawn_output_id, drawn_particles, drawn_table,
};
use super::filter::is_named_like_a_wgsl_builtin;
use super::grid::{Alive, BuiltGrid, GridParticles, Sizes, build_grid};
use super::kernels::{
    BoundInput, Kernel, PLACEMENT, ROW_COUNT, STEP, UpdateKernels, UpdatePart, population_birth,
    population_columns, rule_input_name, seed_kernel, update_kernels,
};
use super::pool::{
    DEFAULT_INITIAL_CAPACITY, MIN_RATE, PoolParts, StepsRate, pool_callee_graph, pool_output_table,
    pool_outputs,
};
use super::roles::{AtBirth, column_playing, role_at_birth};
use super::shape::{is_shape_member, shape_member, shape_member_contract};
use super::system_plan::{SourcesTested, copied_columns_of, declared_births, filter_reads};
use super::{
    AttributeKey, Composition, Conflict, DeclaredInstance, DeclaredSystem, Derived, Dimension, Mode,
    ParticleFilter, ParticleRule, RuleDeclaration,
    ParticleSystemPlan, PerGrid, Population, ReflectedRule, RuleInstance, SpawnSource, Storage,
    SystemSource, TableSpawner, Writer, find_conflicts, plan_particle_system,
};
use super::{ParticleShape, RuleInputKind};
use crate::Callee;
use crate::connect_role_inputs;
use crate::gpu_helpers::{HirAllInOneComputePass, UniformFields};
use crate::hir_graph::{HirGraph, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::{
    InputPin, IntoOutputPin, OutputPin, OutputPinSpec, OutputPins, TypedAtConstruction,
};
use crate::table::HirRowCount;
use runtime::UiNodePath;
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::prelude::FrequencyValue;
use slots::{
    Accepts, BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding, FloatWidth,
    Form, InheritedRole, InputSlot, InputSlotContract, IntWidth, Interface, LeafType, Member,
    OutputSlot, OutputSlotContract, Produces, Role, SlotId, SlotType, Table, ValueType,
};
use std::collections::{HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// A rule placed in a system: by the UiNode placing it, what it declares and its code reflected in
/// the system's dimension, with the roles whose `drive_<role>` toggle is off and the particles its
/// stages run on.
#[derive(Clone, Debug)]
pub struct ParticleRuleInstance {
    pub id: UiNodePath,
    /// Shared with its holder's, which the editor keeps.
    pub declaration: Arc<RuleDeclaration>,
    /// Its code, in the dimension of the system placing it ([`Self::new`]); `None` while it is not
    /// reflected yet: the system's conflicts are found from its declaration alone
    /// ([`HirParticleSystem::conflicts`]), but it neither plans nor builds.
    pub reflected: Option<Arc<ReflectedRule>>,
    pub undriven: HashSet<ElementRole>,
    pub filter: ParticleFilter,
}

impl ParticleRuleInstance {
    /// `rule`, placed by `id` in a system of `dimension`, driving every role and filtering
    /// nothing: the one place a rule meets its system's dimension. An error where it does not
    /// compile there.
    pub fn new(id: UiNodePath, rule: &ParticleRule, dimension: Dimension) -> Result<Self> {
        let mut instance = Self::declared(id, rule.declaration.clone());
        instance.reflected = Some(rule.reflected_in(dimension)?.clone());
        Ok(instance)
    }

    /// The rule `declaration` declares, placed by `id` before its code is reflected.
    pub fn declared(id: UiNodePath, declaration: Arc<RuleDeclaration>) -> Self {
        Self {
            id,
            declaration,
            reflected: None,
            undriven: HashSet::new(),
            filter: ParticleFilter::default(),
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

/// Particles stepped by their rules, in one of two modes its rules decide. A **fixed
/// population** has one particle per row of its `population` Table, each row's columns playing
/// a role seeding that attribute. A **pool** has no population: its spawners - rules, and Table
/// spawners giving birth to a particle per row of their Table at each frame - give birth to
/// particles, its kill rules kill them, in slots of buffers that grow as it needs (`pool.rs`).
/// Its pins are its population's, if it has one (`population`), its Table spawners' Tables
/// (`table_spawner`) and its rules' run-time inputs (`rule_input`); its outputs are the particle
/// Table, each attribute a column of its role - a fixed population's role-less columns
/// forwarded, and the numbers of every Table spawner's, each particle's copied from its row at its
/// birth - and, for a pool, its deaths Table (`deaths`): the particles that died over the frame,
/// as they died - and the event of its finishing (`finished`): every spawner ended, and no
/// particle left; and a Table per filtered renderer of the particles it draws
/// (`drawn_output`).
///
/// It expands into a call of a callee whose step half runs the kernels over the attributes'
/// states, as often as the rules' `min_rate` ask, and whose output half gathers the Table - for a
/// pool, a call of a frame's callee, which calls its steps' (`pool.rs`). In a
/// fixed population, a read-write attribute is a buffer state seeded by its own seeding kernel,
/// called with the population's columns, so a new Table re-seeds it; one written only at birth is
/// its seeding kernel's output, which runs again only when the population changes, or the
/// population's column itself when it gives it as it is.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirParticleSystem {
    pub label: Option<String>,
    /// The rules' run-time inputs, each named `rule<index>_<slot>` (`rule_input`).
    rule_inputs: Vec<InputPin<TypedAtConstruction>>,
    /// Each Table spawner's Table, in `SystemMode::Pool`'s order (`table_spawner`).
    table_inputs: Vec<InputPin<TypedAtConstruction>>,
    /// The parts of its caller's clock its call reads, and the placement its kernels seed their
    /// random streams with, each playing its role.
    role_pins: Vec<InputPin<TypedAtConstruction>>,
    /// How often its step half runs at least, with `MinRateFrom::Input` (`min_rate_input`), its
    /// rules' `min_rate` a floor under it.
    #[hir_node(no_setter)]
    min_rate_input: Option<InputPin<DtyFrequency>>,
    /// How many slots a pool starts with; a fixed population has as many particles as rows.
    pub initial_capacity: NonZeroU32,
    interface: Interface,
    bound_types: BoundTypes,
    /// The highest `min_rate` of its rules: how often its step half runs at least - a floor
    /// under `min_rate_input` when it has one - and once a frame when none asks for a rate and
    /// it has no `min_rate_input`.
    min_rate: Option<FrequencyValue>,
    output_table: Table,
    /// Which rule each run-time input is of, in `rule_inputs`' order.
    rule_input_owners: Vec<(UiNodePath, SlotId)>,
    dimension: Dimension,
    shape: ParticleShape,
    /// By id.
    rules: Vec<ParticleRuleInstance>,
    plan: ParticleSystemPlan,
    #[hir_node(pin_group)]
    mode: SystemMode,
    /// The filters of the renderers drawing some of its particles alone.
    renderer_filters: Vec<ParticleFilter>,
}

/// What a system's mode needs to build its callee.
#[derive(Debug, Clone, InputPinGroup)]
#[expect(
    clippy::large_enum_variant,
    reason = "one per HirParticleSystem, which holds its plan and its rules beside it"
)]
enum SystemMode {
    Fixed {
        /// The pin of the population's Table.
        table: InputPin<TypedAtConstruction>,
        population: ParticlePopulation,
        /// Each attribute a column of the population playing a role seeds, and that column's id.
        seeded: Vec<(AttributeKey, SlotId)>,
        attributes: Vec<(super::Attribute, AttributeColumn)>,
        /// The population's role-less columns the output Table leaves out, and why.
        left_out: Vec<(SlotId, NotCopied)>,
    },
    Pool {
        /// By id.
        table_spawners: Vec<PoolTableSpawner>,
    },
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
    left_out: Vec<(SlotId, NotCopied)>,
}

impl HirParticleSystem {
    /// What keeps a system of `sources` from planning (`find_conflicts`), for its author to
    /// resolve before [`Self::new`], which refuses a system with any as our bug. Read from what its
    /// rules declare: their code need not be reflected yet.
    pub fn conflicts(dimension: Dimension, sources: &ParticleSources) -> Result<Vec<Conflict>> {
        let (populations, table_spawners) = declared_sources(dimension, sources)?;
        Ok(find_conflicts(&declared_system(
            &sources.rules,
            &populations,
            &table_spawners,
        )))
    }

    /// The plan of a system of `sources` (`plan_particle_system`), without building its kernels:
    /// what its author is told about it. Errors as [`Self::new`] does.
    pub fn plan_of(dimension: Dimension, sources: &ParticleSources) -> Result<ParticleSystemPlan> {
        let (populations, table_spawners) =
            read_sources(dimension, &sources.populations, &sources.table_spawners)?;
        plan_particle_system(&system_source(
            dimension,
            sources.shape,
            &sources.rules,
            populations,
            &table_spawners,
            &sources.renderer_filters,
        )?)
    }

    /// The role-less columns of the Tables of the Table spawners of `sources` their particles
    /// copy at birth, each with its encoding: what a filter's condition may name besides the
    /// roles (`ParticleFilter::verify`). Errors as [`Self::plan_of`] does on a column whose type
    /// is not its role's.
    pub fn copied_columns(
        dimension: Dimension,
        sources: &ParticleSources,
    ) -> Result<Vec<(SlotId, Encoding)>> {
        let table_spawners = pool_table_spawners(&sources.table_spawners, dimension)?;
        let spawners: Vec<TableSpawner> = (table_spawners.iter())
            .map(PoolTableSpawner::source)
            .collect();
        Ok(copied_columns_of(&spawners))
    }

    /// The columns of the Tables of the population and the Table spawners of `sources` a rule's
    /// Set writes over at birth, each with the UiNode its Table is wired into and that rule: a
    /// column is its attribute's starting value, which its author is told is overridden, never
    /// silently. Read from what its rules declare, as [`Self::conflicts`] is; errs on a Table
    /// column whose type is not its role's.
    pub fn overridden_columns(
        dimension: Dimension,
        sources: &ParticleSources,
    ) -> Result<Vec<ColumnOverride>> {
        let (populations, table_spawners) = declared_sources(dimension, sources)?;
        let births = declared_births(&declared_system(
            &sources.rules,
            &populations,
            &table_spawners,
        ));
        let mut tables = Vec::new();
        for population in &sources.populations {
            let seeded = given_by_columns(table_roles(&population.table, dimension)?);
            tables.push((SpawnSource::Population(population.id.clone()), seeded));
        }
        for spawner in &sources.table_spawners {
            let given = given_by_columns(spawned_roles(table_roles(&spawner.table, dimension)?));
            tables.push((SpawnSource::TableSpawner(spawner.id.clone()), given));
        }
        let mut overrides = Vec::new();
        for (spawn_source, given) in tables {
            let (_, compositions) = (births.iter())
                .find(|(source, _)| *source == spawn_source)
                .internal_context("a Table's births missing from its system")?;
            for (key, column) in given {
                let set = (compositions.get(&key)).and_then(|composition| composition.set.as_ref());
                match set {
                    Some(Writer::Rule(rule, _)) => overrides.push(ColumnOverride {
                        ui_node: spawn_source.id().clone(),
                        column,
                        rule: rule.clone(),
                    }),
                    Some(Writer::Column(_)) | None => {}
                }
            }
        }
        Ok(overrides)
    }

    /// Plans the system (`plan_particle_system`): a fixed population when `sources` has a
    /// population, a pool otherwise, stepping at least as often as `min_rate_from` says. A user
    /// error on a Table column whose type is not its role's, on a rule that does not work in
    /// `dimension`, on a filter's condition that does not compile (`ParticleFilter::verify`) and
    /// on a pool with no spawner; an internal one on rules still in conflict.
    pub fn new(
        dimension: Dimension,
        sources: ParticleSources,
        min_rate_from: MinRateFrom,
    ) -> Result<Self> {
        let ParticleSources {
            shape,
            mut rules,
            populations,
            mut table_spawners,
            renderer_filters,
        } = sources;
        rules.sort_by(|a, b| a.id.cmp(&b.id));
        table_spawners.sort_by(|a, b| a.id.cmp(&b.id));
        let (read_populations, table_spawners) =
            read_sources(dimension, &populations, &table_spawners)?;
        let source = system_source(
            dimension,
            shape,
            &rules,
            read_populations,
            &table_spawners,
            &renderer_filters,
        )?;
        let columns = copied_columns_of(&source.table_spawners);
        // Planning reads only the filters of the stages they test: a rule's is the user's anyway.
        for rule in &rules {
            (rule.filter.verify(&columns, dimension))
                .map_err(|error| error.attach(rule.id.clone()))?;
        }
        let plan = plan_particle_system(&source)?;
        let (rule_slots, rule_input_owners): (Vec<_>, Vec<_>) =
            rule_slots(&source.rules)?.into_iter().unzip();
        let rule_inputs = rule_slots.iter().map(argument_pin).collect();
        let min_rate = highest_min_rate(
            (rules.iter()).filter_map(|rule| rule.declaration.min_rate.as_ref()),
        );
        // What the rate reads - the call's for a fixed population, its steps' for a pool - and the
        // frame delta its kernels read for `dt`.
        let mut inherited_roles: Vec<InheritedRole> = match (min_rate_from, &min_rate) {
            (MinRateFrom::Input, _) | (MinRateFrom::Rules, Some(_)) => {
                UpdateRate::min_with_default_cap(())
            }
            (MinRateFrom::Rules, None) => UpdateRate::EveryFrame,
        }
        .clock_roles()
        .into_iter()
        .map(InheritedRole::Clock)
        .collect();
        let frame_delta = InheritedRole::Clock(ClockRole::FrameDelta);
        if !inherited_roles.contains(&frame_delta) {
            inherited_roles.push(frame_delta);
        }
        let random_roles = random_seed_roles(&source.rules);
        inherited_roles.extend(random_roles.iter().cloned());
        // A fixed population's Table comes first, a pool's Tables after its rules' inputs.
        let (mode, output_table, population_input, pool_tables, outputs, bound_types, callee_roles) =
            match plan.mode {
                Mode::Fixed => {
                    let population = (populations.into_iter().next())
                        .internal_context("a fixed population's system without its population")?;
                    let seeded = given_by_columns(table_roles(&population.table, dimension)?);
                    let attributes = attribute_columns(&plan, &seeded)?;
                    let (output_table, left_out) =
                        output_table(&population.table, &seeded, &plan, &attributes, dimension)?;
                    let population_input = InputSlotContract::bundle(
                        SlotId::new("population")?,
                        BundleContract::new(Vec::new(), true)?,
                    )
                    .generic();
                    let bound_types = BoundTypes::binding(
                        population_input.id.clone(),
                        population.table.slot_type(),
                    );
                    let outputs = vec![OutputSlot::new(output_contract(
                        &output_table,
                        &plan,
                        &attributes,
                    )?)];
                    let table = InputPin::new_typed(
                        "population",
                        DataType::Slot(population.table.slot_type()),
                    );
                    let mode = SystemMode::Fixed {
                        table,
                        population,
                        seeded,
                        attributes,
                        left_out,
                    };
                    // Its call's rate reads the rest itself.
                    let callee_roles = [InheritedRole::Clock(ClockRole::FrameDelta)]
                        .into_iter()
                        .chain(random_roles)
                        .collect();
                    (
                        mode,
                        output_table,
                        Some(InputSlot::new(population_input)),
                        Vec::new(),
                        outputs,
                        bound_types,
                        callee_roles,
                    )
                }
                Mode::Pool => {
                    let output_table = pool_output_table(&plan, dimension)?;
                    let outputs = pool_outputs(&output_table, &plan, dimension)?;
                    let mut bindings = Vec::new();
                    let mut pool_tables = Vec::new();
                    for (index, spawner) in table_spawners.iter().enumerate() {
                        let input = InputSlotContract::bundle(
                            table_slot_id(index)?,
                            BundleContract::new(Vec::new(), true)?,
                        )
                        .generic();
                        bindings.push((input.id.clone(), spawner.table.slot_type()));
                        pool_tables.push(InputSlot::new(input));
                    }
                    // Its steps' call, in its callee, reads them all.
                    let callee_roles = inherited_roles.clone();
                    (
                        SystemMode::Pool { table_spawners },
                        output_table,
                        None,
                        pool_tables,
                        outputs,
                        bindings.into_iter().collect(),
                        callee_roles,
                    )
                }
            };
        // A pool's rate, which its steps' call, in its callee, reads.
        let rate_input = match (&mode, min_rate_from) {
            (SystemMode::Pool { .. }, MinRateFrom::Input) => {
                Some(InputSlot::new(InputSlotContract::new(
                    SlotId::new(MIN_RATE)?,
                    LeafType::single(ValueType::Frequency),
                    Accepts::List(vec![Encoding::Frequency(FloatWidth::F64)]),
                )))
            }
            (SystemMode::Fixed { .. }, _) | (SystemMode::Pool { .. }, MinRateFrom::Rules) => None,
        };
        let table_inputs = (pool_tables.iter())
            .map(|slot| {
                let table = bound_types.require(&slot.contract.id)?;
                Ok(InputPin::new_typed(
                    slot.contract.id.as_str(),
                    DataType::Slot(table.clone()),
                ))
            })
            .collect::<Result<_>>()?;
        // A Table per filtered renderer (`drawn_columns`).
        let mut outputs = outputs;
        for index in 0..renderer_filters.len() {
            outputs.push(OutputSlot::new(drawn_contract(
                drawn_output_id(index),
                &drawn_columns(&output_table, &plan, dimension),
            )?));
        }
        let interface = Interface {
            inputs: (population_input.into_iter())
                .chain(rule_slots)
                .chain(pool_tables)
                .chain(rate_input)
                .chain(callee_roles.into_iter().map(InputSlot::of_inherited_role))
                .collect(),
            outputs,
            functions: Vec::new(),
        };
        let role_pins = (inherited_roles.into_iter())
            .map(|role| {
                InputPin::new_typed(
                    format!("role_{}", role.slot_id()),
                    DataType::Slot(role.slot_type()),
                )
                .with_role(Role::Inherited(role))
            })
            .collect();
        let min_rate_input = match min_rate_from {
            MinRateFrom::Input => Some(InputPin::new(MIN_RATE)),
            MinRateFrom::Rules => None,
        };
        Ok(Self {
            label: None,
            rule_inputs,
            table_inputs,
            role_pins,
            min_rate_input,
            initial_capacity: DEFAULT_INITIAL_CAPACITY,
            interface,
            bound_types,
            min_rate,
            output_table,
            rule_input_owners,
            dimension,
            shape,
            rules,
            plan,
            mode,
            renderer_filters,
        })
    }

    /// The population or each Table spawner whose Table has role-less columns the particle Table
    /// leaves out, and the warning naming them and why.
    pub fn left_out_columns(&self) -> Vec<(UiNodePath, Error)> {
        let (tables, fix): (Vec<LeftOutOfTable<'_>>, _) = match &self.mode {
            SystemMode::Fixed {
                population,
                left_out,
                ..
            } => (
                vec![(&population.id, &left_out[..])],
                "the particle Table holds its population's columns named like no role",
            ),
            SystemMode::Pool { table_spawners } => (
                (table_spawners.iter())
                    .map(|spawner| (&spawner.id, &spawner.left_out[..]))
                    .collect(),
                "the particle Table holds the columns of numbers and of 2- or 4-component vectors, named like no role nor WGSL keyword or function",
            ),
        };
        (tables.into_iter())
            .filter(|(_, left_out)| !left_out.is_empty())
            .map(|(id, left_out)| {
                let columns: Vec<String> = (left_out.iter())
                    .map(|(id, why)| format!("`{id}` ({})", why.reason()))
                    .collect();
                let warning = user_error!(
                    "its Table's columns {} are left out of the particle Table",
                    columns.join(", ")
                )
                .fix(fix);
                (id.clone(), warning)
            })
            .collect()
    }

    /// The pin of a fixed population's Table. Errs for a pool, which has none.
    pub fn population(&mut self) -> Result<&mut InputPin<TypedAtConstruction>> {
        match &mut self.mode {
            SystemMode::Fixed { table, .. } => Ok(table),
            SystemMode::Pool { .. } => Err(internal_error!("a pool has no population")),
        }
    }

    /// The pin of the Table of the Table spawner placed by `spawner`.
    pub fn table_spawner(
        &mut self,
        spawner: &UiNodePath,
    ) -> Result<&mut InputPin<TypedAtConstruction>> {
        let SystemMode::Pool { table_spawners, .. } = &self.mode else {
            return Err(internal_error!("a fixed population has no Table spawner"));
        };
        let index = (table_spawners.iter())
            .position(|candidate| candidate.id == *spawner)
            .with_internal_context(|| format!("the system has no Table spawner {spawner}"))?;
        self.table_inputs
            .get_mut(index)
            .internal_context("a Table spawner without its pin")
    }

    /// The pin of its minimum rate. Errs on a system whose rate is its rules'.
    pub fn min_rate_input(&mut self) -> Result<&mut InputPin<DtyFrequency>> {
        self.min_rate_input
            .as_mut()
            .internal_context("a particle system whose rate is its rules' has no rate input")
    }

    /// The pin of the run-time input `slot` of the rule placed by `rule`.
    pub fn rule_input(
        &mut self,
        rule: &UiNodePath,
        slot: &SlotId,
    ) -> Result<&mut InputPin<TypedAtConstruction>> {
        let index = (self.rule_input_owners.iter())
            .position(|(owner, owned)| owner == rule && owned == slot)
            .with_internal_context(|| format!("the rule {rule} has no run-time input `{slot}`"))?;
        self.rule_inputs
            .get_mut(index)
            .internal_context("a rule input without its pin")
    }

    /// The rule placed by a UiNode, and which of its run-time inputs, the pin named `pin` is; `None`
    /// for a pin of no rule's.
    pub fn rule_of_input(&self, pin: &str) -> Option<(UiNodePath, &SlotId)> {
        let index = (self.rule_inputs.iter()).position(|input| input.name == pin)?;
        let (rule, slot) = self.rule_input_owners.get(index)?;
        Some((rule.clone(), slot))
    }

    pub fn output_table(&self) -> &Table {
        &self.output_table
    }

    /// What it outputs for its author to read: its particle Table, and for a pool, its deaths
    /// Table and the event of its finishing. Its filtered renderers' Tables are left out
    /// ([`Self::drawn_output`]).
    pub fn readable_outputs(&self) -> Vec<OutputSlot> {
        let drawn: Vec<SlotId> = (0..self.renderer_filters.len())
            .map(drawn_output_id)
            .collect();
        (self.interface.outputs.iter())
            .filter(|output| !drawn.contains(&output.contract.id))
            .cloned()
            .collect()
    }

    /// The name of its output of the Table of the particles passing the filter at `index` of its
    /// sources' `renderer_filters`, and that Table's type (`drawn_columns`).
    pub fn drawn_output(&self, index: usize) -> Result<(SlotId, Table)> {
        Ok((
            drawn_output_id(index),
            drawn_table(&drawn_columns(
                &self.output_table,
                &self.plan,
                self.dimension,
            ))?,
        ))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        (self.interface.outputs.iter())
            .map(|output| {
                // Each column in the encoding its contract says: an attribute's storage, a
                // column forwarded from a Table known at runtime only.
                OutputPinSpec::new(
                    output.contract.id.as_str(),
                    DataType::Slot(output.contract.slot_type()),
                )
                .with_produces(output.contract.leaf_produces())
                .with_part_produces(|_| slots::Produces::AtRuntime)
            })
            .collect()
    }

    /// The callee its call makes: a fixed population's, or a pool's.
    fn callee_graph(&self) -> Result<HirGraph> {
        let source = match &self.mode {
            SystemMode::Fixed {
                population, seeded, ..
            } => system_source(
                self.dimension,
                self.shape,
                &self.rules,
                vec![population_source(population.id.clone(), seeded)],
                &[],
                &self.renderer_filters,
            )?,
            SystemMode::Pool { table_spawners } => system_source(
                self.dimension,
                self.shape,
                &self.rules,
                Vec::new(),
                table_spawners,
                &self.renderer_filters,
            )?,
        };
        match &self.mode {
            SystemMode::Fixed {
                population,
                seeded,
                attributes,
                ..
            } => callee_graph(CalleeParts {
                source: &source,
                plan: &self.plan,
                population: &population.table,
                seeded,
                attributes,
                output_table: &self.output_table,
                interface: &self.interface,
                bound_types: &self.bound_types,
                rule_input_owners: &self.rule_input_owners,
                renderer_filters: &self.renderer_filters,
            }),
            SystemMode::Pool { table_spawners } => pool_callee_graph(PoolParts {
                source: &source,
                plan: &self.plan,
                interface: &self.interface,
                bound_types: &self.bound_types,
                rule_input_owners: &self.rule_input_owners,
                table_spawners,
                renderer_filters: &self.renderer_filters,
                initial_capacity: self.initial_capacity,
                min_rate: match self.min_rate_input {
                    Some(_) => StepsRate::Input {
                        floor: self.min_rate.clone(),
                    },
                    None => match &self.min_rate {
                        Some(min_rate) => StepsRate::Constant(min_rate.clone()),
                        None => StepsRate::EveryFrame,
                    },
                },
            }),
        }
    }
}

impl TypedHirNode for HirParticleSystem {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let callee_graph = self.callee_graph()?;
        // A pool's callee is a frame's, calling its steps at the rate.
        let (update_rate, floor) = match (&self.mode, &self.min_rate_input, self.min_rate) {
            (SystemMode::Fixed { .. }, Some(input), floor) => (
                UpdateRate::min_with_default_cap(input.require_producer()?),
                floor,
            ),
            (SystemMode::Fixed { .. }, None, Some(min_rate)) => (
                UpdateRate::min_with_default_cap(graph.add_node(HirConstant::new(min_rate))),
                None,
            ),
            (SystemMode::Fixed { .. }, None, None) | (SystemMode::Pool { .. }, _, _) => {
                (UpdateRate::EveryFrame, None)
            }
        };
        let mut call = HirCall::new(
            self.label.unwrap_or_else(|| "particle system".to_owned()),
            &self.interface,
            &self.bound_types,
            Callee::compiling("a particle system", callee_graph),
            update_rate,
        )?;
        if let Some(floor) = floor {
            call.floor_min_rate(graph.add_node(HirConstant::new(floor)))?;
        }
        if let SystemMode::Fixed { table, .. } = &self.mode {
            call.input_pin("population")?
                .connect(table.require_producer()?)?;
        }
        for pin in self.rule_inputs.iter().chain(&self.table_inputs) {
            call.input_pin(&pin.name)?
                .connect(pin.require_producer()?)?;
        }
        if let (SystemMode::Pool { .. }, Some(input)) = (&self.mode, &self.min_rate_input) {
            call.input_pin(MIN_RATE)?
                .connect(input.require_producer()?)?;
        }
        let role_pins = self.role_pins;
        connect_role_inputs(&mut call, |role| {
            (role_pins.iter())
                .find(|pin| pin.plays(role))
                .and_then(|pin| pin.producer())
        })?;
        Ok(graph.add_node(call))
    }
}

/// The call's argument pin for a rule's run-time input: its label, and a value's default and editing.
fn argument_pin(slot: &InputSlot) -> InputPin<TypedAtConstruction> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.slot_type()),
    );
    pin.label = slot.label.clone();
    pin.description = slot.description.clone();
    if let Some(default) = &slot.default {
        pin.default = Some(default.clone());
        pin.editing_spec = slot.editing_spec.clone();
    }
    pin
}

/// Each role a column of `table` plays, and that column's id. A user error on a column playing a
/// role it cannot hold.
fn table_roles(table: &Table, dimension: Dimension) -> Result<Vec<(ElementRole, SlotId)>> {
    let mut roles = Vec::new();
    for role in ElementRole::iter() {
        if let Some((column, _)) = column_playing(table, role, dimension)? {
            roles.push((role, column.id.clone()));
        }
    }
    Ok(roles)
}

/// A column of the Tables of a population or a Table spawner a rule's Set writes over at birth
/// (`HirParticleSystem::overridden_columns`), by its system's ids, or read at the UiNodes of the
/// scene compiled (`ColumnOverride<NodeId>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnOverride<Id = UiNodePath> {
    /// The population or the Table spawner whose Table holds it.
    pub ui_node: Id,
    pub column: SlotId,
    pub rule: Id,
}

impl<Id> ColumnOverride<Id> {
    /// It, each id mapped by `map`.
    pub fn map_ids<To>(&self, map: impl Fn(&Id) -> To) -> ColumnOverride<To> {
        ColumnOverride {
            ui_node: map(&self.ui_node),
            column: self.column.clone(),
            rule: map(&self.rule),
        }
    }
}

/// The slot of the Table of a pool's Table spawner at `index`.
fn table_slot_id(index: usize) -> Result<SlotId> {
    SlotId::new(format!("spawner{index}_table"))
}

/// What the planner reads of `populations` and `table_spawners`: each population's roles, and
/// what a pool's callee reads of each Table spawner. A user error on a column whose type is not
/// its role's.
fn read_sources(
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

/// The populations and the Table spawners of `sources` as its system reads them
/// ([`read_sources`]).
fn declared_sources(
    dimension: Dimension,
    sources: &ParticleSources,
) -> Result<(Vec<Population>, Vec<TableSpawner>)> {
    let (populations, table_spawners) =
        read_sources(dimension, &sources.populations, &sources.table_spawners)?;
    let table_spawners = (table_spawners.iter())
        .map(PoolTableSpawner::source)
        .collect();
    Ok((populations, table_spawners))
}

/// The system of `rules`, `populations` and `table_spawners`, as its rules declare themselves.
fn declared_system<'a>(
    rules: &'a [ParticleRuleInstance],
    populations: &'a [Population],
    table_spawners: &'a [TableSpawner],
) -> DeclaredSystem<'a> {
    let rules = (rules.iter())
        .map(|rule| DeclaredInstance {
            id: &rule.id,
            declaration: &rule.declaration,
            undriven: &rule.undriven,
            filter: &rule.filter,
        })
        .collect();
    DeclaredSystem::new(rules, populations, table_spawners)
}

fn population_source(id: UiNodePath, seeded: &[(AttributeKey, SlotId)]) -> Population {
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
fn pool_table_spawners(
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
fn spawned_roles(playing: Vec<(ElementRole, SlotId)>) -> Vec<(ElementRole, SlotId)> {
    (playing.into_iter())
        .filter(|(role, _)| role_at_birth(*role) == AtBirth::FromItsRow)
        .collect()
}

/// The attribute each of the columns `playing` a role gives a particle at its birth
/// (`AttributeKey::given_by_column`), and that column's id: the one place a Table's column
/// becomes an attribute, so nothing after sees a `size` column as anything but a `base_size`.
fn given_by_columns(playing: Vec<(ElementRole, SlotId)>) -> Vec<(AttributeKey, SlotId)> {
    (playing.into_iter())
        .map(|(role, id)| (AttributeKey::given_by_column(role), id))
        .collect()
}

/// Why the output Table leaves a role-less column of a population's or a Table spawner's Table
/// out: a population's only for [`NotCopied::NamedLikeARole`], forwarding every other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotCopied {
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
    fn reason(self) -> String {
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

impl PoolTableSpawner {
    fn source(&self) -> TableSpawner {
        TableSpawner {
            id: self.id.clone(),
            given: self.given.iter().map(|(key, _)| key.clone()).collect(),
            copied_columns: self.copied_columns.clone(),
        }
    }
}

/// A user error on a renderer's filter whose condition does not compile
/// (`ParticleFilter::verify`).
fn system_source<'a>(
    dimension: Dimension,
    shape: ParticleShape,
    rules: &'a [ParticleRuleInstance],
    populations: Vec<Population>,
    table_spawners: &[PoolTableSpawner],
    renderer_filters: &[ParticleFilter],
) -> Result<SystemSource<'a>> {
    let table_spawners: Vec<TableSpawner> = (table_spawners.iter())
        .map(PoolTableSpawner::source)
        .collect();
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
                // Whoever builds it waits for its rules' reflections.
                let reflected = (rule.reflected.as_ref())
                    .internal_context("a system planned before its rule is reflected")
                    .map_err(|error| error.attach(rule.id.clone()))?;
                if reflected.dimension != dimension {
                    return Err(internal_error!(
                        "a rule reflected in {} placed in a {} system",
                        reflected.dimension.label(),
                        dimension.label()
                    )
                    .attach(rule.id.clone()));
                }
                Ok(RuleInstance {
                    id: rule.id.clone(),
                    declaration: &rule.declaration,
                    reflected,
                    undriven: rule.undriven.clone(),
                    filter: rule.filter.clone(),
                })
            })
            .collect::<Result<_>>()?,
        populations,
        table_spawners,
        external_reads,
    })
}

/// Whether `pass` takes the `parameters` uniform's field `name` - the step's duration, `dt`: the
/// composed kernel drops the uniform where no stage reads it.
pub(super) fn takes_field(pass: &HirAllInOneComputePass, name: &str) -> bool {
    (pass.input_pins().iter()).any(|pin| pin.name() == name)
}

/// What the kernels of a system of `rules` seed their random streams with, when one of them draws
/// random numbers: the step index and the placement.
pub(super) fn random_seed_roles(rules: &[RuleInstance]) -> Vec<InheritedRole> {
    if rules.iter().any(|rule| rule.reflected.draws_random()) {
        vec![
            InheritedRole::Clock(ClockRole::StepIndex),
            InheritedRole::Placement,
        ]
    } else {
        Vec::new()
    }
}

/// Connects each `parameters` field `pass` seeds random streams with - [`STEP`] and
/// [`PLACEMENT`] - to what `producer_of` gives for the role it plays, which decides how the
/// value narrows to the field's `u32` (`Narrowing::for_role`): a step index wraps, a placement
/// folds.
pub(super) fn connect_random_seeds(
    pass: &mut HirAllInOneComputePass,
    producer_of: impl Fn(&InheritedRole) -> Option<OutputPin<TypedAtConstruction>>,
) -> Result<()> {
    for (field, role) in [
        (STEP, InheritedRole::Clock(ClockRole::StepIndex)),
        (PLACEMENT, InheritedRole::Placement),
    ] {
        if !takes_field(pass, field) {
            continue;
        }
        let producer = producer_of(&role).with_internal_context(|| {
            format!("a particle kernel reads the {role} it is not given")
        })?;
        pass.declare_uniform_field(
            field,
            Encoding::Integer(IntWidth::U32),
            Some(Role::Inherited(role)),
        )?;
        pass.input_pin(field)?.connect(producer)?;
    }
    Ok(())
}

/// Where a fixed population's kept attribute's column comes from.
#[derive(Clone, Debug)]
enum AttributeColumn {
    /// The population's column of this id, as it is: written at birth by the population alone.
    Population(SlotId),
    /// Written at birth only, by its seeding kernel, which runs again only when its arguments
    /// change: a pure op, cached.
    Seeded,
    /// Updated: a buffer state, seeded by its own kernel, named by its attribute
    /// (`AttributeKey::state_id`), so a recompile adding an attribute keeps the others.
    State(StateId),
}

/// Every attribute the system stores, and where its column comes from.
fn attribute_columns(
    plan: &ParticleSystemPlan,
    seeded: &[(AttributeKey, SlotId)],
) -> Result<Vec<(super::Attribute, AttributeColumn)>> {
    let birth = population_birth(plan)?;
    let mut columns = Vec::new();
    for attribute in &plan.attributes {
        if attribute.storage == Storage::Folded {
            continue;
        }
        let as_it_is = match birth.compositions.get(&attribute.key) {
            Some(Composition {
                set: Some(Writer::Column(_)),
                multiply,
                add,
            }) if attribute.storage == Storage::ReadOnly
                && multiply.is_empty()
                && add.is_empty() =>
            {
                seeded.iter().find(|(key, _)| *key == attribute.key)
            }
            _ => None,
        };
        let column = match (as_it_is, attribute.storage) {
            (Some((_, id)), _) => AttributeColumn::Population(id.clone()),
            (None, Storage::ReadWrite) => {
                AttributeColumn::State(attribute.key.state_id("attribute"))
            }
            (None, Storage::ReadOnly | Storage::Folded) => AttributeColumn::Seeded,
        };
        columns.push((attribute.clone(), column));
    }
    Ok(columns)
}

/// The particle Table: a column per stored attribute playing a role, in the roles' order, then
/// the population's other members - but its role-less columns named like a role, which a role's
/// column would share a name with, returned left out, as a Table spawner's are.
fn output_table(
    population: &Table,
    seeded: &[(AttributeKey, SlotId)],
    plan: &ParticleSystemPlan,
    attributes: &[(super::Attribute, AttributeColumn)],
    dimension: Dimension,
) -> Result<(Table, Vec<(SlotId, NotCopied)>)> {
    let mut columns = Vec::new();
    // TODO(Particles) a public custom attribute's column, `<instance label>.<id>`, once a slot id
    // can carry it.
    for (role, holding) in plan.table_columns() {
        let member = match column_of(attributes, &holding.key)? {
            AttributeColumn::Population(id) => population_member(population, id)?.clone(),
            AttributeColumn::Seeded | AttributeColumn::State(_) => Member::playing(
                role,
                SlotType::column_holding(&super::role_encoding(role, dimension)),
            ),
        };
        columns.push(member);
    }
    // Its system's shape, never the one a population's Table carries.
    let forwarded = (population.members().iter()).filter(|member| {
        !seeded.iter().any(|(_, id)| *id == member.id) && !is_shape_member(member)
    });
    let (forwarded_columns, table_wide): (Vec<&Member>, Vec<&Member>) =
        forwarded.partition(|member| member.slot_type.column_type().is_some());
    let (named_like_a_role, forwarded_columns): (Vec<&Member>, Vec<&Member>) = (forwarded_columns
        .into_iter())
    .partition(|member| ElementRole::from_name(member.id.as_str()).is_some());
    columns.extend(forwarded_columns.into_iter().cloned());
    let table_wide = (table_wide.into_iter().cloned())
        .chain([shape_member()?])
        .collect();
    let left_out = (named_like_a_role.into_iter())
        .map(|member| (member.id.clone(), NotCopied::NamedLikeARole))
        .collect();
    let table = Table::new(columns, table_wide).internal_context("the particle Table")?;
    Ok((table, left_out))
}

/// Where the column of the stored attribute `key` comes from.
fn column_of<'a>(
    attributes: &'a [(super::Attribute, AttributeColumn)],
    key: &AttributeKey,
) -> Result<&'a AttributeColumn> {
    (attributes.iter())
        .find(|(attribute, _)| attribute.key == *key)
        .map(|(_, column)| column)
        .with_internal_context(|| format!("{key:?} is not stored"))
}

fn population_member<'a>(population: &'a Table, id: &SlotId) -> Result<&'a Member> {
    (population.members().iter())
        .find(|member| member.id == *id)
        .with_internal_context(|| format!("the population has no member `{id}`"))
}

/// The call's output: the particle Table, each attribute's column in the encoding its kernel
/// stores, each forwarded member as the population's data holds it.
fn output_contract(
    table: &Table,
    plan: &ParticleSystemPlan,
    attributes: &[(super::Attribute, AttributeColumn)],
) -> Result<OutputSlotContract> {
    let members = (table.members().iter())
        .map(|member| {
            if is_shape_member(member) {
                return shape_member_contract();
            }
            let slot_type = member.slot_type.as_leaf().with_internal_context(|| {
                format!("the particle Table's member `{}` is no column", member.id)
            })?;
            // A column its kernels store, rather than its population's as it is.
            let stored = match member.role {
                Some(Role::Element(role)) => plan.table_column(role).filter(|holding| {
                    column_of(attributes, &holding.key)
                        .is_ok_and(|column| !matches!(column, AttributeColumn::Population(_)))
                }),
                _ => None,
            };
            let produces = match stored {
                Some(attribute) => Produces::Fixed(attribute.encoding),
                None => Produces::AtRuntime,
            };
            let contract =
                OutputSlotContract::column(member.id.clone(), slot_type.clone(), produces);
            Ok(match &member.role {
                Some(role) => contract.with_role(role.clone()),
                None => contract,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OutputSlotContract::bundle(
        SlotId::new("particles")?,
        BundleContract::new(members, true)?,
    ))
}

/// One input slot per run-time input of each rule in `dimension`, renamed `rule<index>_<slot>` apart
/// from the other rules', with which rule and slot each is.
fn rule_slots(rules: &[RuleInstance]) -> Result<Vec<(InputSlot, (UiNodePath, SlotId))>> {
    let mut slots = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        for input in rule.reflected.inputs() {
            if input.contract.compile_time {
                continue;
            }
            let mut slot = input.clone();
            // Labelled as the rule labels it, never by its id among the system's inputs: the value
            // it reads is the rule UiNode's input.
            slot.label = Some(input.label().into_owned());
            slot.contract.id = rule_slot_id(index, &input.contract.id)?;
            // Its condition names the rule's toggles, which are compiled in, not inputs.
            slot.contract.used_when = None;
            // A value reaches the call as a value holds it, which the uniform write converts into
            // what the rule's code reads (`parameter_stored_as`); an image is converted on its way.
            if RuleInputKind::of(input) == RuleInputKind::Value
                && let Some(leaf) = slot.contract.leaf_mut()
            {
                leaf.accepts = Accepts::of_cpu_value(*leaf.slot_type.value_type());
            }
            slots.push((slot, (rule.id.clone(), input.contract.id.clone())));
        }
    }
    Ok(slots)
}

fn rule_slot_id(rule_index: usize, slot: &SlotId) -> Result<SlotId> {
    SlotId::new(rule_input_name(rule_index, slot))
}

struct CalleeParts<'a> {
    source: &'a SystemSource<'a>,
    plan: &'a ParticleSystemPlan,
    population: &'a Table,
    seeded: &'a [(AttributeKey, SlotId)],
    attributes: &'a [(super::Attribute, AttributeColumn)],
    output_table: &'a Table,
    interface: &'a Interface,
    bound_types: &'a BoundTypes,
    /// Which rule each run-time input is of, in the interface's order.
    rule_input_owners: &'a [(UiNodePath, SlotId)],
    renderer_filters: &'a [ParticleFilter],
}

/// The callee: its step half reads each attribute's state 1 step ago, updates it with the update
/// kernel and writes it; its output half reads each 0 steps ago into the particle Table.
fn callee_graph(parts: CalleeParts) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let mut positional = positional.into_iter();
    let population = positional
        .next()
        .internal_context("a particle system's callee takes its population first")?;
    let rule_arguments: RuleArguments = (parts.rule_input_owners.iter().cloned())
        .zip(positional)
        .collect();
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;

    let member = |graph: &mut HirGraph, id: &SlotId| -> Result<OutputPin<TypedAtConstruction>> {
        let mut member = HirBundleMember::new(Bundle::clone(parts.population), id)?;
        member.bundle.connect(population.clone())?;
        Ok(graph.add_node(member))
    };
    let birth = population_birth(parts.plan)?;
    let columns = population_columns(parts.source, birth)?;
    let mut column_producers = Vec::new();
    for key in columns {
        let (_, id) = (parts.seeded.iter())
            .find(|(seeded, _)| seeded == key)
            .internal_context("a population's seeded attribute without its column")?;
        column_producers.push((key, member(&mut graph, id)?));
    }
    let row_count = {
        let mut count = HirRowCount::new(parts.population.clone())?;
        count.table.connect(population.clone())?;
        graph.add_node(count)
    };

    // The seed arguments every seeding kernel shares: keyed alike, the states re-seed
    // together.
    let seed_kernels = (parts.attributes.iter())
        .filter(|(_, column)| !matches!(column, AttributeColumn::Population(_)))
        .map(|(attribute, column)| {
            let kernel = seed_kernel(parts.source, parts.plan, &attribute.key)?;
            Ok((attribute, column, kernel))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut seed_arguments: Vec<(String, OutputPin<TypedAtConstruction>)> =
        vec![(ROW_COUNT.to_owned(), row_count.into_output_pin())];
    // Named as the seeding kernels bind them.
    for (key, binding) in (seed_kernels.iter()).flat_map(|(_, _, kernel)| &kernel.column_bindings) {
        if seed_arguments.iter().any(|(name, _)| name == binding) {
            continue;
        }
        let (_, producer) = (column_producers.iter())
            .find(|(seeded, _)| *seeded == key)
            .with_internal_context(|| format!("a population's column giving {key:?}"))?;
        seed_arguments.push((binding.clone(), producer.clone()));
    }
    // A seeding kernel drawing random numbers seeds their streams with the placement too: a
    // seed argument, so another placement seeds the population again.
    if let Some(placement) = roles.producer_of(&InheritedRole::Placement) {
        seed_arguments.push((PLACEMENT.to_owned(), placement));
    }
    let init_inputs: Vec<&BoundInput> = (seed_kernels.iter())
        .flat_map(|(_, _, kernel)| &kernel.bound_inputs)
        .collect();
    for input in &init_inputs {
        if !seed_arguments.iter().any(|(name, _)| *name == input.name) {
            seed_arguments.push((input.name.clone(), rule_argument(&rule_arguments, input)?));
        }
    }
    // Seeded together, so an edit of one Init rule seeds the whole population again, never one
    // attribute while the others keep running.
    let state_ids: Vec<StateId> = (seed_kernels.iter())
        .filter_map(|(_, column, _)| match column {
            AttributeColumn::State(id) => Some(*id),
            AttributeColumn::Seeded | AttributeColumn::Population(_) => None,
        })
        .collect();
    let mut states = Vec::new();
    let mut seeded = Vec::new();
    for (attribute, column, kernel) in &seed_kernels {
        let seed = seed_graph(kernel, attribute.encoding, &seed_arguments)?;
        match column {
            AttributeColumn::State(id) => states.push((
                attribute.key.clone(),
                buffer_state(*id, attribute.encoding, seed, &seed_arguments, &state_ids)?,
            )),
            AttributeColumn::Seeded => {
                let mut seed = seed;
                for (name, argument) in &seed_arguments {
                    seed.input_pin(name)?.connect(argument.clone())?;
                }
                seeded.push((attribute.key.clone(), graph.add_node(seed).output_pin()?));
            }
            AttributeColumn::Population(_) => {}
        }
    }

    // The step half.
    let attribute_producer =
        |graph: &mut HirGraph, key: &AttributeKey, steps_ago: i64| -> Result<_> {
            let (_, column) = (parts.attributes.iter())
                .find(|(attribute, _)| attribute.key == *key)
                .with_internal_context(|| format!("{key:?} is not stored"))?;
            match column {
                AttributeColumn::Population(id) => member(graph, id),
                AttributeColumn::Seeded => (seeded.iter())
                    .find(|(seeded_key, _)| seeded_key == key)
                    .map(|(_, producer)| producer.clone())
                    .with_internal_context(|| format!("{key:?} was not seeded")),
                AttributeColumn::State(_) => {
                    let (_, state) = (states.iter())
                        .find(|(state_key, _)| state_key == key)
                        .with_internal_context(|| format!("{key:?} has no state"))?;
                    Ok(state.read(graph, steps_ago))
                }
            }
        };
    if !states.is_empty() {
        let kernels = update_kernels(parts.source, parts.plan)?;
        // Each read once: a second read of a state 1 step ago would stop the state lending its
        // buffer to the write (`276-State Entry Lending.md`).
        let mut attributes = AttributeBuffers::new();
        for (key, _) in &kernels.first().attribute_bindings {
            attributes.insert(key.clone(), attribute_producer(&mut graph, key, 1)?);
        }
        let dt = seconds(&mut graph, frame_delta)?;
        add_update(
            &mut graph,
            (parts.source, parts.plan),
            &kernels,
            &rule_arguments,
            (&mut attributes, &Alive::Rows(row_count)),
            |_, kernel, part| {
                let mut pass = kernel.population_pass(part.label(), row_count)?;
                if takes_field(&pass, "dt") {
                    pass.input_pin("dt")?.connect(dt)?;
                }
                connect_random_seeds(&mut pass, |role| roles.producer_of(role))?;
                for input in &kernel.bound_inputs {
                    input.connect(&mut pass, rule_argument(&rule_arguments, input)?)?;
                }
                Ok(pass)
            },
        )?;
        for (key, state) in &states {
            state.write(&mut graph, attribute_buffer(&attributes, key)?);
        }
    }

    // The output half.
    let particles = {
        let mut bundle = HirBundle::new(Bundle::clone(parts.output_table));
        for member_type in parts.output_table.members() {
            if is_shape_member(member_type) {
                bundle
                    .input_pin(member_type.id.as_str())?
                    .connect(graph.add_node(HirConstant::new(parts.source.shape)))?;
                continue;
            }
            let holding = match member_type.role {
                Some(Role::Element(role)) => parts.plan.table_column(role),
                _ => None,
            };
            let producer = match holding {
                Some(attribute) => attribute_producer(&mut graph, &attribute.key, 0)?,
                None => member(&mut graph, &member_type.id)?,
            };
            bundle
                .input_pin(member_type.id.as_str())?
                .connect(producer)?;
        }
        graph.add_node(bundle)
    };
    let particles = particles.into_output_pin();
    // In its interface's order, which a call's outputs are matched by.
    graph.add_output("particles", particles.clone());
    // Its one source is its population.
    let population = population_birth(parts.plan)?.source.id();
    for (index, filter) in parts.renderer_filters.iter().enumerate() {
        let sources = if filter.passes_source(population) {
            DrawnSources::AllOfThem
        } else {
            DrawnSources::NoneOfThem
        };
        let drawn = drawn_particles(
            &mut graph,
            parts.output_table,
            parts.plan,
            particles.clone(),
            sources,
            filter,
            parts.source.dimension,
        )?;
        graph.add_output(drawn_output_id(index).as_str(), drawn);
    }
    Ok(graph)
}

/// The binding of the buffer of `key` in `kernel`.
pub(super) fn binding_of<'a>(kernel: &'a Kernel, key: &AttributeKey) -> Result<&'a str> {
    (kernel.attribute_bindings.iter())
        .find(|(bound, _)| bound == key)
        .map(|(_, name)| name.as_str())
        .with_internal_context(|| format!("the kernel binds no buffer of {key:?}"))
}

/// The current buffer of each stored attribute a step binds, by attribute.
pub(super) type AttributeBuffers = HashMap<AttributeKey, OutputPin<TypedAtConstruction>>;

/// The buffer of `key` in `attributes`.
pub(super) fn attribute_buffer(
    attributes: &AttributeBuffers,
    key: &AttributeKey,
) -> Result<OutputPin<TypedAtConstruction>> {
    (attributes.get(key))
        .cloned()
        .with_internal_context(|| format!("{key:?} has no buffer"))
}

/// Adds a step's update, the passes of `kernels` in order: each made by `new_pass`, which wires
/// what is its own - its dispatch, its inputs, a pool's lists - then wired to the buffers in
/// `attributes`, which then hold what it wrote, and to the grid it traverses, built once a step
/// of the particles `alive` gives. Returns the last pass.
pub(super) fn add_update(
    graph: &mut HirGraph,
    (source, plan): (&SystemSource, &ParticleSystemPlan),
    kernels: &UpdateKernels,
    rule_arguments: &RuleArguments,
    (attributes, alive): (&mut AttributeBuffers, &Alive),
    mut new_pass: impl FnMut(&mut HirGraph, &Kernel, UpdatePart) -> Result<HirAllInOneComputePass>,
) -> Result<OutputPins> {
    // The constraints' passes share the grid the first of them builds, its cells as the
    // prediction left the particles, each particle walking the cells around the one it was
    // sorted into (`GRID_SORTED_POSITIONS`): one a pass moves into another cell meets its new
    // neighbours only at the next step's grid, and they meet it only then too. Standard in
    // position-based dynamics, where a pass moves particles little; a grid per pass would
    // multiply the sort's cost by the passes.
    let mut grids: PerGrid<Option<BuiltGrid>> = PerGrid::default();
    // Wired alike but for what the pass before wrote: made once, its shader reflected once.
    let mut intermediate_constraints: Option<HirAllInOneComputePass> = None;
    let mut last = None;
    for (part, kernel) in kernels.passes() {
        let mut pass = match (part, &intermediate_constraints) {
            (UpdatePart::IntermediateConstraints, Some(made)) => made.clone(),
            _ => {
                let pass = new_pass(graph, kernel, part)?;
                if part == UpdatePart::IntermediateConstraints {
                    intermediate_constraints = Some(pass.clone());
                }
                pass
            }
        };
        for (key, binding) in &kernel.attribute_bindings {
            kernel.connect_array(&mut pass, binding, attribute_buffer(attributes, key)?)?;
        }
        let grid = match part.grid(plan) {
            Some((kind, traversed)) => {
                let built = grids.get_mut(kind);
                if built.is_none() {
                    let particles = GridParticles {
                        neighbor_reads: (traversed.reads.iter())
                            .map(|key| {
                                Ok((
                                    key.clone(),
                                    plan.attribute(key)?.encoding,
                                    attribute_buffer(attributes, key)?,
                                ))
                            })
                            .collect::<Result<_>>()?,
                        alive: alive.clone(),
                        sizes: sizes(plan, alive),
                    };
                    *built = Some(build_grid(
                        graph,
                        source,
                        traversed,
                        rule_arguments,
                        particles,
                    )?);
                }
                let grid = built.as_mut().internal_context("a grid just built")?;
                connect_grid(graph, plan, grid, (kernel, part), &mut pass)?;
                Some(grid)
            }
            None => None,
        };
        let written = graph.add_node(pass);
        rebind_written(plan, kernel, &written, attributes, grid)?;
        last = Some(written);
    }
    last.internal_context("an update of no pass")
}

/// How the particles' sizes change, of which `alive` gives the living ones.
fn sizes(plan: &ParticleSystemPlan, alive: &Alive) -> Sizes {
    let storages = (Derived::Size.parts()).map(|part| {
        plan.attribute(&part)
            .map_or(Storage::Folded, |part| part.storage)
    });
    if storages.iter().all(|storage| *storage == Storage::Folded) {
        return Sizes::Folded;
    }
    match alive {
        Alive::Rows(_) if !storages.contains(&Storage::ReadWrite) => Sizes::GivenOnce,
        Alive::Rows(_) | Alive::List { .. } => Sizes::Changing,
    }
}

/// Wires `pass`, dispatching `kernel`, the update's `part`, to `grid`, and to a fresh copy of each
/// attribute it writes for the next pass to read of its neighbours
/// (`Kernel::next_neighbor_bindings`).
fn connect_grid(
    graph: &mut HirGraph,
    plan: &ParticleSystemPlan,
    grid: &BuiltGrid,
    (kernel, part): (&Kernel, UpdatePart),
    pass: &mut HirAllInOneComputePass,
) -> Result<()> {
    grid.connect(pass, kernel, part.is_after_the_cut())?;
    // Written up to the count: no need to clear them.
    for (key, name) in &kernel.next_neighbor_bindings {
        let next = HirUninitializedBuffer::new(
            plan.attribute(key)?.encoding,
            BufferLengthSlot::like(grid.copy(key)?.clone())?,
        )?;
        pass.input_pin(name)?.connect(graph.add_node(next))?;
    }
    Ok(())
}

/// Makes what `written`, dispatching `kernel`, wrote the buffers the next pass reads: in
/// `attributes`, and in `grid`, the grid it traversed, the copies it wrote for the next pass.
fn rebind_written(
    plan: &ParticleSystemPlan,
    kernel: &Kernel,
    written: &OutputPins,
    attributes: &mut AttributeBuffers,
    grid: Option<&mut BuiltGrid>,
) -> Result<()> {
    for attribute in &plan.attributes {
        if attribute.storage == Storage::ReadWrite {
            let binding = binding_of(kernel, &attribute.key)?;
            attributes.insert(attribute.key.clone(), written.output_pin_named(binding)?);
        }
    }
    if let Some(grid) = grid {
        for (key, name) in &kernel.next_neighbor_bindings {
            grid.set_copy(key, written.output_pin_named(name)?)?;
        }
    }
    Ok(())
}

/// The call's argument for each rule's run-time input, by the rule and the input's slot.
pub(super) type RuleArguments = HashMap<(UiNodePath, SlotId), OutputPin<TypedAtConstruction>>;

/// What feeds `input`: the call's argument for its rule's input.
pub(super) fn rule_argument(
    rule_arguments: &RuleArguments,
    input: &BoundInput,
) -> Result<OutputPin<TypedAtConstruction>> {
    (rule_arguments.get(&(input.rule.clone(), input.slot.clone())))
        .cloned()
        .with_internal_context(|| {
            format!(
                "no argument for the input `{}` of the rule {}",
                input.slot, input.rule
            )
        })
}

/// A duration as a number of seconds, what a kernel's `dt` holds.
pub(super) fn seconds(
    graph: &mut HirGraph,
    duration: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyNumber>> {
    let mut in_seconds = HirConvertTo::<DtyNumber>::as_a_wire_reads(DataType::DURATION)?;
    in_seconds.input.connect(duration)?;
    Ok(graph.add_node(in_seconds))
}

/// A state's seed: `kernel` writing a zeroed buffer of `encoding`, one invocation per row, its
/// bindings fed by the seed's parameters, named as in `arguments`.
fn seed_graph(
    kernel: &Kernel,
    encoding: Encoding,
    arguments: &[(String, OutputPin<TypedAtConstruction>)],
) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let parameters: Vec<(String, OutputPin<TypedAtConstruction>)> = (arguments.iter())
        .map(|(name, argument)| {
            let parameter = graph.add_parameter_dyn(name.clone(), argument.pin_type());
            (name.clone(), parameter)
        })
        .collect();
    let parameter = |name: &str| {
        (parameters.iter())
            .find(|(candidate, _)| candidate == name)
            .map(|(_, parameter)| parameter.clone())
            .with_internal_context(|| format!("the seed takes no `{name}`"))
    };
    let row_count = parameter(ROW_COUNT)?.try_typed::<DtyCount>()?;
    let zeroed = {
        let zeroed = HirZeroedBuffer::new(encoding, BufferLengthSlot::count(row_count))?;
        graph.add_node(zeroed)
    };
    let (_, binding) = (kernel.attribute_bindings.first())
        .internal_context("a seeding kernel binding no attribute")?;
    let pass = {
        let mut pass = kernel.population_pass("particle seed", row_count)?;
        pass.input_pin(binding)?.connect(zeroed)?;
        for (_, name) in &kernel.column_bindings {
            kernel.connect_array(&mut pass, name, parameter(name)?)?;
        }
        for input in &kernel.bound_inputs {
            input.connect(&mut pass, parameter(&input.name)?)?;
        }
        connect_random_seeds(&mut pass, |role| match role {
            InheritedRole::Placement => parameter(PLACEMENT).ok(),
            _ => None,
        })?;
        graph.add_node(pass)
    };
    graph.set_output(pass.output_pin_named(binding)?);
    Ok(graph)
}

/// A buffer state of `encoding`'s elements, seeded by `seed`, called with `arguments`, together
/// with the states `seeded_together_with` (`StateSpecOfEncoding::seeded_together_with`).
pub(super) fn buffer_state(
    id: StateId,
    encoding: Encoding,
    seed: HirGraph,
    arguments: &[(String, OutputPin<TypedAtConstruction>)],
    seeded_together_with: &[StateId],
) -> Result<StateSpecOfEncoding> {
    // TODO(Particles) a 3D system's `vec3` attributes: a storage array of them is padded, which no
    // buffer stores (`reflect_storage_element`).
    buffer_element_size_in_bytes(&encoding).context("a particle attribute in a state")?;
    let arguments = arguments.iter().map(|(_, pin)| pin.clone()).collect();
    // One step back is all the update reads.
    let depth = NonZeroUsize::MIN;
    Ok(
        StateSpecOfEncoding::with_seed_arguments(id, depth, encoding, Form::List, seed, arguments)
            .seeded_together_with(seeded_together_with),
    )
}

/// A Table's UiNode and the role-less columns the particle Table leaves out of it.
type LeftOutOfTable<'a> = (&'a UiNodePath, &'a [(SlotId, NotCopied)]);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::ui_node_path;
    use crate::particles::{RADIUS_INPUT, TestRule, test_rule, test_rule_source};
    use crate::test_utils::compile_blocking;
    use runtime::{NodeId, UiNodePath};
    use slots::SimulationRole;
    use slots::prelude::NumberValue;
    use std::num::NonZeroU32;

    const GRAVITY: TestRule = TestRule {
        wgsl: r"
fn force() -> Vector { var down = Vector(); down.y = -strength(); return down; }
",
        declaration: r#"{"outputs": [{"role": "force"}]}"#,
    };
    const INIT_VELOCITY: TestRule = TestRule {
        wgsl: r"
fn init() -> Vector { var sideways = Vector(); sideways.x = speed(); return sideways; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "velocity"}}}]}"#,
    };

    /// A system codegens: its population and rule inputs reach a call whose callee steps the
    /// update kernel over states seeded by their own kernels.
    #[test]
    fn a_system_compiles_into_one_call_of_its_callee() {
        let mut graph = HirGraph::new();
        let table = words();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    instance(1, GRAVITY, "strength", None),
                    instance(2, INIT_VELOCITY, "speed", None),
                ],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system.population().unwrap().connect(population).unwrap();
        for (rule, slot) in [(1, "strength"), (2, "speed")] {
            system
                .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
                .unwrap();
        }
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        assert!(
            (executable.entry_function().code.operations.iter())
                .any(|operation| matches!(operation, Operation::Call(_)))
        );
    }

    const DARKEN: TestRule = TestRule {
        wgsl: r"
fn evolve(color: vec4<f32>, opacity: f32) -> vec4<f32> { return color * amount() * opacity; }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "color", "space": "LinearSrgb", "alpha": "Straight"}, {"role": "opacity"}], "returns": {"role": "color", "space": "LinearSrgb", "alpha": "Straight"}}}]}"#,
    };

    /// A Table's colours play `color` as the colours they are, and its numbers `opacity`: the
    /// system compiles, each column bound converted into what its kernels read - its colours
    /// decoded into linear light - and its particle Table's colours drawn as sprites.
    #[test]
    fn a_colour_column_plays_the_colour_role_and_a_number_one_the_opacity() {
        let table = Table::new(
            vec![
                column("position", ValueType::Vector2, Some(ElementRole::Position)),
                column("tint", ValueType::Color, Some(ElementRole::Color)),
                column("alpha", ValueType::Number, Some(ElementRole::Opacity)),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = HirGraph::new();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, DARKEN, "amount", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system.population().unwrap().connect(population).unwrap();
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new("amount").unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
            .unwrap();
        let output_table = system.output_table().clone();
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        let mut sprites = crate::particles::HirParticleSprites::new(output_table).unwrap();
        sprites.particles.connect(particles).unwrap();
        crate::plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites).unwrap();
        let image = graph.add_node(sprites);
        graph.set_output(image);
        compile_blocking(Box::new(graph)).unwrap();
    }

    const COLOR_FROM_IMAGE: TestRule = TestRule {
        wgsl: r"
fn evolve(position: Vector) -> vec4<f32> { return sample_image(uv_in_image(position)); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "position"}], "returns": {"role": "color", "space": "LinearSrgb", "alpha": "Straight"}}}]}"#,
    };

    /// A rule sampling an image takes it as an argument of the call, bound as a texture by the
    /// kernel calling its stage: the system compiles, a pass binding the image.
    #[test]
    fn a_rule_sampling_an_image_binds_it_in_its_kernel() {
        let mut graph = HirGraph::new();
        let table = words();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let image = graph.add_parameter_dyn("image", DataType::COLOR_IMAGE);
        const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;
        let rule = ParticleRuleInstance::new(
            ui_node_path(0, 1),
            &test_rule(COLOR_FROM_IMAGE, &[IMAGE_INPUT]),
            Dimension::Two,
        )
        .unwrap();
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![rule],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system.population().unwrap().connect(population).unwrap();
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new("image").unwrap())
            .unwrap()
            .connect(image)
            .unwrap();
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let binds_a_texture = |operation: &Operation| match operation {
            Operation::ComputePass(pass) => (pass.bindings.iter())
                .any(|binding| matches!(binding.resource, BindingResource::Texture(_))),
            _ => false,
        };
        assert!(
            (executable.functions()).any(|(_, function)| function
                .code
                .operations
                .iter()
                .any(binds_a_texture))
        );
    }

    const RANDOM_SPRAY: TestRule = TestRule {
        wgsl: r"
import test::random::random_direction;
fn emit_count() -> u32 { return u32(speed()); }
fn spawn(rng: ptr<function, u32>) -> Vector { return random_direction(rng); }
",
        declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"parameters": [{"role": "rng"}], "returns": {"role": "velocity"}}}]}"#,
    };

    /// A system drawing random numbers takes its placement as a value passed into its call, never
    /// written into its code: a scene holding it, placed by two UiNodes, compiles into one
    /// function both calls share, which takes the placement as a parameter.
    #[test]
    fn two_placements_of_a_scene_drawing_random_numbers_share_its_function() {
        let mut scene = HirGraph::new();
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, RANDOM_SPRAY, "speed", None)],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new("speed").unwrap())
            .unwrap()
            .connect(scene.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let outputs = system.readable_outputs().to_vec();
        let particles = scene
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        scene.add_output("particles", particles);
        assert!(scene.role_parameters().contains(&&InheritedRole::Placement));
        let interface = Interface {
            inputs: (scene.role_parameters().into_iter())
                .map(|role| InputSlot::of_inherited_role(role.clone()))
                .collect(),
            outputs: outputs.into_iter().take(1).collect(),
            functions: Vec::new(),
        };
        let callee = Callee::compiling("a particle scene", scene);
        let mut graph = HirGraph::new();
        let mut placed = Vec::new();
        for counter in [7, 8] {
            let mut call = HirCall::new(
                "particles",
                &interface,
                &BoundTypes::default(),
                callee.clone(),
                UpdateRate::EveryFrame,
            )
            .unwrap();
            call.call_site = Some(UiNodePath::of_ui_node(NodeId::new(0, counter)));
            placed.push(graph.add_node(call).output_pin().unwrap());
        }
        graph.set_output(placed[0].clone());
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let callees: Vec<_> = (executable.entry_function().code.operations.iter())
            .filter_map(|operation| match operation {
                Operation::Call(call) => Some(call.function),
                _ => None,
            })
            .collect();
        let [first, second] = callees[..] else {
            panic!("expected two calls, got {callees:?}");
        };
        assert_eq!(first, second);
    }

    const INIT_POSITION: TestRule = TestRule {
        wgsl: r"
fn init() -> Vector { var at = Vector(); at.x = offset(); return at; }
",
        declaration: r#"{"outputs": [{"role": "init", "type": {"returns": {"role": "position"}}}]}"#,
    };

    /// An Init rule setting what a column of the population seeds writes over it: the system
    /// compiles, and says which column the rule overrides.
    #[test]
    fn an_init_rule_overrides_a_population_column_and_says_so() {
        let table = words();
        let population = ParticlePopulation {
            id: ui_node_path(0, 3),
            table: table.clone(),
        };
        let sources = ParticleSources {
            rules: vec![instance(1, INIT_POSITION, "offset", None)],
            populations: vec![population],
            ..ParticleSources::default()
        };
        assert_eq!(
            HirParticleSystem::overridden_columns(Dimension::Two, &sources).unwrap(),
            [ColumnOverride {
                ui_node: ui_node_path(0, 3),
                column: SlotId::new("position").unwrap(),
                rule: ui_node_path(0, 1),
            }]
        );
        let untouched = ParticleSources {
            rules: vec![instance(1, GRAVITY, "strength", None)],
            ..sources.clone()
        };
        assert_eq!(
            HirParticleSystem::overridden_columns(Dimension::Two, &untouched).unwrap(),
            []
        );

        let mut graph = HirGraph::new();
        let parameter = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let mut system =
            HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules).unwrap();
        system.population().unwrap().connect(parameter).unwrap();
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new("offset").unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        compile_blocking(Box::new(graph)).unwrap();
    }

    const SPRAY: TestRule = TestRule {
        wgsl: r"
fn emit_count() -> u32 { return 2u; }
fn ended() -> bool { return speed() < 0.0; }
fn spawn(element_id: u32) -> Vector { var up = Vector(); up.y = speed() * f32(element_id); return up; }
",
        declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "ended"}, {"role": "spawn", "type": {"parameters": [{"role": "element_id"}], "returns": {"role": "velocity"}}}]}"#,
    };

    /// A pool codegens: its spawner's and its rules' inputs reach a call whose callee grows the
    /// pool, gives birth and updates, outputting its Table and the event of its finishing.
    #[test]
    fn a_pool_compiles_into_one_call_with_its_finished_event() {
        let mut graph = HirGraph::new();
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    instance(1, SPRAY, "speed", None),
                    instance(2, GRAVITY, "strength", None),
                ],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        assert!(system.population().is_err());
        for (rule, slot) in [(1, "speed"), (2, "strength")] {
            system
                .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
                .unwrap();
        }
        let table = system.output_table().clone();
        for role in [
            ElementRole::Position,
            ElementRole::Velocity,
            ElementRole::Id,
        ] {
            assert!(table.column_with_role(role).is_some(), "{role:?}");
        }
        let outputs = graph.add_node(system);
        assert!(outputs.output_pin_named("finished").is_ok());
        graph.set_output(outputs.output_pin_named("particles").unwrap());
        compile_blocking(Box::new(graph)).unwrap();
    }

    /// A filtered renderer's Table, of a pool by its source and a condition, and of a fixed
    /// population by a condition, codegens beside the particle Table, and is no output its author
    /// reads among the others.
    #[test]
    fn a_filtered_renderer_s_table_compiles_in_both_modes() {
        let filter = |sources: Vec<UiNodePath>| ParticleFilter {
            sources,
            condition: Some("position.y > 0.0".to_owned()),
        };
        let pool = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, SPRAY, "speed", None)],
                renderer_filters: vec![filter(vec![ui_node_path(0, 1)]), filter(Vec::new())],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let table = words();
        let fixed = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, GRAVITY, "strength", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: table.clone(),
                }],
                renderer_filters: vec![filter(vec![ui_node_path(0, 3)])],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        for (mut system, rule, slot) in [(pool, 1, "speed"), (fixed, 1, "strength")] {
            let mut graph = HirGraph::new();
            if let Ok(population) = system.population() {
                population
                    .connect(
                        graph.add_parameter_dyn("population", DataType::Slot(table.slot_type())),
                    )
                    .unwrap();
            }
            system
                .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
                .unwrap();
            let (drawn, _) = system.drawn_output(0).unwrap();
            assert!(!(system.readable_outputs().iter()).any(|output| output.contract.id == drawn));
            let outputs = graph.add_node(system);
            graph.set_output(outputs.output_pin_named(drawn.as_str()).unwrap());
            compile_blocking(Box::new(graph)).unwrap();
        }
    }

    const CLICK: TestRule = TestRule {
        wgsl: r"
fn emit_count() -> u32 { return 1u; }
fn spawn() -> Vector { return Vector(); }
",
        declaration: r#"{"outputs": [{"role": "emit_count"}, {"role": "spawn", "type": {"returns": {"role": "position"}}}]}"#,
    };

    /// A pool none of whose kernels reads the step's duration - a spawner placing its births,
    /// nothing moving them - codegens: a kernel with no `dt` is given none.
    #[test]
    fn a_pool_whose_kernels_read_no_step_duration_compiles() {
        let mut graph = HirGraph::new();
        let rule = test_rule(CLICK, &[]);
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    ParticleRuleInstance::new(ui_node_path(0, 1), &rule, Dimension::Two)
                        .unwrap(),
                ],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let outputs = graph.add_node(system);
        graph.set_output(outputs.output_pin_named("particles").unwrap());
        compile_blocking(Box::new(graph)).unwrap();
    }

    /// A rate input reaches a fixed population's call and a pool's steps alike: both codegen
    /// with nothing else feeding the rate.
    #[test]
    fn a_rate_input_steps_both_modes() {
        for population in [false, true] {
            let mut graph = HirGraph::new();
            let table = words();
            let population = population.then(|| ParticlePopulation {
                id: ui_node_path(0, 3),
                table: table.clone(),
            });
            let fixed = population.is_some();
            // Its rules' rate a floor under the input.
            let stiff = Some(FrequencyValue(60.0));
            let rules = if fixed {
                vec![instance(2, GRAVITY, "strength", stiff)]
            } else {
                vec![
                    instance(1, SPRAY, "speed", None),
                    instance(2, GRAVITY, "strength", stiff),
                ]
            };
            let sources = ParticleSources {
                rules,
                populations: population.into_iter().collect(),
                ..ParticleSources::default()
            };
            let mut system =
                HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Input).unwrap();
            if fixed {
                let population =
                    graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
                system.population().unwrap().connect(population).unwrap();
            }
            let inputs: &[(u64, &str)] = if fixed {
                &[(2, "strength")]
            } else {
                &[(1, "speed"), (2, "strength")]
            };
            for (rule, slot) in inputs {
                system
                    .rule_input(&ui_node_path(0, *rule), &SlotId::new(*slot).unwrap())
                    .unwrap()
                    .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
                    .unwrap();
            }
            system
                .min_rate_input()
                .unwrap()
                .connect(graph.add_node(HirConstant::new(FrequencyValue(90.0))));
            let particles = graph
                .add_node(system)
                .output_pin_named("particles")
                .unwrap();
            graph.set_output(particles);
            compile_blocking(Box::new(graph)).unwrap();
        }
    }

    /// Its attributes' states are seeded together: an edit of one Init rule seeds every
    /// attribute again, never one while the others keep running.
    #[test]
    fn a_fixed_populations_states_are_seeded_together() {
        let table = words();
        let mut graph = HirGraph::new();
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(2, GRAVITY, "strength", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: table.clone(),
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        system.population().unwrap().connect(population).unwrap();
        system
            .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let states = (executable.functions())
            .find(|(_, function)| function.code.states.len() >= 2)
            .map(|(_, function)| function.code.states.clone())
            .expect("a function holds the attributes' states");
        for (id, state) in &states {
            let mut together = state.seeded_together_with.clone();
            together.push(*id);
            together.sort();
            assert_eq!(together, states.keys().copied().collect::<Vec<_>>());
        }
    }

    /// A role-less column named like a role or like a WGSL builtin is left out, with a warning:
    /// copied, it would be a second column of the role's name, or a name a filter's condition
    /// reads as the builtin.
    #[test]
    fn a_column_named_like_a_role_or_a_builtin_is_not_copied() {
        let table = Table::new(
            vec![
                column("age", ValueType::Number, None),
                column("length", ValueType::Number, None),
                column("weight", ValueType::Number, None),
                column("position", ValueType::Vector2, Some(ElementRole::Position)),
            ],
            vec![],
        )
        .unwrap();
        let sources = ParticleSources {
            rules: vec![instance(2, GRAVITY, "strength", None)],
            table_spawners: vec![ParticleTableSpawner {
                id: ui_node_path(0, 3),
                table,
            }],
            ..ParticleSources::default()
        };
        let copied: Vec<String> = (HirParticleSystem::copied_columns(Dimension::Two, &sources)
            .unwrap()
            .into_iter())
        .map(|(id, _)| id.to_string())
        .collect();
        assert_eq!(copied, ["weight"]);
        let system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules).unwrap();
        assert_eq!(system.left_out_columns().len(), 1);
    }

    /// A pool of a Table spawner codegens: its Table reaches a call whose callee gives birth to
    /// a particle per row, outputting its particle Table - the Table's role-less number column
    /// copied into each particle, its words not, which it warns of - and its deaths Table. An
    /// Init rule setting the column's role says it overrides it.
    #[test]
    fn a_pool_spawning_from_a_table_compiles_and_copies_its_numbers() {
        let table = Table::new(
            vec![
                column("text", ValueType::Text, None),
                column("weight", ValueType::Number, None),
                column("position", ValueType::Vector2, Some(ElementRole::Position)),
            ],
            vec![],
        )
        .unwrap();
        let spawner = ParticleTableSpawner {
            id: ui_node_path(0, 3),
            table: table.clone(),
        };
        let overriding = ParticleSources {
            rules: vec![instance(1, INIT_POSITION, "offset", None)],
            table_spawners: vec![spawner.clone()],
            ..ParticleSources::default()
        };
        assert_eq!(
            HirParticleSystem::overridden_columns(Dimension::Two, &overriding).unwrap(),
            [ColumnOverride {
                ui_node: ui_node_path(0, 3),
                column: SlotId::new("position").unwrap(),
                rule: ui_node_path(0, 1),
            }]
        );

        let mut graph = HirGraph::new();
        let parameter = graph.add_parameter_dyn("table", DataType::Slot(table.slot_type()));
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(2, GRAVITY, "strength", None)],
                table_spawners: vec![spawner],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system
            .table_spawner(&ui_node_path(0, 3))
            .unwrap()
            .connect(parameter)
            .unwrap();
        system
            .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let members = system.output_table().members();
        assert!(members.iter().any(|member| member.id.as_str() == "weight"));
        assert!(!members.iter().any(|member| member.id.as_str() == "text"));
        let left_out = system.left_out_columns();
        assert!(
            matches!(&left_out[..], [(spawner, _)] if *spawner == ui_node_path(0, 3)),
            "{left_out:?}"
        );
        let outputs = graph.add_node(system);
        graph.set_output(outputs.output_pin_named("deaths").unwrap());
        graph.add_output("particles", outputs.output_pin_named("particles").unwrap());
        compile_blocking(Box::new(graph)).unwrap();
    }

    /// Two Table spawners' role-less columns, each particle copying its own row's: a name both
    /// have, of one ValueType, is one column of the particle Table; a name the first has in another
    /// ValueType is left out of the second's, which warns of it. A filter's condition reads them by
    /// their name - a rule's and a renderer's, whose drawn Table carries them too - and it all
    /// codegens.
    #[test]
    fn two_table_spawners_copy_their_columns_into_their_particles() {
        let table = |heading| {
            Table::new(
                vec![
                    column("position", ValueType::Vector2, Some(ElementRole::Position)),
                    column("weight", ValueType::Number, None),
                    column("heading", heading, None),
                ],
                vec![],
            )
            .unwrap()
        };
        let (first, second) = (ui_node_path(0, 3), ui_node_path(0, 4));
        let weighted = ParticleFilter {
            sources: Vec::new(),
            condition: Some("weight > 1.0 && heading.x > 0.0".to_owned()),
        };
        let sources = ParticleSources {
            rules: vec![ParticleRuleInstance {
                filter: weighted.clone(),
                ..instance(2, GRAVITY, "strength", None)
            }],
            table_spawners: vec![
                ParticleTableSpawner {
                    id: first,
                    table: table(ValueType::Vector2),
                },
                ParticleTableSpawner {
                    id: second.clone(),
                    table: table(ValueType::Number),
                },
            ],
            renderer_filters: vec![weighted.clone()],
            ..ParticleSources::default()
        };
        let columns = HirParticleSystem::copied_columns(Dimension::Two, &sources).unwrap();
        weighted.verify(&columns, Dimension::Two).unwrap();

        let mut graph = HirGraph::new();
        let mut system =
            HirParticleSystem::new(Dimension::Two, sources.clone(), MinRateFrom::Rules).unwrap();
        for (index, spawner) in sources.table_spawners.iter().enumerate() {
            let parameter = graph.add_parameter_dyn(
                format!("table{index}"),
                DataType::Slot(spawner.table.slot_type()),
            );
            system
                .table_spawner(&spawner.id)
                .unwrap()
                .connect(parameter)
                .unwrap();
        }
        system
            .rule_input(&ui_node_path(0, 2), &SlotId::new("strength").unwrap())
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
            .unwrap();
        let has = |table: &Table, id: &str, value_type: ValueType| {
            (table.members().iter()).any(|member| {
                member.id.as_str() == id
                    && member.slot_type.column_type().map(LeafType::value_type) == Some(&value_type)
            })
        };
        let output_table = system.output_table().clone();
        assert!(has(&output_table, "weight", ValueType::Number));
        assert!(has(&output_table, "heading", ValueType::Vector2));
        let (drawn_id, drawn_table) = system.drawn_output(0).unwrap();
        assert!(has(&drawn_table, "weight", ValueType::Number));
        let left_out = system.left_out_columns();
        assert!(
            matches!(&left_out[..], [(spawner, _)] if *spawner == second),
            "{left_out:?}"
        );
        let outputs = graph.add_node(system);
        graph.set_output(outputs.output_pin_named("particles").unwrap());
        graph.add_output(
            drawn_id.as_str(),
            outputs.output_pin_named(drawn_id.as_str()).unwrap(),
        );
        compile_blocking(Box::new(graph)).unwrap();
    }

    /// With neither a population nor a spawner, nothing would ever live in it.
    #[test]
    fn a_pool_without_a_spawner_is_refused() {
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, GRAVITY, "strength", None)],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        );
        assert!(system.is_err());
    }

    /// Its Table: a column per stored role, the population's role-less columns forwarded.
    #[test]
    fn the_particle_table_holds_the_roles_and_forwards_the_other_columns() {
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, GRAVITY, "strength", Some(FrequencyValue(60.0)))],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: words(),
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let table = system.output_table();
        for role in [
            ElementRole::Position,
            ElementRole::Velocity,
            ElementRole::Id,
        ] {
            assert!(table.column_with_role(role).is_some(), "{role:?}");
        }
        assert!((table.members().iter()).any(|member| member.id.as_str() == "text"));
        assert_eq!(system.min_rate, Some(FrequencyValue(60.0)));
    }

    /// A population's role-less column named like a role (`position` with its role taken away)
    /// is left out of the particle Table, whose column playing that role holds the name, and
    /// warned of - never forwarded beside it, two members of one id.
    #[test]
    fn a_population_column_named_like_a_role_it_does_not_play_is_left_out() {
        let population = Table::new(
            vec![
                column("text", ValueType::Text, None),
                column("position", ValueType::Vector2, None),
            ],
            vec![],
        )
        .unwrap();
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, GRAVITY, "strength", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: population,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let members = system.output_table().members();
        let positions: Vec<&Member> = (members.iter())
            .filter(|member| member.id.as_str() == "position")
            .collect();
        assert!(
            matches!(&positions[..], [member] if member.role == Some(Role::Element(ElementRole::Position))),
            "{positions:?}"
        );
        assert!(members.iter().any(|member| member.id.as_str() == "text"));
        let left_out = system.left_out_columns();
        assert!(
            matches!(&left_out[..], [(population, _)] if *population == ui_node_path(0, 3)),
            "{left_out:?}"
        );
    }

    /// The particle Table carries its system's shape, never the one its population's Table
    /// carries - another system's particle Table - and so does each Table drawn of it.
    #[test]
    fn the_particle_table_carries_its_system_s_shape() {
        let words = words();
        let columns = words.members().to_vec();
        let population = Table::new(columns, vec![shape_member().unwrap()]).unwrap();
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                shape: ParticleShape::Box,
                rules: vec![instance(1, GRAVITY, "strength", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: population,
                }],
                renderer_filters: vec![ParticleFilter::default()],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let shapes = |table: &Table| {
            (table.members().iter())
                .filter(|member| is_shape_member(member))
                .count()
        };
        assert_eq!(shapes(system.output_table()), 1);
        let (_, drawn) = system.drawn_output(0).unwrap();
        assert_eq!(shapes(&drawn), 1);
    }

    #[test]
    fn a_population_column_not_holding_its_role_is_refused() {
        let table = Table::new(
            vec![column(
                "position",
                ValueType::Number,
                Some(ElementRole::Position),
            )],
            vec![],
        )
        .unwrap();
        let system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![instance(1, GRAVITY, "strength", None)],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        );
        assert!(system.is_err());
    }

    /// Pulls each particle toward the mean of its neighbours' positions.
    const COHESION: TestRule = TestRule {
        wgsl: r"
struct Neighborhood { offset: Vector, count: f32 }
fn interact(position: Vector, other_position: Vector) -> Neighborhood {
    return Neighborhood(other_position - position, 1.0);
}
fn force(position: Vector, neighbors: Neighborhood) -> Vector {
    return neighbors.offset / max(neighbors.count, 1.0);
}
",
        declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"id": "other_position", "role": "position", "of": "other"}]}}, {"role": "force", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}]}}]}"#,
    };

    /// A neighbour rule placed by the UiNode `counter`, its radius its one input.
    fn neighbor_rule(counter: u64) -> ParticleRuleInstance {
        let mut source = test_rule_source(COHESION, &[RADIUS_INPUT]);
        source.read_neighbors_within_radius();
        let rule = ParticleRule::new(source).unwrap();
        ParticleRuleInstance::new(ui_node_path(0, counter), &rule, Dimension::Two).unwrap()
    }

    /// The key words of each sort `executable` runs.
    fn key_word_counts_of_sorts(executable: &Executable) -> Vec<usize> {
        (executable.functions())
            .flat_map(|(_, function)| function.code.operations.iter())
            .filter_map(|operation| match operation {
                Operation::SortByKeys(sort) => Some(sort.keys.len()),
                _ => None,
            })
            .collect()
    }

    /// Two neighbour rules share one grid, built once a step: one sort, of a fixed population by
    /// the cell alone - its slots are in `element_id` order already - of a pool by the cell then
    /// the `element_id`, its slots in no fixed order. Both compile.
    #[test]
    fn neighbor_rules_share_one_grid_sorted_by_one_key_word_or_two() {
        for pool in [false, true] {
            let mut graph = HirGraph::new();
            let mut rules = vec![neighbor_rule(1), neighbor_rule(2)];
            let mut populations = Vec::new();
            if pool {
                rules.push(instance(3, SPRAY, "speed", None));
            } else {
                populations.push(ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: words(),
                });
            }
            let mut system = HirParticleSystem::new(
                Dimension::Two,
                ParticleSources {
                    rules,
                    populations,
                    ..ParticleSources::default()
                },
                MinRateFrom::Rules,
            )
            .unwrap();
            if !pool {
                let table =
                    graph.add_parameter_dyn("population", DataType::Slot(words().slot_type()));
                system.population().unwrap().connect(table).unwrap();
            }
            let mut inputs = vec![(1, "radius"), (2, "radius")];
            if pool {
                inputs.push((3, "speed"));
            }
            for (rule, slot) in inputs {
                system
                    .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                    .unwrap()
                    .connect(graph.add_node(HirConstant::new(NumberValue(0.2))))
                    .unwrap();
            }
            let particles = graph
                .add_node(system)
                .output_pin_named("particles")
                .unwrap();
            graph.set_output(particles);
            let executable = compile_blocking(Box::new(graph)).unwrap();
            let expected = if pool { 2 } else { 1 };
            assert_eq!(
                key_word_counts_of_sorts(&executable),
                [expected],
                "pool: {pool}"
            );
        }
    }

    /// Pushes each particle out of the neighbours it touches, read where the integration put them,
    /// over three passes.
    const COLLIDE: TestRule = TestRule {
        wgsl: r"
import test::dimension::largest_side;
struct Push { away: Vector, count: f32 }
fn interact(position: Vector, size: Vector, other_position: Vector, other_size: Vector) -> Push {
    let offset = position - other_position;
    let overlap = 0.5 * (largest_side(size) + largest_side(other_size)) - length(offset);
    return Push(select(Vector(), 0.5 * overlap * normalize(offset), overlap > 0.0), 1.0);
}
fn constraint(position: Vector, neighbors: Push) -> Vector {
    return position + neighbors.away / max(neighbors.count, 1.0);
}
",
        declaration: r#"{"outputs": [{"role": "interact", "type": {"parameters": [{"role": "position"}, {"role": "size"}, {"id": "other_position", "role": "position", "of": "other"}, {"id": "other_size", "role": "size", "of": "other"}]}}, {"role": "constraint", "type": {"parameters": [{"role": "position"}, {"id": "neighbors", "role": "interact"}], "returns": {"role": "position"}}}]}"#,
    };

    fn collision_rule(counter: u64) -> ParticleRuleInstance {
        let mut source = test_rule_source(COLLIDE, &[]);
        source.read_touching_neighbors();
        source.constraint_options_mut().hard = true;
        source.constraint_options_mut().iterations = NonZeroU32::new(3);
        let rule = ParticleRule::new(source).unwrap();
        ParticleRuleInstance::new(ui_node_path(0, counter), &rule, Dimension::Two).unwrap()
    }

    /// A step builds a grid for its neighbour forces, before the update, and one for its
    /// neighbour constraints, after the integration: one, one, or two sorts a step, in both
    /// modes, each compiling. A constraint's grid is built once whatever its iterations.
    #[test]
    fn a_step_builds_a_grid_for_its_forces_and_one_for_its_constraints() {
        for pool in [false, true] {
            for (forces, constraints, sorts) in
                [(true, false, 1), (false, true, 1), (true, true, 2)]
            {
                let mut graph = HirGraph::new();
                let mut rules = Vec::new();
                let mut inputs = Vec::new();
                if forces {
                    rules.push(neighbor_rule(1));
                    inputs.push((1, "radius"));
                }
                if constraints {
                    rules.push(collision_rule(2));
                }
                let mut populations = Vec::new();
                if pool {
                    rules.push(instance(3, SPRAY, "speed", None));
                    inputs.push((3, "speed"));
                } else {
                    populations.push(ParticlePopulation {
                        id: ui_node_path(0, 3),
                        table: words(),
                    });
                }
                let mut system = HirParticleSystem::new(
                    Dimension::Two,
                    ParticleSources {
                        rules,
                        populations,
                        ..ParticleSources::default()
                    },
                    MinRateFrom::Rules,
                )
                .unwrap();
                if !pool {
                    let table =
                        graph.add_parameter_dyn("population", DataType::Slot(words().slot_type()));
                    system.population().unwrap().connect(table).unwrap();
                }
                for (rule, slot) in inputs {
                    system
                        .rule_input(&ui_node_path(0, rule), &SlotId::new(slot).unwrap())
                        .unwrap()
                        .connect(graph.add_node(HirConstant::new(NumberValue(0.2))))
                        .unwrap();
                }
                let particles = graph
                    .add_node(system)
                    .output_pin_named("particles")
                    .unwrap();
                graph.set_output(particles);
                let executable = compile_blocking(Box::new(graph)).unwrap();
                assert_eq!(
                    key_word_counts_of_sorts(&executable).len(),
                    sorts,
                    "pool: {pool}, forces: {forces}, constraints: {constraints}"
                );
            }
        }
    }

    /// Words at positions: a `text` column, playing no role, and a `position` one.
    fn words() -> Table {
        Table::new(
            vec![
                column("text", ValueType::Text, None),
                column("position", ValueType::Vector2, Some(ElementRole::Position)),
            ],
            vec![],
        )
        .unwrap()
    }

    fn column(id: &str, value_type: ValueType, role: Option<ElementRole>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(value_type),
            role: role.map(Role::Element),
        }
    }

    fn instance(
        counter: u64,
        rule: TestRule,
        input: &str,
        min_rate: Option<FrequencyValue>,
    ) -> ParticleRuleInstance {
        let declared =
            format!(r#"{{"id": "{input}", "type": {{"value_type": "Number"}}, "default": 1.0}}"#);
        let mut source = test_rule_source(rule, &[&declared]);
        if let Some(min_rate) = min_rate {
            source.set_min_rate(SimulationRole::Force, min_rate);
        }
        let rule = ParticleRule::new(source).unwrap();
        ParticleRuleInstance::new(ui_node_path(0, counter), &rule, Dimension::Two).unwrap()
    }
}

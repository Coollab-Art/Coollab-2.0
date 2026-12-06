//! A particle system as a HirNode: its rules and its population, if any, in; its particle
//! Table out.

mod rule_inputs;
#[cfg(test)]
mod tests;

use super::ParticleShape;
use super::drawn::{drawn_columns, drawn_contract, drawn_output_id, drawn_table};
use super::fixed_population::{
    AttributeColumn, CalleeParts, attribute_columns, callee_graph, output_contract, output_table,
};
use super::pool::{
    DEFAULT_INITIAL_CAPACITY, MIN_RATE, PoolParts, StepsRate, pool_callee_graph, pool_output_table,
    pool_outputs, table_slot_id,
};
use super::rule_functions::RuleFunction;
use super::step::{RuleArgument, random_seed_roles};
use super::system_plan::{copied_columns_of, declared_births, sorted_by_id};
use super::system_sources::{
    DeclaredSources, MinRateFrom, NotCopied, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, PoolTableSpawner, given_by_columns, highest_min_rate,
    planner_tables, pool_table_spawners, population_source, read_sources, spawned_roles,
    spawner_sources, system_source, table_roles,
};
use super::{
    AttributeKey, Conflict, DeclaredSystem, Dimension, Mode, ParticleFilter, ParticleSystemPlan,
    SpawnSource, SystemSource, Writer, find_conflicts, plan_particle_system,
};
use crate::Callee;
use crate::connect_role_inputs;
use crate::gpu_helpers::ImageFilter;
use crate::hir_graph::{HirGraph, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::{InputPin, OutputPinSpec, OutputPins, TypedAtConstruction};
use rule_inputs::RuleInput;
use runtime::UiNodePath;
use runtime::operations::prelude::*;
use slots::prelude::FrequencyValue;
use slots::{
    AcceptedEncodings, BoundTypes, BundleContract, ClockRole, Encoding, InheritedRole, InputSlot,
    InputSlotContract, Interface, LeafType, OutputSlot, Role, SlotId, Table, ValueType,
};
use std::num::NonZeroU32;
use utils::{Error, OptionExt, Result, internal_error, user_error};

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
    /// How the functions wired into its rules' inputs filter the images they read.
    pub image_filter: ImageFilter,
    /// Its rules' run-time inputs, in the order of its rules sorted by id, then of each rule's
    /// inputs.
    #[hir_node(pin_in = "pin")]
    rule_inputs: Vec<RuleInput>,
    /// Each Table spawner's Table, in `SystemMode::Pool`'s order (`table_spawner`).
    table_inputs: Vec<InputPin<TypedAtConstruction>>,
    /// The parts of its caller's clock its call reads, and the placement its kernels seed their
    /// random streams with, each playing its role - and the render size, which its call never
    /// reads but the unit placing it then takes, for the bake of a function a rule reads that
    /// needs the fragment stage, at the render's aspect (`ResolutionSource::HostFootprint`).
    role_pins: Vec<InputPin<TypedAtConstruction>>,
    /// How often its step half runs at least, with `MinRateFrom::Input` (`min_rate_input`), its
    /// rules' `min_rate` a floor under it.
    #[hir_node(no_setter)]
    min_rate_input: Option<InputPin<DtyFrequency>>,
    /// How many slots a pool starts with; a fixed population has as many particles as rows.
    pub initial_capacity: NonZeroU32,
    /// Its call's slots but for its rules' arguments, whose slots depend on the functions wired
    /// into them ([`Self::resolve_rule_inputs`]).
    call_slots: CallSlots,
    bound_types: BoundTypes,
    /// The highest `min_rate` of its rules: how often its step half runs at least - a floor
    /// under `min_rate_input` when it has one - and once a frame when none asks for a rate and
    /// it has no `min_rate_input`.
    min_rate: Option<FrequencyValue>,
    output_table: Table,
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

impl HirParticleSystem {
    /// What keeps a system of `sources` from planning (`find_conflicts`), for its author to
    /// resolve before [`Self::new`], which refuses a system with any as our bug. Read from what its
    /// rules declare: their code need not be reflected yet.
    pub fn conflicts(dimension: Dimension, sources: &DeclaredSources) -> Result<Vec<Conflict>> {
        let (populations, table_spawners) = planner_tables(dimension, sources)?;
        let system = DeclaredSystem::new(sources.rules.clone(), &populations, &table_spawners);
        Ok(find_conflicts(&system))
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

    /// The role-less columns of the Tables of `table_spawners` their particles copy at birth,
    /// each with its encoding: what a filter's condition may name besides the roles
    /// (`ParticleFilter::verify`). Errors as [`Self::plan_of`] does on a column whose type is not
    /// its role's.
    pub fn copied_columns(
        dimension: Dimension,
        table_spawners: &[ParticleTableSpawner],
    ) -> Result<Vec<(SlotId, Encoding)>> {
        let table_spawners = pool_table_spawners(table_spawners, dimension)?;
        Ok(copied_columns_of(&spawner_sources(&table_spawners)))
    }

    /// The columns of the Tables of the population and the Table spawners of `sources` a rule's
    /// Set writes over at birth, each with the UiNode its Table is wired into and that rule: a
    /// column is its attribute's starting value, which its author is told is overridden, never
    /// silently. Read from what its rules declare, as [`Self::conflicts`] is; errs on a Table
    /// column whose type is not its role's.
    pub fn overridden_columns(
        dimension: Dimension,
        sources: &DeclaredSources,
    ) -> Result<Vec<ColumnOverride>> {
        let (populations, table_spawners) = planner_tables(dimension, sources)?;
        let births = declared_births(&DeclaredSystem::new(
            sources.rules.clone(),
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
            rules,
            populations,
            mut table_spawners,
            renderer_filters,
        } = sources;
        let rules = sorted_by_id(rules, |rule| &rule.id);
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
        let mut rule_inputs = Vec::new();
        for (rule_index, rule) in rules.iter().enumerate() {
            for declared in rule.reflected.inputs() {
                if !declared.contract.compile_time {
                    rule_inputs.push(RuleInput::new(rule_index, rule, declared)?);
                }
            }
        }
        let min_rate = highest_min_rate(
            (rules.iter()).filter_map(|rule| rule.rule.declaration.min_rate.as_ref()),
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
                    AcceptedEncodings::only(Encoding::Frequency),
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
        let call_slots = CallSlots {
            population: population_input,
            tables: pool_tables,
            rate: rate_input,
            roles: (callee_roles.into_iter())
                .map(InputSlot::of_inherited_role)
                .collect(),
            outputs,
        };
        // Its call never reads the render size: its pin only has the unit placing it take one,
        // which the bake `insert_bakes` adds for a rule's function needing the fragment stage
        // reads (`ResolutionSource::HostFootprint`).
        let role_pins = (inherited_roles.into_iter())
            .chain([InheritedRole::render_size()])
            .map(role_pin)
            .collect();
        let min_rate_input = match min_rate_from {
            MinRateFrom::Input => Some(InputPin::new(MIN_RATE)),
            MinRateFrom::Rules => None,
        };
        Ok(Self {
            label: None,
            image_filter: ImageFilter::default(),
            rule_inputs,
            table_inputs,
            role_pins,
            min_rate_input,
            initial_capacity: DEFAULT_INITIAL_CAPACITY,
            call_slots,
            bound_types,
            min_rate,
            output_table,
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
        let index = self.rule_input_index(rule, slot.as_str())?;
        (self.rule_inputs.get_mut(index))
            .map(|input| &mut input.pin)
            .with_internal_context(|| format!("no rule input {index}"))
    }

    /// The run-time input `slot` of the rule placed by `rule`.
    fn find_rule_input(&self, rule: &UiNodePath, slot: &str) -> Result<&RuleInput> {
        let index = self.rule_input_index(rule, slot)?;
        (self.rule_inputs.get(index)).with_internal_context(|| format!("no rule input {index}"))
    }

    /// The index among its rule inputs of the run-time input `slot` of the rule placed by `rule`.
    fn rule_input_index(&self, rule: &UiNodePath, slot: &str) -> Result<usize> {
        (self.rule_inputs.iter())
            .position(|input| input.rule == *rule && input.declared.contract.id.as_str() == slot)
            .with_internal_context(|| format!("the rule {rule} has no run-time input `{slot}`"))
    }

    /// The rule placed by a UiNode, and which of its run-time inputs, the pin named `pin` is; `None`
    /// for a pin of no rule's.
    pub fn rule_of_input(&self, pin: &str) -> Option<(UiNodePath, &SlotId)> {
        let input = (self.rule_inputs.iter()).find(|input| input.pin.name == pin)?;
        Some((input.rule.clone(), &input.declared.contract.id))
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
        (self.call_slots.outputs.iter())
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
        (self.call_slots.outputs.iter())
            .map(|output| {
                // Each column in the encoding its contract says: an attribute's storage, a
                // column forwarded from a Table known at runtime only.
                OutputPinSpec::new(
                    output.contract.id.as_str(),
                    DataType::Slot(output.contract.slot_type()),
                )
                .with_produces(output.contract.leaf_produces())
                .with_part_produces(|_| slots::ProducedEncoding::AtRuntime)
            })
            .collect()
    }

    /// What plans it and builds its kernels, but the functions wired into its rules' inputs,
    /// known only once it expands.
    fn source(&self) -> Result<SystemSource<'_>> {
        match &self.mode {
            SystemMode::Fixed {
                population, seeded, ..
            } => system_source(
                self.dimension,
                self.shape,
                &self.rules,
                vec![population_source(population.id.clone(), seeded)],
                &[],
                &self.renderer_filters,
            ),
            SystemMode::Pool { table_spawners } => system_source(
                self.dimension,
                self.shape,
                &self.rules,
                Vec::new(),
                table_spawners,
                &self.renderer_filters,
            ),
        }
    }

    /// The callee its call makes: a fixed population's, or a pool's, composing `functions`, its
    /// interface `interface`, each of `rule_arguments` feeding a rule's input or a leaf of the
    /// function wired into one.
    fn callee_graph(
        &self,
        functions: Vec<RuleFunction>,
        (interface, bound_types): (&Interface, &BoundTypes),
        rule_arguments: &[RuleArgument],
    ) -> Result<HirGraph> {
        let mut source = self.source()?;
        source.functions = functions;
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
                interface,
                bound_types,
                rule_arguments,
                renderer_filters: &self.renderer_filters,
            }),
            SystemMode::Pool { table_spawners } => pool_callee_graph(PoolParts {
                source: &source,
                plan: &self.plan,
                interface,
                bound_types,
                rule_arguments,
                table_spawners,
                renderer_filters: &self.renderer_filters,
                initial_capacity: self.initial_capacity,
                min_rate: match (&self.min_rate_input, &self.min_rate) {
                    (Some(_), floor) => StepsRate::Input {
                        floor: floor.clone(),
                    },
                    (None, Some(min_rate)) => StepsRate::Constant(min_rate.clone()),
                    (None, None) => StepsRate::EveryFrame,
                },
            }),
        }
    }
}

/// The slots of a system's call but for its rules' arguments, which depend on the functions
/// wired into its rules' inputs.
#[derive(Debug, Clone)]
struct CallSlots {
    /// A fixed population's Table.
    population: Option<InputSlot>,
    /// A pool's Tables, one per Table spawner.
    tables: Vec<InputSlot>,
    /// A pool's rate, which its steps' call, in its callee, reads.
    rate: Option<InputSlot>,
    /// The inherited roles its callee reads.
    roles: Vec<InputSlot>,
    outputs: Vec<OutputSlot>,
}

impl CallSlots {
    /// The call's interface, its rules' arguments `rule_arguments`: a fixed population's Table
    /// first, a pool's Tables after its rules' arguments.
    fn interface(&self, rule_arguments: &[RuleArgument]) -> Interface {
        Interface {
            inputs: (self.population.iter().cloned())
                .chain(rule_arguments.iter().map(|argument| argument.slot.clone()))
                .chain(self.tables.iter().cloned())
                .chain(self.rate.iter().cloned())
                .chain(self.roles.iter().cloned())
                .collect(),
            outputs: self.outputs.clone(),
            functions: Vec::new(),
        }
    }
}

/// The pin playing `role`, named after it.
fn role_pin(role: InheritedRole) -> InputPin<TypedAtConstruction> {
    InputPin::new_typed(
        format!("role_{}", role.slot_id()),
        DataType::Slot(role.slot_type()),
    )
    .with_role(Role::Inherited(role))
}

impl TypedHirNode for HirParticleSystem {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let (functions, rule_arguments) = self.resolve_rule_inputs(graph)?;
        let interface = self.call_slots.interface(&rule_arguments);
        // Each Table a function wired into a rule reads is bound to its generic argument.
        let mut bound_types = self.bound_types.clone();
        for argument in &rule_arguments {
            if argument.slot.contract.is_generic() {
                let table =
                    (argument.producer.pin_type().slot_type()).with_internal_context(|| {
                        format!("the argument `{}` is no data", argument.slot.contract.id)
                    })?;
                bound_types.insert(argument.slot.contract.id.clone(), table);
            }
        }
        let callee_graph =
            self.callee_graph(functions, (&interface, &bound_types), &rule_arguments)?;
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
        // TODO(Particles) made while expanding, its graph composing the functions wired into its
        // rules: its call crosses no function, so only codegen builds it. Made with the HirNode, it
        // would take those functions as code across its call, specialized per code (`HirCall`'s
        // crossing), like any callee.
        let mut call = HirCall::new(
            self.label.unwrap_or_else(|| "particle system".to_owned()),
            &interface,
            &bound_types,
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
        for argument in rule_arguments {
            (call.input_pin(argument.slot.contract.id.as_str())?).connect(argument.producer)?;
        }
        for pin in &self.table_inputs {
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
        graph.add_node(call)
    }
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

/// A Table's UiNode and the role-less columns the particle Table leaves out of it.
type LeftOutOfTable<'a> = (&'a UiNodePath, &'a [(SlotId, NotCopied)]);

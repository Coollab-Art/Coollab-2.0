//! A particle system as a HirNode: its rules and its population, if any, in; its particle
//! Table out.

use super::drawn::{drawn_columns, drawn_contract, drawn_output_id, drawn_table};
use super::fixed_population::{
    AttributeColumn, CalleeParts, attribute_columns, callee_graph, output_contract, output_table,
};
use super::generated::{function_input_type, lifted_input_type};
use super::kernels::rule_input_name;
use super::pool::{
    DEFAULT_INITIAL_CAPACITY, MIN_RATE, PoolParts, StepsRate, pool_callee_graph, pool_output_table,
    pool_outputs,
};
use super::rule_functions::{
    RuleFunction, RuleInputRead, leaf_slot, resolve_function, rule_leaf_names,
};
use super::step::{RuleArgumentOwner, random_seed_roles};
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
use super::{ParticleShape, RuleInputKind};
use crate::Callee;
use crate::connect_role_inputs;
use crate::gpu_helpers::{FunctionShader, ImageFilter, LeafName};
use crate::hir_graph::{HirGraph, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, OutputPins, PinType, TypedAtConstruction};
use runtime::UiNodePath;
use runtime::operations::prelude::*;
use slots::prelude::FrequencyValue;
use slots::{
    Accepts, BoundTypes, BundleContract, ClockRole, Encoding, FloatWidth, Form, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, OutputSlot, Role, SlotId, Table, ValueType,
    ValueTypeFamily,
};
use std::num::NonZeroU32;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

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
    /// random streams with, each playing its role - and, once a rule's input reads a function of
    /// a 2D position, the render size, whose aspect a function needing the fragment stage is
    /// baked at (`resolve_function`).
    role_pins: Vec<InputPin<TypedAtConstruction>>,
    /// How often its step half runs at least, with `MinRateFrom::Input` (`min_rate_input`), its
    /// rules' `min_rate` a floor under it.
    #[hir_node(no_setter)]
    min_rate_input: Option<InputPin<DtyFrequency>>,
    /// How many slots a pool starts with; a fixed population has as many particles as rows.
    pub initial_capacity: NonZeroU32,
    /// Its call's interface but for its rules' inputs, whose slots depend on the functions wired
    /// into them ([`Self::resolve_rule_inputs`]).
    interface_without_rule_inputs: Interface,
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
                    rule_inputs.push(RuleInput::new(rule_index, &rule.id, declared)?);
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
        let interface_without_rule_inputs = Interface {
            inputs: (population_input.into_iter())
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
        let may_bake = rule_inputs.iter().any(RuleInput::may_be_baked);
        let mut system = Self {
            label: None,
            image_filter: ImageFilter::default(),
            rule_inputs,
            table_inputs,
            role_pins,
            min_rate_input,
            initial_capacity: DEFAULT_INITIAL_CAPACITY,
            interface_without_rule_inputs,
            bound_types,
            min_rate,
            output_table,
            dimension,
            shape,
            rules,
            plan,
            mode,
            renderer_filters,
        };
        if may_bake {
            system.take_the_render_size();
        }
        Ok(system)
    }

    /// Retypes the run-time input `slot` of the rule placed by `rule` for a function of `wired`
    /// wired into it: a value input lifts it, read at the particle's position, which its stages
    /// reading it therefore read - an unsupported error on a function of anything else. A function
    /// input, or a value wired into a value input, stays as it is.
    pub fn retype_for_lifted_function(
        &mut self,
        rule: &UiNodePath,
        slot: &SlotId,
        wired: &LeafType,
    ) -> Result<()> {
        let position = ValueTypeFamily::Position.in_dimension(self.dimension);
        let input = self.find_rule_input(rule, slot)?;
        if input.read == RuleInputRead::Function || *wired.form() == Form::Value {
            return Ok(());
        }
        if !wired.form().is_function_of(position) {
            let parameters = (wired.form().parameters())
                .map_or_else(|| "nothing".to_owned(), ToString::to_string);
            return Err(unsupported_error!(
                "a function of {parameters} wired into the value `{}` of a particle rule",
                input.declared.label()
            )
            .fix(format!(
                "wire a function of a single {}: the particle's position",
                position.label()
            )));
        }
        let lifted = lifted_input_type(&input.declared, wired.form().clone())?;
        let mut retyped = InputPin::new_typed(input.pin.name.clone(), lifted.pin_type());
        retyped.label = input.pin.label.clone();
        retyped.description = input.pin.description.clone();
        input.pin = retyped;
        input.read = RuleInputRead::Lifted;
        if input.may_be_baked() {
            self.take_the_render_size();
        }
        self.plan_again()
    }

    /// Plans it again, from its rules and the inputs a function is lifted into: their stages read
    /// the particle's position. A role is in its particle Table whoever reads it, so its outputs
    /// stay as they are.
    fn plan_again(&mut self) -> Result<()> {
        let plan = plan_particle_system(&self.source()?)?;
        if let SystemMode::Fixed {
            seeded, attributes, ..
        } = &mut self.mode
        {
            *attributes = attribute_columns(&plan, seeded)?;
        }
        self.plan = plan;
        Ok(())
    }

    /// Takes its caller's render size, once: the aspect a function of a 2D position needing the
    /// fragment stage is baked at. Taken only where a rule input reads one, so a system reading
    /// none does not recompile when the output's size changes.
    fn take_the_render_size(&mut self) {
        let role = InheritedRole::render_size();
        if self.role_pins.iter().any(|pin| pin.plays(&role)) {
            return;
        }
        self.role_pins.push(
            InputPin::new_typed(
                format!("role_{}", role.slot_id()),
                DataType::Slot(role.slot_type()),
            )
            .with_role(Role::Inherited(role)),
        );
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
        Ok(&mut self.find_rule_input(rule, slot)?.pin)
    }

    fn find_rule_input(&mut self, rule: &UiNodePath, slot: &SlotId) -> Result<&mut RuleInput> {
        (self.rule_inputs.iter_mut())
            .find(|input| input.rule == *rule && input.declared.contract.id == *slot)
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
        (self.interface_without_rule_inputs.outputs.iter())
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
        (self.interface_without_rule_inputs.outputs.iter())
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

    /// What plans it and builds its kernels, but the functions wired into its rules' inputs,
    /// known only once it expands: its rules, each with the inputs a function is lifted into.
    fn source(&self) -> Result<SystemSource<'_>> {
        let mut source = match &self.mode {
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
        for input in &self.rule_inputs {
            if input.read == RuleInputRead::Lifted {
                (source.rules.get_mut(input.rule_index))
                    .internal_context("a rule input of no rule")?
                    .lifted_inputs
                    .insert(input.declared.contract.id.clone());
            }
        }
        Ok(source)
    }

    /// The callee its call makes: a fixed population's, or a pool's, composing `functions`, its
    /// interface `interface`, the argument at each position of `argument_owners` feeding that
    /// rule input or leaf.
    fn callee_graph(
        &self,
        functions: Vec<RuleFunction>,
        interface: &Interface,
        argument_owners: &[RuleArgumentOwner],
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
                bound_types: &self.bound_types,
                argument_owners,
                renderer_filters: &self.renderer_filters,
            }),
            SystemMode::Pool { table_spawners } => pool_callee_graph(PoolParts {
                source: &source,
                plan: &self.plan,
                interface,
                bound_types: &self.bound_types,
                argument_owners,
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

    /// The functions wired into its rules' inputs, each resolved in `graph`
    /// (`resolve_function`), and its call's interface: each rule input a slot of the call - a
    /// value's, or one per leaf of the function wired into it - after its population's, if it has
    /// one. Each rule argument comes with what it feeds and what feeds it.
    fn resolve_rule_inputs(&self, graph: &mut IrGraph) -> Result<ResolvedRuleInputs> {
        let render_size = (self.role_pins.iter())
            .find(|pin| pin.plays(&InheritedRole::render_size()))
            .and_then(|pin| pin.producer());
        let mut slots = Vec::new();
        let mut resolved = ResolvedRuleInputs {
            functions: Vec::new(),
            interface: Interface::default(),
            argument_owners: Vec::new(),
            arguments: Vec::new(),
        };
        for input in &self.rule_inputs {
            let PinType::ValueFunction(read) = input.pin.pin_type() else {
                let slot = input.value_slot()?;
                (resolved.arguments)
                    .push((slot.contract.id.clone(), input.pin.require_producer()?));
                resolved.argument_owners.push(input.owner(None));
                slots.push(slot);
                continue;
            };
            let shader = resolve_function(
                graph,
                &input.pin,
                &read,
                self.image_filter,
                render_size.clone(),
                &input.declared.label(),
            )
            .map_err(|error| error.attach(input.rule.clone()))?;
            slots.extend(resolved.push_function_leaves(input, &shader)?);
            resolved.functions.push(RuleFunction {
                rule: input.rule.clone(),
                slot: input.declared.contract.id.clone(),
                shader,
                read,
                read_as: input.read,
            });
        }
        let mut interface = self.interface_without_rule_inputs.clone();
        let at = match self.mode {
            SystemMode::Fixed { .. } => 1,
            SystemMode::Pool { .. } => 0,
        };
        interface.inputs.splice(at..at, slots);
        resolved.interface = interface;
        Ok(resolved)
    }
}

/// What [`HirParticleSystem::resolve_rule_inputs`] resolves.
struct ResolvedRuleInputs {
    functions: Vec<RuleFunction>,
    /// Its call's.
    interface: Interface,
    /// What each of its rules' arguments feeds, in the order of `interface`.
    argument_owners: Vec<RuleArgumentOwner>,
    /// What feeds each of its rules' arguments, by its slot.
    arguments: Vec<(SlotId, OutputPin<TypedAtConstruction>)>,
}

impl ResolvedRuleInputs {
    /// The argument of each leaf of `shader`, the function wired into `input`, named as its
    /// kernels bind it (`rule_leaf_names`). Returns their slots.
    fn push_function_leaves(
        &mut self,
        input: &RuleInput,
        shader: &FunctionShader,
    ) -> Result<Vec<InputSlot>> {
        let names = rule_leaf_names(input.rule_index, &input.declared.contract.id);
        let mut slots = Vec::new();
        for leaf in shader.leaves() {
            let id = SlotId::new(names.binding(&leaf.name))?;
            slots.push(leaf_slot(id.clone(), leaf)?);
            self.argument_owners
                .push(input.owner(Some(leaf.name.clone())));
            self.arguments.push((id, leaf.producer.clone()));
        }
        Ok(slots)
    }
}

/// A run-time input of one of a system's rules.
#[derive(Debug, Clone)]
struct RuleInput {
    /// Named `rule<index>_<slot>` (`rule_input_name`), apart from the other rules' inputs: a
    /// value's typed as data, unless a function is lifted into it, a function input's as the
    /// function its code calls.
    pin: InputPin<TypedAtConstruction>,
    rule: UiNodePath,
    /// Its rule's index among the system's rules sorted by id.
    rule_index: usize,
    /// As its rule declares it.
    declared: InputSlot,
    read: RuleInputRead,
}

impl RuleInput {
    /// `declared`, an input of the rule placed by `rule`, of index `rule_index`: its pin labelled
    /// as the rule labels it, with a value's default and editing.
    fn new(rule_index: usize, rule: &UiNodePath, declared: &InputSlot) -> Result<Self> {
        let (pin_type, read) = match RuleInputKind::of(declared) {
            RuleInputKind::Value => (
                DataType::Slot(declared.contract.slot_type()).into(),
                RuleInputRead::Value,
            ),
            RuleInputKind::Function => (
                function_input_type(declared)?.pin_type(),
                RuleInputRead::Function,
            ),
        };
        let mut pin =
            InputPin::new_typed(rule_input_name(rule_index, &declared.contract.id), pin_type);
        // Never by its id among the system's inputs: the value it reads is the rule UiNode's input.
        pin.label = Some(declared.label().into_owned());
        pin.description = declared.description.clone();
        if let Some(default) = &declared.default {
            pin.default = Some(default.clone());
            pin.editing_spec = declared.editing_spec.clone();
        }
        Ok(Self {
            pin,
            rule: rule.clone(),
            rule_index,
            declared: declared.clone(),
            read,
        })
    }

    /// Whether a function wired into it may need baking: one it reads as a function of a 2D
    /// position.
    fn may_be_baked(&self) -> bool {
        match self.pin.pin_type() {
            PinType::ValueFunction(read) => read.leaf_type().is_image(),
            PinType::Data(_) => false,
        }
    }

    /// The call's slot of a value input, named as its pin: taking a value as a value holds it,
    /// which the uniform write converts into what the rule's code reads (`parameter_stored_as`).
    fn value_slot(&self) -> Result<InputSlot> {
        let mut slot = self.declared.clone();
        slot.label = self.pin.label.clone();
        slot.contract.id = SlotId::new(self.pin.name.clone())?;
        // Its condition names the rule's toggles, which are compiled in, not inputs.
        slot.contract.used_when = None;
        if let Some(leaf) = slot.contract.leaf_mut() {
            leaf.accepts = Accepts::of_cpu_value(*leaf.slot_type.value_type());
        }
        Ok(slot)
    }

    /// What an argument feeding it, or its function's leaf `leaf`, feeds.
    fn owner(&self, leaf: Option<LeafName>) -> RuleArgumentOwner {
        RuleArgumentOwner {
            rule: self.rule.clone(),
            slot: self.declared.contract.id.clone(),
            leaf,
        }
    }
}

impl TypedHirNode for HirParticleSystem {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let ResolvedRuleInputs {
            functions,
            interface,
            argument_owners,
            arguments,
        } = self.resolve_rule_inputs(graph)?;
        let callee_graph = self.callee_graph(functions, &interface, &argument_owners)?;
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
            &interface,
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
        for (slot, argument) in arguments {
            call.input_pin(slot.as_str())?.connect(argument)?;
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
        Ok(graph.add_node(call))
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

/// The slot of the Table of a pool's Table spawner at `index`.
fn table_slot_id(index: usize) -> Result<SlotId> {
    SlotId::new(format!("spawner{index}_table"))
}

/// A Table's UiNode and the role-less columns the particle Table leaves out of it.
type LeftOutOfTable<'a> = (&'a UiNodePath, &'a [(SlotId, NotCopied)]);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::ParticleRule;
    use crate::particles::shape::{is_shape_member, shape_member};
    use crate::particles::ui_node_path;
    use crate::particles::{RADIUS_INPUT, TestRule, test_rule, test_rule_source};
    use crate::test_utils::compile_blocking;
    use runtime::{NodeId, UiNodePath};
    use slots::SimulationRole;
    use slots::prelude::NumberValue;
    use slots::{ElementRole, Member, SlotType};
    use std::num::NonZeroU32;
    use std::sync::Arc;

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
fn evolve(position: Vector) -> vec4<f32> { return image(position); }
",
        declaration: r#"{"outputs": [{"role": "evolve", "type": {"parameters": [{"role": "position"}], "returns": {"role": "color", "space": "LinearSrgb", "alpha": "Straight"}}}]}"#,
    };

    /// An image wired into a rule's function input is an argument of the call, bound as a
    /// texture by the kernel calling its stage, read through a function filtering it: the system
    /// compiles, a pass binding the image.
    #[test]
    fn a_rule_sampling_an_image_binds_it_in_its_kernel() {
        let mut graph = HirGraph::new();
        let table = words();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let image = graph.add_parameter_dyn("image", DataType::COLOR_IMAGE);
        const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;
        let rule = ParticleRuleInstance::new(
            ui_node_path(0, 1),
            Arc::new(test_rule(COLOR_FROM_IMAGE, &[IMAGE_INPUT])),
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
            HirParticleSystem::overridden_columns(Dimension::Two, &sources.declared()).unwrap(),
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
            HirParticleSystem::overridden_columns(Dimension::Two, &untouched.declared()).unwrap(),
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
                    ParticleRuleInstance::new(ui_node_path(0, 1), Arc::new(rule), Dimension::Two)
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
        let copied: Vec<String> =
            (HirParticleSystem::copied_columns(Dimension::Two, &sources.table_spawners)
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
            HirParticleSystem::overridden_columns(Dimension::Two, &overriding.declared()).unwrap(),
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
        let columns =
            HirParticleSystem::copied_columns(Dimension::Two, &sources.table_spawners).unwrap();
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
        ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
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
        ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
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
        ParticleRuleInstance::new(ui_node_path(0, counter), Arc::new(rule), Dimension::Two).unwrap()
    }

    const SHAPE_INPUT: &str = r#"{"id": "shape", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "SignedDistance"}}}"#;
    const ATTRACTED_BY_A_SHAPE: TestRule = TestRule {
        wgsl: r"
fn force(position: Vector) -> Vector { return -shape(position) * normalize(position + 1e-6); }
",
        declaration: r#"{"outputs": [{"role": "force", "type": {"parameters": [{"role": "position"}]}}]}"#,
    };
    const CURVE_INPUT: &str = r#"{"id": "curve", "type": {"parameters": [{"id": "t", "type": "Number"}], "returns": {"type": "Number"}}}"#;
    const PUSHED_ALONG_A_CURVE: TestRule = TestRule {
        wgsl: r"
fn force() -> Vector { var pushed = Vector(); pushed.x = curve(0.5); return pushed; }
",
        declaration: r#"{"outputs": [{"role": "force"}]}"#,
    };

    /// A system of one rule `rule` declaring `inputs`, over a population, its input `slot` wired
    /// to what `wired` adds to the graph, compiled.
    fn compiled_with_wired(
        rule: TestRule,
        inputs: &[&str],
        slot: &str,
        wired: impl FnOnce(&mut HirGraph, &mut HirParticleSystem) -> OutputPin<TypedAtConstruction>,
    ) -> Result<Executable> {
        let mut graph = HirGraph::new();
        let table = words();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let rule = ParticleRuleInstance::new(
            ui_node_path(0, 1),
            Arc::new(test_rule(rule, inputs)),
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
        let producer = wired(&mut graph, &mut system);
        system
            .rule_input(&ui_node_path(0, 1), &SlotId::new(slot).unwrap())
            .unwrap()
            .connect(producer)
            .unwrap();
        crate::plug_unwired_value_inputs_with_constants(&mut graph, &mut system).unwrap();
        let particles = graph
            .add_node(system)
            .output_pin_named("particles")
            .unwrap();
        graph.set_output(particles);
        compile_blocking(Box::new(graph))
    }

    /// A ValueFunction of `form`, computing `encoding`, `wgsl`'s `main`.
    fn function(
        graph: &mut HirGraph,
        wgsl: &str,
        encoding: Encoding,
        form: Form,
    ) -> OutputPin<TypedAtConstruction> {
        let function = HirValueFunction::new(
            wgsl,
            "main",
            ValueFunctionType { encoding, form },
            vec![],
            crate::CodeEnvironment::none(),
        )
        .unwrap();
        graph.add_node(function)
    }

    /// The code of each shader module `executable` creates, by its stage.
    fn shader_modules(executable: &Executable) -> Vec<(ShaderStage, String)> {
        (executable.functions())
            .flat_map(|(_, function)| function.code.operations.iter())
            .filter_map(|operation| match operation {
                Operation::ShaderModule(module) => Some((module.stage, module.code.clone())),
                _ => None,
            })
            .collect()
    }

    fn is_fragment((stage, _): &(ShaderStage, String)) -> bool {
        *stage == ShaderStage::Fragment
    }

    /// A shape wired into a rule's function input runs in any stage: composed into the kernel,
    /// with no bake.
    #[test]
    fn a_disk_wired_into_a_rules_shape_is_composed_into_its_kernel() {
        let executable =
            compiled_with_wired(ATTRACTED_BY_A_SHAPE, &[SHAPE_INPUT], "shape", |graph, _| {
                function(
                    graph,
                    "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
                    Encoding::SignedDistance(FloatWidth::F32),
                    Form::IMAGE,
                )
            })
            .unwrap();
        let modules = shader_modules(&executable);
        assert!(!modules.iter().any(is_fragment), "{modules:?}");
    }

    /// A function needing the fragment stage, of a 2D position, is baked, at the reference
    /// frame, and read from its image.
    #[test]
    fn a_function_calling_a_derivative_wired_into_a_rule_is_baked() {
        const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;
        let executable =
            compiled_with_wired(COLOR_FROM_IMAGE, &[IMAGE_INPUT], "image", |graph, _| {
                function(
                    graph,
                    "fn main(position: vec2f) -> vec4f { return vec4f(dpdx(position.x)); }",
                    Encoding::linear_float_color(slots::AlphaEncoding::Premultiplied),
                    Form::IMAGE,
                )
            })
            .unwrap();
        let modules = shader_modules(&executable);
        let baked = (modules.iter()).find(|module| is_fragment(module));
        assert!(
            baked.is_some_and(|(_, code)| code.contains("dpdx")),
            "{modules:?}"
        );
    }

    /// A function needing the fragment stage that nothing bakes - of a Number - is refused, naming
    /// what needs it.
    #[test]
    fn a_function_calling_a_derivative_nothing_bakes_is_refused_with_its_reason() {
        let compiled =
            compiled_with_wired(PUSHED_ALONG_A_CURVE, &[CURVE_INPUT], "curve", |graph, _| {
                let parameters = slots::Parameters::new(vec![slots::Parameter {
                    id: "t".into(),
                    value_type: ValueType::Number,
                }])
                .unwrap();
                function(
                    graph,
                    "fn main(t: f32) -> f32 { return dpdx(t); }",
                    Encoding::Number(FloatWidth::F32),
                    Form::Function { parameters },
                )
            });
        let error = compiled.expect_err("a derivative in a compute kernel");
        assert!(error.to_string().contains("dpdx"), "{error}");
    }

    /// A drawn shape composed into a kernel antialiases its edge over the footprint, which a
    /// kernel declares too: it composes, with no bake.
    #[test]
    fn a_shape_drawn_into_a_particle_kernel_reads_the_systems_footprint() {
        const IMAGE_INPUT: &str = r#"{"id": "image", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}}"#;
        let executable =
            compiled_with_wired(COLOR_FROM_IMAGE, &[IMAGE_INPUT], "image", |graph, _| {
                function(
                    graph,
                    "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
                    Encoding::SignedDistance(FloatWidth::F32),
                    Form::IMAGE,
                )
            })
            .unwrap();
        let modules = shader_modules(&executable);
        assert!(!modules.iter().any(is_fragment), "{modules:?}");
    }

    /// A function of the position lifted into a value input is composed into the kernel, called
    /// at each particle's position, with no bake.
    #[test]
    fn a_function_lifted_into_gravitys_strength_is_bound_to_the_position() {
        let executable = compiled_with_wired(
            GRAVITY,
            &[r#"{"id": "strength", "type": {"value_type": "Number"}, "default": 1.0}"#],
            "strength",
            |graph, system| {
                let field = function(
                    graph,
                    "fn main(position: vec2f) -> f32 { return position.x; }",
                    Encoding::Number(FloatWidth::F32),
                    Form::IMAGE,
                );
                system
                    .retype_for_lifted_function(
                        &ui_node_path(0, 1),
                        &SlotId::new("strength").unwrap(),
                        &LeafType::holding(&Encoding::Number(FloatWidth::F32), Form::IMAGE),
                    )
                    .unwrap();
                field
            },
        )
        .unwrap();
        let modules = shader_modules(&executable);
        assert!(!modules.iter().any(is_fragment), "{modules:?}");
    }

    /// A function lifted into an input of a rule reads the particle's position, so the rule runs
    /// after the one setting it, whatever their ids.
    #[test]
    fn a_rule_reading_a_lifted_input_runs_after_the_rule_setting_the_position() {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    instance(1, INIT_VELOCITY, "speed", None),
                    instance(2, INIT_POSITION, "offset", None),
                ],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: words(),
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        system
            .retype_for_lifted_function(
                &ui_node_path(0, 1),
                &SlotId::new("speed").unwrap(),
                &LeafType::holding(&Encoding::Number(FloatWidth::F32), Form::IMAGE),
            )
            .unwrap();
        assert_eq!(
            system.plan.births[0].init_order,
            [ui_node_path(0, 2), ui_node_path(0, 1)]
        );
    }

    /// Only a function of the particle's position is lifted into a value input.
    #[test]
    fn a_function_of_a_number_lifted_into_a_value_input_is_refused() {
        let rule = instance(1, GRAVITY, "strength", None);
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![rule],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(0, 3),
                    table: words(),
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )
        .unwrap();
        let parameters = slots::Parameters::new(vec![slots::Parameter {
            id: "t".into(),
            value_type: ValueType::Number,
        }])
        .unwrap();
        let of_a_number = LeafType::holding(
            &Encoding::Number(FloatWidth::F32),
            Form::Function { parameters },
        );
        assert!(
            system
                .retype_for_lifted_function(
                    &ui_node_path(0, 1),
                    &SlotId::new("strength").unwrap(),
                    &of_a_number
                )
                .is_err()
        );
    }
}

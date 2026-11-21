//! A particle system as a DataNode: its rules and its population in, its particle Table out.

use super::kernels::{
    Kernel, ParameterField, population_birth, population_columns, seed_kernel, update_kernel,
};
use super::{
    AttributeKey, Composition, Dimension, InitReach, ParticleSystemPlan, Population, ReflectedRule,
    RuleInstance, Storage, SystemSource, Writer, plan_particle_system,
};
use crate::Callee;
use crate::connect_role_inputs;
use crate::data_graph::{DataGraph, DataNode, DynOutputNode, TypedDataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{
    InputPin, IntoOutputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction,
};
use runtime::NodeId;
use runtime::operations::prelude::*;
use slots::prelude::{FrequencyValue, IntegerValue};
use slots::{
    BoundConversion, BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding,
    InheritedRole, InputSlot, InputSlotContract, Interface, Member, OutputSlot, OutputSlotContract,
    Produces, Role, SimpleType, SlotId, SlotType, Table, TimeUnit, TypeKind, WireReading,
};
use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroUsize;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};

/// A rule placed in a system: by the UiNode placing it, with the roles whose `drive_<role>`
/// toggle is off.
#[derive(Clone, Debug)]
pub struct ParticleRuleInstance {
    pub id: NodeId,
    pub rule: ReflectedRule,
    pub undriven: HashSet<ElementRole>,
}

/// The Table a fixed population's particles are the rows of, by the UiNode placing it ("Particles
/// from Table").
#[derive(Clone, Debug)]
pub struct ParticlePopulation {
    pub id: NodeId,
    pub table: Table,
}

/// A fixed population of particles stepped by its rules: one particle per row of the
/// `population` Table, each row's columns playing a role seeding that attribute. Its pins are the
/// population and its rules' value inputs (`rule_input`); its output is the particle Table, each
/// attribute a column of its role, the population's role-less columns forwarded.
///
/// It expands into a call of a callee whose step half runs the update kernel over the attributes'
/// states, as often as the rules' `min_rate_hz` ask, and whose output half gathers the Table. A
/// read-write attribute is a buffer state seeded by its own seeding kernel, called with the
/// population's columns, so a new Table re-seeds it; one written only at birth is its seeding
/// kernel's output, which runs again only when the population changes, or the population's column
/// itself when it gives it as it is.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnParticleSystem {
    pub label: Option<String>,
    /// The population's Table.
    pub population: InputPin<TypedAtConstruction>,
    /// The rules' value inputs, each named `<rule><index>_<slot>` (`rule_input`).
    rule_inputs: Vec<InputPin<TypedAtConstruction>>,
    /// The parts of its caller's clock its call reads, each playing its role.
    clock: Vec<InputPin<TypedAtConstruction>>,
    interface: Interface,
    bound_types: BoundTypes,
    callee: Callee,
    /// How often its step half runs at least, the highest `min_rate_hz` of its rules.
    min_rate: FrequencyValue,
    output_table: Table,
    /// Which rule each value input is of, in `rule_inputs`' order.
    rule_input_owners: Vec<(NodeId, SlotId)>,
}

/// The rate a system whose rules ask none steps at: so low that every frame is one substep.
// HACK(Particles) a call stepped every frame (`UpdateRate::EveryFrame`) decides its output half
// before its step writes, so the output Table, a state read 0 steps ago, would show the state one
// step behind, or run twice when the render re-decides it. A minimum rate runs its output half
// after its substeps. Use `EveryFrame` once a whole step is pulled as a step half, then an output
// half.
const ONE_STEP_PER_FRAME: FrequencyValue = FrequencyValue(1e-6);

impl DtnParticleSystem {
    /// Plans the system (`plan_particle_system`). A user error on a population column whose type
    /// is not its role's, or a rule that does not work in `dimension`; an internal one on rules
    /// still in conflict.
    pub fn new(
        dimension: Dimension,
        rules: Vec<ParticleRuleInstance>,
        population: ParticlePopulation,
    ) -> Result<Self> {
        let mut rules = rules;
        rules.sort_by_key(|rule| rule.id);
        let roles = population_roles(&population.table, dimension)?;
        let source = system_source(dimension, &rules, &population, &roles);
        let plan = plan_particle_system(&source)?;
        let attributes = attribute_columns(&plan, &roles)?;
        let output_table = output_table(&population.table, &roles, &attributes, dimension)?;

        let (rule_slots, rule_input_owners) = rule_slots(&rules)?;
        let population_input = InputSlotContract::bundle(
            SlotId::new("population")?,
            BundleContract::new(Vec::new(), true)?,
        )
        .generic();
        let bound_types =
            BoundTypes::binding(population_input.id.clone(), population.table.slot_type());
        let interface = Interface {
            inputs: std::iter::once(InputSlot::new(population_input))
                .chain(rule_slots)
                .chain([InputSlot::of_inherited_role(InheritedRole::Clock(
                    ClockRole::FrameDelta,
                ))])
                .collect(),
            outputs: vec![OutputSlot::new(output_contract(
                &output_table,
                &attributes,
            )?)],
            functions: Vec::new(),
        };
        let callee_graph = callee_graph(CalleeParts {
            source: &source,
            plan: &plan,
            population: &population.table,
            roles: &roles,
            attributes: &attributes,
            output_table: &output_table,
            interface: &interface,
            bound_types: &bound_types,
        })?;
        let min_rate = (rules.iter())
            .filter_map(|rule| rule.rule.min_rate_hz)
            .reduce(f64::max)
            .map_or(ONE_STEP_PER_FRAME, FrequencyValue);

        let rule_inputs = (interface.inputs.iter())
            .filter(|slot| !slot.contract.is_inherited())
            .skip(1)
            .map(argument_pin)
            .collect();
        // What the call's rate reads, and the frame delta its callee reads for `dt`.
        let mut clock_roles = UpdateRate::min_with_default_cap(()).clock_roles();
        if !clock_roles.contains(&ClockRole::FrameDelta) {
            clock_roles.push(ClockRole::FrameDelta);
        }
        let clock = (clock_roles.into_iter())
            .map(|role| {
                let role = InheritedRole::Clock(role);
                InputPin::new_typed(
                    format!("clock_{}", role.slot_id()),
                    DataType::Slot(role.slot_type()),
                )
                .with_role(Role::Inherited(role))
            })
            .collect();
        Ok(Self {
            label: None,
            population: InputPin::new_typed(
                "population",
                DataType::Slot(population.table.slot_type()),
            ),
            rule_inputs,
            clock,
            interface,
            bound_types,
            callee: Callee::compiling("a particle system", callee_graph),
            min_rate,
            output_table,
            rule_input_owners,
        })
    }

    /// The pin of the value input `slot` of the rule placed by `rule`.
    pub fn rule_input(
        &mut self,
        rule: NodeId,
        slot: &SlotId,
    ) -> Result<&mut InputPin<TypedAtConstruction>> {
        let index = (self.rule_input_owners.iter())
            .position(|(owner, owned)| *owner == rule && owned == slot)
            .with_internal_context(|| format!("the rule {rule} has no value input `{slot}`"))?;
        self.rule_inputs
            .get_mut(index)
            .internal_context("a rule input without its pin")
    }

    /// What it outputs.
    pub fn output_table(&self) -> &Table {
        &self.output_table
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("particles", self.data_type())]
    }
}

impl DynOutputNode for DtnParticleSystem {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.output_table.slot_type())
    }
}

impl TypedDataNode for DtnParticleSystem {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let rate = graph.add_node(DtnConstant::new(self.min_rate));
        let mut call = DtnCall::new(
            self.label.unwrap_or_else(|| "particle system".to_owned()),
            &self.interface,
            &self.bound_types,
            self.callee,
            UpdateRate::min_with_default_cap(rate),
        )?;
        call.input_pin("population")?
            .connect(self.population.require_producer()?)?;
        for pin in &self.rule_inputs {
            call.input_pin(&pin.name)?
                .connect(pin.require_producer()?)?;
        }
        let clock = self.clock;
        connect_role_inputs(&mut call, |role| {
            (clock.iter())
                .find(|pin| pin.plays(role))
                .and_then(|pin| pin.producer())
        })?;
        graph.add_node(call).output_pin()
    }
}

/// The call's argument pin for a rule's value input: its default, editing and label.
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
fn population_roles(table: &Table, dimension: Dimension) -> Result<Vec<(ElementRole, SlotId)>> {
    let mut roles = Vec::new();
    for role in ElementRole::iter() {
        let Some(column) = table.column_with_role(role) else {
            continue;
        };
        let wanted = super::role_encoding(role, dimension).kind();
        let held = column.slot_type.column_type().map(SimpleType::kind);
        if held != Some(&wanted) {
            return Err(user_error!(
                "the column `{}` plays the particles' {}, but holds {}",
                column.id,
                role.slot_id(),
                column.slot_type
            )
            .fix(format!("give it a column of {}", wanted.label())));
        }
        roles.push((role, column.id.clone()));
    }
    Ok(roles)
}

fn system_source<'a>(
    dimension: Dimension,
    rules: &'a [ParticleRuleInstance],
    population: &ParticlePopulation,
    roles: &[(ElementRole, SlotId)],
) -> SystemSource<'a> {
    SystemSource {
        dimension,
        rules: (rules.iter())
            .map(|rule| RuleInstance {
                id: rule.id,
                rule: &rule.rule,
                undriven: rule.undriven.clone(),
                reach: InitReach::AllSources,
            })
            .collect(),
        populations: vec![Population {
            id: population.id,
            roles: roles.iter().map(|(role, _)| *role).collect(),
        }],
        external_reads: Vec::new(),
    }
}

/// Where a kept attribute's column comes from.
#[derive(Clone, Debug)]
enum AttributeColumn {
    /// The population's column of this id, as it is: written at birth by the population alone.
    Population(SlotId),
    /// Written at birth only, by its seeding kernel, which runs again only when its arguments
    /// change: a pure op, cached.
    Seeded,
    /// Updated: a buffer state, seeded by its own kernel.
    State(StateId),
}

/// Every attribute the system stores, and where its column comes from.
fn attribute_columns(
    plan: &ParticleSystemPlan,
    roles: &[(ElementRole, SlotId)],
) -> Result<Vec<(super::Attribute, AttributeColumn)>> {
    let birth = population_birth(plan)?;
    let mut next_state = 0;
    let mut columns = Vec::new();
    for attribute in &plan.attributes {
        if attribute.storage == Storage::Folded {
            continue;
        }
        let as_it_is = match (&attribute.key, birth.compositions.get(&attribute.key)) {
            (
                AttributeKey::Role(role),
                Some(Composition {
                    set: Some(Writer::Population(_)),
                    multiply,
                    add,
                }),
            ) if attribute.storage == Storage::ReadOnly
                && multiply.is_empty()
                && add.is_empty() =>
            {
                roles.iter().find(|(played, _)| played == role)
            }
            _ => None,
        };
        let column = match (as_it_is, attribute.storage) {
            (Some((_, id)), _) => AttributeColumn::Population(id.clone()),
            (None, Storage::ReadWrite) => {
                next_state += 1;
                AttributeColumn::State(StateId(next_state - 1))
            }
            (None, Storage::ReadOnly | Storage::Folded) => AttributeColumn::Seeded,
        };
        columns.push((attribute.clone(), column));
    }
    Ok(columns)
}

/// The particle Table: a column per stored role, then the population's other members.
fn output_table(
    population: &Table,
    roles: &[(ElementRole, SlotId)],
    attributes: &[(super::Attribute, AttributeColumn)],
    dimension: Dimension,
) -> Result<Table> {
    let mut columns = Vec::new();
    for (attribute, column) in attributes {
        // TODO(Particles) a public custom attribute's column, `<instance label>.<id>`, once a
        // slot id can carry it.
        let AttributeKey::Role(role) = attribute.key else {
            continue;
        };
        columns.push(match column {
            AttributeColumn::Population(id) => population_member(population, id)?.clone(),
            AttributeColumn::Seeded | AttributeColumn::State(_) => Member {
                id: role.slot_id(),
                slot_type: SlotType::column_of(super::role_encoding(role, dimension).kind()),
                role: Some(Role::Element(role)),
            },
        });
    }
    let forwarded = (population.members().iter())
        .filter(|member| !roles.iter().any(|(_, id)| *id == member.id));
    let (forwarded_columns, table_wide): (Vec<&Member>, Vec<&Member>) =
        forwarded.partition(|member| member.slot_type.column_type().is_some());
    columns.extend(forwarded_columns.into_iter().cloned());
    Table::new(columns, table_wide.into_iter().cloned().collect())
        .internal_context("the particle Table")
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
    attributes: &[(super::Attribute, AttributeColumn)],
) -> Result<OutputSlotContract> {
    let members = (table.members().iter())
        .map(|member| {
            let slot_type = member.slot_type.as_simple().with_internal_context(|| {
                format!("the particle Table's member `{}` is no column", member.id)
            })?;
            let stored = attributes.iter().find(|(attribute, column)| {
                !matches!(column, AttributeColumn::Population(_))
                    && attribute.key
                        == AttributeKey::Role(match member.role {
                            Some(Role::Element(role)) => role,
                            _ => return false,
                        })
            });
            let produces = match stored {
                Some((attribute, _)) => Produces::Fixed(attribute.encoding),
                None => Produces::AtRuntime,
            };
            let contract = OutputSlotContract::new(member.id.clone(), slot_type.clone(), produces);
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

/// One input slot per value input of each rule, renamed `rule<index>_<slot>` apart from the other
/// rules', and which rule and slot each is.
fn rule_slots(rules: &[ParticleRuleInstance]) -> Result<(Vec<InputSlot>, Vec<(NodeId, SlotId)>)> {
    let mut slots = Vec::new();
    let mut owners = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        for input in &rule.rule.inputs {
            if input.contract.compile_time {
                continue;
            }
            let mut slot = input.clone();
            slot.contract.id = rule_slot_id(index, &input.contract.id)?;
            // Its condition names the rule's toggles, which are compiled in, not inputs.
            slot.contract.used_when = None;
            slots.push(slot);
            owners.push((rule.id, input.contract.id.clone()));
        }
    }
    Ok((slots, owners))
}

fn rule_slot_id(rule_index: usize, slot: &SlotId) -> Result<SlotId> {
    SlotId::new(format!("rule{rule_index}_{slot}"))
}

struct CalleeParts<'a> {
    source: &'a SystemSource<'a>,
    plan: &'a ParticleSystemPlan,
    population: &'a Table,
    roles: &'a [(ElementRole, SlotId)],
    attributes: &'a [(super::Attribute, AttributeColumn)],
    output_table: &'a Table,
    interface: &'a Interface,
    bound_types: &'a BoundTypes,
}

/// The callee: its step half reads each attribute's state 1 step ago, updates it with the update
/// kernel and writes it; its output half reads each 0 steps ago into the particle Table.
fn callee_graph(parts: CalleeParts) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let mut positional = positional.into_iter();
    let population = positional
        .next()
        .internal_context("a particle system's callee takes its population first")?;
    let rule_values: BTreeMap<SlotId, OutputPin<TypedAtConstruction>> = (parts.interface.inputs)
        .iter()
        .filter(|slot| !slot.contract.is_inherited())
        .skip(1)
        .map(|slot| slot.contract.id.clone())
        .zip(positional)
        .collect();
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;

    let member = |graph: &mut DataGraph, id: &SlotId| -> Result<OutputPin<TypedAtConstruction>> {
        let mut member = DtnBundleMember::new(Bundle::clone(parts.population), id)?;
        member.bundle.connect(population.clone())?;
        Ok(graph.add_node(member))
    };
    let birth = population_birth(parts.plan)?;
    let columns = population_columns(parts.source, birth);
    let mut column_producers = Vec::new();
    for role in &columns {
        let (_, id) = (parts.roles.iter())
            .find(|(played, _)| played == role)
            .internal_context("a population role without its column")?;
        column_producers.push((*role, member(&mut graph, id)?));
    }
    let row_count = {
        let first = (parts.population.columns().next())
            .internal_context("a population Table with no column")?;
        let mut count = DtnElementCount::new(DataType::Slot(first.slot_type.clone()))?;
        count.buffer.connect(member(&mut graph, &first.id)?)?;
        graph.add_node(count)
    };

    // The seed arguments every seeding kernel shares: they keying alike, the states re-seed
    // together.
    let seed_kernels = (parts.attributes.iter())
        .filter(|(_, column)| !matches!(column, AttributeColumn::Population(_)))
        .map(|(attribute, column)| {
            let kernel = seed_kernel(parts.source, parts.plan, &attribute.key)?;
            Ok((attribute, column, kernel))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut seed_arguments: Vec<(String, OutputPin<TypedAtConstruction>)> =
        vec![("row_count".to_owned(), row_count.into_output_pin())];
    for (role, producer) in &column_producers {
        seed_arguments.push((format!("column_{}", role.slot_id()), producer.clone()));
    }
    let init_parameters: Vec<&ParameterField> = (seed_kernels.iter())
        .flat_map(|(_, _, kernel)| &kernel.parameters)
        .collect();
    for parameter in &init_parameters {
        if !seed_arguments
            .iter()
            .any(|(name, _)| *name == parameter.name)
        {
            seed_arguments.push((parameter.name.clone(), rule_value(&rule_values, parameter)?));
        }
    }
    let mut states = Vec::new();
    let mut seeded = Vec::new();
    for (attribute, column, kernel) in &seed_kernels {
        let seed = seed_graph(kernel, attribute.encoding, &seed_arguments)?;
        match column {
            AttributeColumn::State(id) => states.push((
                attribute.key.clone(),
                BufferState::new(*id, attribute.encoding, seed, &seed_arguments)?,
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
        |graph: &mut DataGraph, key: &AttributeKey, steps_ago: i64| -> Result<_> {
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
                    state.read(graph, steps_ago)
                }
            }
        };
    let update = update_kernel(parts.source, parts.plan)?;
    if !states.is_empty() {
        let pass = {
            let mut pass = DtnAllInOneComputePass::new(&update.wgsl, TextureReads::NONE)?;
            pass.label = Some("particle update".to_owned());
            pass.invocation_count_x.connect(row_count);
            pass.input_pin("dt")?
                .connect(seconds(&mut graph, frame_delta)?)?;
            for parameter in &update.parameters {
                pass.input_pin(&parameter.name)?
                    .connect(rule_value(&rule_values, parameter)?)?;
            }
            for (key, binding) in &update.attribute_bindings {
                let previous = attribute_producer(&mut graph, key, 1)?;
                pass.input_pin(binding)?.connect(previous)?;
            }
            graph.add_node(pass)
        };
        for (key, state) in &states {
            state.write(
                &mut graph,
                pass.output_pin_named(binding_of(&update, key)?)?,
            )?;
        }
    }

    // The output half.
    let particles = {
        let mut bundle = DtnBundle::new(Bundle::clone(parts.output_table));
        for member_type in parts.output_table.members() {
            let producer = match member_type.role {
                Some(Role::Element(role))
                    if (parts.attributes.iter())
                        .any(|(attribute, _)| attribute.key == AttributeKey::Role(role)) =>
                {
                    attribute_producer(&mut graph, &AttributeKey::Role(role), 0)?
                }
                _ => member(&mut graph, &member_type.id)?,
            };
            bundle
                .input_pin(member_type.id.as_str())?
                .connect(producer)?;
        }
        graph.add_node(bundle)
    };
    graph.set_output(particles);
    Ok(graph)
}

fn binding_of<'a>(kernel: &'a Kernel, key: &AttributeKey) -> Result<&'a str> {
    (kernel.attribute_bindings.iter())
        .find(|(bound, _)| bound == key)
        .map(|(_, name)| name.as_str())
        .with_internal_context(|| format!("the kernel binds no buffer of {key:?}"))
}

/// What feeds `parameter`: the call's argument for its rule's input.
fn rule_value(
    rule_values: &BTreeMap<SlotId, OutputPin<TypedAtConstruction>>,
    parameter: &ParameterField,
) -> Result<OutputPin<TypedAtConstruction>> {
    // The kernel names a rule's input as its slot is renamed (`rule_slots`).
    let id = SlotId::new(&parameter.name)?;
    rule_values
        .get(&id)
        .cloned()
        .with_internal_context(|| format!("no argument for the rule input `{id}`"))
}

/// A duration as a number of seconds, what a kernel's `dt` holds.
fn seconds(
    graph: &mut DataGraph,
    duration: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyNumber>> {
    let mut in_seconds = DtnConvertTo::<DtyNumber>::new_from(DataType::DURATION);
    in_seconds.conversion =
        BoundConversion::of_reading(WireReading::DurationToNumber(TimeUnit::Seconds));
    in_seconds.input.connect(duration)?;
    Ok(graph.add_node(in_seconds))
}

/// A state's seed: `kernel` writing a zeroed buffer of `encoding`, one invocation per row, its
/// bindings fed by the seed's parameters, named as in `arguments`.
fn seed_graph(
    kernel: &Kernel,
    encoding: Encoding,
    arguments: &[(String, OutputPin<TypedAtConstruction>)],
) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let parameters: Vec<(String, OutputPin<TypedAtConstruction>)> = (arguments.iter())
        .map(|(name, argument)| {
            let parameter = graph.add_parameter_dyn(name.clone(), argument.data_type());
            (name.clone(), parameter)
        })
        .collect();
    let parameter = |name: &str| {
        (parameters.iter())
            .find(|(candidate, _)| candidate == name)
            .map(|(_, parameter)| parameter.clone())
            .with_internal_context(|| format!("the seed takes no `{name}`"))
    };
    let row_count = parameter("row_count")?.try_typed::<DtyInteger>()?;
    let zeroed = {
        let mut zeroed = DtnZeroedBuffer::new(encoding)?;
        zeroed.length.connect(row_count);
        graph.add_node(zeroed)
    };
    let (_, binding) = (kernel.attribute_bindings.first())
        .internal_context("a seeding kernel binding no attribute")?;
    let pass = {
        let mut pass = DtnAllInOneComputePass::new(&kernel.wgsl, TextureReads::NONE)?;
        pass.label = Some("particle seed".to_owned());
        pass.invocation_count_x.connect(row_count);
        pass.input_pin(binding)?.connect(zeroed)?;
        for (_, name) in &kernel.column_bindings {
            pass.input_pin(name)?.connect(parameter(name)?)?;
        }
        for field in &kernel.parameters {
            pass.input_pin(&field.name)?
                .connect(parameter(&field.name)?)?;
        }
        graph.add_node(pass)
    };
    graph.set_output(pass.output_pin_named(binding)?);
    Ok(graph)
}

/// A buffer state of one attribute, of the static type its encoding's kind gives.
enum BufferState {
    Number(StateSpec<DtyBuffer<DtyNumber>>),
    Integer(StateSpec<DtyBuffer<DtyInteger>>),
    Vector2(StateSpec<DtyBuffer<DtyVector2>>),
    Vector4(StateSpec<DtyBuffer<DtyVector4>>),
}

impl BufferState {
    fn new(
        id: StateId,
        encoding: Encoding,
        seed: DataGraph,
        arguments: &[(String, OutputPin<TypedAtConstruction>)],
    ) -> Result<Self> {
        let arguments: Vec<_> = arguments.iter().map(|(_, pin)| pin.clone()).collect();
        // One step back is all the update reads.
        let depth = NonZeroUsize::MIN;
        Ok(match encoding.kind() {
            TypeKind::Number => {
                Self::Number(StateSpec::with_seed_arguments(id, depth, seed, arguments))
            }
            TypeKind::Integer => {
                Self::Integer(StateSpec::with_seed_arguments(id, depth, seed, arguments))
            }
            TypeKind::Vector2 => {
                Self::Vector2(StateSpec::with_seed_arguments(id, depth, seed, arguments))
            }
            TypeKind::Vector4 => {
                Self::Vector4(StateSpec::with_seed_arguments(id, depth, seed, arguments))
            }
            // TODO(Particles) a 3D system's `vec3` attributes: a storage array of them is padded,
            // which no buffer stores (`reflect_storage_element`).
            kind => {
                return Err(unsupported_error!(
                    "a particle attribute of kind {kind:?} in a state"
                ));
            }
        })
    }

    fn read(
        &self,
        graph: &mut DataGraph,
        steps_ago: i64,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        Ok(match self {
            Self::Number(spec) => read(graph, spec, steps_ago),
            Self::Integer(spec) => read(graph, spec, steps_ago),
            Self::Vector2(spec) => read(graph, spec, steps_ago),
            Self::Vector4(spec) => read(graph, spec, steps_ago),
        })
    }

    fn write(&self, graph: &mut DataGraph, next: OutputPin<TypedAtConstruction>) -> Result<()> {
        match self {
            Self::Number(spec) => write(graph, spec, next),
            Self::Integer(spec) => write(graph, spec, next),
            Self::Vector2(spec) => write(graph, spec, next),
            Self::Vector4(spec) => write(graph, spec, next),
        }
    }
}

fn read<T: WithDataType + StaticPinKind + 'static>(
    graph: &mut DataGraph,
    spec: &StateSpec<T>,
    steps_ago: i64,
) -> OutputPin<TypedAtConstruction> {
    let mut read = DtnStateRead::new(spec);
    read.steps_ago
        .connect(graph.add_node(DtnConstant::new(IntegerValue(steps_ago))));
    graph.add_node(read).into_output_pin()
}

fn write<T: WithDataType + StaticPinKind + 'static>(
    graph: &mut DataGraph,
    spec: &StateSpec<T>,
    next: OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let mut write = DtnStateWrite::new(spec);
    write.next.connect(next)?;
    graph.add_node(write);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{ParticleRuleSource, reflect_rule};
    use crate::test_utils::compile_blocking;
    use slots::prelude::NumberValue;
    use slots::{DeclaredInput, declared_input_slots};

    const GRAVITY: &str = r"
struct ForceOut { force: Vec }
fn force() -> ForceOut { var down = Vec(); down.y = -strength(); return ForceOut(down); }
";
    const INIT_VELOCITY: &str = r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { var sideways = Vec(); sideways.x = speed(); return InitOut(sideways); }
";

    /// A system codegens: its population and rule inputs reach a call whose callee steps the
    /// update kernel over states seeded by their own kernels.
    #[test]
    fn a_system_compiles_into_one_call_of_its_callee() {
        let mut graph = DataGraph::new();
        let table = words();
        let population = graph.add_parameter_dyn("population", DataType::Slot(table.slot_type()));
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            vec![
                instance(1, GRAVITY, "strength", None),
                instance(2, INIT_VELOCITY, "speed", None),
            ],
            ParticlePopulation {
                id: NodeId::new(0, 3),
                table,
            },
        )
        .unwrap();
        system.population.connect(population).unwrap();
        for (rule, slot) in [(1, "strength"), (2, "speed")] {
            system
                .rule_input(NodeId::new(0, rule), &SlotId::new(slot).unwrap())
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(NumberValue(1.0))))
                .unwrap();
        }
        let particles = graph.add_node(system);
        graph.set_output(particles);
        let module = compile_blocking(Box::new(graph)).unwrap();
        assert!(
            (module.entry_function().operations.iter())
                .any(|operation| matches!(operation, Operation::Call(_)))
        );
    }

    /// Its Table: a column per stored role, the population's role-less columns forwarded.
    #[test]
    fn the_particle_table_holds_the_roles_and_forwards_the_other_columns() {
        let system = DtnParticleSystem::new(
            Dimension::Two,
            vec![instance(1, GRAVITY, "strength", Some(60.0))],
            ParticlePopulation {
                id: NodeId::new(0, 3),
                table: words(),
            },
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
        assert_eq!(system.min_rate, FrequencyValue(60.0));
    }

    #[test]
    fn a_population_column_not_holding_its_role_is_refused() {
        let table = Table::new(
            vec![column(
                "position",
                TypeKind::Number,
                Some(ElementRole::Position),
            )],
            vec![],
        )
        .unwrap();
        let system = DtnParticleSystem::new(
            Dimension::Two,
            vec![instance(1, GRAVITY, "strength", None)],
            ParticlePopulation {
                id: NodeId::new(0, 3),
                table,
            },
        );
        assert!(system.is_err());
    }

    /// Words at positions: a `text` column, playing no role, and a `position` one.
    fn words() -> Table {
        Table::new(
            vec![
                column("text", TypeKind::Text, None),
                column("position", TypeKind::Vector2, Some(ElementRole::Position)),
            ],
            vec![],
        )
        .unwrap()
    }

    fn column(id: &str, kind: TypeKind, role: Option<ElementRole>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(kind),
            role: role.map(Role::Element),
        }
    }

    fn instance(
        counter: u64,
        wgsl: &str,
        input: &str,
        min_rate_hz: Option<f64>,
    ) -> ParticleRuleInstance {
        let declared: Vec<DeclaredInput> = serde_json::from_str(&format!(
            r#"[{{"id": "{input}", "type": {{"kind": "Number"}}, "default": 1.0}}]"#
        ))
        .unwrap();
        let rule = reflect_rule(&ParticleRuleSource {
            wgsl: wgsl.to_owned(),
            inputs: declared_input_slots(&declared).unwrap(),
            attributes: Vec::new(),
            multiply: Vec::new(),
            add: Vec::new(),
            hard: false,
            min_rate_hz,
        })
        .unwrap();
        ParticleRuleInstance {
            id: NodeId::new(0, counter),
            rule,
            undriven: HashSet::new(),
        }
    }
}

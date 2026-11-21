//! A pool: a particle system whose particles are born from its spawners and die from its kill
//! rules, in slots of buffers that grow as it needs. Its callee is two calls deep. The outer one,
//! a frame's, calls the inner one, which steps the pool - in substeps, at its rules' minimum
//! rate - then reads back the counters of the frame's last step and decides from them, once a
//! frame, the capacity the next frame's steps grow the pool to and whether it finished. Each
//! step grows it first, if it is below that capacity - its buffers made bigger, the new slots
//! pushed onto its dead stack - then the emit kernel decides each spawner's births, each
//! spawner's kernel gives birth, and the update runs over the living particles, killing some.
//! Its output Table gathers the living particles' attributes through the alive list. See
//! `278-Particle Pool.md`.

use super::kernels::{
    ADDED, ALIVE, ALIVE_COUNT, BIRTHS, COUNTERS, DEAD, DEAD_COUNT, FIRST_SLOT, GROWN_BY, Kernel,
    NEXT_ALIVE, NEXT_ALIVE_COUNT, PUSH_SLOTS_WGSL, births_binding, counters_len, emit_kernel,
    gather_kernel, pool_update_kernel, spawn_kernel, spawner_births,
};
use super::roles::column_contract;
use super::system::{
    BufferState, RuleValues, connect_random_seeds, rule_value, seconds, takes_field,
};
use super::system_plan::sorted;
use super::{AttributeKey, Dimension, ParticleSystemPlan, Storage, SystemSource};
use crate::data_graph::{DataGraph, DataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::{Callee, RoleProducers, connect_role_inputs};
use runtime::NodeId;
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::prelude::{BoolValue, EventValue, FrequencyValue, IntegerValue, Value};
use slots::{
    Accepts, BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding, InheritedRole,
    InputSlot, InputSlotContract, IntWidth, Interface, Member, OutputSlot, OutputSlotContract,
    Produces, Role, Shape, SimpleType, SlotId, SlotType, Table, TypeKind,
};
use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroUsize};
use utils::{OptionExt, Result, ResultExt};

/// How many slots a pool starts with, unless it is told otherwise.
pub const DEFAULT_INITIAL_CAPACITY: NonZeroU32 = NonZeroU32::MIN.saturating_add(1023);

/// What a slot index, an alive or a dead list's element, is stored as.
const SLOT: Encoding = Encoding::Integer(IntWidth::U32);

/// The inner callee's input of the capacity its steps grow the pool to, and its output of the
/// counters of its last step.
const CAPACITY: &str = "capacity";
/// The input of a pool's outer callee its steps' rate reads, with `MinRateFrom::Input`.
pub(super) const MIN_RATE: &str = "min_rate";
const COUNTERS_OUTPUT: &str = "counters";

/// A pool's output Table: a column per stored role.
pub(super) fn pool_output_table(plan: &ParticleSystemPlan, dimension: Dimension) -> Result<Table> {
    let columns = output_attributes(plan)
        .map(|(role, _)| Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(super::role_encoding(role, dimension).kind()),
            role: Some(Role::Element(role)),
        })
        .collect();
    Table::new(columns, Vec::new()).internal_context("a pool's particle Table")
}

/// A pool's outputs: its particle Table, each column in the encoding its kernels store, and the
/// event of its finishing.
pub(super) fn pool_outputs(table: &Table, plan: &ParticleSystemPlan) -> Result<Vec<OutputSlot>> {
    Ok(vec![
        particles_output(table, plan)?,
        OutputSlot::new(
            OutputSlotContract::new(
                SlotId::new("finished")?,
                SimpleType::single(TypeKind::Event),
                Produces::AtRuntime,
            )
            .with_role(Role::Finished),
        ),
    ])
}

/// The particle Table, each column in the encoding its kernels store.
fn particles_output(table: &Table, plan: &ParticleSystemPlan) -> Result<OutputSlot> {
    let members = output_attributes(plan)
        .map(|(role, encoding)| {
            let member = table
                .column_with_role(role)
                .internal_context("a pool's role without its column")?;
            let slot_type = member
                .slot_type
                .as_simple()
                .internal_context("a pool's column is no simple type")?;
            Ok(column_contract(
                member.id.clone(),
                slot_type.clone(),
                Produces::Fixed(encoding),
            )
            .with_role(Role::Element(role)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OutputSlot::new(OutputSlotContract::bundle(
        SlotId::new("particles")?,
        BundleContract::new(members, true)?,
    )))
}

/// The roles a pool stores, which its output Table holds, and the encoding of each.
fn output_attributes(plan: &ParticleSystemPlan) -> impl Iterator<Item = (ElementRole, Encoding)> {
    (plan.attributes.iter()).filter_map(|attribute| match (&attribute.key, attribute.storage) {
        (_, Storage::Folded) => None,
        // TODO(Particles) a public custom attribute's column, `<instance label>.<id>`, once a
        // slot id can carry it.
        (AttributeKey::Custom(..), _) => None,
        (AttributeKey::Role(role), Storage::ReadOnly | Storage::ReadWrite) => {
            Some((*role, attribute.encoding))
        }
    })
}

pub(super) struct PoolParts<'a> {
    pub source: &'a SystemSource<'a>,
    pub plan: &'a ParticleSystemPlan,
    /// The outer callee's: the rules' value inputs, then the clock roles its steps read.
    pub interface: &'a Interface,
    pub bound_types: &'a BoundTypes,
    /// Which rule each value input is of, in the interface's order.
    pub rule_input_owners: &'a [(NodeId, SlotId)],
    pub initial_capacity: NonZeroU32,
    /// How often its steps run at least.
    pub min_rate: StepsRate,
}

/// How often a pool's steps run at least.
pub(super) enum StepsRate {
    EveryFrame,
    Constant(FrequencyValue),
    /// What its outer callee's [`MIN_RATE`] input gives, after the rules' value inputs, never
    /// below `floor`, its rules' rate, when they ask for one.
    Input {
        floor: Option<FrequencyValue>,
    },
}

/// The outer callee of a pool, a frame's: calls the inner one, stepping the pool to the capacity
/// decided at the frame before, then reads back the counters of its last step and decides the
/// next frame's capacity and whether it finished.
pub(super) fn pool_callee_graph(parts: PoolParts) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let states = FrameStates::new(parts.initial_capacity);
    let steps = {
        let step_interface = step_interface(&parts, parts.source.dimension)?;
        let mut positional = positional.into_iter();
        let rule_values: Vec<_> = positional
            .by_ref()
            .take(parts.rule_input_owners.len())
            .collect();
        let (update_rate, floor) = match &parts.min_rate {
            StepsRate::Constant(min_rate) => (
                UpdateRate::min_with_default_cap(
                    graph.add_node(DtnConstant::new(min_rate.clone())),
                ),
                None,
            ),
            StepsRate::Input { floor } => (
                UpdateRate::min_with_default_cap(
                    positional
                        .next()
                        .internal_context("a pool's rate input follows its rules' inputs")?
                        .try_typed::<DtyFrequency>()?,
                ),
                floor.clone(),
            ),
            StepsRate::EveryFrame => (UpdateRate::EveryFrame, None),
        };
        let mut call = DtnCall::new(
            "particle steps",
            &step_interface,
            &BoundTypes::default(),
            Callee::compiling(
                "a pool's steps",
                pool_step_graph(StepParts {
                    source: parts.source,
                    plan: parts.plan,
                    interface: &step_interface,
                    rule_input_owners: parts.rule_input_owners,
                })?,
            ),
            update_rate,
        )?;
        if let Some(floor) = floor {
            call.floor_min_rate(graph.add_node(DtnConstant::new(floor)))?;
        }
        let rule_slots = (parts.interface.positional_inputs()).map(|slot| slot.contract.id.clone());
        for (slot, value) in rule_slots.zip(rule_values) {
            call.input_pin(slot.as_str())?.connect(value)?;
        }
        call.input_pin(CAPACITY)?
            .connect(states.capacity.read(&mut graph, 1))?;
        connect_role_inputs(&mut call, |role| roles.producer_of(role))?;
        graph.add_node(call)
    };
    let snapshot = {
        let counters = steps.output_pin_named(COUNTERS_OUTPUT)?;
        let read_back = {
            let mut read_back = DtnReadBack::new(counters.data_type())?;
            read_back.label = Some("particle counters".to_owned());
            read_back.data.connect(counters)?;
            graph.add_node(read_back)
        };
        let mut snapshot =
            DtnPoolSnapshot::new(parts.initial_capacity, slot_size_in_bytes(parts.plan)?);
        snapshot
            .counters
            .connect(read_back.try_typed::<DtyOption<DtyBuffer<DtyInteger>>>()?);
        snapshot
            .was_finished
            .connect(states.finished.read(&mut graph, 1));
        graph.add_node(snapshot)
    };
    states.capacity.write(&mut graph, snapshot.capacity);
    states.finished.write(&mut graph, snapshot.finished);
    states
        .just_finished
        .write(&mut graph, snapshot.just_finished);
    graph.add_output("particles", steps.output_pin_named("particles")?);
    let finished = states.just_finished.read(&mut graph, 0);
    graph.add_output("finished", finished);
    Ok(graph)
}

/// The inner callee's interface: the rules' value inputs, the capacity, the frame delta its `dt`
/// reads and, when a rule draws random numbers, the step index and the placement seeding them;
/// its particle Table and its counters out.
fn step_interface(parts: &PoolParts, dimension: Dimension) -> Result<Interface> {
    let plan = parts.plan;
    let capacity = InputSlot::new(InputSlotContract::new(
        SlotId::new(CAPACITY)?,
        SimpleType::single(TypeKind::Integer),
        Accepts::List(vec![Encoding::Integer(IntWidth::I64)]),
    ));
    Ok(Interface {
        // The rules' value inputs come first, the outer callee's minimum rate after them.
        inputs: (parts.interface.positional_inputs())
            .take(parts.rule_input_owners.len())
            .cloned()
            .chain([
                capacity,
                InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::FrameDelta)),
            ])
            .chain(
                (parts.source.rules.iter())
                    .any(|rule| rule.rule.draws_random())
                    .then(|| {
                        [
                            InheritedRole::Clock(ClockRole::StepIndex),
                            InheritedRole::Placement,
                        ]
                        .map(InputSlot::of_inherited_role)
                    })
                    .into_iter()
                    .flatten(),
            )
            .collect(),
        outputs: vec![
            particles_output(&pool_output_table(plan, dimension)?, plan)?,
            OutputSlot::new(OutputSlotContract::new(
                SlotId::new(COUNTERS_OUTPUT)?,
                SimpleType::shaped(TypeKind::Integer, Shape::Buffer),
                Produces::Fixed(SLOT),
            )),
        ],
        functions: Vec::new(),
    })
}

struct StepParts<'a> {
    source: &'a SystemSource<'a>,
    plan: &'a ParticleSystemPlan,
    /// `step_interface`.
    interface: &'a Interface,
    rule_input_owners: &'a [(NodeId, SlotId)],
}

/// The inner callee of a pool, a step's: its step half grows it to the capacity it is given, if
/// it is below, then gives birth and updates; its output half gathers its Table and gives the
/// counters of its last step.
fn pool_step_graph(parts: StepParts) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, &BoundTypes::default())?;
    let mut positional = positional.into_iter();
    let rule_values: RuleValues = (parts.rule_input_owners.iter().cloned())
        .zip(positional.by_ref())
        .collect();
    let capacity = positional
        .next()
        .internal_context("a pool's steps take its capacity after the rules' inputs")?
        .try_typed::<DtyInteger>()?;
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;
    let dt = seconds(&mut graph, frame_delta)?;
    let states = StepStates::new(parts.plan)?;
    let kernel_inputs = KernelInputs {
        dt,
        roles: &roles,
        rule_values: &rule_values,
    };

    // Grows, if it must.
    let grown = |graph: &mut DataGraph, state: &BufferState, encoding| -> Result<_> {
        let mut grow = DtnGrowBuffer::new(encoding)?;
        grow.buffer.connect(state.read(graph, 1)?)?;
        grow.capacity.connect(capacity);
        Ok(graph.add_node(grow))
    };
    let dead_count = states.dead_count.read(&mut graph, 1);
    let (dead, grown_by) = {
        let grown_dead = grown(&mut graph, &states.dead, SLOT)?;
        let grown_by = grown_dead.output_pin_named("grown_by")?;
        let mut push = DtnAllInOneComputePass::new(PUSH_SLOTS_WGSL, TextureReads::NONE)?;
        push.label = Some("particle slots pushed".to_owned());
        push.invocation_count_x
            .connect(grown_by.try_typed::<DtyInteger>()?);
        push.input_pin(FIRST_SLOT)?
            .connect(grown_dead.output_pin_named("previous_capacity")?)?;
        push.input_pin(ADDED)?.connect(grown_by.clone())?;
        push.input_pin(DEAD_COUNT)?.connect(dead_count)?;
        push.input_pin(DEAD)?
            .connect(grown_dead.output_pin_named("output")?)?;
        (graph.add_node(push).output_pin_named(DEAD)?, grown_by)
    };
    let mut alive = grown(&mut graph, &states.alive, SLOT)?.output_pin_named("output")?;
    let mut alive_count = states.alive_count.read(&mut graph, 1).into_output_pin();
    let mut attributes: HashMap<AttributeKey, OutputPin<TypedAtConstruction>> = HashMap::new();
    for (key, (encoding, state)) in &states.attributes {
        let grown = grown(&mut graph, state, *encoding)?.output_pin_named("output")?;
        attributes.insert(key.clone(), grown);
    }

    // Births.
    let spawners = spawner_births(parts.plan).len();
    let emit = {
        let kernel = emit_kernel(parts.source, parts.plan)?;
        let mut emit = kernel_inputs.pass(&kernel, "particle births")?;
        emit.invocation_count_x
            .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
        emit.input_pin(GROWN_BY)?.connect(grown_by)?;
        emit.input_pin(ALIVE_COUNT)?.connect(alive_count.clone())?;
        emit.input_pin(DEAD)?.connect(dead.clone())?;
        emit.input_pin(DEAD_COUNT)?.connect(dead_count)?;
        emit.input_pin(COUNTERS)?
            .connect(states.counters.read(&mut graph, 1)?)?;
        for index in 0..spawners {
            let births = births_binding(index);
            emit.input_pin(&births)?.connect(count(&mut graph, 0))?;
            emit.count_bounded_by(&births, DEAD)?;
        }
        graph.add_node(emit)
    };
    let counters = emit.output_pin_named(COUNTERS)?;
    states.counters.write(&mut graph, counters.clone())?;
    for index in 0..spawners {
        let kernel = spawn_kernel(parts.source, parts.plan, index)?;
        let births = emit.output_pin_named(&births_binding(index))?;
        let spawn = {
            let mut spawn = kernel_inputs.pass(&kernel, "particle spawn")?;
            spawn
                .invocation_count_x
                .connect(births.try_typed::<DtyCount>()?);
            spawn.input_pin(BIRTHS)?.connect(births)?;
            spawn.input_pin(COUNTERS)?.connect(counters.clone())?;
            spawn.input_pin(DEAD)?.connect(dead.clone())?;
            spawn.input_pin(ALIVE)?.connect(alive.clone())?;
            spawn.input_pin(ALIVE_COUNT)?.connect(alive_count.clone())?;
            spawn.buffer_counted_by(ALIVE, ALIVE_COUNT)?;
            for (key, binding) in &kernel.attribute_bindings {
                spawn
                    .input_pin(binding)?
                    .connect(attribute(&attributes, key)?)?;
            }
            graph.add_node(spawn)
        };
        alive = spawn.output_pin_named(ALIVE)?;
        alive_count = spawn.output_pin_named(ALIVE_COUNT)?;
        for (key, binding) in &kernel.attribute_bindings {
            attributes.insert(key.clone(), spawn.output_pin_named(binding)?);
        }
    }

    // The update, and the deaths.
    let kills = !parts.plan.kills.is_empty() || parts.plan.dies_of_age;
    let update = {
        let kernel = pool_update_kernel(parts.source, parts.plan)?;
        let mut update = kernel_inputs.pass(&kernel, "particle update")?;
        update
            .invocation_count_x
            .connect(alive_count.try_typed::<DtyCount>()?);
        update.input_pin(ALIVE_COUNT)?.connect(alive_count)?;
        // Written up to its count: no need to clear it.
        let next_alive = {
            let mut next_alive = DtnUninitializedBuffer::new(SLOT, alive.data_type())?;
            next_alive.like.connect(alive.clone())?;
            graph.add_node(next_alive)
        };
        update.input_pin(ALIVE)?.connect(alive)?;
        update.input_pin(NEXT_ALIVE)?.connect(next_alive)?;
        update
            .input_pin(NEXT_ALIVE_COUNT)?
            .connect(count(&mut graph, 0))?;
        update.buffer_counted_by(NEXT_ALIVE, NEXT_ALIVE_COUNT)?;
        if kills {
            update.input_pin(DEAD)?.connect(dead.clone())?;
            update
                .input_pin(DEAD_COUNT)?
                .connect(emit.output_pin_named(DEAD_COUNT)?)?;
        }
        for (key, binding) in &kernel.attribute_bindings {
            update
                .input_pin(binding)?
                .connect(attribute(&attributes, key)?)?;
        }
        let written = graph.add_node(update);
        for (key, binding) in &kernel.attribute_bindings {
            if (parts.plan.attributes.iter())
                .any(|attribute| attribute.key == *key && attribute.storage == Storage::ReadWrite)
            {
                attributes.insert(key.clone(), written.output_pin_named(binding)?);
            }
        }
        written
    };
    states
        .alive
        .write(&mut graph, update.output_pin_named(NEXT_ALIVE)?)?;
    states.alive_count.write(
        &mut graph,
        update.output_pin_named(NEXT_ALIVE_COUNT)?.try_typed()?,
    );
    // Without a kill rule, nothing dies: the dead stack is as the births left it.
    let (dead, dead_count) = match kills {
        true => (
            update.output_pin_named(DEAD)?,
            update.output_pin_named(DEAD_COUNT)?,
        ),
        false => (dead, emit.output_pin_named(DEAD_COUNT)?),
    };
    states.dead.write(&mut graph, dead)?;
    states.dead_count.write(&mut graph, dead_count.try_typed()?);
    for (key, (_, state)) in &states.attributes {
        state.write(&mut graph, attribute(&attributes, key)?)?;
    }

    // The output half.
    let alive_count = states.alive_count.read(&mut graph, 0);
    let alive = states.alive.read(&mut graph, 0)?;
    let output_table = pool_output_table(parts.plan, parts.source.dimension)?;
    let gathered: Vec<(AttributeKey, Encoding)> = output_attributes(parts.plan)
        .map(|(role, encoding)| (AttributeKey::Role(role), encoding))
        .collect();
    let gather_kernel = gather_kernel(&gathered, &sorted(&parts.source.rules))?;
    let gather = {
        let mut gather = DtnAllInOneComputePass::new(&gather_kernel.wgsl, TextureReads::NONE)?;
        gather.label = Some("particle Table".to_owned());
        gather.invocation_count_x.connect(alive_count);
        gather.input_pin(ALIVE_COUNT)?.connect(alive_count)?;
        gather.input_pin(ALIVE)?.connect(alive.clone())?;
        for ((key, encoding), (_, attribute, column)) in gathered.iter().zip(&gather_kernel.columns)
        {
            let (_, (_, state)) = (states.attributes.iter())
                .find(|(stored, _)| stored == key)
                .with_internal_context(|| format!("{key:?} has no state"))?;
            gather
                .input_pin(attribute)?
                .connect(state.read(&mut graph, 0)?)?;
            // Written up to the alive count, which counts it: no need to clear it.
            let column_buffer = {
                let mut column = DtnUninitializedBuffer::new(*encoding, alive.data_type())?;
                column.like.connect(alive.clone())?;
                graph.add_node(column)
            };
            gather.input_pin(column)?.connect(column_buffer)?;
            gather.buffer_counted_by(column, ALIVE_COUNT)?;
        }
        graph.add_node(gather)
    };
    let particles = {
        let mut bundle = DtnBundle::new(Bundle::clone(&output_table));
        for ((key, _), (_, _, column)) in gathered.iter().zip(&gather_kernel.columns) {
            let AttributeKey::Role(role) = key else {
                continue;
            };
            bundle
                .input_pin(role.slot_id().as_str())?
                .connect(gather.output_pin_named(column)?)?;
        }
        graph.add_node(bundle)
    };
    graph.add_output("particles", particles);
    let counters = states.counters.read(&mut graph, 0)?;
    graph.add_output(COUNTERS_OUTPUT, counters);
    Ok(graph)
}

/// What a slot takes on the GPU: each stored attribute in its state, each role in the output
/// Table's column too, and its place in the alive lists and the dead stack.
fn slot_size_in_bytes(plan: &ParticleSystemPlan) -> Result<u64> {
    let mut size = 3 * buffer_element_size_in_bytes(&SLOT)?;
    for attribute in &plan.attributes {
        if attribute.storage != Storage::Folded {
            size += buffer_element_size_in_bytes(&attribute.encoding)?;
        }
    }
    for (_, encoding) in output_attributes(plan) {
        size += buffer_element_size_in_bytes(&encoding)?;
    }
    Ok(size)
}

fn attribute(
    attributes: &HashMap<AttributeKey, OutputPin<TypedAtConstruction>>,
    key: &AttributeKey,
) -> Result<OutputPin<TypedAtConstruction>> {
    (attributes.get(key).cloned()).with_internal_context(|| format!("{key:?} is not stored"))
}

/// A count of `value`: 0 for what a kernel appends through.
fn count(graph: &mut DataGraph, value: i64) -> OutputPin<DtyCount> {
    let mut count = DtnCountFromInteger::new("a pool's count");
    count
        .integer
        .connect(graph.add_node(DtnConstant::new(IntegerValue(value))));
    graph.add_node(count)
}

/// What a pool's kernels share: the step's duration, the roles seeding random streams when a
/// rule draws random numbers, and the rules' value inputs.
struct KernelInputs<'a> {
    dt: OutputPin<DtyNumber>,
    roles: &'a RoleProducers,
    rule_values: &'a RuleValues,
}

impl KernelInputs<'_> {
    /// A pass dispatching `kernel`, its `dt` and what seeds its random streams - unless no stage
    /// it runs reads them, which leaves it none - and its rules' inputs wired.
    fn pass(&self, kernel: &Kernel, label: &str) -> Result<DtnAllInOneComputePass> {
        let mut pass = DtnAllInOneComputePass::new(&kernel.wgsl, TextureReads::NONE)
            .with_internal_context(|| format!("the {label} kernel:\n{}", kernel.wgsl))?;
        pass.label = Some(label.to_owned());
        if takes_field(&pass, "dt") {
            pass.input_pin("dt")?.connect(self.dt)?;
        }
        connect_random_seeds(&mut pass, |role| self.roles.producer_of(role))?;
        for parameter in &kernel.parameters {
            parameter.connect(&mut pass, rule_value(self.rule_values, parameter)?)?;
        }
        Ok(pass)
    }
}

/// The outer callee's states, each kept 1 frame back.
struct FrameStates {
    /// What its steps grow it to: its initial capacity before its first frame.
    capacity: StateSpec<DtyInteger>,
    finished: StateSpec<DtyBool>,
    just_finished: StateSpec<DtyEvent>,
}

impl FrameStates {
    fn new(initial_capacity: NonZeroU32) -> Self {
        let depth = NonZeroUsize::MIN;
        Self {
            capacity: StateSpec::new(
                StateId(0),
                depth,
                constant(Value::Integer(IntegerValue(i64::from(
                    initial_capacity.get(),
                )))),
            ),
            finished: StateSpec::new(StateId(1), depth, constant(Value::Bool(BoolValue(false)))),
            just_finished: StateSpec::new(
                StateId(2),
                depth,
                constant(Value::Event(EventValue::default())),
            ),
        }
    }
}

/// A seed giving `value`.
fn constant(value: Value) -> DataGraph {
    let mut graph = DataGraph::new();
    let constant = graph.add_node(DtnConstantDyn::new(value));
    graph.set_output(constant);
    graph
}

/// The inner callee's states, each kept 1 step back. Its capacity is its buffers', never kept
/// apart from them, so no failed step can leave the two disagreeing.
struct StepStates {
    counters: BufferState,
    /// The slots of its living particles, and their count.
    alive: BufferState,
    alive_count: StateSpec<DtyCount>,
    /// Its free slots, a stack, and their count.
    dead: BufferState,
    dead_count: StateSpec<DtyCount>,
    /// Each stored attribute's slots.
    attributes: Vec<(AttributeKey, (Encoding, BufferState))>,
}

impl StepStates {
    /// Every state seeded as a pool of one slot, free - slot 0, the dead stack's zero - which
    /// its first step grows to the capacity it is given.
    fn new(plan: &ParticleSystemPlan) -> Result<Self> {
        let mut next = 0;
        let mut id = || {
            next += 1;
            StateId(next - 1)
        };
        let count_seed = |value| {
            let mut graph = DataGraph::new();
            let count = count(&mut graph, value);
            graph.set_output(count);
            graph
        };
        let buffer = |id, encoding, length| -> Result<BufferState> {
            let mut graph = DataGraph::new();
            let zeroed = {
                let mut zeroed = DtnZeroedBuffer::new(encoding)?;
                zeroed
                    .length
                    .connect(graph.add_node(DtnConstant::new(IntegerValue(length))));
                graph.add_node(zeroed)
            };
            graph.set_output(zeroed);
            BufferState::new(id, encoding, graph, &[], &[])
        };
        let depth = NonZeroUsize::MIN;
        let counters_length = counters_len(spawner_births(plan).len()) as i64;
        Ok(Self {
            counters: buffer(id(), SLOT, counters_length)?,
            alive: buffer(id(), SLOT, 1)?,
            alive_count: StateSpec::new(id(), depth, count_seed(0)),
            dead: buffer(id(), SLOT, 1)?,
            dead_count: StateSpec::new(id(), depth, count_seed(1)),
            attributes: (plan.attributes.iter())
                .filter(|attribute| attribute.storage != Storage::Folded)
                .map(|attribute| {
                    Ok((
                        attribute.key.clone(),
                        (attribute.encoding, buffer(id(), attribute.encoding, 1)?),
                    ))
                })
                .collect::<Result<_>>()?,
        })
    }
}

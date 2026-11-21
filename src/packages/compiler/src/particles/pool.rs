//! A pool: a particle system whose particles are born from its spawners and die from its kill
//! rules, in slots of buffers that grow as it needs. Each step, its counters read back say what
//! it needs: it grows first, if it must - its buffers made bigger, the new slots pushed onto its
//! dead stack - then the emit kernel decides each spawner's births, each spawner's kernel gives
//! birth, and the update runs over the living particles, killing some. Its output Table gathers
//! the living particles' attributes through the alive list.

use super::kernels::{
    ALIVE, ALIVE_COUNT, BIRTHS, COUNTERS, DEAD, DEAD_COUNT, GROWN_BY, Kernel, NEXT_ALIVE,
    NEXT_ALIVE_COUNT, PUSH_SLOTS_WGSL, births_binding, counters_len, emit_kernel, gather_kernel,
    pool_update_kernel, spawn_kernel, spawner_births,
};
use super::system::{BufferState, RuleValues, rule_value, seconds};
use super::system_plan::sorted;
use super::{AttributeKey, Dimension, ParticleSystemPlan, Storage, SystemSource};
use crate::data_graph::{DataGraph, DataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, StaticPinKind, TypedAtConstruction};
use runtime::NodeId;
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::prelude::{BoolValue, EventValue, IntegerValue, Value};
use slots::{
    BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding, InheritedRole, IntWidth,
    Interface, Member, OutputSlot, OutputSlotContract, Produces, Role, SimpleType, SlotId,
    SlotType, Table, TypeKind,
};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use utils::{OptionExt, Result, ResultExt};

/// How many slots a pool starts with, unless it is told otherwise.
pub const DEFAULT_INITIAL_CAPACITY: u32 = 1024;

/// What a slot index, an alive or a dead list's element, is stored as.
const SLOT: Encoding = Encoding::Integer(IntWidth::U32);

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
    let members = output_attributes(plan)
        .map(|(role, encoding)| {
            let member = table
                .column_with_role(role)
                .internal_context("a pool's role without its column")?;
            let slot_type = member
                .slot_type
                .as_simple()
                .internal_context("a pool's column is no simple type")?;
            Ok(OutputSlotContract::new(
                member.id.clone(),
                slot_type.clone(),
                Produces::Fixed(encoding),
            )
            .with_role(Role::Element(role)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(vec![
        OutputSlot::new(OutputSlotContract::bundle(
            SlotId::new("particles")?,
            BundleContract::new(members, true)?,
        )),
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
    pub interface: &'a Interface,
    pub bound_types: &'a BoundTypes,
    /// Which rule each value input is of, in the interface's order.
    pub rule_input_owners: &'a [(NodeId, SlotId)],
    pub initial_capacity: u32,
}

/// The callee of a pool: its step half grows it if its counters say it must, then gives birth
/// and updates; its output half gathers its Table and says whether it finished.
pub(super) fn pool_callee_graph(parts: PoolParts) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let rule_values: RuleValues = (parts.rule_input_owners.iter().cloned())
        .zip(positional)
        .collect();
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;
    let dt = seconds(&mut graph, frame_delta)?;
    let states = PoolStates::new(parts.plan)?;
    let kernels = Kernels {
        dt,
        rule_values: &rule_values,
    };

    // Grows, if it must.
    let capacity_before = read(&mut graph, &states.capacity, 1);
    let counters_before = states.counters.read(&mut graph, 1)?;
    let snapshot = {
        let read_back = {
            let mut read_back = DtnReadBack::new(counters_before.data_type())?;
            read_back.label = Some("particle counters".to_owned());
            read_back.data.connect(counters_before.clone())?;
            graph.add_node(read_back)
        };
        let mut snapshot =
            DtnPoolSnapshot::new(parts.initial_capacity, slot_size_in_bytes(parts.plan)?);
        snapshot.capacity.connect(capacity_before);
        snapshot
            .counters
            .connect(read_back.try_typed::<DtyBuffer<DtyInteger>>()?);
        snapshot
            .was_finished
            .connect(read(&mut graph, &states.finished, 1));
        graph.add_node(snapshot)
    };
    write(&mut graph, &states.capacity, snapshot.capacity)?;
    write(&mut graph, &states.finished, snapshot.finished)?;
    write(&mut graph, &states.just_finished, snapshot.just_finished)?;
    let grown = |graph: &mut DataGraph, state: &BufferState, encoding| -> Result<_> {
        let mut grow = DtnGrowBuffer::new(encoding)?;
        grow.buffer.connect(state.read(graph, 1)?)?;
        grow.capacity.connect(snapshot.capacity);
        Ok(graph.add_node(grow))
    };
    let dead_count = read(&mut graph, &states.dead_count, 1);
    let dead = {
        let mut push = DtnAllInOneComputePass::new(PUSH_SLOTS_WGSL, TextureReads::NONE)?;
        push.label = Some("particle slots pushed".to_owned());
        push.invocation_count_x.connect(snapshot.grown_by);
        push.input_pin("first_slot")?.connect(capacity_before)?;
        push.input_pin("added")?.connect(snapshot.grown_by)?;
        push.input_pin(DEAD_COUNT)?.connect(dead_count)?;
        push.input_pin(DEAD)?
            .connect(grown(&mut graph, &states.dead, SLOT)?)?;
        graph.add_node(push).output_pin_named(DEAD)?
    };
    let mut alive = grown(&mut graph, &states.alive, SLOT)?;
    let mut alive_count = read(&mut graph, &states.alive_count, 1).into_output_pin();
    let mut attributes: HashMap<AttributeKey, OutputPin<TypedAtConstruction>> = HashMap::new();
    for (key, (encoding, state)) in &states.attributes {
        attributes.insert(key.clone(), grown(&mut graph, state, *encoding)?);
    }

    // Births.
    let spawners = spawner_births(parts.plan).len();
    let emit = {
        let kernel = emit_kernel(parts.source, parts.plan)?;
        let mut emit = kernels.pass(&kernel, "particle births")?;
        emit.invocation_count_x
            .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
        emit.input_pin(GROWN_BY)?.connect(snapshot.grown_by)?;
        emit.input_pin(ALIVE_COUNT)?.connect(alive_count.clone())?;
        emit.input_pin(DEAD)?.connect(dead.clone())?;
        emit.input_pin(DEAD_COUNT)?.connect(dead_count)?;
        emit.input_pin(COUNTERS)?.connect(counters_before)?;
        for index in 0..spawners {
            let births = births_binding(index);
            emit.input_pin(&births)?.connect(zero_count(&mut graph))?;
            emit.bound_count_by(&births, DEAD)?;
        }
        graph.add_node(emit)
    };
    let counters = emit.output_pin_named(COUNTERS)?;
    states.counters.write(&mut graph, counters.clone())?;
    for index in 0..spawners {
        let kernel = spawn_kernel(parts.source, parts.plan, index)?;
        let births = emit.output_pin_named(&births_binding(index))?;
        let spawn = {
            let mut spawn = kernels.pass(&kernel, "particle spawn")?;
            spawn
                .invocation_count_x
                .connect(births.try_typed::<DtyCount>()?);
            spawn.input_pin(BIRTHS)?.connect(births)?;
            spawn.input_pin(COUNTERS)?.connect(counters.clone())?;
            spawn.input_pin(DEAD)?.connect(dead.clone())?;
            spawn.input_pin(ALIVE)?.connect(alive.clone())?;
            spawn.input_pin(ALIVE_COUNT)?.connect(alive_count.clone())?;
            spawn.count_written_by(ALIVE, ALIVE_COUNT)?;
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
    let kills = !parts.plan.kills.is_empty();
    let update = {
        let kernel = pool_update_kernel(parts.source, parts.plan)?;
        let mut update = kernels.pass(&kernel, "particle update")?;
        update
            .invocation_count_x
            .connect(alive_count.try_typed::<DtyCount>()?);
        update.input_pin(ALIVE_COUNT)?.connect(alive_count)?;
        update.input_pin(ALIVE)?.connect(alive)?;
        let next_alive = {
            let mut zeroed = DtnZeroedBuffer::new(SLOT)?;
            zeroed.length.connect(snapshot.capacity);
            graph.add_node(zeroed)
        };
        update.input_pin(NEXT_ALIVE)?.connect(next_alive)?;
        update
            .input_pin(NEXT_ALIVE_COUNT)?
            .connect(zero_count(&mut graph))?;
        update.count_written_by(NEXT_ALIVE, NEXT_ALIVE_COUNT)?;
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
    write(
        &mut graph,
        &states.alive_count,
        update.output_pin_named(NEXT_ALIVE_COUNT)?.try_typed()?,
    )?;
    // Without a kill rule, nothing dies: the dead stack is as the births left it.
    let (dead, dead_count) = match kills {
        true => (
            update.output_pin_named(DEAD)?,
            update.output_pin_named(DEAD_COUNT)?,
        ),
        false => (dead, emit.output_pin_named(DEAD_COUNT)?),
    };
    states.dead.write(&mut graph, dead)?;
    write(&mut graph, &states.dead_count, dead_count.try_typed()?)?;
    for (key, (_, state)) in &states.attributes {
        state.write(&mut graph, attribute(&attributes, key)?)?;
    }

    // The output half.
    let alive_count = read(&mut graph, &states.alive_count, 0);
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
        gather
            .input_pin(ALIVE)?
            .connect(states.alive.read(&mut graph, 0)?)?;
        for ((key, encoding), (_, attribute, column)) in gathered.iter().zip(&gather_kernel.columns)
        {
            let (_, (_, state)) = (states.attributes.iter())
                .find(|(stored, _)| stored == key)
                .with_internal_context(|| format!("{key:?} has no state"))?;
            gather
                .input_pin(attribute)?
                .connect(state.read(&mut graph, 0)?)?;
            let zeroed = {
                let mut zeroed = DtnZeroedBuffer::new(*encoding)?;
                zeroed.length.connect(alive_count);
                graph.add_node(zeroed)
            };
            gather.input_pin(column)?.connect(zeroed)?;
            gather.count_written_by(column, ALIVE_COUNT)?;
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
    // TODO(Particles) a pool finishing in a substep before a frame's last fires nothing: the last
    // substep's event, which the output half shows, is untriggered. An event shown by a frame
    // wants the substeps' events merged.
    let finished = read(&mut graph, &states.just_finished, 0);
    graph.add_output("finished", finished);
    Ok(graph)
}

/// What a slot takes on the GPU: each stored attribute, in its state and in the output Table's
/// column, and its place in the alive lists and the dead stack.
fn slot_size_in_bytes(plan: &ParticleSystemPlan) -> Result<u64> {
    let mut size = 3 * buffer_element_size_in_bytes(&SLOT)?;
    for attribute in &plan.attributes {
        if attribute.storage != Storage::Folded {
            size += 2 * buffer_element_size_in_bytes(&attribute.encoding)?;
        }
    }
    Ok(size)
}

fn attribute(
    attributes: &HashMap<AttributeKey, OutputPin<TypedAtConstruction>>,
    key: &AttributeKey,
) -> Result<OutputPin<TypedAtConstruction>> {
    (attributes.get(key).cloned()).with_internal_context(|| format!("{key:?} is not stored"))
}

/// A count of 0: what a count a kernel appends through starts at.
fn zero_count(graph: &mut DataGraph) -> OutputPin<DtyCount> {
    let mut count = DtnCountFromInteger::new("a count appended through");
    count
        .integer
        .connect(graph.add_node(DtnConstant::new(IntegerValue(0))));
    graph.add_node(count)
}

/// What a pool's kernels share: the step's duration, and the rules' value inputs.
struct Kernels<'a> {
    dt: OutputPin<DtyNumber>,
    rule_values: &'a RuleValues,
}

impl Kernels<'_> {
    /// A pass dispatching `kernel`, its `dt` and its rules' inputs wired.
    fn pass(&self, kernel: &Kernel, label: &str) -> Result<DtnAllInOneComputePass> {
        let mut pass = DtnAllInOneComputePass::new(&kernel.wgsl, TextureReads::NONE)
            .with_internal_context(|| format!("the {label} kernel:\n{}", kernel.wgsl))?;
        pass.label = Some(label.to_owned());
        pass.input_pin("dt")?.connect(self.dt)?;
        for parameter in &kernel.parameters {
            parameter.connect(&mut pass, rule_value(self.rule_values, parameter)?)?;
        }
        Ok(pass)
    }
}

/// A pool's states, each kept 1 step back.
struct PoolStates {
    /// 0 before its first step.
    capacity: StateSpec<DtyInteger>,
    finished: StateSpec<DtyBool>,
    just_finished: StateSpec<DtyEvent>,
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

impl PoolStates {
    /// Every state seeded empty: no slot before the first step grows the pool.
    fn new(plan: &ParticleSystemPlan) -> Result<Self> {
        let mut next = 0;
        let mut id = || {
            next += 1;
            StateId(next - 1)
        };
        let constant = |value| {
            let mut graph = DataGraph::new();
            let constant = graph.add_node(DtnConstantDyn::new(value));
            graph.set_output(constant);
            graph
        };
        let zero_count = {
            let mut graph = DataGraph::new();
            let count = zero_count(&mut graph);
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
            BufferState::new(id, encoding, graph, &[])
        };
        let depth = NonZeroUsize::MIN;
        let counters_length = counters_len(spawner_births(plan).len()) as i64;
        Ok(Self {
            capacity: StateSpec::new(id(), depth, constant(Value::Integer(IntegerValue(0)))),
            finished: StateSpec::new(id(), depth, constant(Value::Bool(BoolValue(false)))),
            just_finished: StateSpec::new(
                id(),
                depth,
                constant(Value::Event(EventValue::default())),
            ),
            counters: buffer(id(), SLOT, counters_length)?,
            alive: buffer(id(), SLOT, 1)?,
            alive_count: StateSpec::new(id(), depth, zero_count.clone()),
            dead: buffer(id(), SLOT, 1)?,
            dead_count: StateSpec::new(id(), depth, zero_count),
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

fn read<T: WithDataType + StaticPinKind + 'static>(
    graph: &mut DataGraph,
    spec: &StateSpec<T>,
    steps_ago: i64,
) -> OutputPin<T> {
    let mut read = DtnStateRead::new(spec);
    read.steps_ago
        .connect(graph.add_node(DtnConstant::new(IntegerValue(steps_ago))));
    graph.add_node(read)
}

fn write<T: WithDataType + StaticPinKind + 'static>(
    graph: &mut DataGraph,
    spec: &StateSpec<T>,
    next: OutputPin<T>,
) -> Result<()> {
    let mut write = DtnStateWrite::new(spec);
    write.next.connect(next);
    graph.add_node(write);
    Ok(())
}

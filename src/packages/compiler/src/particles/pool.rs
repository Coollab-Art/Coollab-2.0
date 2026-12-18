//! A pool: a particle system whose particles are born from its spawners and die from its kill
//! rules, in slots of buffers that grow as it needs. Its callee is two calls deep. The outer one,
//! a frame's, calls the inner one, which steps the pool - in substeps, at its rules' minimum
//! rate - then reads back the counters of the frame's last step and decides from them, once a
//! frame, the capacity the next frame's steps grow the pool to and whether it finished. Each
//! step grows it first, if it is below that capacity - its buffers made bigger, the new slots
//! pushed onto its dead stack - then the emit kernel decides each spawner's births, each
//! spawner's kernel gives birth, and the update runs over the living particles, killing some.
//! Its output Table gathers the living particles' attributes through the alive list, and its
//! deaths Table holds the particles as they died over the frame's steps - a per-frame
//! accumulator its frame's first step empties. See `278-Particle Pool.md`, and for the deaths
//! Table and the Table spawners' presizing, `283-Spawn from Table and Deaths Table.md`.

use super::bindings::declare_elements;
use super::drawn::{DrawnSources, drawn_columns, drawn_contract, drawn_output_id, drawn_particles};
use super::grid::Alive;
use super::kernels::{
    ADDED, ALIVE, ALIVE_COUNT, BIRTHS, BIRTHS_PRESIZED, COPIED_COUNT, COUNTERS, DEAD, DEAD_COUNT,
    DEATHS_COUNT, FIRST_SLOT, FRAME_START, GROWN_BY, Kernel, NEXT_ALIVE, NEXT_ALIVE_COUNT,
    births_binding, copied_binding, counters_len, deaths_binding, deaths_copy_wgsl, emit_kernel,
    gather_kernel, pool_kills, push_slots_wgsl, rows_binding, spawn_kernel, spawner_births,
    stored_roles, update_kernels,
};
use super::shape::{add_shape_value, shape_member, shape_member_contract};
use super::step::{
    AttributeBuffers, RuleArgument, RuleArguments, add_update, attribute_buffer, buffer_state,
    connect_random_seeds, parameter, parameters_by_slot, rule_argument, rule_arguments_from,
    seconds,
};
use super::system_plan::sorted;
use super::system_sources::PoolTableSpawner;
use super::{
    AttributeKey, Dimension, ParticleFilter, ParticleSystemPlan, SpawnSource, Storage,
    SystemSource, attribute_domain, attribute_stored, constant_count,
};
use crate::gpu_helpers::{HirAllInOneComputePass, TextureReads, UniformFields};
use crate::hir_graph::HirGraph;
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::table::HirRowCount;
use crate::{Callee, RoleProducers, connect_role_inputs};
use runtime::UiNodePath;
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::prelude::{BoolValue, EventValue, FrequencyValue, IntegerValue, Value};
use slots::{
    AcceptedEncodings, BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding, Form,
    InheritedRole, InputSlot, InputSlotContract, Interface, LeafType, Member, OutputSlot,
    OutputSlotContract, ProducedEncoding, Role, SlotId, SlotType, Stored, Table, ValueType,
};
use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroUsize};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// How many slots a pool starts with, unless it is told otherwise.
pub const DEFAULT_INITIAL_CAPACITY: NonZeroU32 = NonZeroU32::MIN.saturating_add(1023);

/// What a slot index, an alive or a dead list's element, is stored as.
const SLOT: Stored = Stored::INTEGER_U32;

/// The inner callee's input of the capacity its steps grow the pool to, and its output of the
/// counters of its last step.
const CAPACITY: &str = "capacity";
/// The output of a pool's deaths Table.
const DEATHS_OUTPUT: &str = "deaths";
/// The input of a pool's outer callee its steps' rate reads, with `MinRateFrom::Input`.
pub(super) const MIN_RATE: &str = "min_rate";
const COUNTERS_OUTPUT: &str = "counters";

/// A pool's output Table: a column per stored role, then the Table spawners' role-less columns
/// its particles copy at birth (`ParticleSystemPlan::copied_columns`).
pub(super) fn pool_output_table(plan: &ParticleSystemPlan, dimension: Dimension) -> Result<Table> {
    let columns = (role_columns(plan, dimension).into_iter())
        .chain(
            plan.copied_columns()
                .into_iter()
                .map(|(id, encoding)| Member {
                    id,
                    slot_type: SlotType::column_holding(&encoding),
                    role: None,
                }),
        )
        .collect();
    Table::new(columns, vec![shape_member()?]).internal_context("a pool's particle Table")
}

/// A pool's deaths Table: the particles that died over a frame's steps, as they died, a column
/// per stored role.
fn deaths_table(plan: &ParticleSystemPlan, dimension: Dimension) -> Result<Table> {
    Table::new(role_columns(plan, dimension), Vec::new()).internal_context("a pool's deaths Table")
}

fn role_columns(plan: &ParticleSystemPlan, dimension: Dimension) -> Vec<Member> {
    (stored_roles(plan).into_iter())
        .map(|(role, _)| {
            Member::playing(
                role,
                SlotType::column_holding(&role.stored_encoding(dimension)),
            )
        })
        .collect()
}

/// A pool's outputs: its particle Table and its deaths Table, each column in the encoding its
/// kernels store, and the event of its finishing.
pub(super) fn pool_outputs(
    table: &Table,
    plan: &ParticleSystemPlan,
    dimension: Dimension,
) -> Result<Vec<OutputSlot>> {
    Ok(vec![
        particles_output(table, plan)?,
        deaths_output(&deaths_table(plan, dimension)?, plan)?,
        OutputSlot::new(
            OutputSlotContract::new(
                SlotId::new("finished")?,
                LeafType::single(ValueType::Event),
                ProducedEncoding::AtRuntime,
            )
            .with_role(Role::Finished),
        ),
    ])
}

/// The particle Table, each column in the encoding its kernels store, the Table spawners' columns
/// after the roles', then its system's shape.
fn particles_output(table: &Table, plan: &ParticleSystemPlan) -> Result<OutputSlot> {
    let mut members = role_contracts(table, plan)?;
    for (id, encoding) in plan.copied_columns() {
        members.push(OutputSlotContract::column(
            id,
            LeafType::holding(&encoding, Form::List),
            attribute_stored(encoding)?,
            attribute_domain(encoding),
        ));
    }
    members.push(shape_member_contract()?);
    Ok(OutputSlot::new(OutputSlotContract::bundle(
        SlotId::new("particles")?,
        BundleContract::new(members, true)?,
    )))
}

/// The deaths Table, each column in the encoding its kernels store.
fn deaths_output(table: &Table, plan: &ParticleSystemPlan) -> Result<OutputSlot> {
    Ok(OutputSlot::new(OutputSlotContract::bundle(
        SlotId::new(DEATHS_OUTPUT)?,
        BundleContract::new(role_contracts(table, plan)?, true)?,
    )))
}

/// The contract of each column of `table` holding a role the pool stores.
fn role_contracts(table: &Table, plan: &ParticleSystemPlan) -> Result<Vec<OutputSlotContract>> {
    (stored_roles(plan).into_iter())
        .map(|(role, encoding)| {
            let member = table
                .column_with_role(role)
                .internal_context("a pool's role without its column")?;
            let slot_type = member
                .slot_type
                .as_leaf()
                .internal_context("a pool's column is no leaf type")?;
            Ok(OutputSlotContract::column(
                member.id.clone(),
                slot_type.clone(),
                attribute_stored(encoding)?,
                attribute_domain(encoding),
            )
            .with_role(Role::Element(role)))
        })
        .collect()
}

/// What a pool's callees are built of.
pub(super) struct PoolParts<'a> {
    pub source: &'a SystemSource<'a>,
    pub plan: &'a ParticleSystemPlan,
    /// The outer callee's: the rules' run-time inputs, then a Table per Table spawner, then the
    /// clock roles its steps read.
    pub interface: &'a Interface,
    /// The types each Table spawner's generic Table input is bound to.
    pub bound_types: &'a BoundTypes,
    /// The arguments of its rules' inputs, each feeding an input or a leaf of the function wired
    /// into one.
    pub rule_arguments: &'a [RuleArgument],
    /// Each taking its Table through the slot `table_slot_id` names by its index.
    pub table_spawners: &'a [PoolTableSpawner],
    /// The filters of its renderers drawing some of its particles alone.
    pub renderer_filters: &'a [ParticleFilter],
    pub initial_capacity: NonZeroU32,
    /// How often its steps run at least.
    pub min_rate: StepsRate,
}

/// How often a pool's steps run at least.
pub(super) enum StepsRate {
    EveryFrame,
    Constant(FrequencyValue),
    /// What its outer callee's [`MIN_RATE`] input gives, after the rules' run-time inputs and the
    /// Tables, never below `floor`, its rules' rate, when they ask for one.
    Input {
        floor: Option<FrequencyValue>,
    },
}

/// The outer callee of a pool, a frame's: calls the inner one, stepping the pool to the capacity
/// decided at the frame before - grown first, for the rows of its Tables the CPU knows of to fit
/// at once - then reads back the counters of its last step and decides the next frame's capacity
/// and whether it finished.
pub(super) fn pool_callee_graph(parts: PoolParts) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let states = FrameStates::new(parts.initial_capacity);
    let step_interface = step_interface(&parts)?;
    let parameters = parameters_by_slot(parts.interface, positional);
    let tables = table_parameters(&parameters, parts.table_spawners.len())?;
    let (update_rate, floor) = match &parts.min_rate {
        StepsRate::Constant(min_rate) => (
            UpdateRate::min_with_default_cap(graph.add_node(HirConstant::new(min_rate.clone()))),
            None,
        ),
        StepsRate::Input { floor } => (
            UpdateRate::min_with_default_cap(
                parameter(&parameters, MIN_RATE)?.try_typed::<DtyFrequency>()?,
            ),
            floor.clone(),
        ),
        StepsRate::EveryFrame => (UpdateRate::EveryFrame, None),
    };
    // Grown for each Table's rows the CPU knows of, before they are born.
    let mut capacity = states.capacity.read(&mut graph, 1);
    let mut needed = states.needed.read(&mut graph, 1);
    let mut births_presized = states.births_presized.read(&mut graph, 1);
    let slot_size_in_bytes = slot_size_in_bytes(parts.plan)?;
    for (spawner, table) in parts.table_spawners.iter().zip(&tables) {
        let rows = row_count(&mut graph, spawner, table.clone())?;
        let presized = {
            let mut presize = HirPresizePool::new(slot_size_in_bytes);
            presize.label = Some("particle pool presized".to_owned());
            presize.capacity.connect(capacity);
            presize.needed.connect(needed);
            presize.births_presized.connect(births_presized);
            presize.births.connect(rows);
            graph.add_node(presize)
        };
        (capacity, needed, births_presized) =
            (presized.capacity, presized.needed, presized.births_presized);
    }
    let steps = {
        let mut steps = HirCall::new(
            "particle steps",
            &step_interface,
            parts.bound_types,
            Callee::compiling("a pool's steps", pool_step_graph(&parts, &step_interface)?),
            update_rate,
        )?;
        if let Some(floor) = floor {
            steps.floor_min_rate(graph.add_node(HirConstant::new(floor)))?;
        }
        let forwarded = (parts.rule_arguments.iter())
            .map(|argument| Ok(argument.slot.contract.id.clone()))
            .chain((0..parts.table_spawners.len()).map(table_slot_id));
        for slot in forwarded {
            let slot = slot?;
            (steps.input_pin(slot.as_str())?).connect(parameter(&parameters, slot.as_str())?)?;
        }
        steps.input_pin(CAPACITY)?.connect(capacity)?;
        // The call gives it untriggered after a frame's first step. Not a reseed of the deaths
        // states: that would start a new state run every frame, leaving the counters' readback
        // no stand-in under `Live` (`283-Spawn from Table and Deaths Table.md`).
        steps
            .input_pin(FRAME_START)?
            .connect(graph.add_node(HirConstant::new(EventValue::triggered_if(true))))?;
        steps.input_pin(BIRTHS_PRESIZED)?.connect(births_presized)?;
        connect_role_inputs(&mut graph, &mut steps, |_, role| roles.producer_of(role))?;
        graph.add_node(steps)
    };
    let snapshot = {
        let counters = steps.output_pin_named(COUNTERS_OUTPUT)?;
        let read_back = {
            let mut read_back = HirReadBack::of(counters)?;
            read_back.label = Some("particle counters".to_owned());
            graph.add_node(read_back)
        };
        let mut snapshot = HirPoolSnapshot::new(parts.initial_capacity, slot_size_in_bytes);
        snapshot
            .counters
            .connect(read_back.try_typed::<DtyOption<DtyBuffer<DtyInteger>>>()?);
        snapshot.capacity.connect(capacity);
        snapshot.births_presized.connect(births_presized);
        snapshot
            .was_finished
            .connect(states.finished.read(&mut graph, 1));
        graph.add_node(snapshot)
    };
    states.capacity.write(&mut graph, snapshot.capacity);
    states.needed.write(&mut graph, snapshot.needed);
    states.births_presized.write(&mut graph, births_presized);
    states.finished.write(&mut graph, snapshot.finished);
    states
        .just_finished
        .write(&mut graph, snapshot.just_finished);
    // In its interface's order, which a call's outputs are matched by.
    graph.add_output("particles", steps.output_pin_named("particles")?);
    graph.add_output(DEATHS_OUTPUT, steps.output_pin_named(DEATHS_OUTPUT)?);
    let finished = states.just_finished.read(&mut graph, 0);
    graph.add_output("finished", finished);
    for index in 0..parts.renderer_filters.len() {
        let id = drawn_output_id(index);
        graph.add_output(id.as_str(), steps.output_pin_named(id.as_str())?);
    }
    Ok(graph)
}

/// The slot of the Table of a pool's Table spawner at `index`.
pub(super) fn table_slot_id(index: usize) -> Result<SlotId> {
    SlotId::new(format!("spawner{index}_table"))
}

/// The parameter of each of a pool's `count` Table spawners' Tables, in order.
fn table_parameters(
    parameters: &HashMap<SlotId, OutputPin<TypedAtConstruction>>,
    count: usize,
) -> Result<Vec<OutputPin<TypedAtConstruction>>> {
    (0..count)
        .map(|index| parameter(parameters, table_slot_id(index)?.as_str()))
        .collect()
}

/// The inner callee's interface: the rules' run-time inputs, the Tables, the capacity, whether the
/// step is its frame's first - an Event, which its call gives untriggered after a frame's first
/// step - the births presized for up to its frame, the frame delta its `dt` reads and, when a rule
/// draws random numbers, the step index and the placement seeding them; its particle Table, its
/// deaths Table and its counters out.
fn step_interface(parts: &PoolParts) -> Result<Interface> {
    let (plan, dimension) = (parts.plan, parts.source.dimension);
    let integer = |id: &str| -> Result<InputSlot> {
        Ok(InputSlot::new(InputSlotContract::new(
            SlotId::new(id)?,
            LeafType::single(ValueType::Integer),
            AcceptedEncodings::only(Encoding::Integer),
        )))
    };
    let frame_start = InputSlot::new(InputSlotContract::new(
        SlotId::new(FRAME_START)?,
        LeafType::single(ValueType::Event),
        AcceptedEncodings::only(Encoding::Event),
    ));
    let output_table = pool_output_table(plan, dimension)?;
    let mut drawn = Vec::new();
    for index in 0..parts.renderer_filters.len() {
        drawn.push(OutputSlot::new(drawn_contract(
            drawn_output_id(index),
            &drawn_columns(&output_table, plan, dimension),
        )?));
    }
    Ok(Interface {
        // The rules' arguments and the Tables, which the outer callee forwards.
        inputs: (parts.rule_arguments.iter())
            .map(|argument| Ok(argument.slot.clone()))
            .chain((0..parts.table_spawners.len()).map(|index| {
                let id = table_slot_id(index)?;
                (parts.interface.input(id.as_str()).cloned())
                    .with_internal_context(|| format!("a pool's callee takes no Table `{id}`"))
            }))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .chain([
                integer(CAPACITY)?,
                frame_start,
                integer(BIRTHS_PRESIZED)?,
                InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::FrameDelta)),
            ])
            .chain(
                (parts.source.rules.iter())
                    .any(|rule| rule.reflected.draws_random())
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
        outputs: [
            particles_output(&output_table, plan)?,
            deaths_output(&deaths_table(plan, dimension)?, plan)?,
            OutputSlot::new(OutputSlotContract::stored(
                SlotId::new(COUNTERS_OUTPUT)?,
                LeafType::list(ValueType::Integer),
                SLOT,
            )),
        ]
        .into_iter()
        .chain(drawn)
        .collect(),
    })
}

/// The count of the rows of `spawner`'s Table, which `table` gives.
fn row_count(
    graph: &mut HirGraph,
    spawner: &PoolTableSpawner,
    table: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyCount>> {
    let mut rows = HirRowCount::new(spawner.table.clone())?;
    rows.table.connect(table)?;
    Ok(graph.add_node(rows))
}

/// The column `id` of `spawner`'s Table, which `table` gives.
fn table_column(
    graph: &mut HirGraph,
    spawner: &PoolTableSpawner,
    table: OutputPin<TypedAtConstruction>,
    id: &SlotId,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut column = HirBundleMember::new(Bundle::clone(&spawner.table), id)?;
    column.bundle.connect(table)?;
    Ok(graph.add_node(column))
}

/// The inner callee of a pool, a step's, of `interface` (`step_interface`): its step half grows
/// it to the capacity it is given, if it is below, then gives birth and updates, appending the
/// deaths to the frame's; its output half gathers its Table, and gives its deaths Table and the
/// counters of its last step.
fn pool_step_graph(parts: &PoolParts, interface: &Interface) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let (positional, roles) = graph.declare_parameters(&interface.inputs, parts.bound_types)?;
    let parameters = parameters_by_slot(interface, positional);
    let rule_arguments = rule_arguments_from(parts.rule_arguments, &parameters)?;
    let tables = table_parameters(&parameters, parts.table_spawners.len())?;
    let table_of =
        |id: &UiNodePath| -> Result<(&PoolTableSpawner, OutputPin<TypedAtConstruction>)> {
            let index = (parts.table_spawners.iter())
                .position(|spawner| spawner.id == *id)
                .with_internal_context(|| format!("no Table spawner {id} in the pool"))?;
            Ok((&parts.table_spawners[index], tables[index].clone()))
        };
    let capacity = parameter(&parameters, CAPACITY)?.try_typed::<DtyInteger>()?;
    let frame_start = parameter(&parameters, FRAME_START)?;
    let births_presized = parameter(&parameters, BIRTHS_PRESIZED)?;
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;
    let dt = seconds(&mut graph, frame_delta)?;
    let states = StepStates::new(parts.plan)?;
    let kernel_inputs = KernelInputs {
        dt,
        roles: &roles,
        rule_arguments: &rule_arguments,
    };

    // Grows, if it must.
    let grown = |graph: &mut HirGraph, state: &StateSpecOfEncoding, element| -> Result<_> {
        let mut grow = HirGrowBuffer::new(element)?;
        grow.buffer.connect(state.read(graph, 1))?;
        grow.capacity.connect(capacity);
        Ok(graph.add_node(grow))
    };
    let dead_count = states.dead_count.read(&mut graph, 1);
    let (dead, grown_by) = {
        let grown_dead = grown(&mut graph, &states.dead, SLOT)?;
        let grown_by = grown_dead.output_pin_named("grown_by")?;
        let mut push = HirAllInOneComputePass::new(&push_slots_wgsl(), TextureReads::NONE, &[])?;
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
    let mut attributes = AttributeBuffers::new();
    for (key, (encoding, state)) in &states.attributes {
        let grown =
            grown(&mut graph, state, attribute_stored(*encoding)?)?.output_pin_named("output")?;
        attributes.insert(key.clone(), grown);
    }
    let mut deaths: Vec<(ElementRole, OutputPin<TypedAtConstruction>)> = Vec::new();
    for (role, (encoding, state)) in &states.deaths {
        deaths.push((
            *role,
            grown(&mut graph, state, attribute_stored(*encoding)?)?.output_pin_named("output")?,
        ));
    }

    // Births.
    let emit = {
        let kernel = emit_kernel(parts.source, parts.plan)?;
        let mut emit = kernel_inputs.pass(&mut graph, &kernel, "particle births")?;
        emit.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        emit.input_pin(GROWN_BY)?.connect(grown_by)?;
        emit.input_pin(ALIVE_COUNT)?.connect(alive_count.clone())?;
        emit.input_pin(DEAD)?.connect(dead.clone())?;
        emit.input_pin(DEAD_COUNT)?.connect(dead_count)?;
        emit.input_pin(COUNTERS)?
            .connect(states.counters.read(&mut graph, 1))?;
        emit.input_pin(DEATHS_COUNT)?
            .connect(states.deaths_count.read(&mut graph, 1))?;
        emit.declare_uniform_field(FRAME_START, Encoding::Event, None)?;
        emit.input_pin(FRAME_START)?.connect(frame_start)?;
        emit.declare_uniform_field(BIRTHS_PRESIZED, Encoding::Integer, None)?;
        emit.input_pin(BIRTHS_PRESIZED)?.connect(births_presized)?;
        for (index, birth) in spawner_births(parts.plan).iter().enumerate() {
            let births = births_binding(index);
            emit.input_pin(&births)?
                .connect(constant_count(&mut graph, 0))?;
            emit.count_bounded_by(&births, DEAD)?;
            if let SpawnSource::TableSpawner(id) = &birth.source {
                let (spawner, table) = table_of(id)?;
                let rows = row_count(&mut graph, spawner, table)?;
                emit.input_pin(&rows_binding(index))?.connect(rows)?;
            }
        }
        graph.add_node(emit)
    };
    let counters = emit.output_pin_named(COUNTERS)?;
    states.counters.write(&mut graph, counters.clone());
    for (index, birth) in spawner_births(parts.plan).iter().enumerate() {
        let kernel = spawn_kernel(parts.source, parts.plan, index)?;
        let births = emit.output_pin_named(&births_binding(index))?;
        let spawn = {
            let mut spawn = kernel_inputs.pass(&mut graph, &kernel, "particle spawn")?;
            if let SpawnSource::TableSpawner(id) = &birth.source {
                let (spawner, table) = table_of(id)?;
                for (key, binding) in &kernel.column_bindings {
                    let id = if let AttributeKey::Column(id) = key {
                        id
                    } else {
                        (spawner.given.iter())
                            .find(|(given, _)| given == key)
                            .map(|(_, id)| id)
                            .with_internal_context(|| format!("a Table's column giving {key:?}"))?
                    };
                    let column = table_column(&mut graph, spawner, table.clone(), id)?;
                    kernel.connect_array(&mut spawn, binding, column)?;
                }
            }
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
                    .connect(attribute_buffer(&attributes, key)?)?;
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
    let kills = pool_kills(parts.plan);
    let update = {
        // The particles alive once born, which the grids hold.
        let grid_alive = Alive::List {
            alive: alive.clone(),
            alive_count: alive_count.clone(),
            element_id: attribute_buffer(&attributes, &AttributeKey::Role(ElementRole::Id))?,
        };
        let kernels = update_kernels(parts.source, parts.plan)?;
        add_update(
            &mut graph,
            (parts.source, parts.plan),
            &kernels,
            &rule_arguments,
            (&mut attributes, &grid_alive),
            |graph, kernel, part| {
                let mut update = kernel_inputs.pass(graph, kernel, part.label())?;
                update
                    .invocation_count_x
                    .connect(alive_count.try_typed::<DtyCount>()?);
                update
                    .input_pin(ALIVE_COUNT)?
                    .connect(alive_count.clone())?;
                // After the cut, the grid gives each invocation its particle.
                if !part.is_after_the_cut() {
                    update.input_pin(ALIVE)?.connect(alive.clone())?;
                }
                if !part.ends_the_update() {
                    return Ok(update);
                }
                // Written up to its count: no need to clear it.
                let next_alive = graph.add_node(HirUninitializedBuffer::new(
                    SLOT,
                    BufferLengthSlot::like(alive.clone())?,
                )?);
                update.input_pin(NEXT_ALIVE)?.connect(next_alive)?;
                update
                    .input_pin(NEXT_ALIVE_COUNT)?
                    .connect(constant_count(graph, 0))?;
                update.buffer_counted_by(NEXT_ALIVE, NEXT_ALIVE_COUNT)?;
                if kills {
                    update.input_pin(DEAD)?.connect(dead.clone())?;
                    update
                        .input_pin(DEAD_COUNT)?
                        .connect(emit.output_pin_named(DEAD_COUNT)?)?;
                    update
                        .input_pin(DEATHS_COUNT)?
                        .connect(emit.output_pin_named(DEATHS_COUNT)?)?;
                    // The deaths buffers are not `buffer_counted_by` `DEATHS_COUNT`: the next
                    // step's emit kernel resets the count in place. Only the deaths Table's copies
                    // are counted; here the count is only bounded by the buffers' length.
                    for (role, buffer) in &deaths {
                        let name = deaths_binding(*role);
                        let encoding = role.stored_encoding(parts.source.dimension);
                        declare_elements(&mut update, [(name.as_str(), encoding)])?;
                        update.input_pin(&name)?.connect(buffer.clone())?;
                    }
                    if let Some((role, _)) = deaths.first() {
                        update.count_bounded_by(DEATHS_COUNT, &deaths_binding(*role))?;
                    }
                }
                Ok(update)
            },
        )?
    };
    states
        .alive
        .write(&mut graph, update.output_pin_named(NEXT_ALIVE)?);
    states.alive_count.write(
        &mut graph,
        update.output_pin_named(NEXT_ALIVE_COUNT)?.try_typed()?,
    );
    // Without a kill rule, nothing dies: the dead stack is as the births left it, the deaths as
    // the emit kernel left them.
    let (dead, dead_count, deaths_count) = if kills {
        for (role, buffer) in &mut deaths {
            *buffer = update.output_pin_named(&deaths_binding(*role))?;
        }
        (
            update.output_pin_named(DEAD)?,
            update.output_pin_named(DEAD_COUNT)?,
            update.output_pin_named(DEATHS_COUNT)?,
        )
    } else {
        (
            dead,
            emit.output_pin_named(DEAD_COUNT)?,
            emit.output_pin_named(DEATHS_COUNT)?,
        )
    };
    states.dead.write(&mut graph, dead);
    states.dead_count.write(&mut graph, dead_count.try_typed()?);
    states
        .deaths_count
        .write(&mut graph, deaths_count.try_typed()?);
    for ((_, (_, state)), (_, buffer)) in states.deaths.iter().zip(&deaths) {
        state.write(&mut graph, buffer.clone());
    }
    for (key, (_, state)) in &states.attributes {
        state.write(&mut graph, attribute_buffer(&attributes, key)?);
    }

    // The output half.
    let (particles, sources_column) = particle_table_output(&mut graph, parts, &states)?;
    // In its interface's order, which a call's outputs are matched by.
    graph.add_output("particles", particles.clone());
    let deaths = deaths_table_output(&mut graph, parts, &states)?;
    graph.add_output(DEATHS_OUTPUT, deaths);
    let counters = states.counters.read(&mut graph, 0);
    graph.add_output(COUNTERS_OUTPUT, counters);
    let output_table = pool_output_table(parts.plan, parts.source.dimension)?;
    for (index, filter) in parts.renderer_filters.iter().enumerate() {
        let sources = match (filter.sources.is_empty(), &sources_column) {
            (true, _) => DrawnSources::AllOfThem,
            (false, Some(column)) => DrawnSources::Column(column.clone()),
            (false, None) => {
                return Err(internal_error!(
                    "a renderer's source filter on a pool keeping no source"
                ));
            }
        };
        let drawn = drawn_particles(
            &mut graph,
            &output_table,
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

/// The particle Table: the stored roles' slots and the Table spawners' columns its particles copied
/// at birth, gathered through the alive list; and the hidden source of each of its rows when the
/// pool keeps it, gathered alike for its filtered renderers.
fn particle_table_output(
    graph: &mut HirGraph,
    parts: &PoolParts,
    states: &StepStates,
) -> Result<(
    OutputPin<TypedAtConstruction>,
    Option<OutputPin<TypedAtConstruction>>,
)> {
    let alive_count = states.alive_count.read(graph, 0);
    let alive = states.alive.read(graph, 0);
    let output_table = pool_output_table(parts.plan, parts.source.dimension)?;
    let source = (parts.plan.stored(&AttributeKey::Source))
        .map(|attribute| (attribute.key.clone(), attribute.encoding));
    // Each gathered attribute, with the column of the particle Table holding it: none for the
    // hidden source.
    let (gathered, gathered_into): (Vec<(AttributeKey, Encoding)>, Vec<Option<SlotId>>) =
        (parts.plan.table_columns().into_iter())
            .map(|(role, attribute)| {
                (
                    (attribute.key.clone(), attribute.encoding),
                    Some(role.slot_id()),
                )
            })
            .chain(
                (parts.plan.copied_columns().into_iter())
                    .map(|(id, encoding)| ((AttributeKey::Column(id.clone()), encoding), Some(id))),
            )
            .chain(source.map(|source| (source, None)))
            .unzip();
    let gather_kernel = gather_kernel(&gathered, &sorted(&parts.source.rules))?;
    let state_of = |key: &AttributeKey| -> Result<&StateSpecOfEncoding> {
        let (_, (_, state)) = (states.attributes.iter())
            .find(|(stored, _)| stored == key)
            .with_internal_context(|| format!("{key:?} has no state"))?;
        Ok(state)
    };
    let gather = {
        let mut gather = HirAllInOneComputePass::new(&gather_kernel.wgsl, TextureReads::NONE, &[])?;
        gather.label = Some("particle Table".to_owned());
        gather.invocation_count_x.connect(alive_count);
        gather.input_pin(ALIVE_COUNT)?.connect(alive_count)?;
        gather.input_pin(ALIVE)?.connect(alive.clone())?;
        // Written up to the alive count, which counts it: no need to clear it.
        let compact_column = |graph: &mut HirGraph,
                              gather: &mut HirAllInOneComputePass,
                              column: &str,
                              encoding|
         -> Result<()> {
            let compact = graph.add_node(HirUninitializedBuffer::new(
                encoding,
                BufferLengthSlot::like(alive.clone())?,
            )?);
            gather.input_pin(column)?.connect(compact)?;
            gather.buffer_counted_by(column, ALIVE_COUNT)
        };
        for ((key, encoding), (_, attribute, column)) in gathered.iter().zip(&gather_kernel.columns)
        {
            let read = state_of(key)?.read(graph, 0);
            declare_elements(
                &mut gather,
                [
                    (attribute.as_str(), *encoding),
                    (column.as_str(), *encoding),
                ],
            )?;
            compact_column(graph, &mut gather, column, attribute_stored(*encoding)?)?;
            gather.input_pin(attribute)?.connect(read)?;
        }
        graph.add_node(gather)
    };
    let particles = {
        let mut particles = HirBundle::new(Bundle::clone(&output_table));
        for (into, (_, _, column)) in gathered_into.iter().zip(&gather_kernel.columns) {
            let Some(id) = into else {
                continue;
            };
            particles
                .input_pin(id.as_str())?
                .connect(gather.output_pin_named(column)?)?;
        }
        particles
            .input_pin(shape_member()?.id.as_str())?
            .connect(add_shape_value(graph, parts.source.shape)?)?;
        graph.add_node(particles)
    };
    let sources_column = (gathered.iter().zip(&gather_kernel.columns))
        .find(|((key, _), _)| *key == AttributeKey::Source)
        .map(|(_, (_, _, column))| gather.output_pin_named(column))
        .transpose()?;
    Ok((particles.into_output_pin(), sources_column))
}

/// The deaths Table: the frame's deaths, copied out of the deaths buffers.
fn deaths_table_output(
    graph: &mut HirGraph,
    parts: &PoolParts,
    states: &StepStates,
) -> Result<OutputPin<TypedAtConstruction>> {
    let roles = stored_roles(parts.plan);
    let copy = {
        let mut copy =
            HirAllInOneComputePass::new(&deaths_copy_wgsl(&roles)?, TextureReads::NONE, &[])?;
        copy.label = Some("particle deaths Table".to_owned());
        let deaths_count = states.deaths_count.read(graph, 0);
        copy.invocation_count_x.connect(deaths_count);
        copy.input_pin(DEATHS_COUNT)?.connect(deaths_count)?;
        copy.input_pin(COPIED_COUNT)?
            .connect(constant_count(graph, 0))?;
        for (role, (encoding, state)) in &states.deaths {
            let deaths = state.read(graph, 0);
            // Written up to the count of the deaths copied, which counts it.
            let copied = graph.add_node(HirUninitializedBuffer::new(
                attribute_stored(*encoding)?,
                BufferLengthSlot::like(deaths.clone())?,
            )?);
            let (death, copied_column) = (deaths_binding(*role), copied_binding(*role));
            declare_elements(
                &mut copy,
                [
                    (death.as_str(), *encoding),
                    (copied_column.as_str(), *encoding),
                ],
            )?;
            copy.input_pin(&death)?.connect(deaths)?;
            copy.input_pin(&copied_column)?.connect(copied)?;
            copy.buffer_counted_by(&copied_binding(*role), COPIED_COUNT)?;
        }
        graph.add_node(copy)
    };
    let deaths = {
        let table = deaths_table(parts.plan, parts.source.dimension)?;
        let mut deaths = HirBundle::new(Bundle::from(table));
        for (role, _) in &roles {
            deaths
                .input_pin(role.slot_id().as_str())?
                .connect(copy.output_pin_named(&copied_binding(*role))?)?;
        }
        graph.add_node(deaths)
    };
    Ok(deaths.into_output_pin())
}

/// What a slot takes on the GPU: each stored attribute in its state, each role in the output
/// Table's column and the deaths Table's too, each Table spawner's column in the output Table's,
/// and its place in the alive lists and the dead stack.
fn slot_size_in_bytes(plan: &ParticleSystemPlan) -> Result<u64> {
    let mut size = 3 * buffer_element_size_in_bytes(&SLOT)?;
    for attribute in &plan.attributes {
        if attribute.storage != Storage::Folded {
            size += buffer_element_size_in_bytes(&attribute_stored(attribute.encoding)?)?;
        }
    }
    for (_, encoding) in stored_roles(plan) {
        size += 2 * buffer_element_size_in_bytes(&attribute_stored(encoding)?)?;
    }
    for (_, encoding) in plan.copied_columns() {
        size += buffer_element_size_in_bytes(&attribute_stored(encoding)?)?;
    }
    Ok(size)
}

/// What a pool's kernels share: the step's duration, the roles seeding random streams when a
/// rule draws random numbers, and the rules' run-time inputs.
struct KernelInputs<'a> {
    dt: OutputPin<DtyNumber>,
    roles: &'a RoleProducers,
    rule_arguments: &'a RuleArguments,
}

impl KernelInputs<'_> {
    /// A pass dispatching `kernel`, its `dt` and what seeds its random streams - unless no stage
    /// it runs reads them, which leaves it none - and its rules' inputs wired.
    fn pass(
        &self,
        graph: &mut HirGraph,
        kernel: &Kernel,
        label: &str,
    ) -> Result<HirAllInOneComputePass> {
        let mut pass = kernel.unwired_pass(label)?;
        if pass.has_input_pin("dt") {
            pass.input_pin("dt")?.connect(self.dt)?;
        }
        connect_random_seeds(&mut pass, |role| self.roles.producer_of(role))?;
        kernel.connect_inputs(graph, &mut pass, |input| {
            rule_argument(self.rule_arguments, input)
        })?;
        Ok(pass)
    }
}

/// The outer callee's states, each kept 1 frame back.
struct FrameStates {
    /// What its steps grow it to: its initial capacity before its first frame.
    capacity: StateSpec<DtyInteger>,
    /// An upper bound of the slots it needs (`HirPoolSnapshot`'s `needed`).
    needed: StateSpec<DtyInteger>,
    /// Every birth presized for so far, modulo 2^32.
    births_presized: StateSpec<DtyInteger>,
    finished: StateSpec<DtyBool>,
    just_finished: StateSpec<DtyEvent>,
}

impl FrameStates {
    fn new(initial_capacity: NonZeroU32) -> Self {
        let depth = NonZeroUsize::MIN;
        let integer = |value: i64| HirGraph::of_constant(Value::Integer(IntegerValue(value)));
        Self {
            capacity: StateSpec::new(
                StateId::named("capacity"),
                depth,
                integer(i64::from(initial_capacity.get())),
            ),
            needed: StateSpec::new(StateId::named("needed"), depth, integer(0)),
            births_presized: StateSpec::new(StateId::named("births presized"), depth, integer(0)),
            finished: StateSpec::new(
                StateId::named("finished"),
                depth,
                HirGraph::of_constant(Value::Bool(BoolValue(false))),
            ),
            just_finished: StateSpec::new(
                StateId::named("just finished"),
                depth,
                HirGraph::of_constant(Value::Event(EventValue::default())),
            ),
        }
    }
}

/// The inner callee's states, each kept 1 step back, each named by what it holds, never by its
/// place among the others, so a recompile keeps those it still has. Its capacity is its buffers',
/// never kept apart from them, so no failed step can leave the two disagreeing.
struct StepStates {
    counters: StateSpecOfEncoding,
    /// The slots of its living particles, and their count.
    alive: StateSpecOfEncoding,
    alive_count: StateSpec<DtyCount>,
    /// Its free slots, a stack, and their count.
    dead: StateSpecOfEncoding,
    dead_count: StateSpec<DtyCount>,
    /// Each stored attribute's slots.
    attributes: Vec<(AttributeKey, (Encoding, StateSpecOfEncoding))>,
    /// The frame's deaths so far, each stored role's column - as many as it has slots, which
    /// bounds the deaths of a frame stepping once - and their count, which a frame's first step
    /// empties.
    // TODO(Particles) kept whether or not anything reads the deaths Table - a second buffer per
    // stored role, an atomic append in every kill, the copy pass: a particle scene is compiled
    // once and shared, so whether a placement reads its deaths is not known when compiling it
    // (`283-Spawn from Table and Deaths Table.md`).
    deaths: Vec<(ElementRole, (Encoding, StateSpecOfEncoding))>,
    deaths_count: StateSpec<DtyCount>,
}

impl StepStates {
    /// Every state seeded as a pool of one slot, free - slot 0, the dead stack's zero - which
    /// its first step grows to the capacity it is given.
    fn new(plan: &ParticleSystemPlan) -> Result<Self> {
        let count_seed = |value| {
            let mut graph = HirGraph::new();
            let count = constant_count(&mut graph, value);
            graph.set_output(count);
            graph
        };
        let buffer = |id, encoding, length| -> Result<StateSpecOfEncoding> {
            let mut graph = HirGraph::new();
            let zeroed = {
                let zeroed = HirZeroedBuffer::new(
                    attribute_stored(encoding)?,
                    BufferLengthSlot::count(graph.add_node(HirConstant::new(IntegerValue(length)))),
                )?;
                graph.add_node(zeroed)
            };
            graph.set_output(zeroed);
            buffer_state(id, encoding, graph, &[], &[])
        };
        let depth = NonZeroUsize::MIN;
        let counters_length = counters_len(spawner_births(plan).len()) as i64;
        Ok(Self {
            counters: buffer(StateId::named("counters"), SLOT.encoding(), counters_length)?,
            alive: buffer(StateId::named("alive"), SLOT.encoding(), 1)?,
            alive_count: StateSpec::new(StateId::named("alive count"), depth, count_seed(0)),
            dead: buffer(StateId::named("dead"), SLOT.encoding(), 1)?,
            dead_count: StateSpec::new(StateId::named("dead count"), depth, count_seed(1)),
            attributes: (plan.attributes.iter())
                .filter(|attribute| attribute.storage != Storage::Folded)
                .map(|attribute| {
                    let id = attribute.key.state_id("attribute");
                    Ok((
                        attribute.key.clone(),
                        (attribute.encoding, buffer(id, attribute.encoding, 1)?),
                    ))
                })
                .collect::<Result<_>>()?,
            deaths: (stored_roles(plan).into_iter())
                .map(|(role, encoding)| {
                    let id = AttributeKey::of_table_role(role).state_id("deaths");
                    Ok((role, (encoding, buffer(id, encoding, 1)?)))
                })
                .collect::<Result<_>>()?,
            deaths_count: StateSpec::new(StateId::named("deaths count"), depth, count_seed(0)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{Attribute, Mode, PerGrid};
    use std::collections::BTreeMap;
    use std::num::NonZeroU32;

    fn plan(attributes: Vec<Attribute>) -> ParticleSystemPlan {
        ParticleSystemPlan {
            mode: Mode::Pool,
            attributes,
            births: Vec::new(),
            forces: Vec::new(),
            force_compositions: BTreeMap::new(),
            integrate: false,
            derive_velocity: false,
            advance_age: false,
            dies_of_age: true,
            constraints: Vec::new(),
            start_constraints: Vec::new(),
            evolve_order: Vec::new(),
            evolve_compositions: BTreeMap::new(),
            kills: Vec::new(),
            grids: PerGrid::default(),
            iterations: NonZeroU32::MIN,
        }
    }

    fn stored(role: ElementRole, encoding: Encoding) -> Attribute {
        Attribute {
            key: AttributeKey::Role(role),
            encoding,
            storage: Storage::ReadWrite,
        }
    }

    /// Each state of a pool's steps, by what it holds.
    fn ids(states: &StepStates) -> Vec<(String, StateId)> {
        let mut ids = vec![
            ("counters".to_owned(), states.counters.id()),
            ("alive".to_owned(), states.alive.id()),
            ("alive count".to_owned(), states.alive_count.id),
            ("dead".to_owned(), states.dead.id()),
            ("dead count".to_owned(), states.dead_count.id),
            ("deaths count".to_owned(), states.deaths_count.id),
        ];
        for (key, (_, state)) in &states.attributes {
            ids.push((format!("attribute {key:?}"), state.id()));
        }
        for (role, (_, state)) in &states.deaths {
            ids.push((format!("deaths {role:?}"), state.id()));
        }
        ids
    }

    /// A recompile adding an attribute - and a column of the deaths Table, before the others -
    /// keeps every other state, never seeding one from another's buffer.
    #[test]
    fn adding_an_attribute_keeps_every_other_state_s_id() {
        let vec2 = Encoding::Vector2;
        let before = StepStates::new(&plan(vec![
            stored(ElementRole::Position, vec2),
            stored(ElementRole::Velocity, vec2),
        ]))
        .unwrap();
        let after = StepStates::new(&plan(vec![
            stored(ElementRole::Age, Encoding::Number),
            stored(ElementRole::Position, vec2),
            stored(ElementRole::Velocity, vec2),
        ]))
        .unwrap();
        let after = ids(&after);
        for (state, id) in ids(&before) {
            assert!(after.contains(&(state.clone(), id)), "{state} changed id");
        }
    }
}
